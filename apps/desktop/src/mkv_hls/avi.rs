//! AVI for AVPlayer: H.264 and HEVC video with MP3, MP2, AC-3 or AAC.
//! The `idx1` index, or OpenDML's `indx` super index and `ix##` chunk
//! indexes for files past 1 GB, give every chunk's place, so segments are
//! read directly and nothing is scanned (unless a file has no index).
//!
//! AVI stores no presentation times: video chunk `n` decodes at
//! `n × dwScale / dwRate`. With B-frames, decode order is not display
//! order, so each picture's order count (from its slice header) orders
//! the pictures between IDRs, and every picture is delayed by the
//! deepest reordering, as FFmpeg's demuxer does. Audio chunks are timed by
//! count (VBR, a frame per chunk) or by byte position (CBR).
//!
//! MPEG-4 Part 2 (Xvid, DivX) stays with libmpv: AVPlayer refuses its
//! Advanced Simple Profile with B-frames in fMP4 HLS (CoreMedia error
//! -8969) and decodes the rest in software.

use super::frames::Framing;
use super::nal::{self, Codec, ParameterSets, PocCounter};
use super::packets::{
    AudioFormat, AudioStream, Demux, Description, Read, Stamp, Unit, VideoCodec, VideoStream,
};
use crate::ffmpeg_rt::Parameters;
use crate::playback::Track;
use anyhow::{Context, Result, bail, ensure};
use std::fs::File;
use std::io::{BufReader, Read as _, Seek, SeekFrom};
use std::path::Path;

const NS: f64 = 1_000_000_000.;
const MAX_CHUNK: u32 = 64 * 1024 * 1024;
/// Segments are at least this long, in ns.
const SEGMENT: i64 = 4_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Chunk {
    /// Where the chunk's data starts.
    offset: u64,
    size: u32,
    key: bool,
}

#[derive(Default)]
struct Stream {
    kind: [u8; 4],
    handler: [u8; 4],
    scale: u32,
    rate: u32,
    start: u32,
    sample_size: u32,
    format: Vec<u8>,
    name: String,
    /// OpenDML: each `ix##` chunk's offset.
    indexes: Vec<u64>,
    chunks: Vec<Chunk>,
}

