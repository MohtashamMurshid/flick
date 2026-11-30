//! Decodes audio AVFoundation can't play (DTS, TrueHD, Vorbis, and others
//! libavcodec decodes) into PCM it can, for the fMP4 HLS Flick serves it.
//!
//! AVPlayer plays integer and float PCM (`ipcm`, `fpcm`) from fMP4 HLS at
//! any rate and up to eight channels, so the decoded audio goes to it as
//! it is: lossless, at the source's rate and channel layout, with no
//! encoder delay to account for. This is what libmpv and VLC send to the
//! audio device too.
//!
//! Containers hand over codec parameters and timed packets (see
//! [`Packets`]); the decoded audio comes back cut at exact sample positions
//! on the media timeline, so consecutive HLS segments join without a gap.
//! A run of segments requested in order reuses one decoder; a seek starts
//! a new one, half a second early, and drops what comes before the cut.

// Only macOS plays through it; elsewhere it is built for its tests.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use crate::ffmpeg_rt::{Decoder, Frame, Parameters, SampleFormat};
use anyhow::{Context, Result, bail, ensure};
use std::collections::VecDeque;

pub const NS_PER_SECOND: i64 = 1_000_000_000;
/// Frames per fMP4 sample, as FFmpeg writes PCM.
pub const CHUNK_FRAMES: usize = 1024;
/// Decoding starts this far before a cut, so decoders that need earlier
/// packets (Vorbis' overlap, TrueHD's major sync, filter history) settle.
const PREROLL_NS: i64 = NS_PER_SECOND / 2;
/// A probe gives up when this many packets decode to nothing.
const PROBE_PACKETS: usize = 2000;
/// Frames the probe measures to find the stream's frame grid.
const PROBE_FRAMES: usize = 64;
/// Timestamped frames a new run decodes before choosing where it is.
const ANCHOR_FRAMES: usize = 16;

/// One compressed audio packet. `pts` is the start of its sound on the
/// media timeline in nanoseconds, when the container gives one; packets
/// without one follow the previous packet. `discard` is padding, in
/// nanoseconds, to drop from the end of the track when it is the last.
pub struct Packet {
    pub pts: Option<i64>,
    pub data: Vec<u8>,
    pub discard: i64,
}

/// A container's audio track, read in decode order.
pub trait Packets {
    /// Continues from a packet at or before `ns` on the media timeline,
    /// so that decoding from there reaches `ns`.
    fn seek(&mut self, ns: i64) -> Result<()>;
    fn next(&mut self) -> Result<Option<Packet>>;
}

/// The PCM Flick serves: one interleaved sample format, rate, and layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pcm {
    pub float: bool,
    /// Bits per sample: 16, 24 (copied PCM only), or 32.
    pub bits: u8,
    pub big_endian: bool,
    pub rate: u32,
    /// ISO/IEC 23091-3 speaker position of each channel, in order.
    pub positions: Vec<u8>,
}

impl Pcm {
    pub fn channels(&self) -> u16 {
        self.positions.len() as u16
    }

    pub fn frame_bytes(&self) -> usize {
        self.positions.len() * usize::from(self.bits / 8)
    }

    /// The sample entry: `ipcm` for integers, `fpcm` for floats
    /// (ISO/IEC 23003-5).
    pub fn fourcc(&self) -> [u8; 4] {
        if self.float { *b"fpcm" } else { *b"ipcm" }
    }

    /// `pcmC`'s fields: format flags (bit 0, little-endian) and sample size.
    pub fn pcm_config(&self) -> [u8; 2] {
        [u8::from(!self.big_endian), self.bits]
    }

    /// `chnl`'s fields after its version (ISO/IEC 14496-12, version 0): a
    /// channel-structured stream with its CICP layout for mono and stereo,
    /// else each channel's position, as FFmpeg writes them.
    pub fn channel_layout(&self) -> Vec<u8> {
        match self.positions.as_slice() {
            [2] => vec![1, 1, 0, 0, 0, 0, 0, 0, 0, 0],
            [0, 1] => vec![1, 2, 0, 0, 0, 0, 0, 0, 0, 0],
            positions => [1, 0]
                .into_iter()
                .chain(positions.iter().copied())
                .collect(),
        }
    }
}

/// FFmpeg's default layout for a channel count, as a channel mask: what
/// libmpv assumes for a track that does not name its channels.
pub fn default_mask(channels: u16) -> Option<u64> {
    Some(match channels {
        1 => 0x4,
        2 => 0x3,
        3 => 0xb,
        4 => 0x107,
        5 => 0x37,
        6 => 0x3f,
        7 => 0x70f,
        8 => 0x63f,
        _ => return None,
    })
}

