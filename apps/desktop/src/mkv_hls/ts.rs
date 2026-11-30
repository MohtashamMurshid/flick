//! MPEG transport streams for AVPlayer: broadcast recordings (`.ts`),
//! camcorder AVCHD and Blu-ray M2TS (`.mts`, `.m2ts`). A transport stream
//! has no index, so opening one reads it through once: the PAT and PMT
//! name the streams, PES headers give each frame's time, and the slice
//! types of video PES packets give the keyframes segments start at.
//!
//! Timestamps are 33-bit 90 kHz counts that wrap every 26.5 hours, and a
//! recording can jump where programs or files were spliced. Each stream's
//! times are unwrapped against an epoch, a new epoch starts where its
//! decode times jump, and epochs are laid end to end on the output
//! timeline. The index keeps where each stream changes epoch, so reading
//! from any segment gives the same times.

use super::frames::Framing;
use super::mpeg2;
use super::nal::{self, Codec, ParameterSets};
use super::packets::{
    AudioFormat, AudioStream, Demux, Description, Read, Stamp, Unit, VideoCodec, VideoStream,
};
use super::{SubtitleScan, SubtitleTrack};
use crate::ffmpeg_rt::Parameters;
use crate::native_subtitles::{Update, bitmap, dvb, pgs};
use crate::playback::Track;
use crate::subtitles::Format;
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read as _, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const SYNC: u8 = 0x47;
pub(super) const CLOCK: i64 = 90_000;
pub(super) const NS: i64 = 1_000_000_000;
/// A jump in decode time beyond these starts a new epoch.
const JUMP_FORWARD: i64 = 10 * CLOCK;
const JUMP_BACK: i64 = CLOCK;
/// Video PES bytes kept for finding the picture type and parameter sets.
const HEAD: usize = 8192;
/// Segments are at least this long, in ns.
pub(super) const SEGMENT: i64 = 4 * NS;
/// A PES larger than this is damage, not a picture.
const MAX_PES: usize = 32 * 1024 * 1024;

/// Where packets are: 188 bytes, or 192 with a 4-byte timecode (M2TS),
/// or 204 with Reed-Solomon parity, from the first sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub size: usize,
    pub lead: usize,
    pub start: u64,
}

/// Packets from the first sync in `head`, which can follow a recorder's
/// own header (Topfield's `.rec` has one).
pub fn geometry(head: &[u8]) -> Result<Geometry> {
    for (size, lead) in [(188, 0), (192, 4), (204, 0)] {
        for start in 0..head.len().saturating_sub(4 * size + lead) {
            let synced = (0..5).all(|k| head.get(start + lead + k * size) == Some(&SYNC));
            if synced {
                return Ok(Geometry {
                    size,
                    lead,
                    start: start as u64,
                });
            }
        }
    }
    bail!("Not an MPEG transport stream")
}

/// Calls `visit` with each packet's file offset and its 188 bytes from
/// `from`, a packet start, until it returns false or the file ends.
/// Damaged stretches are skipped by finding the sync again.
fn packets(
    file: &mut File,
    geometry: Geometry,
    from: u64,
    mut visit: impl FnMut(u64, &[u8]) -> Result<bool>,
) -> Result<()> {
    const CHUNK: usize = 1 << 20;
    let size = geometry.size;
    let lead = geometry.lead;
    let mut buffer = vec![0u8; CHUNK];
    let (mut base, mut len, mut at) = (from, 0usize, 0usize);
    let mut eof = false;
    let mut lost = false;
    file.seek(SeekFrom::Start(from))?;
    loop {
        if !eof && len - at < 2 * size {
            buffer.copy_within(at..len, 0);
            base += at as u64;
            len -= at;
            at = 0;
            while len < buffer.len() {
                let read = file.read(&mut buffer[len..])?;
                if read == 0 {
                    eof = true;
                    break;
                }
                len += read;
            }
        }
        if at + size > len {
            return Ok(());
        }
        let synced = buffer[at + lead] == SYNC
            && (!lost || at + size + lead >= len || buffer[at + size + lead] == SYNC);
        if !synced {
            lost = true;
            at += 1;
            continue;
        }
        lost = false;
        if !visit(base + at as u64, &buffer[at + lead..at + lead + 188])? {
            return Ok(());
        }
        at += size;
    }
}

struct Packet<'a> {
    pid: u16,
    start: bool,
    scrambled: bool,
    payload: &'a [u8],
}

fn parse(packet: &[u8]) -> Option<Packet<'_>> {
    if packet[1] & 0x80 != 0 {
        return None;
    }
    let control = (packet[3] >> 4) & 3;
    let at = if control & 2 != 0 {
        5 + usize::from(packet[4])
    } else {
        4
    };
    Some(Packet {
        pid: (u16::from(packet[1] & 0x1f) << 8) | u16::from(packet[2]),
        start: packet[1] & 0x40 != 0,
        scrambled: packet[3] >> 6 != 0,
        payload: if control & 1 != 0 {
            packet.get(at..).unwrap_or_default()
        } else {
            &[]
        },
    })
}

/// A PSI section collected across packets.
#[derive(Default)]
struct Section {
    data: Vec<u8>,
    active: bool,
}

impl Section {
    fn push(&mut self, packet: &Packet<'_>) -> Option<&[u8]> {
        if packet.start {
            let pointer = usize::from(*packet.payload.first()?);
            self.data.clear();
            self.data
                .extend_from_slice(packet.payload.get(1 + pointer..)?);
            self.active = true;
        } else if self.active {
            self.data.extend_from_slice(packet.payload);
        } else {
            return None;
        }
        if self.data.len() >= 3 {
            let len = 3 + ((usize::from(self.data[1] & 0x0f) << 8) | usize::from(self.data[2]));
            if self.data.len() >= len {
                self.active = false;
                return Some(&self.data[..len]);
            }
        }
        None
    }
}