impl Stream {
    fn seconds_per_unit(&self) -> f64 {
        f64::from(self.scale) / f64::from(self.rate)
    }
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    data.get(at..at + 2)
        .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn fourcc(data: &[u8], at: usize) -> [u8; 4] {
    data.get(at..at + 4)
        .map_or([0; 4], |b| [b[0], b[1], b[2], b[3]])
}

/// Walks RIFF chunks in `data`: (id, list type for LISTs, body).
fn chunks(mut data: &[u8], mut visit: impl FnMut([u8; 4], Option<[u8; 4]>, &[u8])) {
    while data.len() >= 8 {
        let id = fourcc(data, 0);
        let size = u32_at(data, 4) as usize;
        let body = &data[8..(8 + size).min(data.len())];
        if id == *b"LIST" && body.len() >= 4 {
            visit(id, Some(fourcc(body, 0)), &body[4..]);
        } else {
            visit(id, None, body);
        }
        data = &data[(8 + size + (size & 1)).min(data.len())..];
    }
}

fn header_list(data: &[u8], streams: &mut Vec<Stream>) {
    chunks(data, |id, list, body| {
        if list == Some(*b"strl") {
            let mut stream = Stream::default();
            chunks(body, |id, _, body| match &id {
                b"strh" => {
                    stream.kind = fourcc(body, 0);
                    stream.handler = fourcc(body, 4);
                    stream.scale = u32_at(body, 20);
                    stream.rate = u32_at(body, 24);
                    stream.start = u32_at(body, 28);
                    stream.sample_size = u32_at(body, 44);
                }
                b"strf" => stream.format = body.to_vec(),
                b"strn" => {
                    stream.name = String::from_utf8_lossy(body)
                        .trim_end_matches('\0')
                        .to_owned();
                }
                b"indx" if body.len() >= 24 && body[3] == 0 => {
                    let count = u32_at(body, 4) as usize;
                    stream.indexes = body[24..]
                        .as_chunks::<16>()
                        .0
                        .iter()
                        .take(count)
                        .map(|entry| {
                            u64::from(u32_at(entry, 0)) | u64::from(u32_at(entry, 4)) << 32
                        })
                        .collect();
                }
                _ => {}
            });
            streams.push(stream);
        } else if id == *b"LIST" {
            header_list(body, streams);
        }
    });
}

/// The stream number and kind of a `movi` chunk id such as `01wb`.
fn stream_of(id: [u8; 4]) -> Option<usize> {
    let digit = |byte: u8| byte.is_ascii_digit().then(|| usize::from(byte - b'0'));
    Some(digit(id[0])? * 10 + digit(id[1])?)
}

pub struct Avi {
    file: BufReader<File>,
    video: Stream,
    audio: Vec<Stream>,
    codec: Codec,
    sets: ParameterSets,
    annexb: bool,
    /// Frames each picture is delayed by for reordering.
    delay: u32,
    /// Video chunk numbers where segments start.
    cut_frames: Vec<usize>,
    times: Vec<i64>,
}

fn video_codec(stream: &Stream) -> Result<Codec> {
    let compression = fourcc(&stream.format, 16);
    for tag in [compression, stream.handler] {
        match &tag.map(|byte| byte.to_ascii_uppercase()) {
            b"H264" | b"X264" | b"AVC1" | b"DAVC" | b"VSSH" => return Ok(Codec::H264),
            b"HEVC" | b"H265" | b"HEV1" | b"HVC1" | b"X265" => return Ok(Codec::Hevc),
            _ => {}
        }
    }
    bail!(
        "Unsupported AVI video codec {}",
        String::from_utf8_lossy(&compression)
    )
}

/// libmpv's codec name and the framing for an AVI audio stream.
fn audio_codec(stream: &Stream) -> (Option<Framing>, &'static str, Option<Vec<u8>>) {
    let mut tag = u16_at(&stream.format, 0);
    let extra = u16_at(&stream.format, 16) as usize;
    let extradata = stream.format.get(18..18 + extra).unwrap_or_default();
    if tag == 0xfffe && extradata.len() >= 8 {
        tag = u16_at(extradata, 6);
    }
    match tag {
        0x0055 => (Some(Framing::Mpeg), "mp3", None),
        0x0050 => (Some(Framing::Mpeg), "mp2", None),
        0x2000 => (Some(Framing::Dolby), "ac3", None),
        0x00ff | 0x1600 | 0x1601 | 0x706d | 0x4143 => {
            if extradata.len() >= 2 && tag != 0x1600 {
                (Some(Framing::Raw), "aac", Some(extradata.to_vec()))
            } else {
                (Some(Framing::Adts), "aac", None)
            }
        }
        0x0001 => (
            None,
            match u16_at(&stream.format, 14) {
                8 => "pcm_u8",
                24 => "pcm_s24le",
                32 => "pcm_s32le",
                _ => "pcm_s16le",
            },
            None,
        ),
        0x0003 if u16_at(&stream.format, 14) == 64 => (None, "pcm_f64le", None),
        0x0003 => (None, "pcm_f32le", None),
        0x2001 => (Some(Framing::Dts), "dts", None),
        0x0160..=0x0163 => (None, "wmav2", None),
        0x566f | 0x674f | 0x6750 | 0x6751 => (None, "vorbis", None),
        _ => (None, "unknown", None),
    }
}

/// libavcodec's decoder for an AVI audio stream and its parameters, from
/// its WAVEFORMATEX, for the codecs Flick can frame.
fn audio_decoder(stream: &Stream, name: &str, config: Option<&[u8]>) -> Option<Parameters> {
    let decoder = match name {
        "dts" => "dca",
        "mp2" => "mp2float",
        "mp3" => "mp3float",
        "ac3" => "eac3",
        "aac" => "aac",
        "pcm_u8" => "pcm_u8",
        "pcm_s16le" => "pcm_s16le",
        "pcm_s24le" => "pcm_s24le",
        "pcm_s32le" => "pcm_s32le",
        "pcm_f32le" => "pcm_f32le",
        "pcm_f64le" => "pcm_f64le",
        _ => return None,
    };
    let format = &stream.format;
    let channels = u16_at(format, 2);
    let rate = u32_at(format, 4);
    (channels > 0 && rate > 0).then(|| Parameters {
        decoder,
        rate,
        channels,
        bits: u16_at(format, 14),
        block_align: u32::from(u16_at(format, 12)),
        extradata: config.unwrap_or_default().to_vec(),
    })
}

impl Avi {
    pub fn open(path: &Path) -> Result<(Self, Description)> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut file = BufReader::with_capacity(256 * 1024, file);
        let mut riff = [0u8; 12];
        file.read_exact(&mut riff)?;
        ensure!(
            &riff[..4] == b"RIFF" && &riff[8..] == b"AVI ",
            "Not an AVI file"
        );
        // Top-level chunks of the first RIFF and any AVIX extensions.
        let mut streams = Vec::new();
        let mut movi: Vec<(u64, u64)> = Vec::new();
        let mut idx1 = None;
        let mut at = 12u64;
        let mut riff_end = 8 + u64::from(u32_at(&riff, 4));
        while at + 8 <= size {
            if at >= riff_end {
                // OpenDML: RIFF AVIX follows.
                file.seek(SeekFrom::Start(at))?;
                let mut header = [0u8; 12];
                if file.read_exact(&mut header).is_err() || &header[..4] != b"RIFF" {
                    break;
                }
                riff_end = at + 8 + u64::from(u32_at(&header, 4));
                at += 12;
                continue;
            }
            file.seek(SeekFrom::Start(at))?;
            let mut header = [0u8; 12];
            file.read_exact(&mut header[..8])?;
            let id = fourcc(&header, 0);
            let len = u64::from(u32_at(&header, 4));
            if id == *b"LIST" {
                file.read_exact(&mut header[8..])?;
                match &fourcc(&header, 8) {
                    b"hdrl" if streams.is_empty() => {
                        ensure!(len <= 16 * 1024 * 1024, "AVI header is too large");
                        let mut body = vec![0; len as usize - 4];
                        file.read_exact(&mut body)?;
                        header_list(&body, &mut streams);
                    }
                    b"movi" => movi.push((at + 8, at + 8 + len)),
                    _ => {}
                }
            } else if id == *b"idx1" && idx1.is_none() {
                ensure!(len <= 512 * 1024 * 1024, "AVI index is too large");
                let mut body = vec![0; len as usize];
                file.read_exact(&mut body)?;
                idx1 = Some(body);
            }
            at += 8 + len + (len & 1);
        }
        ensure!(!movi.is_empty(), "AVI has no movi list");
        let video_index = streams
            .iter()
            .position(|stream| stream.kind == *b"vids")
            .context("AVI has no video")?;
        ensure!(
            streams
                .iter()
                .filter(|stream| stream.kind == *b"vids")
                .count()
                == 1,
            "AVI has several video streams"
        );
        let codec = video_codec(&streams[video_index])?;
        // Chunk lists: OpenDML indexes, then idx1, then a scan.
        if streams.iter().any(|stream| !stream.indexes.is_empty()) {
            for stream in &mut streams {
                for &index in &stream.indexes.clone() {
                    read_standard_index(&mut file, index, &mut stream.chunks)?;
                }
            }
        } else if let Some(index) = idx1.as_deref().filter(|index| index.len() >= 16) {
            read_idx1(&mut file, index, movi[0].0, &mut streams)?;
        } else {
            for &(start, end) in &movi {
                scan(&mut file, start + 4, end, &mut streams)?;
            }
        }
        let video = std::mem::take(&mut streams[video_index]);
        ensure!(
            video.scale > 0 && video.rate > 0 && !video.chunks.is_empty(),
            "Invalid AVI video stream"
        );
        let frame = video.seconds_per_unit();
        // Parameter sets from the format's extradata or the first keyframe.
        let extradata = video.format.get(40..).unwrap_or_default();
        let annexb = !extradata.first().is_some_and(|&byte| byte == 1);
        let mut sets = if annexb {
            let mut sets = ParameterSets::default();
            for unit in nal::units(extradata) {
                sets.add(codec, unit);
            }
            sets
        } else {
            ParameterSets::from_config(codec, extradata)?
        };
        let first_key = video
            .chunks
            .iter()
            .position(|chunk| chunk.key && chunk.size > 0)
            .context("AVI has no video keyframe")?;
        if sets.sps.is_empty() || sets.pps.is_empty() {
            let data = read_chunk(&mut file, video.chunks[first_key])?;
            for unit in nal::units(&data) {
                sets.add(codec, unit);
            }
        }
        ensure!(
            sets.sps.len() == 1,
            "Video parameter sets change or are missing"
        );
        let mut avi = Self {
            file,
            video,
            audio: Vec::new(),
            codec,
            sets,
            annexb,
            delay: 0,
            cut_frames: Vec::new(),
            times: Vec::new(),
        };
        // Cuts at IDR keyframes at least four seconds apart.
        let start = f64::from(avi.video.start);
        let total = avi.video.chunks.len();
        let duration_frames = total as f64 + start;
        let mut last = None;
        for index in first_key..total {
            let chunk = avi.video.chunks[index];
            if !chunk.key || chunk.size == 0 {
                continue;
            }
            let time = ((index as f64 + start) * frame * NS) as i64;
            let remaining = ((duration_frames - index as f64) * frame * NS) as i64;
            if last.is_some_and(|last| time < last + SEGMENT || remaining < 1_000_000_000) {
                continue;
            }
            let head = read_head(&mut avi.file, chunk)?;
            if !avi.is_idr(&head) {
                continue;
            }
            avi.cut_frames.push(index);
            last = Some(time);
        }
        ensure!(!avi.cut_frames.is_empty(), "AVI has no IDR keyframe");
        // The reordering depth, from the first segment's pictures.
        let end = avi
            .cut_frames
            .get(1)
            .copied()
            .unwrap_or(total)
            .min(first_key + 300);
        let pictures = avi.pictures(avi.cut_frames[0], end)?;
        avi.delay = pictures
            .iter()
            .map(|&(index, slot)| index.saturating_sub(slot))
            .max()
            .unwrap_or(0) as u32;
        avi.times = avi
            .cut_frames
            .iter()
            .map(|&index| avi.frame_ns(index as u64 + u64::from(avi.delay)))
            .collect();
        let duration = avi.frame_ns(total as u64 + u64::from(avi.delay));
        let mut audio = Vec::new();
        let mut audio_streams = Vec::new();
        let mut duration = duration;
        for stream in streams.into_iter().filter(|stream| stream.kind == *b"auds") {
            let (framing, name, config) = audio_codec(&stream);
            let first = match (framing, stream.chunks.iter().find(|chunk| chunk.size > 0)) {
                (Some(_), Some(&chunk)) => Some(read_chunk(&mut avi.file, chunk)?),
                _ => None,
            };
            let decoder = audio_decoder(&stream, name, config.as_deref());
            let format = match (framing, first) {
                (Some(Framing::Raw), Some(first)) => AudioFormat::Frames {
                    framing: Framing::Raw,
                    first,
                    config,
                },
                (Some(framing), Some(first)) => match super::frames::resync(framing, &first) {
                    Some(at) => AudioFormat::Frames {
                        framing,
                        first: first[at..].to_vec(),
                        config: None,
                    },
                    None => AudioFormat::Other,
                },
                (None, _) if decoder.is_some() => AudioFormat::Units,
                _ => AudioFormat::Other,
            };
            if stream.scale > 0 && stream.rate > 0 {
                let blocks = stream.chunks.iter().filter(|chunk| chunk.size > 0).count();
                let end = chunk_time(&stream, blocks, total_bytes(&stream));
                duration = duration.max(end as i64);
            }
            audio.push(AudioStream {
                format,
                decoder,
                codec: name.into(),
                language: String::new(),
                title: stream.name.clone(),
                origin: chunk_time(&stream, 0, 0) as i64,
            });
            audio_streams.push(stream);
        }
        avi.audio = audio_streams;
        let description = Description {
            video: VideoStream {
                codec: match codec {
                    Codec::H264 => VideoCodec::H264,
                    Codec::Hevc => VideoCodec::Hevc,
                },
                sets: avi.sets.clone(),
                annexb,
                frame_ns: Some((frame * NS) as u64),
                sequence: None,
                fields: None,
            },
            audio,
            subtitle_tracks: Vec::<Track>::new(),
            subtitles: Vec::new(),
            scan: None,
            chapters: Vec::new(),
            duration,
            precision: 1000,
        };
        Ok((avi, description))
    }