/// The ISO/IEC 23091-3 position of each channel in an FFmpeg channel
/// mask, in FFmpeg's (native) order. The pairs follow FFmpeg's MP4 muxer.
pub fn positions(mask: u64) -> Result<Vec<u8>> {
    const POSITIONS: [(u32, u8); 32] = [
        (0, 0),   // front left: L
        (1, 1),   // front right: R
        (2, 2),   // front center: C
        (3, 3),   // LFE
        (4, 8),   // back left: Lsr
        (5, 9),   // back right: Rsr
        (6, 6),   // front left of center: Lc
        (7, 7),   // front right of center: Rc
        (8, 10),  // back center: Cs
        (9, 4),   // side left: Ls
        (10, 5),  // side right: Rs
        (11, 25), // top center: Ts
        (12, 17), // top front left: Lv
        (13, 19), // top front center: Cv
        (14, 18), // top front right: Rv
        (15, 20), // top back left: Lvr
        (16, 22), // top back center: Cvr
        (17, 21), // top back right: Rvr
        (31, 15), // wide left: Lw
        (32, 16), // wide right: Rw
        (33, 11), // surround direct left: Lsd
        (34, 12), // surround direct right: Rsd
        (35, 26), // LFE 2
        (36, 23), // top side left: Lvss
        (37, 24), // top side right: Rvss
        (38, 29), // bottom front center: Cb
        (39, 27), // bottom front left: Lb
        (40, 28), // bottom front right: Rb
        (41, 13), // side surround left: Lss
        (42, 14), // side surround right: Rss
        (43, 30), // top surround left: Lvs
        (44, 31), // top surround right: Rvs
    ];
    ensure!(mask != 0, "Audio has no channel positions");
    (0..64)
        .filter(|bit| mask & (1 << bit) != 0)
        .map(|bit| {
            POSITIONS
                .iter()
                .find(|(channel, _)| *channel == bit)
                .map(|(_, position)| *position)
                .with_context(|| format!("No MP4 speaker position for FFmpeg channel {bit}"))
        })
        .collect()
}

/// Decoded audio for part of a segment: `frames` of interleaved PCM
/// starting at `pts`, in samples at the PCM rate.
#[derive(Debug, PartialEq)]
pub struct Chunk {
    pub pts: i64,
    pub frames: usize,
    pub data: Vec<u8>,
}

/// Whether decoding can start with `packet`: TrueHD and MLP only from an
/// access unit with a major sync, where the stream's parameters are;
/// before one, libavcodec drops what it is sent, and says so.
fn starts(decoder: &str, packet: &[u8]) -> bool {
    !matches!(decoder, "truehd" | "mlp")
        || matches!(packet.get(4..8), Some([0xf8, 0x72, 0x6f, 0xba | 0xbb]))
}

pub fn ticks(ns: i64, rate: u32) -> i64 {
    let scaled = i128::from(ns) * i128::from(rate);
    ((scaled + scaled.signum() * i128::from(NS_PER_SECOND / 2)) / i128::from(NS_PER_SECOND)) as i64
}

fn nanos(ticks: i64, rate: u32) -> i64 {
    (i128::from(ticks) * i128::from(NS_PER_SECOND) / i128::from(rate)) as i64
}

/// Decoded audio waiting to be handed out, with its position.
struct Block {
    pts: i64,
    data: Vec<u8>,
}

/// One decoder session over consecutive segments.
struct Run {
    decoder: Decoder,
    timeline: Timeline,
    /// Whether a packet has gone to the decoder.
    sent: bool,
    /// The last packet's end padding, in samples.
    discard: i64,
    ended: bool,
}

/// Where a stream's decoded frames fall: the first one's position plus
/// multiples of `step` samples, the largest step all its frame sizes
/// share (512 for DTS, 40 for TrueHD at 48 kHz, 64 for most Vorbis).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Grid {
    origin: i64,
    step: i64,
}

/// Places decoded audio on the media timeline.
///
/// Matroska rounds times to a millisecond, which is up to 24 samples at
/// 48 kHz either way. A run decodes on from wherever it starts, so the
/// rounding only matters for where a new run starts: it decodes a few
/// frames first, then takes the grid position that best fits all their
/// times, which is where a run from the start of the file puts them.
struct Timeline {
    /// Where the next segment must start; nothing before it is kept.
    start: i64,
    blocks: VecDeque<Block>,
    /// The end of the decoded audio, or `start` before any.
    covered: i64,
    /// Where the next decoded sample goes, once anchored.
    clock: Option<i64>,
    /// Frames decoded before the run is anchored, with their times.
    unplaced: Vec<(Option<i64>, i64, Vec<u8>)>,
    grid: Grid,
    /// Timestamp differences within this are rounding, not gaps.
    tolerance: i64,
    frame_bytes: usize,
}

