//! MPEG-2 program streams for AVPlayer: `.mpg` and `.mpeg` files, and DVD
//! `.vob` files, with MPEG-2 video. A program stream is a run of packs,
//! each with a few PES packets: video (stream IDs 0xE0–0xEF), MPEG audio
//! (0xC0–0xDF), and private stream 1 (0xBD), whose first payload byte
//! names a DVD substream: AC-3 (0x80–0x87), DTS (0x88–0x8F), LPCM
//! (0xA0–0xA7), or subpictures (0x20–0x3F).
//!
//! As with transport streams, opening a file reads it through once for
//! its streams, keyframes, and clock jumps (DVD VOBs restart their clock at
//! cell boundaries). Video packets are as small as 2 KB, so pictures span
//! many of them, and some pictures get no presentation time: frames are
//! found in the joined payloads ([`mpeg2::frames`]), and their times
//! follow their group of pictures.

use super::SubtitleTrack;
use super::frames::{self, Framing};
use super::mpeg2;
use super::nal::ParameterSets;
use super::packets::{
    AudioFormat, AudioStream, Demux, Description, Read, Stamp, Unit, VideoCodec, VideoStream,
};
use super::ts::{self, CLOCK, Clock, NS, Timing, pes_header, ticks_ns};
use crate::ffmpeg_rt::Parameters;
use crate::playback::Track;
use anyhow::{Context, Result, bail, ensure};
use std::fs::File;
use std::io::{Read as _, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

const PACK: u8 = 0xba;
const END: u8 = 0xb9;
const SYSTEM: u8 = 0xbb;
const PRIVATE_1: u8 = 0xbd;
/// Joined video payloads are split into frames once they reach this.
const BATCH: usize = 4 << 20;

/// A stream's key: the PES stream ID, and for private stream 1 the
/// substream ID after it.
fn key(id: u8, sub: u8) -> u16 {
    u16::from(id) << 8 | if id == PRIVATE_1 { u16::from(sub) } else { 0 }
}

/// What a PES packet's stream is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Video,
    /// Audio with its framing (none for LPCM) and libmpv's codec name.
    Audio(Option<Framing>, &'static str),
    Subpicture,
}

fn kind(id: u8, sub: u8) -> Option<Kind> {
    Some(match (id, sub) {
        (0xe0..=0xef, _) => Kind::Video,
        (0xc0..=0xdf, _) => Kind::Audio(Some(Framing::Mpeg), "mp2"),
        (PRIVATE_1, 0x80..=0x87) => Kind::Audio(Some(Framing::Dolby), "ac3"),
        (PRIVATE_1, 0x88..=0x8f) => Kind::Audio(Some(Framing::Dts), "dts"),
        (PRIVATE_1, 0xa0..=0xa7) => Kind::Audio(None, "pcm_dvd"),
        (PRIVATE_1, 0x20..=0x3f) => Kind::Subpicture,
        _ => return None,
    })
}

/// The bytes before a private stream 1 substream's data: the substream ID
/// and, for audio, its frame count and first access unit pointer. LPCM's
/// own three-byte header stays, for libavcodec's `pcm_dvd` decoder.
fn private_skip(sub: u8) -> usize {
    match sub {
        0x80..=0x8f | 0xa0..=0xa7 => 4,
        _ => 1,
    }
}

/// One PES packet: its stream, the PES header's times, and its payload.
struct Pes<'a> {
    stream: u16,
    pts: Option<i64>,
    dts: Option<i64>,
    payload: &'a [u8],
}

fn pes(packet: &[u8]) -> Option<Pes<'_>> {
    let id = packet[3];
    if !matches!(id, 0xe0..=0xef | 0xc0..=0xdf | PRIVATE_1) {
        return None;
    }
    let (at, pts, dts) = pes_header(packet)?;
    let mut payload = packet.get(at..)?;
    let mut sub = 0;
    if id == PRIVATE_1 {
        sub = *payload.first()?;
        payload = payload.get(private_skip(sub)..)?;
    }
    Some(Pes {
        stream: key(id, sub),
        pts,
        dts,
        payload,
    })
}