/// Program map PIDs from a PAT section, in order.
fn pat(section: &[u8]) -> Vec<u16> {
    if section.len() < 12 || section[0] != 0 {
        return Vec::new();
    }
    section[8..section.len() - 4]
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|entry| entry[0] != 0 || entry[1] != 0)
        .map(|entry| (u16::from(entry[2] & 0x1f) << 8) | u16::from(entry[3]))
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Video(VideoCodec),
    /// Video only libmpv plays, by libmpv's codec name.
    OtherVideo(&'static str),
    Audio(Option<Framing>, &'static str),
    Dvb {
        composition: u16,
        ancillary: u16,
    },
    Pgs,
    /// Subtitles only libmpv (and Flick's teletext reader) show.
    OtherSubtitle(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Es {
    pub pid: u16,
    pub kind: Kind,
    pub language: String,
    /// Blu-ray TrueHD, which carries an AC-3 version on the same PID.
    pub core: bool,
}

fn descriptors(mut data: &[u8], mut visit: impl FnMut(u8, &[u8])) {
    while data.len() >= 2 {
        let len = usize::from(data[1]);
        let Some(body) = data.get(2..2 + len) else {
            return;
        };
        visit(data[0], body);
        data = &data[2 + len..];
    }
}

fn language(code: &[u8]) -> String {
    String::from_utf8_lossy(code)
        .trim_matches(|c: char| c == '\0' || c.is_whitespace())
        .to_owned()
}

/// The elementary streams of a PMT section, in order.
pub fn pmt(section: &[u8]) -> Vec<Es> {
    if section.len() < 16 || section[0] != 2 {
        return Vec::new();
    }
    let end = section.len() - 4;
    let info = (usize::from(section[10] & 0x0f) << 8) | usize::from(section[11]);
    let mut hdmv = false;
    descriptors(
        section.get(12..12 + info).unwrap_or_default(),
        |tag, body| {
            if tag == 5 && body.starts_with(b"HDMV") {
                hdmv = true;
            }
        },
    );
    let mut streams = Vec::new();
    let mut at = 12 + info;
    while at + 5 <= end {
        let stream_type = section[at];
        let pid = (u16::from(section[at + 1] & 0x1f) << 8) | u16::from(section[at + 2]);
        let len = (usize::from(section[at + 3] & 0x0f) << 8) | usize::from(section[at + 4]);
        let body = section
            .get(at + 5..(at + 5 + len).min(end))
            .unwrap_or_default();
        at += 5 + len;
        let mut lang = String::new();
        let mut registration = [0u8; 4];
        let mut private = None;
        descriptors(body, |tag, data| match tag {
            0x0a if data.len() >= 3 => lang = language(&data[..3]),
            0x05 if data.len() >= 4 => registration.copy_from_slice(&data[..4]),
            0x59 if data.len() >= 8 => {
                lang = language(&data[..3]);
                private = Some(Kind::Dvb {
                    composition: u16::from_be_bytes([data[4], data[5]]),
                    ancillary: u16::from_be_bytes([data[6], data[7]]),
                });
            }
            0x56 | 0x46 => {
                if lang.is_empty() && data.len() >= 3 {
                    lang = language(&data[..3]);
                }
                private.get_or_insert(Kind::OtherSubtitle("dvb_teletext"));
            }
            0x6a => {
                private.get_or_insert(Kind::Audio(Some(Framing::Dolby), "ac3"));
            }
            0x7a => {
                private.get_or_insert(Kind::Audio(Some(Framing::Dolby), "eac3"));
            }
            0x7b | 0x73 => {
                private.get_or_insert(Kind::Audio(Some(Framing::Dts), "dts"));
            }
            0x7f => {
                private.get_or_insert(Kind::Audio(None, "ac4"));
            }
            _ => {}
        });
        let kind = match (stream_type, hdmv) {
            (0x1b, _) => Kind::Video(VideoCodec::H264),
            (0x24, _) => Kind::Video(VideoCodec::Hevc),
            // MPEG-1 video is refused once its sequence header is read.
            (0x01 | 0x02, _) => Kind::Video(VideoCodec::Mpeg2),
            (0x10, _) => Kind::OtherVideo("mpeg4"),
            (0xea, _) => Kind::OtherVideo("vc1"),
            (0x20, _) | (0x91, true) => continue, // MVC views, interactive graphics
            (0x03 | 0x04, _) => Kind::Audio(Some(Framing::Mpeg), "mp3"),
            (0x0f, _) => Kind::Audio(Some(Framing::Adts), "aac"),
            (0x11, _) => Kind::Audio(Some(Framing::Latm), "aac_latm"),
            (0x81, _) => Kind::Audio(Some(Framing::Dolby), "ac3"),
            (0x87, _) => Kind::Audio(Some(Framing::Dolby), "eac3"),
            (0x80, true) => Kind::Audio(None, "pcm_bluray"),
            // FFmpeg writes DTS and TrueHD with these types outside Blu-ray
            // too, and its demuxer finds them there by their content.
            (0x82, _) | (0x85 | 0x86 | 0xa2, true) => Kind::Audio(Some(Framing::Dts), "dts"),
            (0x83, _) => Kind::Audio(Some(Framing::TrueHd), "truehd"),
            (0x84 | 0xa1, true) => Kind::Audio(Some(Framing::Dolby), "eac3"),
            (0x90, true) => Kind::Pgs,
            (0x92, true) => Kind::OtherSubtitle("hdmv_text_subtitle"),
            (0x06, _) => match (private, &registration) {
                (Some(kind), _) => kind,
                (None, b"AC-3") => Kind::Audio(Some(Framing::Dolby), "ac3"),
                (None, b"EAC3") => Kind::Audio(Some(Framing::Dolby), "eac3"),
                (None, b"DTS1" | b"DTS2" | b"DTS3") => Kind::Audio(Some(Framing::Dts), "dts"),
                (None, b"Opus") => Kind::Audio(None, "opus"),
                _ => continue,
            },
            _ => continue,
        };
        streams.push(Es {
            pid,
            core: hdmv && stream_type == 0x83,
            kind,
            language: lang,
        });
    }
    streams
}

/// A PES header's payload offset, PTS and DTS.
pub(super) fn pes_header(data: &[u8]) -> Option<(usize, Option<i64>, Option<i64>)> {
    if data.len() < 9 || data[..3] != [0, 0, 1] {
        return None;
    }
    if matches!(
        data[3],
        0xbc | 0xbe | 0xbf | 0xf0 | 0xf1 | 0xf2 | 0xf8 | 0xff
    ) {
        return Some((6, None, None));
    }
    let flags = data[7] >> 6;
    let end = 9 + usize::from(data[8]);
    let time = |at: usize| -> Option<i64> {
        let b = data.get(at..at + 5)?;
        Some(
            (i64::from((b[0] >> 1) & 7) << 30)
                | (i64::from(b[1]) << 22)
                | (i64::from(b[2] >> 1) << 15)
                | (i64::from(b[3]) << 7)
                | i64::from(b[4] >> 1),
        )
    };
    let pts = if flags & 2 != 0 { time(9) } else { None };
    let dts = if flags == 3 { time(14) } else { None };
    (end <= data.len()).then_some((end, pts, dts))
}

/// A PES header's stream_id_extension (ISO/IEC 13818-1 2.4.3.7), which
/// tells the AC-3 frames a Blu-ray TrueHD stream carries (0x76) from its
/// own (0x72).
fn pes_extension_id(data: &[u8]) -> Option<u8> {
    if data.len() < 9 || data[..3] != [0, 0, 1] || data[7] & 1 == 0 {
        return None;
    }
    let flags = data[7];
    let mut at = 9;
    at += match flags >> 6 {
        2 => 5,
        3 => 10,
        _ => 0,
    };
    for (bit, size) in [(5, 6), (4, 3), (3, 1), (2, 1), (1, 2)] {
        if flags & (1 << bit) != 0 {
            at += size;
        }
    }
    let extension = *data.get(at)?;
    at += 1;
    if extension & 0x80 != 0 {
        at += 16; // private data
    }
    if extension & 0x40 != 0 {
        at += 1 + usize::from(*data.get(at)?); // pack header
    }
    if extension & 0x20 != 0 {
        at += 2; // packet sequence counter
    }
    if extension & 0x10 != 0 {
        at += 2; // P-STD buffer
    }
    if extension & 1 == 0 || data.get(at)? & 0x7f == 0 {
        return None;
    }
    let id = *data.get(at + 1)?;
    (id & 0x80 == 0).then_some(id)
}

/// Which PES of a Blu-ray TrueHD PID a stream takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Core {
    /// All of them: any other stream.
    All,
    /// The TrueHD stream, without the AC-3 frames carried beside it.
    Skip,
    /// The AC-3 frames: a track of their own, as FFmpeg lists them.
    Only,
}

impl Core {
    fn takes(self, pes: &[u8]) -> bool {
        let core = pes_extension_id(pes) == Some(0x76);
        match self {
            Self::All => true,
            Self::Skip => !core,
            Self::Only => core,
        }
    }
}

/// A 33-bit timestamp unwrapped against a reference, to within half the
/// wrap either way.
fn unwrap(raw: i64, reference: i64) -> i64 {
    let delta = (raw - reference).rem_euclid(1 << 33);
    reference
        + if delta >= 1 << 32 {
            delta - (1 << 33)
        } else {
            delta
        }
}

pub(super) fn ticks_ns(ticks: i64) -> i64 {
    let scaled = i128::from(ticks) * 100_000;
    ((scaled + scaled.signum() * 4) / 9) as i64
}

/// Times on the output timeline, from the scan's epochs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timing {
    /// Each epoch's reference timestamp, and what the output adds to an
    /// unwrapped time.
    epochs: Vec<(i64, i64)>,
    /// Per PID, the offsets of the PES packets where it enters each next
    /// epoch.
    switches: HashMap<u16, Vec<u64>>,
    video: u16,
}

impl Timing {
    /// The output time in ns of an unwrapped time in `epoch`.
    pub(super) fn output(&self, epoch: usize, unwrapped: i64) -> i64 {
        ticks_ns(unwrapped + self.epochs[epoch].1)
    }

    fn epoch(&self, pid: u16, offset: u64) -> usize {
        self.switches
            .get(&pid)
            .map_or(0, |list| list.partition_point(|&at| at <= offset))
            .min(self.epochs.len().saturating_sub(1))
    }

    /// The output time in ns of `raw` on `pid` at `offset`. Subtitles
    /// follow the video's epochs.
    pub(super) fn ns(&self, pid: u16, offset: u64, raw: i64) -> i64 {
        let pid = if pid == self.video || self.switches.contains_key(&pid) {
            pid
        } else {
            self.video
        };
        let (reference, delta) = self.epochs[self.epoch(pid, offset)];
        ticks_ns(unwrap(raw, reference) + delta)
    }
}

struct Epoch {
    reference: i64,
    first: i64,
    last: i64,
}

#[derive(Default)]
pub(super) struct Clock {
    epochs: Vec<Epoch>,
    streams: HashMap<u16, (usize, i64)>,
    switches: HashMap<u16, Vec<u64>>,
}

impl Clock {
    /// The epoch and unwrapped PTS of a PES, from its decode time `check`
    /// (its PTS when there is no DTS).
    pub(super) fn observe(&mut self, pid: u16, offset: u64, check: i64, pts: i64) -> (usize, i64) {
        if self.epochs.is_empty() {
            self.epochs.push(Epoch {
                reference: check,
                first: i64::MAX,
                last: i64::MIN,
            });
        }
        let latest = self.epochs.len() - 1;
        // A stream first seen after a splice joins the epoch its time fits.
        let fits = |epoch: &Epoch| {
            let time = unwrap(check, epoch.reference);
            epoch.first > epoch.last
                || (epoch.first - JUMP_FORWARD..=epoch.last + JUMP_FORWARD).contains(&time)
        };
        let (mut epoch, last) = self.streams.get(&pid).map_or_else(
            || {
                let epoch = (0..=latest)
                    .rev()
                    .find(|&epoch| fits(&self.epochs[epoch]))
                    .unwrap_or(latest);
                (epoch, None)
            },
            |&(epoch, last)| (epoch, Some(last)),
        );
        let mut unwrapped = unwrap(check, self.epochs[epoch].reference);
        if let Some(last) = last
            && (unwrapped - last > JUMP_FORWARD || last - unwrapped > JUMP_BACK)
        {
            if epoch == latest {
                self.epochs.push(Epoch {
                    reference: check,
                    first: i64::MAX,
                    last: i64::MIN,
                });
            }
            epoch += 1;
            self.switches.entry(pid).or_default().push(offset);
            unwrapped = unwrap(check, self.epochs[epoch].reference);
        }
        self.streams.insert(pid, (epoch, unwrapped));
        let pts = unwrap(pts, self.epochs[epoch].reference);
        let entry = &mut self.epochs[epoch];
        entry.first = entry.first.min(pts);
        entry.last = entry.last.max(pts);
        (epoch, pts)
    }

    /// Lays the epochs end to end from zero: the timing, and where the
    /// last ends in ticks.
    pub(super) fn timing(self, video: u16, frame: i64) -> (Timing, i64) {
        let mut epochs = Vec::with_capacity(self.epochs.len());
        let mut end = 0;
        for epoch in &self.epochs {
            if epoch.first > epoch.last {
                epochs.push((epoch.reference, end - epoch.reference));
                continue;
            }
            let delta = end - epoch.first;
            epochs.push((epoch.reference, delta));
            end = epoch.last + delta + frame;
        }
        (
            Timing {
                epochs,
                switches: self.switches,
                video,
            },
            end,
        )
    }
}

/// Typical spacing of the first presentation times: the frame duration.
fn frame_ticks(pts: &[i64]) -> i64 {
    let mut sorted = pts.to_vec();
    sorted.sort_unstable();
    let mut gaps: Vec<i64> = sorted
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|gap| (1..CLOCK).contains(gap))
        .collect();
    gaps.sort_unstable();
    gaps.get(gaps.len() / 2).copied().unwrap_or(0)
}