impl Timeline {
    fn new(start: i64, grid: Grid, tolerance: i64, frame_bytes: usize) -> Self {
        Self {
            start,
            blocks: VecDeque::new(),
            covered: start,
            clock: None,
            unplaced: Vec::new(),
            grid,
            tolerance,
            frame_bytes,
        }
    }

    /// Keeps nothing decoded before `lead`; earlier output is silence.
    fn after(mut self, lead: i64) -> Self {
        self.covered = self.covered.max(lead);
        self
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

/// Where a run of gapless frames starts, from `(offset, pts)` pairs: each
/// time, less the samples before it, gives the start to within the
/// rounding; the middle of their range is the best fit, and exact when the
/// rounding errors are symmetric, as they are when frames are not whole
/// milliseconds. Frames after the first gap don't count.
fn fitted_start(times: &[(i64, i64)], tolerance: i64) -> Option<i64> {
    let &(first_offset, first) = times.first()?;
    let estimate = first - first_offset;
    let (low, high) = times
        .iter()
        .map(|(offset, pts)| pts - offset)
        .take_while(|start| (start - estimate).abs() <= tolerance)
        .fold((estimate, estimate), |(low, high), start| {
            (low.min(start), high.max(start))
        });
    Some((low + high).div_euclid(2))
}

pub struct Transcoder {
    parameters: Parameters,
    pcm: Pcm,
    /// Where the sound starts; decoded audio before it is codec priming.
    lead: i64,
    grid: Grid,
    /// Timestamp differences within this are rounding, not gaps.
    tolerance: i64,
    run: Option<Run>,
}

impl Transcoder {
    /// Opens a decoder and decodes the start of the track to learn its PCM.
    /// `precision` is how finely the container stores times, in
    /// nanoseconds (Matroska's TimestampScale). `lead` is where the sound
    /// starts on the timeline, in nanoseconds: what decodes before it is
    /// the encoder's priming (Matroska's CodecDelay), dropped as FFmpeg
    /// drops it.
    pub fn open(
        parameters: Parameters,
        precision: i64,
        lead: i64,
        packets: &mut dyn Packets,
    ) -> Result<Self> {
        let mut decoder = Decoder::new(&parameters)?;
        packets.seek(0)?;
        let mut pcm = None;
        let (mut times, mut step, mut offset) = (Vec::new(), 0, 0);
        let mut sent = false;
        for _ in 0..PROBE_PACKETS {
            let packet = packets.next()?;
            if !sent
                && let Some(packet) = &packet
                && !starts(parameters.decoder, &packet.data)
            {
                continue;
            }
            sent = true;
            let rate = pcm.as_ref().map_or(parameters.rate, |pcm: &Pcm| pcm.rate);
            decoder.send(
                packet.as_ref().map(|packet| packet.data.as_slice()),
                packet
                    .as_ref()
                    .and_then(|packet| packet.pts)
                    .map(|ns| ticks(ns, rate)),
            )?;
            while let Some(frame) = decoder.receive()? {
                if pcm.is_none() {
                    pcm = Some(pcm_for(&frame)?);
                }
                if pcm.as_ref().is_some_and(|pcm| frame.rate != pcm.rate) {
                    bail!("The audio track changed its rate");
                }
                let samples = i64::try_from(frame.samples)?;
                if let Some(pts) = frame.pts {
                    times.push((offset, pts));
                }
                offset += samples;
                step = gcd(step, samples);
            }
            if packet.is_none() || times.len() >= PROBE_FRAMES {
                break;
            }
        }
        let pcm = pcm.context("The audio track decoded to nothing")?;
        // Matroska rounds each packet's time to its precision (a
        // millisecond for most files); allow that twice, plus a margin.
        let tolerance = ticks(2 * precision.max(1) + NS_PER_SECOND / 1000, pcm.rate).max(1);
        // The probe's packet times used the container's rate; a decoder
        // that reports another has no usable grid.
        let same_rate = pcm.rate == parameters.rate;
        let grid = Grid {
            origin: fitted_start(&times, tolerance)
                .filter(|_| same_rate)
                .unwrap_or(0),
            step: if same_rate { step.max(1) } else { 1 },
        };
        tracing::debug!(
            decoder = parameters.decoder,
            rate = pcm.rate,
            channels = pcm.channels(),
            float = pcm.float,
            bits = pcm.bits,
            step = grid.step,
            "Decoding audio to PCM for AVFoundation"
        );
        Ok(Self {
            parameters,
            lead: ticks(lead, pcm.rate),
            pcm,
            grid,
            tolerance,
            run: None,
        })
    }

    pub fn pcm(&self) -> &Pcm {
        &self.pcm
    }

    /// The audio from `start` to `end` (to the end of the track when
    /// `None`), in samples at the PCM rate, as chunks of up to
    /// [`CHUNK_FRAMES`]. Holes in the source's timeline come back as
    /// silence; a track that ends early returns what it has.
    pub fn range(
        &mut self,
        start: i64,
        end: Option<i64>,
        packets: &mut dyn Packets,
    ) -> Result<Vec<Chunk>> {
        let rate = self.pcm.rate;
        let preroll = ticks(PREROLL_NS, rate);
        if self
            .run
            .as_ref()
            .is_none_or(|run| run.timeline.start != start)
        {
            tracing::debug!(start, "Decoding audio from a new position");
            packets.seek(nanos(start - preroll, rate))?;
            self.run = Some(Run {
                decoder: Decoder::new(&self.parameters)?,
                timeline: Timeline::new(start, self.grid, self.tolerance, self.pcm.frame_bytes())
                    .after(self.lead),
                sent: false,
                discard: 0,
                ended: false,
            });
        }
        let run = self.run.as_mut().expect("run was just set");
        while !run.ended && end.is_none_or(|end| run.timeline.covered < end) {
            match packets.next()? {
                Some(packet) => {
                    let pts = packet.pts.map(|ns| ticks(ns, rate));
                    // Packets well before the cut need not be decoded.
                    if !run.sent
                        && (pts.is_some_and(|pts| pts < start - preroll)
                            || !starts(self.parameters.decoder, &packet.data))
                    {
                        continue;
                    }
                    run.sent = true;
                    run.discard = ticks(packet.discard, rate).max(0);
                    if !run.decoder.send(Some(&packet.data), pts)? {
                        tracing::debug!(?pts, "Skipped a damaged audio packet");
                    }
                }
                None => {
                    run.decoder.send(None, None)?;
                    run.ended = true;
                }
            }
            while let Some(frame) = run.decoder.receive()? {
                run.timeline.write(&frame, &self.pcm)?;
            }
            if run.ended {
                run.timeline.anchor();
                run.timeline.trim(run.discard);
            }
        }
        let covered = run.timeline.covered;
        let end = end.unwrap_or(covered).min(covered).max(start);
        Ok(run.timeline.take(end))
    }
}

impl Timeline {
    fn write(&mut self, frame: &Frame<'_>, pcm: &Pcm) -> Result<()> {
        ensure!(
            frame.channels == pcm.positions.len() && frame.rate == pcm.rate,
            "The audio track changed its channels or rate"
        );
        if frame.samples == 0 {
            return Ok(());
        }
        let mut data = Vec::with_capacity(frame.samples * self.frame_bytes);
        interleave(frame, pcm, 0, &mut data)?;
        self.push(frame.pts, i64::try_from(frame.samples)?, data);
        Ok(())
    }

    fn push(&mut self, pts: Option<i64>, samples: i64, data: Vec<u8>) {
        let Some(clock) = self.clock else {
            self.unplaced.push((pts, samples, data));
            let timed = self
                .unplaced
                .iter()
                .filter(|frame| frame.0.is_some())
                .count();
            if timed >= ANCHOR_FRAMES {
                self.anchor();
            }
            return;
        };
        let at = match pts {
            Some(pts) if (pts - clock).abs() > self.tolerance => {
                tracing::debug!(pts, clock, "Audio timestamps jumped");
                pts
            }
            _ => clock,
        };
        self.place(at, samples, data);
    }

    /// Places the frames decoded so far: the first at the grid position
    /// that best fits the times of those that follow it without a gap,
    /// the rest as decoding continues.
    fn anchor(&mut self) {
        if self.clock.is_some() {
            return;
        }
        let frames = std::mem::take(&mut self.unplaced);
        let mut offset = 0;
        let mut times: Vec<(i64, i64)> = Vec::new();
        for (pts, samples, _) in &frames {
            if let Some(pts) = pts {
                times.push((offset, *pts));
            }
            offset += samples;
        }
        let mut at = self.covered;
        if let Some(start) = fitted_start(&times, self.tolerance) {
            // The grid point nearest the best fit, unless the grid is no
            // finer than the rounding (a 40-sample step is still fine:
            // the fit is within a few samples).
            let Grid { origin, step } = self.grid;
            let snapped = origin + (start - origin + step / 2).div_euclid(step) * step;
            at = if (snapped - start).abs() <= self.tolerance {
                snapped
            } else {
                start
            };
        }
        self.clock = Some(at);
        for (pts, samples, data) in frames {
            self.push(pts, samples, data);
        }
    }

    /// Drops `samples` from the end of the decoded audio.
    fn trim(&mut self, samples: i64) {
        let end = self.covered - samples;
        while let Some(block) = self.blocks.back_mut() {
            let frames = (block.data.len() / self.frame_bytes) as i64;
            if block.pts >= end {
                self.blocks.pop_back();
            } else {
                block
                    .data
                    .truncate(((end - block.pts).min(frames) as usize) * self.frame_bytes);
                break;
            }
        }
        self.covered = self.covered.min(end).max(self.start);
    }

    fn place(&mut self, pts: i64, samples: i64, mut data: Vec<u8>) {
        self.clock = Some(pts + samples);
        // A gap stays empty and is handed out as silence. Drop what
        // precedes the cut or overlaps audio already decoded.
        let skip = (self.covered - pts).clamp(0, samples);
        if skip == samples {
            return;
        }
        data.drain(..skip as usize * self.frame_bytes);
        self.covered = pts + samples;
        self.blocks.push_back(Block {
            pts: pts + skip,
            data,
        });
    }

    /// Hands out the audio before `end`, filling holes with silence.
    fn take(&mut self, end: i64) -> Vec<Chunk> {
        let frame_bytes = self.frame_bytes;
        let total = usize::try_from(end - self.start).unwrap_or(0);
        let mut out = vec![0; total * frame_bytes];
        while let Some(block) = self.blocks.front_mut() {
            if block.pts >= end {
                break;
            }
            let frames = block.data.len() / frame_bytes;
            let from = usize::try_from(block.pts - self.start).unwrap_or(0);
            let count = frames.min(total - from);
            out[from * frame_bytes..(from + count) * frame_bytes]
                .copy_from_slice(&block.data[..count * frame_bytes]);
            if count == frames {
                self.blocks.pop_front();
            } else {
                block.data.drain(..count * frame_bytes);
                block.pts += count as i64;
            }
        }
        let start = self.start;
        self.start = end;
        out.chunks(CHUNK_FRAMES * frame_bytes)
            .enumerate()
            .map(|(index, data)| Chunk {
                pts: start + (index * CHUNK_FRAMES) as i64,
                frames: data.len() / frame_bytes,
                data: data.to_vec(),
            })
            .collect()
    }
}

/// The PCM a decoder's frames become: integers stay integers (8-bit
/// widened to 16), floats become 32-bit floats; little-endian.
fn pcm_for(frame: &Frame<'_>) -> Result<Pcm> {
    let (float, bits) = match frame.format {
        SampleFormat::U8 | SampleFormat::S16 => (false, 16),
        SampleFormat::S32 => (false, 32),
        SampleFormat::F32 | SampleFormat::F64 => (true, 32),
        SampleFormat::S64 => bail!("64-bit integer audio is unsupported"),
    };
    let channels = u16::try_from(frame.channels)?;
    let mask = match frame.mask {
        Some(mask) if mask.count_ones() == u32::from(channels) => mask,
        _ => default_mask(channels).context("Too many audio channels for a default layout")?,
    };
    ensure!(
        (1..=48_000 * 4).contains(&frame.rate),
        "Invalid audio sample rate"
    );
    Ok(Pcm {
        float,
        bits,
        big_endian: false,
        rate: frame.rate,
        positions: positions(mask)?,
    })
}

/// Appends `frame` from sample `skip` on to `out` as interleaved `pcm`.
fn interleave(frame: &Frame<'_>, pcm: &Pcm, skip: usize, out: &mut Vec<u8>) -> Result<()> {
    let channels = frame.channels;
    let width = frame.format.bytes();
    let same = matches!(
        (frame.format, pcm.float, pcm.bits),
        (SampleFormat::S16, false, 16)
            | (SampleFormat::S32, false, 32)
            | (SampleFormat::F32, true, 32)
    );
    // The common cases: the decoder's own format, packed or planar.
    if same && !frame.planar {
        out.extend_from_slice(&frame.planes[0][skip * channels * width..]);
        return Ok(());
    }
    if same {
        out.reserve((frame.samples - skip) * channels * width);
        for sample in skip..frame.samples {
            let at = sample * width;
            for plane in &frame.planes {
                out.extend_from_slice(&plane[at..at + width]);
            }
        }
        return Ok(());
    }
    let read = |sample: usize, channel: usize| -> &[u8] {
        let (plane, index) = if frame.planar {
            (channel, sample)
        } else {
            (0, sample * channels + channel)
        };
        &frame.planes[plane][index * width..(index + 1) * width]
    };
    for sample in skip..frame.samples {
        for channel in 0..channels {
            let bytes = read(sample, channel);
            match (frame.format, pcm.float, pcm.bits) {
                (SampleFormat::S16, false, 16)
                | (SampleFormat::S32, false, 32)
                | (SampleFormat::F32, true, 32) => out.extend_from_slice(bytes),
                (SampleFormat::U8, false, 16) => {
                    out.extend_from_slice(&((i16::from(bytes[0]) - 128) << 8).to_le_bytes());
                }
                (SampleFormat::F64, true, 32) => {
                    let value = f64::from_le_bytes(bytes.try_into()?);
                    out.extend_from_slice(&(value as f32).to_le_bytes());
                }
                _ => bail!("The audio track changed its sample format"),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truehd_runs_start_at_a_major_sync() {
        let major = [0x50, 0x20, 0, 0, 0xf8, 0x72, 0x6f, 0xba];
        let mlp = [0x50, 0x20, 0, 0, 0xf8, 0x72, 0x6f, 0xbb];
        let plain = [0x40, 0x10, 0, 0, 1, 2, 3, 4];
        assert!(starts("truehd", &major));
        assert!(starts("mlp", &mlp));
        assert!(!starts("truehd", &plain));
        assert!(!starts("truehd", &[0x40]));
        // Other decoders start anywhere.
        assert!(starts("dca", &plain));
        assert!(starts("eac3", &[]));
    }

    #[test]
    fn channel_masks_map_to_mp4_speaker_positions() {
        // 5.1(side), as DTS and TrueHD decode: L R C LFE Ls Rs.
        assert_eq!(positions(0x60f).unwrap(), [0, 1, 2, 3, 4, 5]);
        // 5.1(back), FFmpeg's default for six channels: L R C LFE Lsr Rsr.
        assert_eq!(positions(0x3f).unwrap(), [0, 1, 2, 3, 8, 9]);
        // 7.1: back pair before side pair in FFmpeg's order.
        assert_eq!(positions(0x63f).unwrap(), [0, 1, 2, 3, 8, 9, 4, 5]);
        // 6.1: L R C LFE Cs Ls Rs.
        assert_eq!(positions(0x70f).unwrap(), [0, 1, 2, 3, 10, 4, 5]);
        // 7.1.4 with top speakers.
        assert_eq!(
            positions(0x63f | 1 << 12 | 1 << 14 | 1 << 15 | 1 << 17).unwrap(),
            [0, 1, 2, 3, 8, 9, 4, 5, 17, 18, 20, 21]
        );
        assert!(
            positions(1 << 29).is_err(),
            "Downmix pairs have no position"
        );
        assert!(positions(0).is_err());
        for channels in 1..=8 {
            let mask = default_mask(channels).unwrap();
            assert_eq!(mask.count_ones(), u32::from(channels));
            assert!(positions(mask).is_ok());
        }
        assert_eq!(default_mask(9), None);
    }

    #[test]
    fn pcm_sample_entries_match_ffmpeg() {
        let stereo = Pcm {
            float: false,
            bits: 16,
            big_endian: false,
            rate: 48000,
            positions: vec![0, 1],
        };
        assert_eq!(stereo.fourcc(), *b"ipcm");
        assert_eq!(stereo.pcm_config(), [1, 16]);
        assert_eq!(stereo.channel_layout(), [1, 2, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(stereo.frame_bytes(), 4);
        // FFmpeg 9.1's chnl for 5.1(back) PCM: explicit positions.
        let surround = Pcm {
            float: true,
            bits: 32,
            big_endian: false,
            rate: 48000,
            positions: positions(0x3f).unwrap(),
        };
        assert_eq!(surround.fourcc(), *b"fpcm");
        assert_eq!(surround.pcm_config(), [1, 32]);
        assert_eq!(surround.channel_layout(), [1, 0, 0, 1, 2, 3, 8, 9]);
        let big = Pcm {
            big_endian: true,
            bits: 32,
            ..stereo
        };
        assert_eq!(big.pcm_config(), [0, 32]);
    }

    #[test]
    fn ticks_round_to_the_nearest_sample() {
        assert_eq!(ticks(1_000_000, 48000), 48);
        assert_eq!(ticks(10_416, 48000), 0);
        assert_eq!(ticks(10_417, 48000), 1);
        assert_eq!(ticks(-10_417, 48000), -1);
        assert_eq!(nanos(48000, 48000), NS_PER_SECOND);
        assert_eq!(ticks(nanos(123_457, 44100), 44100), 123_457);
    }

    fn pcm() -> Pcm {
        Pcm {
            float: false,
            bits: 16,
            big_endian: false,
            rate: 48000,
            positions: vec![0, 1],
        }
    }

    /// A stereo s16 frame whose samples count up from `first`, wrapping
    /// at 30000.
    fn frame_data(first: i64, samples: usize) -> Vec<u8> {
        (0..samples as i64)
            .flat_map(|n| {
                let value = ((first + n) % 30000) as i16;
                [value.to_le_bytes(), (-value).to_le_bytes()]
            })
            .flatten()
            .collect()
    }

    fn write(timeline: &mut Timeline, pts: Option<i64>, first: i64, samples: usize) {
        let data = frame_data(first, samples);
        let frame = Frame {
            samples,
            format: SampleFormat::S16,
            planar: false,
            channels: 2,
            mask: Some(3),
            rate: 48000,
            pts,
            planes: vec![&data],
        };
        timeline.write(&frame, &pcm()).unwrap();
    }

    fn timeline(start: i64, step: i64) -> Timeline {
        // Three milliseconds, as for Matroska's usual precision.
        Timeline::new(start, Grid { origin: 0, step }, 144, 4)
    }

    fn values(chunks: &[Chunk]) -> Vec<i16> {
        chunks
            .iter()
            .flat_map(|chunk| chunk.data.chunks(4))
            .map(|frame| i16::from_le_bytes([frame[0], frame[1]]))
            .collect()
    }

    #[test]
    fn decoded_audio_is_cut_at_exact_sample_positions() {
        let mut run = timeline(1000, 512);
        // Pre-roll before the cut is dropped; the frame across it is split.
        write(&mut run, Some(0), 0, 512);
        write(&mut run, Some(512), 512, 512);
        write(&mut run, Some(1024), 1024, 512);
        run.anchor();
        let chunks = run.take(1300);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].pts, 1000);
        assert_eq!(chunks[0].frames, 300);
        assert_eq!(values(&chunks), (1000..1300).collect::<Vec<i16>>());
        // The next segment starts exactly where this one stopped.
        write(&mut run, Some(1536), 1536, 512);
        let next = run.take(2048);
        assert_eq!(next[0].pts, 1300);
        assert_eq!(values(&next), (1300..2048).collect::<Vec<i16>>());
    }

    /// Millisecond times of frames at `positions` (48 samples a
    /// millisecond), as Matroska stores them.
    fn rounded(position: i64) -> i64 {
        (position as f64 / 48.).round() as i64 * 48
    }

    /// A run starting mid-stream lands where a run from the start puts the
    /// same frames, though each time is off by up to 24 samples.
    fn check_grid(step: i64, sizes: &[i64]) {
        let mut positions = vec![0];
        for n in 0..400 {
            positions.push(positions[n] + sizes[n % sizes.len()]);
        }
        for first in [37, 101, 150, 233] {
            let start = positions[first + 3];
            let mut run = timeline(start, step);
            for window in positions[first..first + 40].windows(2) {
                let samples = (window[1] - window[0]) as usize;
                write(&mut run, Some(rounded(window[0])), window[0], samples);
            }
            let end = positions[first + 39];
            let got = values(&run.take(end));
            let want: Vec<i16> = (start..end).map(|p| (p % 30000) as i16).collect();
            assert_eq!(got, want, "step {step}, run from frame {first}");
        }
    }

    #[test]
    fn the_fitted_start_undoes_millisecond_rounding() {
        // Vorbis' 1024-sample frames from 1024 on, at 21.333 ms each.
        let times: Vec<_> = (0..20)
            .map(|n| (n * 1024, rounded(1024 + n * 1024)))
            .collect();
        assert_eq!(times[0].1, 1008, "the first time alone is 16 early");
        assert_eq!(fitted_start(&times, 144), Some(1024));
        // Frames after a gap are left out of the fit.
        let mut gapped = times.clone();
        gapped[10].1 += 48_000;
        gapped[11].1 += 48_000;
        assert_eq!(fitted_start(&gapped, 144), Some(1024));
        assert_eq!(fitted_start(&[], 144), None);
    }

    #[test]
    fn new_runs_land_on_the_frame_grid() {
        check_grid(40, &[40]); // TrueHD access units at 48 kHz
        check_grid(512, &[512]); // DTS
        check_grid(64, &[1024, 1024, 576, 128, 128, 576]); // Vorbis
        check_grid(1152, &[1152]); // MPEG Layer II
    }

    #[test]
    fn rounded_timestamps_keep_the_decoded_clock() {
        let mut run = timeline(0, 40);
        // Millisecond timestamps of 40-sample TrueHD access units: 0, 1,
        // 2, 3 ms for samples 0, 40, 80, 120 (48, 96, 144 ticks).
        write(&mut run, Some(0), 0, 40);
        write(&mut run, Some(48), 40, 40);
        write(&mut run, Some(96), 80, 40);
        write(&mut run, Some(144), 120, 40);
        run.anchor();
        assert_eq!(run.clock, Some(160));
        let chunks = run.take(160);
        assert_eq!(values(&chunks), (0..160).collect::<Vec<i16>>());
    }

    #[test]
    fn gaps_become_silence_and_overlaps_are_dropped() {
        let mut run = timeline(0, 1);
        write(&mut run, Some(0), 1, 100);
        // 400 samples missing in the source.
        write(&mut run, Some(500), 501, 100);
        // Within the tolerance, a timestamp is rounding: the clock holds.
        write(&mut run, Some(650), 601, 100);
        // After a backward jump, audio already placed is kept and the
        // overlap is dropped.
        write(&mut run, Some(400), 9000, 400);
        run.anchor();
        let chunks = run.take(900);
        let values = values(&chunks);
        assert_eq!(values.len(), 900);
        assert_eq!(&values[..100], (1..101).collect::<Vec<i16>>());
        assert!(values[100..500].iter().all(|&v| v == 0));
        assert_eq!(&values[500..700], (501..701).collect::<Vec<i16>>());
        assert_eq!(&values[700..800], (9300..9400).collect::<Vec<i16>>());
        assert!(values[800..].iter().all(|&v| v == 0));
    }

    #[test]
    fn end_padding_is_trimmed() {
        let mut run = timeline(0, 1);
        write(&mut run, Some(0), 0, 600);
        write(&mut run, Some(600), 600, 600);
        run.anchor();
        run.trim(700);
        assert_eq!(run.covered, 500);
        assert_eq!(values(&run.take(500)), (0..500).collect::<Vec<i16>>());
        assert!(run.blocks.is_empty());
    }

    #[test]
    fn chunks_hold_at_most_1024_frames() {
        let mut run = timeline(0, 1);
        write(&mut run, Some(0), 0, 2500);
        run.anchor();
        let chunks = run.take(2500);
        assert_eq!(
            chunks.iter().map(|c| (c.pts, c.frames)).collect::<Vec<_>>(),
            [(0, 1024), (1024, 1024), (2048, 452)]
        );
    }

    #[test]
    fn planar_and_converted_samples_interleave() {
        let left: Vec<u8> = [1.5f32, -0.25]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let right: Vec<u8> = [0.5f32, 0.75]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let frame = Frame {
            samples: 2,
            format: SampleFormat::F32,
            planar: true,
            channels: 2,
            mask: Some(3),
            rate: 48000,
            pts: None,
            planes: vec![&left, &right],
        };
        let pcm = pcm_for(&frame).unwrap();
        assert_eq!((pcm.float, pcm.bits), (true, 32));
        let mut out = Vec::new();
        interleave(&frame, &pcm, 1, &mut out).unwrap();
        let floats: Vec<f32> = out
            .chunks(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        assert_eq!(floats, [-0.25, 0.75]);

        let bytes = [0u8, 128, 255];
        let frame = Frame {
            samples: 3,
            format: SampleFormat::U8,
            planar: false,
            channels: 1,
            mask: None,
            rate: 8000,
            pts: None,
            planes: vec![&bytes],
        };
        let pcm = pcm_for(&frame).unwrap();
        assert_eq!(pcm.positions, [2]);
        let mut out = Vec::new();
        interleave(&frame, &pcm, 0, &mut out).unwrap();
        let ints: Vec<i16> = out
            .chunks(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(ints, [-32768, 0, 32512]);
    }
}