    fn frame_ns(&self, frames: u64) -> i64 {
        ((frames as f64 + f64::from(self.video.start)) * self.video.seconds_per_unit() * NS).round()
            as i64
    }

    fn is_idr(&self, head: &[u8]) -> bool {
        let units: Vec<&[u8]> = if self.annexb {
            nal::units(head).collect()
        } else {
            let mut list = Vec::new();
            let mut at = 0;
            while at + 4 <= head.len() {
                let len = u32_at_be(head, at) as usize;
                list.push(&head[at + 4..(at + 4 + len).min(head.len())]);
                at += 4 + len;
            }
            list
        };
        units
            .into_iter()
            .map(|unit| self.codec.kind(unit))
            .find(|&kind| self.codec.is_slice(kind))
            .is_some_and(|kind| match self.codec {
                Codec::H264 => kind == 5,
                Codec::Hevc => matches!(kind, 16..=21),
            })
    }

    /// Video chunk numbers `from..to` with the presentation slot of each
    /// picture: pictures between IDRs take that period's chunk numbers in
    /// order of their picture order count.
    fn pictures(&mut self, from: usize, to: usize) -> Result<Vec<(usize, usize)>> {
        let mut counter = PocCounter::new(self.codec, &self.sets)?;
        let mut periods: Vec<Vec<(usize, i64)>> = Vec::new();
        for index in from..to {
            let chunk = self.video.chunks[index];
            if chunk.size == 0 {
                continue;
            }
            let data = read_chunk(&mut self.file, chunk)?;
            let poc = counter.picture(&data, self.annexb)?;
            if poc.reset || periods.is_empty() {
                periods.push(Vec::new());
            }
            periods
                .last_mut()
                .expect("A period was started")
                .push((index, poc.value));
        }
        let mut out = Vec::new();
        for period in periods {
            let mut slots: Vec<usize> = period.iter().map(|&(index, _)| index).collect();
            slots.sort_unstable();
            let mut order = period.clone();
            order.sort_by_key(|&(index, poc)| (poc, index));
            for ((index, _), slot) in order.into_iter().zip(slots) {
                out.push((index, slot));
            }
        }
        out.sort_unstable();
        Ok(out)
    }
}