/// Whether a picture can start a segment, from the start of its PES
/// payload, adding the parameter sets it carries; None until there is
/// enough to tell.
fn picture_kind(codec: Codec, head: &[u8], ended: bool, sets: &mut ParameterSets) -> Option<bool> {
    let mut recovery = false;
    let mut units = nal::units(head).peekable();
    while let Some(unit) = units.next() {
        let whole = ended || units.peek().is_some();
        let kind = codec.kind(unit);
        if whole && matches!((codec, kind), (Codec::H264, 7 | 8) | (Codec::Hevc, 32..=34)) {
            sets.add(codec, unit);
        }
        match codec {
            Codec::H264 if kind == 6 && whole => recovery |= sei_has_recovery_point(unit),
            Codec::H264 if kind == 5 => return Some(true),
            Codec::H264 if kind == 1 => {
                let rbsp = nal::rbsp(&unit[..unit.len().min(16)]);
                let mut bits = nal::Bits::new(&rbsp[1..]);
                let intra = bits.ue().is_ok() && bits.ue().is_ok_and(|kind| kind % 5 == 2);
                return Some(intra && recovery);
            }
            Codec::Hevc if codec.is_slice(kind) => return Some(codec.is_random_access(kind)),
            _ => {}
        }
    }
    ended.then_some(false)
}

fn sei_has_recovery_point(nal: &[u8]) -> bool {
    let rbsp = nal::rbsp(nal);
    let mut at = 1;
    let value = |at: &mut usize| {
        let mut sum = 0usize;
        while let Some(&byte) = rbsp.get(*at) {
            sum += usize::from(byte);
            *at += 1;
            if byte != 0xff {
                break;
            }
        }
        sum
    };
    while at + 1 < rbsp.len() {
        let kind = value(&mut at);
        let size = value(&mut at);
        if kind == 6 {
            return true;
        }
        at += size;
    }
    false
}

struct VideoPes {
    offset: u64,
    stamp: Option<(usize, i64)>,
    head: Vec<u8>,
    done: bool,
}

#[derive(Clone, Copy)]
struct Key {
    offset: u64,
    epoch: usize,
    /// The earliest presentation time in its group of pictures: the
    /// keyframe's own, or for MPEG-2's open GOPs, that of the B frames
    /// shown before the I frame, which the segment keeps.
    pts: i64,
}

struct AudioScan {
    pid: u16,
    core: Core,
    /// PES starts: offset, epoch, unwrapped PTS.
    pes: Vec<(u64, usize, i64)>,
    first: Vec<u8>,
    collecting: bool,
}

#[derive(Clone, Copy)]
enum Role {
    Video,
    Audio(usize),
}

#[derive(Default)]
struct Scan {
    pat: Section,
    pmts: Vec<(u16, Section)>,
    streams: Option<Vec<Es>>,
    roles: HashMap<u16, Role>,
    clock: Clock,
    video: Option<VideoPes>,
    codec: Option<VideoCodec>,
    keys: Vec<Key>,
    sets: ParameterSets,
    /// H.264 picture order fields, once an SPS says pictures can be
    /// fields, to look for field-coded pictures.
    interlaced: Option<nal::Order>,
    fields: bool,
    /// The H.264 first field waiting for its second: its parity (bottom)
    /// and frame number.
    open_field: Option<(bool, u32)>,
    /// Frames whose fields came top first, and bottom first.
    field_order: (u32, u32),
    /// MPEG-2: the first sequence header, the first pictures, and the
    /// first field waiting for its second (structure, temporal reference).
    sequence: Option<mpeg2::Sequence>,
    pictures: Vec<mpeg2::Picture>,
    open_picture: Option<(u8, u16)>,
    first_pts: Vec<i64>,
    audio: Vec<AudioScan>,
    /// The first PES the scan timed: packets before the program map was
    /// read are not on the timeline.
    first_offset: Option<u64>,
    error: Option<anyhow::Error>,
    packets: u64,
}

impl Scan {
    fn packet(&mut self, offset: u64, raw: &[u8]) -> bool {
        self.packets += 1;
        let Some(packet) = parse(raw) else {
            return true;
        };
        if self.streams.is_none() {
            if packet.pid == 0 {
                if let Some(section) = self.pat.push(&packet) {
                    for pid in pat(section) {
                        if !self.pmts.iter().any(|(known, _)| *known == pid) {
                            self.pmts.push((pid, Section::default()));
                        }
                    }
                }
            } else if let Some((_, section)) =
                self.pmts.iter_mut().find(|(pid, _)| *pid == packet.pid)
                && let Some(section) = section.push(&packet)
            {
                let streams = pmt(section);
                if streams
                    .iter()
                    .any(|es| matches!(es.kind, Kind::Video(_) | Kind::OtherVideo(_)))
                    && let Err(error) = self.program(streams)
                {
                    self.error = Some(error);
                    return false;
                }
            }
            // A recording without tables in its first 64 MB is not one.
            if self.packets > 350_000 && self.streams.is_none() {
                self.error = Some(anyhow::anyhow!("No program map with video"));
                return false;
            }
            return true;
        }
        let Some(&role) = self.roles.get(&packet.pid) else {
            return true;
        };
        if packet.scrambled {
            self.error = Some(anyhow::anyhow!("The transport stream is scrambled"));
            return false;
        }
        if packet.start {
            self.first_offset.get_or_insert(offset);
        }
        match role {
            Role::Video => self.video_packet(offset, &packet),
            Role::Audio(index) => self.audio_packet(index, offset, &packet),
        }
        true
    }

    fn program(&mut self, streams: Vec<Es>) -> Result<()> {
        let video = streams
            .iter()
            .find(|es| matches!(es.kind, Kind::Video(_) | Kind::OtherVideo(_)))
            .context("Missing video")?;
        let codec = match &video.kind {
            Kind::Video(codec) => *codec,
            Kind::OtherVideo(name) => bail!("Unsupported video codec {name}"),
            _ => unreachable!(),
        };
        self.codec = Some(codec);
        self.roles.insert(video.pid, Role::Video);
        let audio: Vec<_> = streams
            .iter()
            .filter(|es| matches!(es.kind, Kind::Audio(..)))
            .collect();
        match audio.first().map(|es| &es.kind) {
            Some(Kind::Audio(Some(_), _)) => {}
            Some(Kind::Audio(None, name)) if decoder_name(name).is_some() => {}
            Some(Kind::Audio(None, name)) => bail!("Unsupported audio codec {name}"),
            _ => bail!("Missing audio"),
        }
        for es in audio {
            self.roles.insert(es.pid, Role::Audio(self.audio.len()));
            let truehd = es.core;
            let scan = |core| AudioScan {
                pid: es.pid,
                core,
                pes: Vec::new(),
                first: Vec::new(),
                collecting: false,
            };
            if truehd {
                // Blu-ray TrueHD carries an AC-3 version beside it, which
                // FFmpeg, and so libmpv, lists as the next track.
                self.audio.push(scan(Core::Skip));
                self.audio.push(scan(Core::Only));
            } else {
                self.audio.push(scan(Core::All));
            }
        }
        self.streams = Some(streams);
        Ok(())
    }