/// Calls `visit` with each PES packet's file offset and bytes (from its
/// start code) from `from`, a packet or pack start, until it returns false
/// or the file ends. Damaged stretches are skipped to the next pack.
fn packets(
    file: &mut File,
    from: u64,
    mut visit: impl FnMut(u64, &[u8]) -> Result<bool>,
) -> Result<()> {
    const CHUNK: usize = 1 << 20;
    let mut buffer = vec![0u8; CHUNK + 65_542];
    let (mut base, mut len, mut at) = (from, 0usize, 0usize);
    let mut eof = false;
    file.seek(SeekFrom::Start(from))?;
    loop {
        if !eof && len - at < 65_542 {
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
        let data = &buffer[at..len];
        if data.len() < 6 {
            return Ok(());
        }
        let size = if data[..3] == [0, 0, 1] {
            match data[3] {
                PACK if data[4] >> 6 == 1 && data.len() >= 14 => 14 + usize::from(data[13] & 7),
                PACK if data[4] >> 4 == 2 => bail!("MPEG-1 program streams are unsupported"),
                END => 4,
                SYSTEM.. => 6 + usize::from(u16::from_be_bytes([data[4], data[5]])),
                _ => 0,
            }
        } else {
            0
        };
        if size == 0 || size > data.len() {
            if size > data.len() && eof {
                return Ok(());
            }
            if size > data.len() {
                continue;
            }
            // Lost: find the next pack.
            let next = (1..data.len().saturating_sub(4))
                .find(|&i| data[i..i + 4] == [0, 0, 1, PACK])
                .unwrap_or(data.len().saturating_sub(4).max(1));
            at += next;
            continue;
        }
        if data[3] > SYSTEM && !visit(base + at as u64, &data[..size])? {
            return Ok(());
        }
        at += size;
    }
}

/// Where a video packet's payload starts in the joined data, the packet's
/// file offset, and its epoch and unwrapped PTS.
type Mark = (usize, u64, Option<(usize, i64)>);

/// Video payloads joined for splitting into frames, with where each
/// packet starts in them.
#[derive(Default)]
struct Joined {
    data: Vec<u8>,
    marks: Vec<Mark>,
}

/// A frame found by the scan.
struct Found {
    offset: u64,
    epoch: usize,
    pts: i64,
    picture: mpeg2::Picture,
}

struct AudioScan {
    stream: u16,
    kind: Kind,
    /// PES starts: offset, epoch, unwrapped PTS.
    pes: Vec<(u64, usize, i64)>,
    first: Vec<u8>,
}

#[derive(Default)]
struct Scan {
    clock: Clock,
    video: Option<u16>,
    joined: Joined,
    sequence: Option<mpeg2::Sequence>,
    pictures: Vec<mpeg2::Picture>,
    frames: Vec<Found>,
    audio: Vec<AudioScan>,
    subpictures: Vec<u16>,
    error: Option<anyhow::Error>,
}

impl Scan {
    fn packet(&mut self, offset: u64, packet: &[u8]) -> bool {
        // Scrambled (CSS) DVDs can't be read.
        if packet.len() > 6 && packet[6] >> 6 == 2 && (packet[6] >> 4) & 3 != 0 {
            self.error = Some(anyhow::anyhow!("The program stream is scrambled"));
            return false;
        }
        let Some(pes) = pes(packet) else {
            return true;
        };
        let id = (pes.stream >> 8) as u8;
        let Some(kind) = kind(id, pes.stream as u8) else {
            return true;
        };
        let stamp = pes.pts.map(|pts| {
            self.clock
                .observe(pes.stream, offset, pes.dts.unwrap_or(pts), pts)
        });
        match kind {
            Kind::Video => {
                if *self.video.get_or_insert(pes.stream) != pes.stream {
                    return true;
                }
                self.joined
                    .marks
                    .push((self.joined.data.len(), offset, stamp));
                self.joined.data.extend_from_slice(pes.payload);
                if self.joined.data.len() >= BATCH
                    && let Err(error) = self.split(false)
                {
                    self.error = Some(error);
                    return false;
                }
            }
            Kind::Audio(..) => {
                let index = match self.audio.iter().position(|a| a.stream == pes.stream) {
                    Some(index) => index,
                    None => {
                        self.audio.push(AudioScan {
                            stream: pes.stream,
                            kind,
                            pes: Vec::new(),
                            first: Vec::new(),
                        });
                        self.audio.len() - 1
                    }
                };
                let scan = &mut self.audio[index];
                if let Some((epoch, pts)) = stamp {
                    scan.pes.push((offset, epoch, pts));
                }
                if scan.first.len() < 32 * 1024 {
                    scan.first.extend_from_slice(pes.payload);
                }
            }
            Kind::Subpicture => {
                if !self.subpictures.contains(&pes.stream) {
                    self.subpictures.push(pes.stream);
                }
            }
        }
        true
    }

    /// Splits the joined video into frames, keeping the last (maybe cut
    /// off) one for the next batch unless the file has ended.
    fn split(&mut self, ended: bool) -> Result<()> {
        let joined = std::mem::take(&mut self.joined);
        let mut frames = mpeg2::frames(&joined.data);
        let keep = if ended {
            None
        } else {
            frames.pop().map(|frame| frame.start)
        };
        // Frames take the time of the packet their picture starts in.
        let times: Vec<(usize, Option<i64>)> = joined
            .marks
            .iter()
            .map(|&(at, _, stamp)| (at, stamp.map(|(_, pts)| pts)))
            .collect();
        mpeg2::stamp(&mut frames, &times);
        for frame in &frames {
            if frame.picture.sequence {
                let sequence = mpeg2::sequence(&joined.data[frame.start..frame.end])?;
                match &self.sequence {
                    None => self.sequence = Some(sequence),
                    Some(first) => mpeg2::same_format(first, &sequence)?,
                }
            }
        }
        let frame_ns = self
            .sequence
            .as_ref()
            .and_then(|sequence| sequence.frame_ns)
            .context("Missing MPEG-2 sequence header")?;
        let mark = |at: usize| joined.marks.partition_point(|m| m.0 <= at) - 1;
        mpeg2::fill_times(&mut frames, i64::try_from(frame_ns)? * CLOCK / NS);
        for frame in &frames {
            // A packet's epoch; an untimed packet's is the last timed one's.
            let Some(epoch) = joined.marks[..=mark(frame.start)]
                .iter()
                .rev()
                .find_map(|m| m.2.map(|(epoch, _)| epoch))
            else {
                continue;
            };
            let Some(pts) = frame.pts else {
                continue;
            };
            if self.pictures.len() < 64 {
                self.pictures.push(frame.picture);
            }
            self.frames.push(Found {
                offset: joined.marks[mark(frame.start)].1,
                epoch,
                pts,
                picture: frame.picture,
            });
        }
        if let Some(keep) = keep {
            let first = mark(keep);
            let shift = joined.marks[first].0;
            self.joined.data = joined.data[shift..].to_vec();
            self.joined.marks = joined.marks[first..]
                .iter()
                .map(|&(at, offset, stamp)| (at - shift, offset, stamp))
                .collect();
            // A packet whose time went to a frame already split off.
            if frames
                .last()
                .is_some_and(|frame| mark(frame.start) == first)
            {
                self.joined.marks[0].2 = None;
            }
        }
        Ok(())
    }

    fn finish(mut self, file: File) -> Result<(Ps, Description)> {
        self.split(true)?;
        let video = self.video.context("No MPEG video")?;
        let sequence = self
            .sequence
            .take()
            .context("Missing MPEG-2 sequence header")?;
        ensure!(!self.audio.is_empty(), "Missing audio");
        let frame_ns = sequence.frame_ns.context("Unknown MPEG-2 frame rate")?;
        let frame = (i64::try_from(frame_ns)? * CLOCK + NS / 2) / NS;
        let (timing, end) = std::mem::take(&mut self.clock).timing(video, frame);
        let timing = Arc::new(timing);
        let duration = ticks_ns(end);
        // Keyframes: I frames after a sequence header, each group starting
        // at its earliest picture.
        let mut keys: Vec<(u64, i64)> = Vec::new();
        let mut seen_sequence = false;
        for found in &self.frames {
            seen_sequence |= found.picture.sequence;
            let time = timing.output(found.epoch, found.pts);
            if found.picture.kind == 1 && seen_sequence {
                keys.push((found.offset, time));
            } else if let Some(key) = keys.last_mut() {
                key.1 = key.1.min(time);
            }
        }
        let mut cuts: Vec<Cut> = Vec::new();
        for &(offset, time) in &keys {
            let last = cuts.last().map(|cut| cut.time);
            if last.is_none_or(|last| time >= last + ts::SEGMENT && duration - time >= NS) {
                cuts.push(Cut {
                    time,
                    video: offset,
                    start: offset,
                    audio_end: Vec::new(),
                });
            }
        }
        ensure!(!cuts.is_empty(), "No video keyframes");
        let audio_pes: Vec<Vec<(u64, i64)>> = self
            .audio
            .iter()
            .map(|scan| {
                scan.pes
                    .iter()
                    .map(|&(offset, epoch, pts)| (offset, timing.output(epoch, pts)))
                    .collect()
            })
            .collect();
        // The first segment takes the sound from the start of the file.
        cuts[0].start = 0;
        for index in 0..cuts.len() {
            let next = cuts.get(index + 1).map(|cut| cut.time);
            let time = cuts[index].time;
            let mut start = cuts[index].start;
            let mut ends = Vec::with_capacity(audio_pes.len());
            for pes in &audio_pes {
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
            let Kind::Audio(framing, name) = scan.kind else {
                continue;
            };
            let first = framing.and_then(|framing| ts::first_frame(framing, &scan.first));
            let codec = match (framing, &first) {
                (Some(Framing::Mpeg), Some(first)) => match frames::mpeg(first).map(|h| h.layer) {
                    Ok(3) => "mp3",
                    Ok(1) => "mp1",
                    _ => name,
                },
                _ => name,
            };
            let decoder = match framing {
                Some(_) => ts::audio_decoder(framing, codec, first.as_deref(), &scan.first),
                None => lpcm_decoder(&scan.first),
            };
            let format = match (framing, first) {
                (Some(framing), Some(first)) => AudioFormat::Frames {
                    framing,
                    first,
                    config: None,
                },
                // DVD LPCM stays on libmpv for now: its PES packets without
                // a timestamp follow the one before, and a segment decoded
                // from a later timestamp came out a few samples off the same
                // segment decoded in order, so audio would shift after a seek.
                (None, _) => AudioFormat::Other,
                _ => AudioFormat::Other,
            };
            audio.push(AudioStream {
                format,
                decoder,
                codec: codec.into(),
                language: String::new(),
                title: String::new(),
                origin: pes.first().map_or(0, |pes| pes.1),
            });
        }
        let subtitle_tracks = (1..=self.subpictures.len())
            .map(|id| Track {
                id: id as i64,
                kind: "sub".into(),
                codec: Some("dvd_subtitle".into()),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let subtitles = self
            .subpictures
            .iter()
            .enumerate()
            .map(|(index, stream)| {
                SubtitleTrack::new(index as i64 + 1, u64::from(*stream), None, &[])
            })
            .collect();
        let fields = mpeg2::interlaced(&sequence, &self.pictures).then(|| {
            self.pictures.first().is_none_or(|picture| {
                if picture.is_field() {
                    picture.structure == 1
                } else {
                    picture.top_field_first
                }
            })
        });
        let times = cuts.iter().map(|cut| cut.time).collect();
        Ok((
            Ps {
                file,
                video,
                audio: self.audio.iter().map(|scan| scan.stream).collect(),
                timing,
                frame_ns: ticks_ns(frame),
                cuts,
                times,
            },
            Description {
                video: VideoStream {
                    codec: VideoCodec::Mpeg2,
                    sets: ParameterSets::default(),
                    annexb: true,
                    frame_ns: Some(ticks_ns(frame) as u64),
                    sequence: Some(sequence),
                    fields,
                },
                audio,
                subtitle_tracks,
                subtitles,
                scan: None,
                chapters: Vec::new(),
                duration,
                precision: NS / CLOCK,
            },
        ))
    }
}

/// libavcodec's `pcm_dvd` decoder for DVD LPCM, from the header after a
/// substream's first access unit pointer: quantization, rate, channels.
fn lpcm_decoder(data: &[u8]) -> Option<Parameters> {
    let header = data.get(..3)?;
    let bits = match header[1] >> 6 {
        0 => 16,
        1 => 20,
        2 => 24,
        _ => return None,
    };
    let rate = match (header[1] >> 4) & 3 {
        0 => 48_000,
        1 => 96_000,
        2 => 44_100,
        _ => 32_000,
    };
    Some(Parameters {
        decoder: "pcm_dvd",
        rate,
        channels: u16::from(header[1] & 7) + 1,
        bits,
        block_align: 0,
        extradata: Vec::new(),
    })
}

struct Cut {
    time: i64,
    /// The packet the keyframe's headers start in.
    video: u64,
    /// Where reading starts: the keyframe, or audio for the same time
    /// muxed before it.
    start: u64,
    /// Per audio stream, the first packet at or after the next cut.
    audio_end: Vec<u64>,
}

pub struct Ps {
    file: File,
    video: u16,
    audio: Vec<u16>,
    timing: Arc<Timing>,
    frame_ns: i64,
    cuts: Vec<Cut>,
    times: Vec<i64>,
}

impl Ps {
    /// Reads the file through and describes it, or says why AVPlayer can't
    /// play it.
    pub fn open(path: &Path) -> Result<(Self, Description)> {
        let mut file = File::open(path)?;
        let mut head = [0u8; 4];
        file.read_exact(&mut head)?;
        ensure!(head == [0, 0, 1, PACK], "Not an MPEG program stream");
        let mut scan = Scan::default();
        packets(&mut file, 0, |offset, packet| {
            Ok(scan.packet(offset, packet))
        })?;
        if let Some(error) = scan.error.take() {
            return Err(error);
        }
        scan.finish(file)
    }
}

/// A packet's payload and time on the output timeline.
fn unit(timing: &Timing, offset: u64, pes: &Pes<'_>) -> Unit {
    Unit {
        data: pes.payload.to_vec(),
        stamp: pes.pts.map_or(Stamp::Follows, |raw| {
            Stamp::Frame(timing.ns(pes.stream, offset, raw))
        }),
        key: false,
    }
}

impl Demux for Ps {
    fn cuts(&self) -> &[i64] {
        &self.times
    }

    fn read(&mut self, number: usize, with_video: bool, audio: Option<usize>) -> Result<Read> {
        let cut = &self.cuts[number];
        let video_end = self
            .cuts
            .get(number + 1)
            .map_or(u64::MAX, |next| next.video);
        let audio_end = audio.map_or(0, |audio| cut.audio_end[audio]);
        let audio_stream = audio.map_or(u16::MAX, |audio| self.audio[audio]);
        let (video_stream, first_video) = (self.video, cut.video);
        let timing = self.timing.clone();
        let from = if audio.is_none() {
            cut.video
        } else {
            cut.start
        };
        let mut read = Read::default();
        let mut video = Vec::new();
        // The next segment's keyframe packet, read too, since it can end
        // this segment's last picture.
        let mut boundary = None;
        let (mut video_done, mut audio_done) = (!with_video, audio.is_none());
        let mut bytes = 0usize;
        packets(&mut self.file, from, |offset, packet| {
            let Some(pes) = pes(packet) else {
                return Ok(true);
            };
            if pes.stream == video_stream && !video_done && offset >= first_video {
                if offset >= video_end {
                    if boundary.is_some() {
                        video_done = true;
                        return Ok(!audio_done);
                    }
                    boundary = Some(video.len());
                }
                bytes += pes.payload.len();
                video.push(unit(&timing, offset, &pes));
            } else if pes.stream == audio_stream && !audio_done {
                if offset >= audio_end {
                    audio_done = true;
                    return Ok(!video_done);
                }
                read.audio.push(unit(&timing, offset, &pes));
            }
            ensure!(bytes < 512 << 20, "Program stream segment is too large");
            Ok(!(video_done && audio_done))
        })?;
        if with_video {
            let stop =
                boundary.map(|index| video[..index].iter().map(|u: &Unit| u.data.len()).sum());
            let packets = video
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
        }
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkv_hls::mpeg2::tests::{gop, picture_unit, sequence_header};

    /// A PES packet with an MPEG-2 header, a PTS when given, and its length.
    fn ts_pes(id: u8, pts: Option<i64>, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0, 0, 1, id, 0, 0, 0x81, 0, 0];
        if let Some(t) = pts {
            out[7] = 0x80;
            out[8] = 5;
            out.extend([
                0x21 | (((t >> 30) & 7) as u8) << 1,
                (t >> 22) as u8,
                (((t >> 15) & 0x7f) as u8) << 1 | 1,
                (t >> 7) as u8,
                ((t & 0x7f) as u8) << 1 | 1,
            ]);
        }
        out.extend_from_slice(payload);
        let len = (out.len() - 6) as u16;
        out[4..6].copy_from_slice(&len.to_be_bytes());
        out
    }

    fn pack() -> Vec<u8> {
        // MPEG-2 pack header, SCR 0, mux rate, no stuffing.
        vec![0, 0, 1, PACK, 0x44, 0, 4, 0, 4, 1, 0x01, 0x89, 0xc3, 0xf8]
    }

    fn private(sub: u8, pts: i64, payload: &[u8]) -> Vec<u8> {
        let mut body = vec![sub];
        if (0x80..=0xa7).contains(&sub) {
            body.extend([1, 0, 1]);
        }
        body.extend_from_slice(payload);
        ts_pes(PRIVATE_1, Some(pts), &body)
    }

    #[test]
    fn packets_skip_packs_and_resync_after_damage() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.mpg");
        let mut data = pack();
        data.extend([0, 0, 1, SYSTEM, 0, 2, 0xaa, 0xbb]);
        data.extend(ts_pes(0xe0, Some(9000), &[1, 2, 3]));
        data.extend([0x12, 0x34, 0x56]); // damage
        data.extend(pack());
        data.extend(private(0x80, 9000, &[0x0b, 0x77]));
        data.extend([0, 0, 1, END]);
        std::fs::write(&path, &data).unwrap();
        let mut seen = Vec::new();
        packets(&mut File::open(&path).unwrap(), 0, |offset, packet| {
            let pes = pes(packet).unwrap();
            seen.push((offset, pes.stream, pes.pts, pes.payload.to_vec()));
            Ok(true)
        })
        .unwrap();
        assert_eq!(
            seen,
            [
                (22, 0xe000, Some(9000), vec![1, 2, 3]),
                (56, 0xbd80, Some(9000), vec![0x0b, 0x77]),
            ]
        );
    }

    #[test]
    fn substreams_are_told_apart_and_lpcm_keeps_its_header() {
        assert_eq!(
            kind(0xbd, 0x80),
            Some(Kind::Audio(Some(Framing::Dolby), "ac3"))
        );
        assert_eq!(
            kind(0xbd, 0x89),
            Some(Kind::Audio(Some(Framing::Dts), "dts"))
        );
        assert_eq!(kind(0xbd, 0xa0), Some(Kind::Audio(None, "pcm_dvd")));
        assert_eq!(kind(0xbd, 0x21), Some(Kind::Subpicture));
        assert_eq!(kind(0xc1, 0), Some(Kind::Audio(Some(Framing::Mpeg), "mp2")));
        assert_eq!(kind(0xbf, 0), None);
        let lpcm = private(0xa0, 0, &[0x00, 0x01, 0x80, 0xff, 0xfe]);
        let parsed = pes(&lpcm).unwrap();
        assert_eq!(parsed.payload, [0x00, 0x01, 0x80, 0xff, 0xfe]);
        // 16-bit, 48 kHz, stereo.
        let decoder = lpcm_decoder(parsed.payload).unwrap();
        assert_eq!(
            (decoder.bits, decoder.rate, decoder.channels),
            (16, 48_000, 2)
        );
        assert_eq!(
            lpcm_decoder(&[0, 0x51, 0]).map(|d| (d.bits, d.rate, d.channels)),
            Some((20, 96_000, 2))
        );
    }

    /// Two GOPs of 25 fps video in 2 KB-like packets with times on the I
    /// frames only, and MP2 audio.
    fn stream() -> Vec<u8> {
        let mut out = Vec::new();
        for gop_index in 0..2i64 {
            let mut video = sequence_header(720, 576, 3, 3, false, None);
            video.extend(gop(gop_index == 0));
            video.extend(picture_unit(1, 0, 3, false));
            video.extend(picture_unit(2, 1, 3, false));
            let pts = 90_000 + gop_index * 7200;
            // Only the first packet is timed.
            for (index, chunk) in video.chunks(20).enumerate() {
                out.extend(pack());
                out.extend(ts_pes(0xe0, (index == 0).then_some(pts), chunk));
            }
            out.extend(pack());
            // An MPEG-1 Layer II frame header, 48 kHz stereo 192 kbit/s.
            let mut frame = vec![0xff, 0xfd, 0xa4, 0x04];
            frame.resize(576, 0);
            out.extend(ts_pes(0xc0, Some(pts), &frame));
        }
        out
    }

    #[test]
    fn scans_find_keyframes_times_and_streams() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.vob");
        std::fs::write(&path, stream()).unwrap();
        let mut file = File::open(&path).unwrap();
        let mut scan = Scan::default();
        packets(&mut file, 0, |offset, packet| {
            Ok(scan.packet(offset, packet))
        })
        .unwrap();
        assert!(scan.error.is_none());
        let found: Vec<_> = {
            scan.split(true).unwrap();
            scan.frames
                .iter()
                .map(|f| (f.picture.kind, f.pts))
                .collect()
        };
        // P frames get their times from their GOP: one frame later.
        assert_eq!(found, [(1, 90_000), (2, 93_600), (1, 97_200), (2, 100_800)]);
        assert_eq!(scan.audio.len(), 1);
        assert_eq!(scan.audio[0].kind, Kind::Audio(Some(Framing::Mpeg), "mp2"));
        assert!(scan.sequence.as_ref().is_some_and(|s| s.width == 720));
    }
}