fn u32_at_be(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 4)
        .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn total_bytes(stream: &Stream) -> u64 {
    stream
        .chunks
        .iter()
        .map(|chunk| u64::from(chunk.size))
        .sum()
}

/// When the audio chunk after `number` others with data, starting `bytes`
/// into the stream, begins, in ns. Empty chunks take no time, as FFmpeg's
/// demuxer reads them.
fn chunk_time(stream: &Stream, number: usize, bytes: u64) -> f64 {
    let unit = stream.seconds_per_unit();
    let start = f64::from(stream.start) * unit;
    if stream.sample_size > 0 {
        (start + bytes as f64 * unit / f64::from(stream.sample_size)) * NS
    } else {
        (start + number as f64 * unit) * NS
    }
}

fn read_chunk(file: &mut BufReader<File>, chunk: Chunk) -> Result<Vec<u8>> {
    ensure!(chunk.size <= MAX_CHUNK, "AVI chunk is too large");
    file.seek(SeekFrom::Start(chunk.offset))?;
    let mut data = vec![0; chunk.size as usize];
    file.read_exact(&mut data)?;
    Ok(data)
}

fn read_head(file: &mut BufReader<File>, chunk: Chunk) -> Result<Vec<u8>> {
    read_chunk(
        file,
        Chunk {
            size: chunk.size.min(4096),
            ..chunk
        },
    )
}