    fn video_packet(&mut self, offset: u64, packet: &Packet<'_>) {
        let codec = self.codec.expect("Video codec is known with the program");
        if packet.start {
            self.finish_video(codec, true);
            let Some((at, pts, dts)) = pes_header(packet.payload) else {
                self.video = None;
                return;
            };
            let stamp = pts.map(|pts| {
                self.clock
                    .observe(packet.pid, offset, dts.unwrap_or(pts), pts)
            });
            self.video = Some(VideoPes {
                offset,
                stamp,
                head: packet.payload[at..].to_vec(),
                done: false,
            });
        } else if let Some(pes) = &mut self.video
            && !pes.done
        {
            pes.head.extend_from_slice(packet.payload);
        }
        if self
            .video
            .as_ref()
            .is_some_and(|pes| !pes.done && pes.head.len() >= HEAD)
        {
            self.finish_video(codec, false);
        }
    }

    /// Decides whether the PES in progress is a keyframe, once its head is
    /// long enough or it has ended.
    fn finish_video(&mut self, codec: VideoCodec, ended: bool) {
        let Some(codec) = codec.nal() else {
            self.finish_mpeg2(ended);
            return;
        };
        let Some(pes) = &mut self.video else {
            return;
        };
        if pes.done {
            return;
        }
        let mut sets = ParameterSets::default();
        let key = picture_kind(codec, &pes.head, ended, &mut sets);
        if key.is_none() && pes.head.len() < HEAD {
            return;
        }
        // A frame's second field, in its own packet: never a keyframe, and
        // timed by the first.
        let mut second = false;
        if let Some(order) = &self.interlaced
            && let Some(slice) = nal::units(&pes.head).find(|unit| codec.is_slice(codec.kind(unit)))
        {
            let field = nal::h264_slice_field(order, slice).ok().flatten();
            second = field.is_some_and(|(bottom, number)| {
                self.open_field
                    .is_some_and(|(open, at)| open != bottom && at == number)
            });
            if second && let Some((bottom, _)) = self.open_field {
                self.fields = true;
                if bottom {
                    self.field_order.1 += 1;
                } else {
                    self.field_order.0 += 1;
                }
            }
            self.open_field = field.filter(|_| !second);
        }
        pes.done = true;
        pes.head = Vec::new();
        if !second
            && let Some((0, pts)) = pes.stamp
            && self.first_pts.len() < 64
        {
            self.first_pts.push(pts);
        }
        if key == Some(true)
            && !second
            && let Some((epoch, pts)) = pes.stamp
        {
            self.keys.push(Key {
                offset: pes.offset,
                epoch,
                pts,
            });
            for set in sets.vps.iter().chain(&sets.sps).chain(&sets.pps) {
                self.sets.add(codec, set);
            }
            if codec == Codec::H264
                && self.interlaced.is_none()
                && let Ok(picture) = self.sets.picture(codec)
                && picture.interlaced
            {
                self.interlaced = Some(picture.order);
            }
        }
    }

    /// MPEG-2: keyframes are I frames after a sequence header has been
    /// seen; their groups start at their earliest picture.
    fn finish_mpeg2(&mut self, ended: bool) {
        let Some(pes) = &mut self.video else {
            return;
        };
        if pes.done {
            return;
        }
        let picture = mpeg2::picture(&pes.head);
        if picture.is_none() && !ended && pes.head.len() < HEAD {
            return;
        }
        if mpeg2::start_codes(&pes.head).any(|(_, code)| code == 0xb3) {
            match (mpeg2::sequence(&pes.head), &self.sequence) {
                (Ok(sequence), None) => self.sequence = Some(sequence),
                (Ok(sequence), Some(first)) => {
                    if let Err(error) = mpeg2::same_format(first, &sequence) {
                        self.error.get_or_insert(error);
                    }
                }
                (Err(error), None) => {
                    self.error.get_or_insert(error);
                }
                (Err(_), Some(_)) => {}
            }
        }
        let (offset, stamp) = (pes.offset, pes.stamp);
        pes.done = true;
        pes.head = Vec::new();
        let Some(picture) = picture else {
            return;
        };
        if self.pictures.len() < 64 {
            self.pictures.push(picture);
        }
        let second = picture.is_field()
            && self.open_picture.is_some_and(|(structure, reference)| {
                structure != picture.structure && reference == picture.temporal_reference
            });
        self.open_picture = (picture.is_field() && !second)
            .then_some((picture.structure, picture.temporal_reference));
        let Some((epoch, pts)) = stamp else {
            return;
        };
        if !second && epoch == 0 && self.first_pts.len() < 64 {
            self.first_pts.push(pts);
        }
        if picture.kind == 1 && !second && self.sequence.is_some() {
            self.keys.push(Key { offset, epoch, pts });
        } else if let Some(key) = self.keys.last_mut()
            && key.epoch == epoch
        {
            key.pts = key.pts.min(pts);
        }
    }

    fn audio_packet(&mut self, mut index: usize, offset: u64, packet: &Packet<'_>) {
        if self.audio[index].core != Core::All {
            // The TrueHD stream or the AC-3 one beside it on the same PID.
            if packet.start {
                self.audio[index].collecting = false;
                self.audio[index + 1].collecting = false;
                if !self.audio[index].core.takes(packet.payload) {
                    index += 1;
                }
            } else if self.audio[index + 1].collecting {
                index += 1;
            }
        }
        let scan = &mut self.audio[index];
        if packet.start {
            scan.collecting = false;
            let Some((at, pts, _)) = pes_header(packet.payload) else {
                return;
            };
            if let Some(pts) = pts {
                let (epoch, pts) = self.clock.observe(scan.pid, offset, pts, pts);
                scan.pes.push((offset, epoch, pts));
                // LATM can send its configuration only every few frames.
                scan.collecting = scan.first.len() < 32 * 1024;
            }
            if scan.collecting {
                scan.first.extend_from_slice(&packet.payload[at..]);
            }
        } else if scan.collecting && scan.first.len() < 64 * 1024 {
            scan.first.extend_from_slice(packet.payload);
        }
    }