fn read_standard_index(file: &mut BufReader<File>, at: u64, chunks: &mut Vec<Chunk>) -> Result<()> {
    file.seek(SeekFrom::Start(at))?;
    let mut header = [0u8; 32];
    file.read_exact(&mut header)?;
    ensure!(
        &header[..2] == b"ix" || header[..4].iter().all(|b| b.is_ascii()),
        "Invalid OpenDML index"
    );
    let len = u32_at(&header, 4) as usize;
    ensure!(header[11] == 1 && len >= 24, "Invalid OpenDML index");
    let count = u32_at(&header, 12) as usize;
    let base = u64::from(u32_at(&header, 20)) | u64::from(u32_at(&header, 24)) << 32;
    ensure!(count <= (len - 24) / 8, "Invalid OpenDML index size");
    let mut entries = vec![0; count * 8];
    file.read_exact(&mut entries)?;
    for entry in entries.as_chunks::<8>().0 {
        let size = u32_at(entry, 4);
        chunks.push(Chunk {
            offset: base + u64::from(u32_at(entry, 0)),
            size: size & 0x7fff_ffff,
            key: size & 0x8000_0000 == 0,
        });
    }
    Ok(())
}

fn read_idx1(
    file: &mut BufReader<File>,
    index: &[u8],
    movi: u64,
    streams: &mut [Stream],
) -> Result<()> {
    // Offsets count from the `movi` list type, or rarely from the file.
    let first = index
        .as_chunks::<16>()
        .0
        .iter()
        .find(|entry| fourcc(*entry, 0) != *b"rec ")
        .context("Empty AVI index")?;
    let mut base = movi;
    file.seek(SeekFrom::Start(movi + u64::from(u32_at(first, 8))))?;
    let mut id = [0u8; 4];
    if file.read_exact(&mut id).is_err() || id != fourcc(first, 0) {
        base = 0;
    }
    for entry in index.as_chunks::<16>().0 {
        let Some(number) = stream_of(fourcc(entry, 0)) else {
            continue;
        };
        if let Some(stream) = streams.get_mut(number) {
            stream.chunks.push(Chunk {
                offset: base + u64::from(u32_at(entry, 8)) + 8,
                size: u32_at(entry, 12),
                key: u32_at(entry, 4) & 0x10 != 0,
            });
        }
    }
    Ok(())
}