    fn finish(mut self, file: File, geometry: Geometry) -> Result<(Ts, Description)> {
        let codec = self.codec.context("No program map with video")?;
        self.finish_video(codec, true);
        let streams = self.streams.take().context("No program map")?;
        ensure!(!self.keys.is_empty(), "No video keyframes");
        if codec == VideoCodec::Mpeg2 {
            ensure!(self.sequence.is_some(), "Missing MPEG-2 sequence header");
        } else {
            ensure!(
                self.sets.sps.len() == 1 && !self.sets.pps.is_empty(),
                "Video parameter sets change or are missing"
            );
        }
        let video_pid = streams
            .iter()
            .find(|es| matches!(es.kind, Kind::Video(_)))
            .map(|es| es.pid)
            .context("Missing video")?;
        let frame = match self
            .sequence
            .as_ref()
            .and_then(|sequence| sequence.frame_ns)
        {
            Some(ns) => (i64::try_from(ns)? * CLOCK + NS / 2) / NS,
            None => frame_ticks(&self.first_pts),
        };
        let (timing, end) = std::mem::take(&mut self.clock).timing(video_pid, frame);
        let timing = Arc::new(timing);
        let output = |epoch: usize, unwrapped: i64| timing.output(epoch, unwrapped);
        let duration = ticks_ns(end);
        let mut cuts: Vec<Cut> = Vec::new();
        for key in &self.keys {
            let time = output(key.epoch, key.pts);
            let last = cuts.last().map(|cut| cut.time);
            if last.is_none_or(|last| time >= last + SEGMENT && duration - time >= NS) {
                cuts.push(Cut {
                    time,
                    video: key.offset,
                    start: key.offset,
                    audio_end: Vec::new(),
                });
            }
        }
        let audio_pes: Vec<Vec<(u64, i64)>> = self
            .audio
            .iter()
            .map(|scan| {
                scan.pes
                    .iter()
                    .map(|&(offset, epoch, pts)| (offset, output(epoch, pts)))
                    .collect()
            })
            .collect();
        cuts[0].start = self.first_offset.unwrap_or(geometry.start);
        for index in 0..cuts.len() {
            let next = cuts.get(index + 1).map(|cut| cut.time);
            let time = cuts[index].time;
            let mut start = cuts[index].start;
            let mut ends = Vec::with_capacity(audio_pes.len());
            for pes in &audio_pes {
                // The last PES starting at or before the cut holds its
                // first frame.
                if index > 0
                    && let Some(&(offset, _)) = pes.iter().rev().find(|(_, t)| *t <= time)
                {
                    start = start.min(offset);
                }
                ends.push(next.map_or(u64::MAX, |next| {
                    pes.iter()
                        .find(|(_, t)| *t >= next)
                        .map_or(u64::MAX, |(offset, _)| *offset)
                }));
            }
            cuts[index].start = start;
            cuts[index].audio_end = ends;
        }
        let mut audio = Vec::new();
        for (scan, pes) in self.audio.iter().zip(&audio_pes) {
            let es = streams
                .iter()
                .find(|es| es.pid == scan.pid && matches!(es.kind, Kind::Audio(..)))
                .context("Missing audio stream")?;
            let (framing, name) = match (&es.kind, scan.core) {
                (_, Core::Only) => (Some(Framing::Dolby), "ac3"),
                (Kind::Audio(framing, name), _) => (*framing, *name),
                _ => unreachable!(),
            };
            let first = framing.and_then(|framing| first_frame(framing, &scan.first));
            let codec = match (framing, &first) {
                (Some(Framing::Mpeg), Some(first)) => {
                    match super::frames::mpeg(first).map(|header| header.layer) {
                        Ok(2) => "mp2",
                        Ok(1) => "mp1",
                        _ => name,
                    }
                }
                // E-AC-3, or an AC-3 core with E-AC-3's dependent
                // substreams, as FFmpeg names them.
                (Some(Framing::Dolby), Some(first))
                    if first[5] >> 3 > 10
                        || super::frames::dolby(first)
                            .ok()
                            .and_then(|frame| first.get(frame.len..))
                            .is_some_and(super::frames::is_dependent) =>
                {
                    "eac3"
                }
                (Some(Framing::Dolby), Some(_)) => "ac3",
                _ => name,
            };
            let decoder = audio_decoder(framing, codec, first.as_deref(), &scan.first);
            let format = match (framing, first) {
                (Some(framing), Some(first)) => AudioFormat::Frames {
                    framing,
                    first,
                    config: None,
                },
                (None, _) if decoder.is_some() => AudioFormat::Units,
                _ => AudioFormat::Other,
            };
            audio.push(AudioStream {
                format,
                decoder,
                codec: codec.into(),
                language: es.language.clone(),
                title: String::new(),
                origin: pes.first().map_or(0, |pes| pes.1),
            });
        }
        let mut subtitle_tracks = Vec::new();
        let mut subtitles = Vec::new();
        for (index, es) in streams
            .iter()
            .filter(|es| {
                matches!(
                    es.kind,
                    Kind::Dvb { .. } | Kind::Pgs | Kind::OtherSubtitle(_)
                )
            })
            .enumerate()
        {
            let id = i64::try_from(index + 1)?;
            let (codec, format, private) = match es.kind {
                Kind::Dvb {
                    composition,
                    ancillary,
                } => (
                    "dvb_subtitle",
                    Some(Format::Dvb),
                    [composition.to_be_bytes(), ancillary.to_be_bytes()].concat(),
                ),
                Kind::Pgs => ("hdmv_pgs_subtitle", Some(Format::Pgs), Vec::new()),
                Kind::OtherSubtitle(name) => (name, None, Vec::new()),
                _ => unreachable!(),
            };
            subtitle_tracks.push(Track {
                id,
                kind: "sub".into(),
                language: es.language.clone(),
                codec: Some(codec.into()),
                ..Default::default()
            });
            subtitles.push(SubtitleTrack::new(id, u64::from(es.pid), format, &private));
        }
        let scan = subtitles
            .iter()
            .any(|track| track.format.is_some())
            .then(|| {
                SubtitleScan::Ts(Subtitles {
                    geometry,
                    timing: timing.clone(),
                })
            });
        // Interlaced video, and whether its top field comes first.
        let fields = match codec {
            VideoCodec::Mpeg2 => self
                .sequence
                .as_ref()
                .filter(|sequence| mpeg2::interlaced(sequence, &self.pictures))
                .map(|_| {
                    self.pictures.first().is_none_or(|picture| {
                        if picture.is_field() {
                            picture.structure == 1
                        } else {
                            picture.top_field_first
                        }
                    })
                }),
            VideoCodec::H264 => {
                let mbaff = self
                    .sets
                    .picture(Codec::H264)
                    .is_ok_and(|picture| picture.order.mbaff);
                (self.fields || mbaff).then_some(self.field_order.0 >= self.field_order.1)
            }
            VideoCodec::Hevc => None,
        };
        let pairing = self.interlaced.take().filter(|_| self.fields);
        let video = VideoStream {
            codec,
            sets: self.sets,
            annexb: true,
            frame_ns: (frame > 0).then(|| ticks_ns(frame) as u64),
            sequence: self.sequence.take(),
            fields,
        };
        let times = cuts.iter().map(|cut| cut.time).collect();
        Ok((
            Ts {
                file,
                geometry,
                codec,
                frame_ns: ticks_ns(frame.max(1)),
                pairing,
                video: video_pid,
                audio: self
                    .audio
                    .iter()
                    .map(|scan| (scan.pid, scan.core))
                    .collect(),
                timing,
                cuts,
                times,
            },
            Description {
                video,
                audio,
                subtitle_tracks,
                subtitles,
                scan,
                chapters: Vec::new(),
                duration,
                precision: NS / CLOCK,
            },
        ))
    }
}

/// The first whole frame of an audio PES payload; for LATM, every frame
/// from the first, since the first with a configuration can come later;
/// for Dolby, with the dependent substreams that follow it.
pub(super) fn first_frame(framing: Framing, data: &[u8]) -> Option<Vec<u8>> {
    let at = super::frames::resync(framing, data)?;
    if framing == Framing::Latm {
        return Some(data[at..].to_vec());
    }
    let frame = super::frames::frame(framing, &data[at..]).ok()?;
    let mut end = at + frame.len;
    while framing == Framing::Dolby
        && let Some(rest) = data.get(end..)
        && super::frames::is_dependent(rest)
        && let Ok(next) = super::frames::dolby(rest)
        && end + next.len <= data.len()
    {
        end += next.len;
    }
    data.get(at..end).map(<[u8]>::to_vec)
}

/// libavcodec's decoder for a stream libmpv names `name`, for the streams
/// a transport stream carries and Flick can frame.
pub fn decoder_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "dts" => "dca",
        "truehd" => "truehd",
        "pcm_bluray" => "pcm_bluray",
        // FFmpeg's E-AC-3 decoder decodes AC-3 too, and an AC-3 core with
        // a dependent E-AC-3 substream as Blu-ray has.
        "ac3" | "eac3" => "eac3",
        "mp1" => "mp1float",
        "mp2" => "mp2float",
        "mp3" => "mp3float",
        "aac" => "aac",
        "aac_latm" => "aac_latm",
        _ => return None,
    })
}

/// The decoder and its parameters for a stream, from its first frame (or,
/// for Blu-ray LPCM, its first PES's header).
pub(super) fn audio_decoder(
    framing: Option<Framing>,
    name: &str,
    first: Option<&[u8]>,
    data: &[u8],
) -> Option<Parameters> {
    let decoder = decoder_name(name)?;
    let (rate, channels, bits) = match (framing, first) {
        (None, _) => {
            let header = super::frames::lpcm(data).ok()?;
            (header.rate, header.channels, header.bits)
        }
        (Some(Framing::Adts), Some(first)) => {
            let header = super::frames::adts(first).ok()?;
            (header.frame.rate, u16::from(header.channels), 0)
        }
        (Some(Framing::Mpeg), Some(first)) => {
            let header = super::frames::mpeg(first).ok()?;
            (header.frame.rate, header.channels, 0)
        }
        (Some(Framing::Latm), Some(first)) => {
            let mux = super::frames::latm_config(first).ok()?;
            (mux.rate, mux.channels, 0)
        }
        (Some(framing), Some(first)) => (super::frames::frame(framing, first).ok()?.rate, 2, 0),
        (Some(_), None) => return None,
    };
    Some(Parameters {
        decoder,
        rate,
        channels,
        bits,
        block_align: 0,
        extradata: Vec::new(),
    })
}

struct Cut {
    time: i64,
    /// The keyframe's PES.
    video: u64,
    /// Where reading starts: the keyframe, or audio for the same time
    /// muxed before it.
    start: u64,
    /// Per audio stream, the first PES at or after the next cut: its
    /// frames for this segment are all before it.
    audio_end: Vec<u64>,
}

pub struct Ts {
    file: File,
    geometry: Geometry,
    codec: VideoCodec,
    /// A frame's duration in ns, for MPEG-2 pictures without a time.
    frame_ns: i64,
    /// H.264 picture order fields when frames are coded as two fields,
    /// which units pair.
    pairing: Option<nal::Order>,
    video: u16,
    /// Each audio stream's PID, and which of its PES it takes.
    audio: Vec<(u16, Core)>,
    timing: Arc<Timing>,
    cuts: Vec<Cut>,
    times: Vec<i64>,
}

impl Ts {
    /// Reads the file through and describes it, or says why AVPlayer
    /// can't play it.
    pub fn open(path: &Path) -> Result<(Self, Description)> {
        let mut file = File::open(path)?;
        let mut head = vec![0; 64 * 1024];
        let mut read = 0;
        while read < head.len() {
            let more = file.read(&mut head[read..])?;
            if more == 0 {
                break;
            }
            read += more;
        }
        let geometry = geometry(&head[..read])?;
        let mut scan = Scan::default();
        packets(&mut file, geometry, geometry.start, |offset, packet| {
            Ok(scan.packet(offset, packet))
        })?;
        if let Some(error) = scan.error.take() {
            return Err(error);
        }
        scan.finish(file, geometry)
    }
}

/// A PES being collected while reading a segment.
struct Collect {
    offset: u64,
    pts: Option<i64>,
    data: Vec<u8>,
}

impl Demux for Ts {
    fn cuts(&self) -> &[i64] {
        &self.times
    }