/// Builds chunk lists by walking a `movi` list, for files with no index.
fn scan(file: &mut BufReader<File>, mut at: u64, end: u64, streams: &mut [Stream]) -> Result<()> {
    let mut header = [0u8; 12];
    while at + 8 <= end {
        file.seek(SeekFrom::Start(at))?;
        if file.read_exact(&mut header[..8]).is_err() {
            break;
        }
        let id = fourcc(&header, 0);
        let len = u64::from(u32_at(&header, 4));
        if id == *b"LIST" {
            at += 12;
            continue;
        }
        if let Some(number) = stream_of(id)
            && let Some(stream) = streams.get_mut(number)
        {
            // Without an index, any picture may be a keyframe; cuts are
            // checked for IDRs.
            stream.chunks.push(Chunk {
                offset: at + 8,
                size: u32::try_from(len)?,
                key: true,
            });
        }
        at += 8 + len + (len & 1);
    }
    Ok(())
}

impl Demux for Avi {
    fn cuts(&self) -> &[i64] {
        &self.times
    }

    fn read(&mut self, number: usize, video: bool, audio: Option<usize>) -> Result<Read> {
        let from = self.cut_frames[number];
        let to = self
            .cut_frames
            .get(number + 1)
            .copied()
            .unwrap_or(self.video.chunks.len());
        let slots = if video {
            self.pictures(from, to)?
        } else {
            Vec::new()
        };
        let mut read = Read::default();
        for (index, slot) in slots {
            let chunk = self.video.chunks[index];
            let data = read_chunk(&mut self.file, chunk)?;
            read.video.push(Unit {
                data,
                stamp: Stamp::Frame(self.frame_ns(slot as u64 + u64::from(self.delay))),
                key: index == from || (chunk.key && self.is_idr_chunk(chunk)?),
            });
        }
        let Some(audio) = audio else {
            return Ok(read);
        };
        // Audio chunks overlapping the segment, with a frame of margin.
        let start = self.times[number] as f64 - 0.2 * NS;
        let end = self
            .times
            .get(number + 1)
            .map_or(f64::INFINITY, |&time| time as f64);
        let stream = &self.audio[audio];
        let mut bytes = 0u64;
        let mut wanted = Vec::new();
        for (index, &chunk) in stream
            .chunks
            .iter()
            .filter(|chunk| chunk.size > 0)
            .enumerate()
        {
            let time = chunk_time(stream, index, bytes);
            let next = chunk_time(stream, index + 1, bytes + u64::from(chunk.size));
            bytes += u64::from(chunk.size);
            if time >= end {
                break;
            }
            if next > start || number == 0 {
                let stamp = if stream.sample_size > 0 {
                    let per_byte = stream.seconds_per_unit() / f64::from(stream.sample_size) * NS;
                    Stamp::Byte(time as i64, per_byte)
                } else {
                    Stamp::Frame(time as i64)
                };
                wanted.push((chunk, stamp));
            }
        }
        for (chunk, stamp) in wanted {
            let data = read_chunk(&mut self.file, chunk)?;
            read.audio.push(Unit {
                data,
                stamp,
                key: true,
            });
        }
        Ok(read)
    }
}