    fn read(&mut self, number: usize, with_video: bool, audio: Option<usize>) -> Result<Read> {
        let cut = &self.cuts[number];
        let (first_video, video_end) = (
            cut.video,
            self.cuts
                .get(number + 1)
                .map_or(u64::MAX, |next| next.video),
        );
        let audio_end = audio.map_or(0, |audio| cut.audio_end[audio]);
        let (audio_pid, core) = audio.map_or((u16::MAX, Core::All), |audio| self.audio[audio]);
        let video_pid = self.video;
        let mpeg2 = self.codec == VideoCodec::Mpeg2;
        // MPEG-2: the next segment's keyframe packet, read too, since it
        // can end this segment's last picture.
        let mut boundary: Option<usize> = None;
        let timing = self.timing.clone();
        let mut read = Read::default();
        let (mut video, mut sound): (Option<Collect>, Option<Collect>) = (None, None);
        let (mut video_done, mut audio_done) = (!with_video, audio.is_none());
        // Video alone starts at its keyframe; audio can be muxed before it.
        let from = if audio.is_none() {
            cut.video
        } else {
            cut.start
        };
        let mut bytes = 0usize;
        let mut error = None;
        let finish = |collect: Option<Collect>, pid: u16, key: bool| -> Option<Unit> {
            let collect = collect?;
            Some(Unit {
                data: collect.data,
                stamp: collect.pts.map_or(Stamp::Follows, |raw| {
                    Stamp::Frame(timing.ns(pid, collect.offset, raw))
                }),
                key,
            })
        };
        packets(&mut self.file, self.geometry, from, |offset, raw| {
            let Some(packet) = parse(raw) else {
                return Ok(true);
            };
            let is_video = packet.pid == video_pid && !video_done;
            let is_audio = packet.pid == audio_pid && !audio_done;
            if !is_video && !is_audio {
                return Ok(true);
            }
            let (collect, end) = if is_video {
                (&mut video, video_end)
            } else {
                (&mut sound, audio_end)
            };
            if packet.start {
                if let Some(unit) = finish(collect.take(), packet.pid, false) {
                    if is_video {
                        read.video.push(unit);
                    } else {
                        read.audio.push(unit);
                    }
                }
                if is_video && mpeg2 && offset >= end && boundary.is_none() {
                    boundary = Some(read.video.len());
                } else if offset >= end {
                    if is_video {
                        video_done = true;
                    } else {
                        audio_done = true;
                    }
                    return Ok(!(video_done && audio_done));
                }
                if (is_video && offset < first_video) || (!is_video && !core.takes(packet.payload))
                {
                    return Ok(true);
                }
                let Some((at, pts, _)) = pes_header(packet.payload) else {
                    return Ok(true);
                };
                *collect = Some(Collect {
                    offset,
                    pts,
                    data: packet.payload[at..].to_vec(),
                });
            } else if let Some(collect) = collect {
                collect.data.extend_from_slice(packet.payload);
                bytes += packet.payload.len();
                if collect.data.len() > MAX_PES || bytes > 512 * 1024 * 1024 {
                    error = Some(anyhow::anyhow!("Transport stream segment is too large"));
                    return Ok(false);
                }
            }
            Ok(true)
        })?;
        if let Some(error) = error {
            return Err(error);
        }
        if !video_done && let Some(unit) = finish(video.take(), video_pid, false) {
            read.video.push(unit);
        }
        if !audio_done && let Some(unit) = finish(sound.take(), audio_pid, false) {
            read.audio.push(unit);
        }
        let Some(codec) = self.codec.nal() else {
            let stop =
                boundary.map(|index| read.video[..index].iter().map(|unit| unit.data.len()).sum());
            let packets = std::mem::take(&mut read.video)
                .into_iter()
                .map(|unit| {
                    let pts = match unit.stamp {
                        Stamp::Frame(ns) => Some(ns),
                        _ => None,
                    };
                    (unit.data, pts)
                })
                .collect();
            read.video = mpeg2::units(packets, stop, self.frame_ns);
            return Ok(read);
        };
        // The cut's PES is its keyframe; others are found by the core.
        if let Some(first) = read.video.first_mut() {
            first.key = true;
        }
        for unit in read.video.iter_mut().skip(1) {
            let head = &unit.data[..unit.data.len().min(HEAD)];
            unit.key = picture_kind(codec, head, true, &mut ParameterSets::default()) == Some(true);
        }
        if let Some(order) = &self.pairing {
            read.video = pair_fields(order, std::mem::take(&mut read.video));
        }
        Ok(read)
    }
}

/// Joins the two fields of each H.264 frame, which a transport stream can
/// carry in packets of their own, into one unit: MP4 keeps a frame's two
/// fields in one sample, and VideoToolbox decodes them to one frame.
fn pair_fields(order: &nal::Order, units: Vec<Unit>) -> Vec<Unit> {
    let field = |unit: &Unit| {
        nal::units(&unit.data)
            .find(|nal| Codec::H264.is_slice(Codec::H264.kind(nal)))
            .and_then(|slice| nal::h264_slice_field(order, slice).ok().flatten())
    };
    let mut out: Vec<Unit> = Vec::with_capacity(units.len());
    let mut open: Option<(bool, u32)> = None;
    for unit in units {
        let this = field(&unit);
        if let (Some((bottom, number)), Some((open_bottom, open_number))) = (this, open)
            && bottom != open_bottom
            && number == open_number
            && let Some(first) = out.last_mut()
        {
            first.data.extend_from_slice(&unit.data);
            open = None;
            continue;
        }
        open = this;
        out.push(unit);
    }
    out
}

/// Reads a recording's DVB and Blu-ray subtitles in the background.
pub struct Subtitles {
    geometry: Geometry,
    timing: Arc<Timing>,
}

enum Decoder {
    Dvb(Box<dvb::Decoder>, Vec<bitmap::Change>),
    Pgs(Box<pgs::Decoder>, Vec<bitmap::Change>),
}

impl Subtitles {
    pub fn read(
        self,
        path: &Path,
        tracks: &[SubtitleTrack],
        cancelled: &AtomicBool,
        publish: impl Fn(i64, Result<Update>),
    ) -> Result<()> {
        let mut decoders: HashMap<u16, (i64, Decoder, Option<Collect>)> = HashMap::new();
        for track in tracks {
            let pid = u16::try_from(track.number())?;
            let decoder = match track.format {
                Some(Format::Dvb) => {
                    let private = track.private();
                    let page = |at: usize| {
                        private
                            .get(at..at + 2)
                            .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
                    };
                    Decoder::Dvb(Box::new(dvb::Decoder::new(page(0), page(2))), Vec::new())
                }
                Some(Format::Pgs) => Decoder::Pgs(Box::default(), Vec::new()),
                _ => continue,
            };
            decoders.insert(pid, (track.id, decoder, None));
        }
        if decoders.is_empty() {
            return Ok(());
        }
        let mut file = File::open(path)?;
        let timing = self.timing;
        let decode = |pid: u16, collect: Collect, entry: &mut (i64, Decoder, Option<Collect>)| {
            let Some(raw) = collect.pts else {
                return Ok(());
            };
            let start = timing.ns(pid, collect.offset, raw) as f64 / NS as f64;
            match &mut entry.1 {
                Decoder::Dvb(decoder, changes) => decoder.packet(&collect.data, start, changes),
                Decoder::Pgs(decoder, changes) => {
                    decoder.packet(&collect.data, start, None, changes)
                }
            }
        };
        let mut publish_at = 5.;
        let mut last = 0.;
        packets(
            &mut file,
            self.geometry,
            self.geometry.start,
            |offset, raw| {
                if cancelled.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                let Some(packet) = parse(raw) else {
                    return Ok(true);
                };
                let Some(entry) = decoders.get_mut(&packet.pid) else {
                    return Ok(true);
                };
                if packet.start {
                    let done = entry.2.take();
                    if let Some((at, pts, _)) = pes_header(packet.payload) {
                        if let Some(pts) = pts {
                            last = timing.ns(packet.pid, offset, pts) as f64 / NS as f64;
                        }
                        entry.2 = Some(Collect {
                            offset,
                            pts,
                            data: packet.payload[at..].to_vec(),
                        });
                    }
                    if let Some(done) = done
                        && let Err(error) = decode(packet.pid, done, entry)
                    {
                        publish(entry.0, Err(error));
                        decoders.remove(&packet.pid);
                    }
                } else if let Some(collect) = &mut entry.2
                    && collect.data.len() < 1024 * 1024
                {
                    collect.data.extend_from_slice(packet.payload);
                }
                if last >= publish_at {
                    for (id, decoder, _) in decoders.values_mut() {
                        if let Some(update) = decoder.take() {
                            publish(*id, Ok(update));
                        }
                    }
                    publish_at = last + 60.;
                }
                Ok(!decoders.is_empty())
            },
        )?;
        for (pid, entry) in &mut decoders {
            if let Some(done) = entry.2.take()
                && let Err(error) = decode(*pid, done, entry)
            {
                publish(entry.0, Err(error));
            }
        }
        for (id, mut decoder, _) in decoders.into_values() {
            if let Some(update) = decoder.take() {
                publish(id, Ok(update));
            }
        }
        Ok(())
    }
}