impl Avi {
    fn is_idr_chunk(&mut self, chunk: Chunk) -> Result<bool> {
        let head = read_head(&mut self.file, chunk)?;
        Ok(self.is_idr(&head))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkv_hls::nal::tests::{h264_pps, h264_slice, h264_sps_1080};

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn list(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        chunk(b"LIST", &[&kind[..], body].concat())
    }

    fn le(values: &[u32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    /// One frame a second: IDRs at 0 and 5, each followed by a P and two
    /// B pictures in decode order, then a P.
    fn pictures() -> Vec<Vec<u8>> {
        let start = |nal: Vec<u8>| [&[0, 0, 0, 1][..], &nal].concat();
        let mut list = Vec::new();
        for _ in 0..2 {
            list.push(
                [
                    start(h264_sps_1080()),
                    start(h264_pps()),
                    start(h264_slice(true, true, 0)),
                ]
                .concat(),
            );
            for (reference, lsb) in [(true, 6), (false, 2), (false, 4), (true, 8)] {
                list.push(start(h264_slice(false, reference, lsb)));
            }
        }
        list
    }

    fn mp3_frame() -> Vec<u8> {
        // MPEG-1 layer III, 128 kb/s, 48 kHz: 384 bytes.
        let mut frame = vec![0xff, 0xfb, 0x94, 0x64];
        frame.resize(384, 0x11);
        frame
    }

    /// An AVI with its movi list and either an idx1 or OpenDML indexes.
    fn avi(open_dml: bool) -> Vec<u8> {
        let video_strh = [
            &b"vidsH264"[..],
            &le(&[0, 0, 0, 1, 1, 0, 10, 0, 0, 0, 0, 0]),
        ]
        .concat();
        let mut bitmap = le(&[40, 1920, 1080]);
        bitmap.extend_from_slice(&[1, 0, 24, 0]);
        bitmap.extend_from_slice(b"H264");
        bitmap.extend(le(&[0; 5]));
        let audio_strh = [
            &b"auds\0\0\0\0"[..],
            &le(&[0, 0, 0, 1152, 48000, 0, 0, 0, 0, 0, 0, 0]),
        ]
        .concat();
        let mut wave = vec![0x55, 0, 2, 0];
        wave.extend(le(&[48000, 16000]));
        wave.extend_from_slice(&[1, 0, 0, 0, 0, 0]);
        // movi: the video, with an MP3 frame, an empty audio chunk and
        // another frame after each picture.
        let mut movi = b"movi".to_vec();
        let mut entries: Vec<([u8; 4], u32, u32, u32)> = Vec::new();
        let mut video_index = Vec::new();
        let mut audio_index = Vec::new();
        for (number, picture) in pictures().into_iter().enumerate() {
            for (id, data, key) in [
                (*b"00dc", picture, number % 5 == 0),
                (*b"01wb", mp3_frame(), true),
                (*b"01wb", Vec::new(), true),
            ] {
                let at = movi.len();
                // idx1 offsets count from the list's `movi` FourCC.
                entries.push((id, if key { 0x10 } else { 0 }, at as u32, data.len() as u32));
                let size = data.len() as u32 | if key { 0 } else { 0x8000_0000 };
                if id == *b"00dc" {
                    video_index.push((at + 8, size));
                } else {
                    audio_index.push((at + 8, size));
                }
                movi.extend(chunk(&id, &data));
            }
        }
        let header = |indexes: &[(u32, [u8; 4])]| -> Vec<u8> {
            let mut strls = Vec::new();
            for (number, (strh, strf)) in [
                (video_strh.clone(), bitmap.clone()),
                (audio_strh.clone(), wave.clone()),
            ]
            .into_iter()
            .enumerate()
            {
                let mut body = [chunk(b"strh", &strh), chunk(b"strf", &strf)].concat();
                if let Some((offset, id)) = indexes.get(number) {
                    let mut indx = vec![4, 0, 0, 0];
                    indx.extend(le(&[1]));
                    indx.extend_from_slice(id);
                    indx.extend(le(&[0, 0, 0]));
                    indx.extend(le(&[*offset, 0, 0, 0]));
                    body.extend(chunk(b"indx", &indx));
                }
                strls.extend(list(b"strl", &body));
            }
            list(b"hdrl", &[chunk(b"avih", &le(&[0; 14])), strls].concat())
        };
        // The header's size doesn't depend on the offsets in it.
        let placeholders = [(0, *b"00dc"), (0, *b"01wb")];
        let header_len = header(if open_dml { &placeholders } else { &[] }).len();
        let movi_at = 12 + header_len + 8 + 4;
        let standard = |id: &[u8; 4], index: &[(usize, u32)]| -> Vec<u8> {
            let base = movi_at as u64 - 4;
            let mut body = vec![2, 0, 0, 1];
            body.extend(le(&[index.len() as u32]));
            body.extend_from_slice(id);
            body.extend_from_slice(&base.to_le_bytes());
            body.extend(le(&[0]));
            for &(offset, size) in index {
                body.extend(le(&[offset as u32, size]));
            }
            chunk(b"ix00", &body)
        };
        let mut indexes = Vec::new();
        if open_dml {
            let video = standard(b"00dc", &video_index);
            let audio = standard(b"01wb", &audio_index);
            let video_at = (movi_at - 4 + movi.len()) as u32;
            let audio_at = video_at + video.len() as u32;
            movi.extend(video);
            movi.extend(audio);
            indexes = vec![(video_at, *b"00dc"), (audio_at, *b"01wb")];
        }
        let mut body = b"AVI ".to_vec();
        body.extend(header(&indexes));
        body.extend(chunk(b"LIST", &movi));
        if !open_dml {
            let mut idx1 = Vec::new();
            for (id, flags, offset, size) in entries {
                idx1.extend_from_slice(&id);
                idx1.extend(le(&[flags, offset, size]));
            }
            body.extend(chunk(b"idx1", &idx1));
        }
        chunk(b"RIFF", &body)
    }

    #[test]
    fn idx1_and_open_dml_indexes_give_the_same_chunks_and_times() {
        let folder = tempfile::tempdir().unwrap();
        let mut found = Vec::new();
        for open_dml in [false, true] {
            let path = folder.path().join(format!("{open_dml}.avi"));
            std::fs::write(&path, avi(open_dml)).unwrap();
            let (mut avi, description) = Avi::open(&path).unwrap();
            assert_eq!(avi.video.chunks.len(), 10);
            assert_eq!(avi.audio[0].chunks.len(), 20);
            assert_eq!(
                avi.video
                    .chunks
                    .iter()
                    .map(|chunk| chunk.key)
                    .collect::<Vec<_>>(),
                [
                    true, false, false, false, false, true, false, false, false, false
                ]
            );
            // B-frames one picture deep: every picture is a frame late.
            assert_eq!(avi.delay, 1);
            assert_eq!(avi.cuts(), [1_000_000_000, 6_000_000_000]);
            assert_eq!(description.audio[0].codec, "mp3");
            let read = avi.read(0, true, Some(0)).unwrap();
            let stamps: Vec<_> = read
                .video
                .iter()
                .map(|unit| match unit.stamp {
                    Stamp::Frame(ns) => ns / 1_000_000_000,
                    _ => -1,
                })
                .collect();
            // Decode order I P B B P: presented I B B P P.
            assert_eq!(stamps, [1, 4, 2, 3, 5]);
            // Empty audio chunks take no time: MP3 frames every 24 ms.
            let audio: Vec<_> = read
                .audio
                .iter()
                .map(|unit| match unit.stamp {
                    Stamp::Frame(ns) => ns / 1_000_000,
                    _ => -1,
                })
                .collect();
            assert_eq!(&audio[..3], &[0, 24, 48]);
            // OpenDML's indx chunks make the header longer: compare places
            // from the first chunk.
            let base = avi.video.chunks[0].offset;
            let relative = |chunks: &[Chunk]| -> Vec<(u64, u32, bool)> {
                chunks
                    .iter()
                    .map(|chunk| (chunk.offset - base, chunk.size, chunk.key))
                    .collect()
            };
            found.push((relative(&avi.video.chunks), relative(&avi.audio[0].chunks)));
        }
        assert_eq!(found[0], found[1]);
    }
}