impl Decoder {
    fn take(&mut self) -> Option<Update> {
        match self {
            Self::Dvb(_, changes) | Self::Pgs(_, changes) if !changes.is_empty() => {
                Some(Update::Bitmap(std::mem::take(changes)))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::mkv_hls::nal::tests::{h264_pps, h264_sps_1080};

    pub const VIDEO: u16 = 0x100;
    pub const AUDIO: u16 = 0x101;
    pub const SECOND_AUDIO: u16 = 0x102;
    pub const SUBTITLES: u16 = 0x103;

    fn timestamp(prefix: u8, t: i64) -> [u8; 5] {
        let t = t.rem_euclid(1 << 33);
        [
            (prefix << 4) | ((((t >> 30) & 7) as u8) << 1) | 1,
            (t >> 22) as u8,
            ((((t >> 15) & 0x7f) as u8) << 1) | 1,
            (t >> 7) as u8,
            (((t & 0x7f) as u8) << 1) | 1,
        ]
    }

    pub fn pes(stream_id: u8, pts: i64, dts: Option<i64>, payload: &[u8]) -> Vec<u8> {
        let header: u8 = if dts.is_some() { 10 } else { 5 };
        let mut out = vec![
            0,
            0,
            1,
            stream_id,
            0,
            0,
            0x80,
            if dts.is_some() { 0xc0 } else { 0x80 },
            header,
        ];
        out.extend(timestamp(if dts.is_some() { 3 } else { 2 }, pts));
        if let Some(dts) = dts {
            out.extend(timestamp(1, dts));
        }
        out.extend_from_slice(payload);
        if stream_id != 0xe0 && out.len() - 6 < 65536 {
            let len = (out.len() - 6) as u16;
            out[4..6].copy_from_slice(&len.to_be_bytes());
        }
        out
    }

    /// Splits a PES or PSI section (with its pointer field) into packets.
    pub fn packetize(pid: u16, data: &[u8], counter: &mut u8, out: &mut Vec<u8>) {
        let mut rest = data;
        let mut first = true;
        while !rest.is_empty() || first {
            let take = rest.len().min(184);
            let mut packet = vec![
                SYNC,
                (if first { 0x40 } else { 0 }) | (pid >> 8) as u8,
                pid as u8,
                0x10 | (*counter & 15),
            ];
            *counter = counter.wrapping_add(1);
            if take < 184 {
                packet[3] |= 0x20;
                let stuffing = 183 - take;
                packet.push(stuffing as u8);
                if stuffing > 0 {
                    packet.push(0);
                    packet.resize(5 + stuffing, 0xff);
                }
            }
            packet.extend_from_slice(&rest[..take]);
            assert_eq!(packet.len(), 188);
            out.extend_from_slice(&packet);
            rest = &rest[take..];
            first = false;
        }
    }

    pub fn tables(out: &mut Vec<u8>, streams: &[(u8, u16, Vec<u8>)]) {
        let pat = [
            0x00,
            0x00,
            0xb0,
            13,
            0x00,
            0x01,
            0xc1,
            0x00,
            0x00,
            0x00,
            0x01,
            0xe0 | 0x10,
            0x00,
            0,
            0,
            0,
            0,
        ];
        packetize(0, &pat, &mut 0, out);
        let mut body = vec![0x00, 0x01, 0xc1, 0x00, 0x00, 0xe1, 0x00, 0xf0, 0x00];
        for (kind, pid, descriptors) in streams {
            body.push(*kind);
            body.extend_from_slice(&(0xe000 | pid).to_be_bytes());
            body.extend_from_slice(&(0xf000 | descriptors.len() as u16).to_be_bytes());
            body.extend_from_slice(descriptors);
        }
        let len = (body.len() + 4) as u16;
        let mut section = vec![0x00, 0x02];
        section.extend_from_slice(&(0xb000 | len).to_be_bytes());
        section.extend(body);
        section.extend([0; 4]);
        packetize(0x1000, &section, &mut 0, out);
    }

    pub fn adts_frame(tag: u8) -> Vec<u8> {
        let len = 7 + 8;
        let mut frame = vec![
            0xff,
            0xf1,
            (1 << 6) | (3 << 2),
            2 << 6,
            (len >> 3) as u8,
            ((len as u8 & 7) << 5) | 0x1f,
            0xfc,
        ];
        frame.extend_from_slice(&[tag; 8]);
        frame
    }

    pub fn keyframe(tag: u8) -> Vec<u8> {
        [
            &[0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1][..],
            &h264_sps_1080(),
            &[0, 0, 0, 1],
            &h264_pps(),
            &[0, 0, 0, 1, 0x65, 0x88, 0x84, tag],
        ]
        .concat()
    }

    pub fn picture(tag: u8) -> Vec<u8> {
        vec![0, 0, 0, 1, 9, 0x30, 0, 0, 0, 1, 0x41, 0x9a, tag]
    }

    /// A stream of 30 fps video with a keyframe each second and AAC in
    /// PES packets of three frames, from `pts` for `frames` frames.
    pub fn media(out: &mut Vec<u8>, start: i64, frames: i64, counters: &mut [u8; 2]) {
        let frame = 3000;
        let audio = 1920 * 3;
        let mut next_audio = start;
        for index in 0..frames {
            let dts = start + index * frame;
            let data = if index % 30 == 0 {
                keyframe(index as u8)
            } else {
                picture(index as u8)
            };
            packetize(
                VIDEO,
                &pes(0xe0, dts + frame, Some(dts), &data),
                &mut counters[0],
                out,
            );
            while next_audio < dts + frame {
                let tags = (next_audio - start) / 1920;
                let payload: Vec<u8> = (0..3).flat_map(|k| adts_frame((tags + k) as u8)).collect();
                packetize(
                    AUDIO,
                    &pes(0xc0, next_audio, None, &payload),
                    &mut counters[1],
                    out,
                );
                next_audio += audio;
            }
        }
    }

    pub fn write(name: &str, data: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(name);
        std::fs::write(&path, data).unwrap();
        (folder, path)
    }

    fn basic_streams() -> Vec<(u8, u16, Vec<u8>)> {
        vec![
            (0x1b, VIDEO, Vec::new()),
            (0x0f, AUDIO, vec![0x0a, 4, b'n', b'o', b'r', 0]),
        ]
    }

    #[test]
    fn finds_188_192_and_offset_packets() {
        let mut stream = Vec::new();
        tables(&mut stream, &basic_streams());
        media(&mut stream, 0, 2, &mut [0; 2]);
        assert_eq!(
            geometry(&stream).unwrap(),
            Geometry {
                size: 188,
                lead: 0,
                start: 0
            }
        );
        let m2ts: Vec<u8> = stream
            .chunks(188)
            .flat_map(|packet| [&[0, 0, 0, 0][..], packet].concat())
            .collect();
        assert_eq!(
            geometry(&m2ts).unwrap(),
            Geometry {
                size: 192,
                lead: 4,
                start: 0
            }
        );
        let shifted = [&[1, 2, 3][..], &stream].concat();
        assert_eq!(geometry(&shifted).unwrap().start, 3);
        assert!(geometry(&[0; 2000]).is_err());
    }

    #[test]
    fn reads_program_maps_with_their_descriptors() {
        let mut stream = Vec::new();
        tables(
            &mut stream,
            &[
                (0x1b, VIDEO, Vec::new()),
                (0x0f, AUDIO, vec![0x0a, 4, b'e', b'n', b'g', 0]),
                (
                    0x06,
                    SECOND_AUDIO,
                    vec![0x6a, 1, 0, 0x0a, 4, b'd', b'e', b'u', 0],
                ),
                (
                    0x06,
                    SUBTITLES,
                    vec![0x59, 8, b'f', b'i', b'n', 0x10, 0, 1, 0, 2],
                ),
                (0x06, 0x104, vec![0x56, 5, b's', b'w', b'e', 0x10, 0x88]),
                (0x02, 0x105, Vec::new()),
            ],
        );
        let mut section = Section::default();
        let mut found = None;
        for packet in stream.chunks(188) {
            let packet = parse(packet).unwrap();
            if packet.pid == 0 {
                assert_eq!(pat(Section::default().push(&packet).unwrap()), [0x1000]);
            } else if let Some(data) = section.push(&packet) {
                found = Some(pmt(data));
            }
        }
        let streams = found.unwrap();
        let kinds: Vec<_> = streams.iter().map(|es| (es.pid, es.kind.clone())).collect();
        assert_eq!(
            kinds,
            [
                (VIDEO, Kind::Video(VideoCodec::H264)),
                (AUDIO, Kind::Audio(Some(Framing::Adts), "aac")),
                (SECOND_AUDIO, Kind::Audio(Some(Framing::Dolby), "ac3")),
                (
                    SUBTITLES,
                    Kind::Dvb {
                        composition: 1,
                        ancillary: 2
                    }
                ),
                (0x104, Kind::OtherSubtitle("dvb_teletext")),
                (0x105, Kind::Video(VideoCodec::Mpeg2)),
            ]
        );
        assert_eq!(streams[2].language, "deu");
        assert_eq!(streams[3].language, "fin");
    }

    #[test]
    fn field_pairs_join_into_one_unit() {
        use crate::mkv_hls::nal::tests::Writer;
        let mut order = nal::h264_sps(&h264_sps_1080()).unwrap().order;
        order.frame_mbs_only = false;
        // An access unit delimiter and a slice for frame `number`, coding
        // a field (bottom or not) or the whole frame.
        let picture = |number: u32, field: Option<bool>| {
            let mut w = Writer::default();
            w.ue(0).ue(5).ue(0).u(4, number);
            match field {
                Some(bottom) => w.u(1, 1).u(1, u32::from(bottom)),
                None => w.u(1, 0),
            };
            w.u(8, 0xaa);
            [&[0, 0, 0, 1, 0x09, 0xf0, 0, 0, 0, 1, 0x41][..], &w.finish()].concat()
        };
        let unit = |data: Vec<u8>, ns: i64| Unit {
            data,
            stamp: Stamp::Frame(ns),
            key: ns == 0,
        };
        let units = vec![
            unit(picture(0, Some(false)), 0),
            unit(picture(0, Some(true)), 20),
            unit(picture(1, Some(false)), 40),
            unit(picture(1, Some(true)), 60),
            // A frame coded whole (MBAFF), then a pair bottom field first.
            unit(picture(2, None), 80),
            unit(picture(3, Some(true)), 120),
            unit(picture(3, Some(false)), 140),
            // A field without its second, then one of another frame.
            unit(picture(4, Some(false)), 160),
            unit(picture(5, Some(true)), 200),
        ];
        let joined = [units[0].data.clone(), units[1].data.clone()].concat();
        let paired = pair_fields(&order, units);
        assert_eq!(
            paired.iter().map(|unit| unit.stamp).collect::<Vec<_>>(),
            [0, 40, 80, 120, 160, 200].map(Stamp::Frame)
        );
        assert!(paired[0].key && !paired[1].key);
        assert_eq!(paired[0].data, joined);
    }

    #[test]
    fn pes_headers_give_pts_and_dts() {
        let data = pes(0xe0, 123_456_789, Some(123_450_000), &[1, 2, 3]);
        assert_eq!(
            pes_header(&data),
            Some((19, Some(123_456_789), Some(123_450_000)))
        );
        let audio = pes(0xc0, (1 << 33) - 1, None, &[9]);
        assert_eq!(pes_header(&audio), Some((14, Some((1 << 33) - 1), None)));
        assert_eq!(
            pes_header(&[0, 0, 1, 0xbe, 0, 0, 0, 0, 0]),
            Some((6, None, None))
        );
        assert!(pes_header(&[0, 0, 2, 0xe0, 0, 0, 0x80, 0x80, 5]).is_none());
    }

    #[test]
    fn timestamps_unwrap_and_epochs_lay_end_to_end() {
        assert_eq!(unwrap(100, (1 << 33) - 100), (1 << 33) + 100);
        assert_eq!(unwrap((1 << 33) - 100, 100), -100);
        let mut clock = Clock::default();
        let wrap = (1 << 33) - CLOCK;
        // A second before the wrap, then two seconds across it.
        assert_eq!(clock.observe(1, 0, wrap, wrap), (0, wrap));
        assert_eq!(clock.observe(1, 188, CLOCK, CLOCK), (0, (1 << 33) + CLOCK));
        // A splice to another recording starts an epoch. Audio first seen
        // after it, but from before it, joins the first epoch, then
        // follows the video into the second.
        let splice = 50 * CLOCK;
        assert_eq!(clock.observe(1, 376, splice, splice), (1, splice));
        assert_eq!(
            clock.observe(2, 564, (1 << 33) - CLOCK / 2, (1 << 33) - CLOCK / 2),
            (0, (1 << 33) - CLOCK / 2)
        );
        assert_eq!(
            clock.observe(2, 752, splice + 1000, splice + 1000),
            (1, splice + 1000)
        );
        let (timing, end) = clock.timing(1, 3000);
        // Epoch 0 ran two seconds and a frame; epoch 1 starts there.
        assert_eq!(timing.ns(1, 188, CLOCK), 2 * NS);
        assert_eq!(timing.ns(1, 376, splice), ticks_ns(2 * CLOCK + 3000));
        assert_eq!(timing.ns(2, 700, (1 << 33) - CLOCK / 2), NS / 2);
        assert_eq!(
            timing.ns(2, 752, splice + 1000),
            ticks_ns(2 * CLOCK + 3000 + 1000)
        );
        assert_eq!(end, 2 * CLOCK + 3000 + 1000 + 3000);
        // Subtitles follow the video's epochs by position.
        assert_eq!(timing.ns(0x999, 400, splice), ticks_ns(2 * CLOCK + 3000));
    }

    #[test]
    fn keyframes_are_idr_or_intra_with_a_recovery_point() {
        let mut sets = ParameterSets::default();
        assert_eq!(
            picture_kind(Codec::H264, &keyframe(0), true, &mut sets),
            Some(true)
        );
        assert_eq!(sets.sps.len(), 1);
        assert_eq!(
            picture_kind(Codec::H264, &picture(0), true, &mut sets),
            Some(false)
        );
        // An I slice (type 7) after a recovery point SEI.
        let recovery = [0, 0, 1, 6, 6, 1, 0x80, 0x80, 0, 0, 1, 0x41, 0x88];
        assert!(sei_has_recovery_point(&recovery[3..8]));
        assert_eq!(
            picture_kind(Codec::H264, &recovery, true, &mut sets),
            Some(true)
        );
        assert_eq!(
            picture_kind(Codec::H264, &[0, 0, 1, 0x41, 0x88], true, &mut sets),
            Some(false)
        );
        // HEVC CRA (21) and TRAIL_R (1).
        assert_eq!(
            picture_kind(Codec::Hevc, &[0, 0, 1, 42, 1, 0xff], true, &mut sets),
            Some(true)
        );
        assert_eq!(
            picture_kind(Codec::Hevc, &[0, 0, 1, 2, 1, 0xff], true, &mut sets),
            Some(false)
        );
        assert_eq!(
            picture_kind(Codec::H264, &[0, 0, 0, 1, 9], false, &mut sets),
            None
        );
    }

    #[test]
    fn segments_start_at_keyframes_and_carry_their_audio() {
        let mut stream = Vec::new();
        tables(&mut stream, &basic_streams());
        let mut counters = [0; 2];
        media(&mut stream, 900_000, 300, &mut counters);
        let (_folder, path) = write("ten.ts", &stream);
        let (mut ts, description) = Ts::open(&path).unwrap();
        assert_eq!(
            ts.cuts(),
            [0, 4, 8].map(|s| s * NS + ticks_ns(3000)),
            "cuts at the keyframes' PTS, a frame after the first DTS"
        );
        assert_eq!(description.duration, ticks_ns(300 * 3000 + 3000));
        assert_eq!(description.video.frame_ns, Some(33_333_333));
        assert_eq!(description.audio.len(), 1);
        assert_eq!(description.audio[0].language, "nor");
        assert_eq!(description.audio[0].codec, "aac");
        let read = ts.read(1, true, Some(0)).unwrap();
        assert_eq!(read.video.len(), 120);
        assert!(read.video[0].key && !read.video[1].key && read.video[30].key);
        assert_eq!(read.video[0].stamp, Stamp::Frame(4 * NS + ticks_ns(3000)));
        let Stamp::Frame(first_audio) = read.audio[0].stamp else {
            panic!("Audio PES without a time");
        };
        let Stamp::Frame(last_audio) = read.audio.last().unwrap().stamp else {
            panic!("Audio PES without a time");
        };
        assert!(first_audio <= 4 * NS + ticks_ns(3000));
        assert!(last_audio + 3 * 21_333_333 >= 8 * NS + ticks_ns(3000));
        let last = ts.read(2, true, Some(0)).unwrap();
        assert_eq!(last.video.len(), 60);
        // The packet core makes decodable fragments from it.
        let mut remux =
            crate::mkv_hls::packets::Remux::new(description, Box::new(ts), stream.len() as u64)
                .unwrap();
        assert_eq!(remux.segments(), 3);
        let (cuts, end) = remux.timeline();
        assert!(super::super::playlist(&cuts, end, "").contains("#EXTINF:4.033333,\n0.m4s"));
        for number in 0..3 {
            let fragment = remux.fragment(super::super::Part::Main, number).unwrap();
            assert_eq!(&fragment[4..8], b"moof");
        }
    }

    #[test]
    fn wraparound_and_splices_keep_one_timeline() {
        let mut stream = Vec::new();
        tables(&mut stream, &basic_streams());
        let mut counters = [0; 2];
        // Six seconds across the 33-bit wrap, then a recording spliced on
        // that starts again at one second.
        media(&mut stream, (1 << 33) - 3 * CLOCK, 180, &mut counters);
        tables(&mut stream, &basic_streams());
        media(&mut stream, CLOCK, 180, &mut counters);
        let (_folder, path) = write("spliced.ts", &stream);
        let (ts, description) = Ts::open(&path).unwrap();
        // The second recording starts a frame after the first ends.
        assert_eq!(
            ts.cuts(),
            [3000, 4 * CLOCK + 3000, 8 * CLOCK + 6000].map(ticks_ns)
        );
        assert_eq!(description.duration, ticks_ns(12 * CLOCK + 6000));
        assert_eq!(ts.timing.epochs.len(), 2);
    }
}
