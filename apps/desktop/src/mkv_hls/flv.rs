//! FLV for AVPlayer: H.264 with AAC or MP3, and the Enhanced RTMP
//! extensions' HEVC and audio FourCCs (AAC, MP3, AC-3, E-AC-3). FLV has
//! no index, so opening one walks its tag headers; each tag carries a
//! millisecond decode time and, for video, a composition offset.

use super::frames::Framing;
use super::nal::{Codec, ParameterSets};
use super::packets::{
    AudioFormat, AudioStream, Demux, Description, Read, Stamp, Unit, VideoCodec, VideoStream,
};
use crate::ffmpeg_rt::Parameters;
use anyhow::{Context, Result, bail, ensure};
use std::fs::File;
use std::io::{BufReader, Read as _, Seek, SeekFrom};
use std::path::Path;

const MS: i64 = 1_000_000;
const SEGMENT: i64 = 4_000_000_000;
const MAX_TAG: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Audio,
    Video,
}

#[derive(Clone, Copy, Debug)]
struct Tag {
    kind: Kind,
    /// Where the tag's data starts.
    offset: u64,
    size: u32,
    /// Decode time in ms.
    time: i64,
    key: bool,
}

/// What a video tag holds, from its first bytes.
#[derive(Debug, PartialEq, Eq)]
enum VideoTag {
    Config(Codec),
    Frame {
        codec: Codec,
        key: bool,
        /// Composition offset in ms.
        composition: i64,
        /// Where the frame's data starts in the tag.
        data: usize,
    },
    Other,
}

fn si24(bytes: &[u8]) -> i64 {
    let value = (i64::from(bytes[0]) << 16) | (i64::from(bytes[1]) << 8) | i64::from(bytes[2]);
    if value & 0x80_0000 != 0 {
        value - 0x100_0000
    } else {
        value
    }
}

fn video_tag(data: &[u8]) -> Result<VideoTag> {
    let first = *data.first().context("Empty FLV video tag")?;
    if first & 0x80 != 0 {
        // Enhanced RTMP: frame type, packet type and a FourCC.
        let frame_type = (first >> 4) & 7;
        let packet = first & 15;
        let codec = match data.get(1..5).context("Short FLV video tag")? {
            b"avc1" => Codec::H264,
            b"hvc1" => Codec::Hevc,
            other => bail!(
                "Unsupported FLV video codec {}",
                String::from_utf8_lossy(other)
            ),
        };
        return Ok(match packet {
            0 => VideoTag::Config(codec),
            1 => VideoTag::Frame {
                codec,
                key: frame_type == 1,
                composition: si24(data.get(5..8).context("Short FLV video tag")?),
                data: 8,
            },
            3 => VideoTag::Frame {
                codec,
                key: frame_type == 1,
                composition: 0,
                data: 5,
            },
            2 | 4 => VideoTag::Other,
            _ => bail!("Unsupported FLV video packet type {packet}"),
        });
    }
    if first >> 4 == 5 {
        return Ok(VideoTag::Other);
    }
    let codec = match first & 15 {
        7 => Codec::H264,
        12 => Codec::Hevc,
        id => bail!("Unsupported FLV video codec {id}"),
    };
    ensure!(data.len() >= 5, "Short FLV video tag");
    Ok(match data[1] {
        0 => VideoTag::Config(codec),
        1 => VideoTag::Frame {
            codec,
            key: first >> 4 == 1,
            composition: si24(&data[2..5]),
            data: 5,
        },
        _ => VideoTag::Other,
    })
}

/// An audio tag's format, and where its payload starts; None for a
/// configuration tag's payload offset of AAC's AudioSpecificConfig.
#[derive(Debug, PartialEq, Eq)]
enum AudioTag {
    Config(usize),
    Frame(Option<Framing>, &'static str, usize),
    Other,
}

fn audio_tag(data: &[u8]) -> Result<AudioTag> {
    let first = *data.first().context("Empty FLV audio tag")?;
    let format = first >> 4;
    if format == 9 {
        let packet = first & 15;
        let (framing, name) = match data.get(1..5).context("Short FLV audio tag")? {
            b"mp4a" => (Some(Framing::Raw), "aac"),
            b".mp3" => (Some(Framing::Mpeg), "mp3"),
            b"ac-3" => (Some(Framing::Dolby), "ac3"),
            b"ec-3" => (Some(Framing::Dolby), "eac3"),
            b"Opus" => (None, "opus"),
            b"fLaC" => (None, "flac"),
            _ => (None, "unknown"),
        };
        return Ok(match packet {
            0 if framing == Some(Framing::Raw) => AudioTag::Config(5),
            0 | 2 | 4 => AudioTag::Other,
            1 => AudioTag::Frame(framing, name, 5),
            _ => AudioTag::Frame(None, name, 5),
        });
    }
    Ok(match format {
        10 => match data.get(1) {
            Some(0) => AudioTag::Config(2),
            Some(1) => AudioTag::Frame(Some(Framing::Raw), "aac", 2),
            _ => AudioTag::Other,
        },
        2 | 14 => AudioTag::Frame(Some(Framing::Mpeg), "mp3", 1),
        0 | 3 => AudioTag::Frame(None, "pcm_s16le", 1),
        1 => AudioTag::Frame(None, "adpcm_swf", 1),
        4..=6 => AudioTag::Frame(None, "nellymoser", 1),
        11 => AudioTag::Frame(None, "speex", 1),
        _ => AudioTag::Frame(None, "unknown", 1),
    })
}

/// libavcodec's decoder for a legacy FLV audio format and its parameters,
/// from the first audio tag's flags: rate, sample size and channels.
fn audio_decoder(name: &str, flags: u8, config: Option<&[u8]>) -> Option<Parameters> {
    let bits = if flags & 2 != 0 { 16 } else { 8 };
    let decoder = match name {
        "pcm_s16le" if bits == 8 => "pcm_u8",
        "pcm_s16le" => "pcm_s16le",
        "adpcm_swf" => "adpcm_swf",
        "nellymoser" => "nellymoser",
        "mp3" => "mp3float",
        "aac" => "aac",
        _ => return None,
    };
    let rate = match flags >> 4 {
        5 => 8000,
        6 => 16000,
        _ => [5512, 11025, 22050, 44100][usize::from((flags >> 2) & 3)],
    };
    Some(Parameters {
        decoder,
        rate,
        channels: if flags & 1 != 0 { 2 } else { 1 },
        bits,
        block_align: 0,
        extradata: config.unwrap_or_default().to_vec(),
    })
}

pub struct Flv {
    file: BufReader<File>,
    tags: Vec<Tag>,
    /// Indexes into `tags` of each segment's keyframe.
    cut_tags: Vec<usize>,
    times: Vec<i64>,
    base: i64,
}

impl Flv {
    pub fn open(path: &Path) -> Result<(Self, Description)> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut file = BufReader::with_capacity(64 * 1024, file);
        let mut header = [0u8; 9];
        file.read_exact(&mut header)?;
        ensure!(&header[..3] == b"FLV", "Not an FLV file");
        let mut at = u64::from(u32::from_be_bytes([
            header[5], header[6], header[7], header[8],
        ])) + 4;
        let mut tags = Vec::new();
        let mut video_config = None;
        let mut audio_config = None;
        let mut audio_format = None;
        let mut first_audio = None;
        let mut tag_header = [0u8; 11];
        let mut probe = [0u8; 16];
        // Where the reader is, so that skipping a tag keeps its buffer.
        let mut position = 9u64;
        let go = |file: &mut BufReader<File>, position: &mut u64, to: u64| -> Result<()> {
            file.seek_relative(i64::try_from(i128::from(to) - i128::from(*position))?)?;
            *position = to;
            Ok(())
        };
        while at + 11 <= size {
            go(&mut file, &mut position, at)?;
            file.read_exact(&mut tag_header)?;
            position += 11;
            let kind = tag_header[0] & 0x1f;
            ensure!(tag_header[0] & 0x20 == 0, "The FLV is encrypted");
            let len = (u32::from(tag_header[1]) << 16)
                | (u32::from(tag_header[2]) << 8)
                | u32::from(tag_header[3]);
            let time = i64::from(
                (u32::from(tag_header[7]) << 24)
                    | (u32::from(tag_header[4]) << 16)
                    | (u32::from(tag_header[5]) << 8)
                    | u32::from(tag_header[6]),
            );
            let data = at + 11;
            if data + u64::from(len) > size {
                break;
            }
            let read = (len as usize).min(probe.len());
            file.read_exact(&mut probe[..read])?;
            position += read as u64;
            match kind {
                9 => match video_tag(&probe[..read])? {
                    VideoTag::Config(codec) => {
                        if video_config.is_none() {
                            let mut body = vec![0; len as usize];
                            go(&mut file, &mut position, data)?;
                            file.read_exact(&mut body)?;
                            position += u64::from(len);
                            // Legacy tags have a packet type and composition
                            // offset; enhanced ones a FourCC.
                            video_config =
                                Some((codec, body.get(5..).unwrap_or_default().to_vec()));
                        }
                    }
                    VideoTag::Frame { key, .. } => tags.push(Tag {
                        kind: Kind::Video,
                        offset: data,
                        size: len,
                        time,
                        key,
                    }),
                    VideoTag::Other => {}
                },
                8 => match audio_tag(&probe[..read])? {
                    AudioTag::Config(skip) => {
                        if audio_config.is_none() {
                            let mut body = vec![0; len as usize];
                            go(&mut file, &mut position, data)?;
                            file.read_exact(&mut body)?;
                            position += u64::from(len);
                            audio_config = body.get(skip..).map(<[u8]>::to_vec);
                        }
                    }
                    AudioTag::Frame(framing, name, skip) => {
                        audio_format.get_or_insert((framing, name, probe[0]));
                        if first_audio.is_none() && len as usize > skip {
                            let mut body = vec![0; len as usize];
                            go(&mut file, &mut position, data)?;
                            file.read_exact(&mut body)?;
                            position += u64::from(len);
                            first_audio = Some(body[skip..].to_vec());
                        }
                        tags.push(Tag {
                            kind: Kind::Audio,
                            offset: data,
                            size: len,
                            time,
                            key: true,
                        });
                    }
                    AudioTag::Other => {}
                },
                _ => {}
            }
            at = data + u64::from(len) + 4;
        }
        let (codec, config) = video_config.context("FLV has no video configuration")?;
        let sets = ParameterSets::from_config(codec, &config)?;
        let length_size = match codec {
            Codec::H264 => config.get(4).map(|byte| (byte & 3) + 1),
            Codec::Hevc => config.get(21).map(|byte| (byte & 3) + 1),
        };
        ensure!(length_size == Some(4), "FLV uses short NAL lengths");
        let (framing, name, flags) = audio_format.context("FLV has no audio")?;
        let base = tags.iter().map(|tag| tag.time).min().context("Empty FLV")?;
        // Cuts at keyframes at least four seconds apart.
        let video_tags: Vec<usize> = (0..tags.len())
            .filter(|&index| tags[index].kind == Kind::Video)
            .collect();
        let end = tags.iter().map(|tag| tag.time).max().unwrap_or(base);
        let mut frame_ms = video_tags
            .windows(2)
            .map(|pair| tags[pair[1]].time - tags[pair[0]].time)
            .filter(|gap| *gap > 0)
            .min()
            .unwrap_or(33);
        frame_ms = frame_ms.max(1);
        let duration = (end - base + frame_ms) * MS;
        let mut cut_tags = Vec::new();
        let mut times = Vec::new();
        let mut file = file;
        for &index in &video_tags {
            let tag = tags[index];
            if !tag.key {
                continue;
            }
            let pts = (tag.time - base) * MS + composition(&mut file, tag)? * MS;
            if times
                .last()
                .is_some_and(|&last| pts < last + SEGMENT || duration - pts < 1_000_000_000)
            {
                continue;
            }
            cut_tags.push(index);
            times.push(pts);
        }
        ensure!(!cut_tags.is_empty(), "FLV has no keyframe");
        let decoder = audio_decoder(name, flags, audio_config.as_deref());
        let format = match (framing, first_audio) {
            (Some(framing), Some(first)) => AudioFormat::Frames {
                framing,
                first,
                config: audio_config,
            },
            (None, Some(_)) if decoder.is_some() => AudioFormat::Units,
            _ => AudioFormat::Other,
        };
        let origin = tags
            .iter()
            .find(|tag| tag.kind == Kind::Audio)
            .map_or(0, |tag| (tag.time - base) * MS);
        let description = Description {
            video: VideoStream {
                codec: match codec {
                    Codec::H264 => VideoCodec::H264,
                    Codec::Hevc => VideoCodec::Hevc,
                },
                sets,
                annexb: false,
                frame_ns: Some(frame_ms as u64 * MS as u64),
                sequence: None,
                fields: None,
            },
            audio: vec![AudioStream {
                format,
                decoder,
                codec: name.into(),
                language: String::new(),
                title: String::new(),
                origin,
            }],
            subtitle_tracks: Vec::new(),
            subtitles: Vec::new(),
            scan: None,
            chapters: Vec::new(),
            duration,
            precision: MS,
        };
        Ok((
            Self {
                file,
                tags,
                cut_tags,
                times,
                base,
            },
            description,
        ))
    }
}

fn read_tag(file: &mut BufReader<File>, tag: Tag) -> Result<Vec<u8>> {
    ensure!(tag.size as usize <= MAX_TAG, "FLV tag is too large");
    file.seek(SeekFrom::Start(tag.offset))?;
    let mut data = vec![0; tag.size as usize];
    file.read_exact(&mut data)?;
    Ok(data)
}

fn composition(file: &mut BufReader<File>, tag: Tag) -> Result<i64> {
    let head = read_tag(
        file,
        Tag {
            size: tag.size.min(16),
            ..tag
        },
    )?;
    Ok(match video_tag(&head)? {
        VideoTag::Frame { composition, .. } => composition,
        _ => 0,
    })
}

impl Demux for Flv {
    fn cuts(&self) -> &[i64] {
        &self.times
    }

    fn read(&mut self, number: usize, video: bool, audio: Option<usize>) -> Result<Read> {
        let from = self.cut_tags[number];
        let to = self
            .cut_tags
            .get(number + 1)
            .copied()
            .unwrap_or(self.tags.len());
        let start = self.times[number] - 200 * MS;
        let end = self.times.get(number + 1).copied().unwrap_or(i64::MAX);
        let mut read = Read::default();
        // Video from the keyframe to the next cut's; audio by time, which
        // can be muxed a little before or after the video.
        let first_audio = if number == 0 {
            0
        } else {
            self.tags[..from]
                .iter()
                .rposition(|tag| tag.kind == Kind::Audio && (tag.time - self.base) * MS < start)
                .map_or(0, |index| index + 1)
        };
        let last = self.tags[to..]
            .iter()
            .position(|tag| tag.kind == Kind::Audio && (tag.time - self.base) * MS >= end)
            .map_or(self.tags.len(), |index| to + index);
        for index in first_audio.min(from)..last {
            let tag = self.tags[index];
            let time = (tag.time - self.base) * MS;
            match tag.kind {
                Kind::Video if video && (from..to).contains(&index) => {
                    let data = read_tag(&mut self.file, tag)?;
                    let VideoTag::Frame {
                        composition,
                        data: skip,
                        ..
                    } = video_tag(&data)?
                    else {
                        continue;
                    };
                    read.video.push(Unit {
                        data: data[skip..].to_vec(),
                        stamp: Stamp::Frame(time + composition * MS),
                        key: tag.key,
                    });
                }
                Kind::Audio if audio.is_some() && (number == 0 || time >= start) && time < end => {
                    let data = read_tag(&mut self.file, tag)?;
                    let AudioTag::Frame(_, _, skip) = audio_tag(&data)? else {
                        continue;
                    };
                    if data.len() > skip {
                        read.audio.push(Unit {
                            data: data[skip..].to_vec(),
                            stamp: Stamp::Frame(time),
                            key: true,
                        });
                    }
                }
                _ => {}
            }
        }
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_and_enhanced_video_tags() {
        assert_eq!(
            video_tag(&[0x17, 0, 0, 0, 0]).unwrap(),
            VideoTag::Config(Codec::H264)
        );
        assert_eq!(
            video_tag(&[0x27, 1, 0xff, 0xff, 0xd8, 9]).unwrap(),
            VideoTag::Frame {
                codec: Codec::H264,
                key: false,
                composition: -40,
                data: 5
            }
        );
        let mut enhanced = vec![0x90];
        enhanced.extend_from_slice(b"hvc1");
        assert_eq!(video_tag(&enhanced).unwrap(), VideoTag::Config(Codec::Hevc));
        let mut frame = vec![0x91];
        frame.extend_from_slice(b"hvc1");
        frame.extend_from_slice(&[0, 0, 80, 1]);
        assert_eq!(
            video_tag(&frame).unwrap(),
            VideoTag::Frame {
                codec: Codec::Hevc,
                key: true,
                composition: 80,
                data: 8
            }
        );
        let mut coded_x = vec![0xa3];
        coded_x.extend_from_slice(b"avc1");
        assert_eq!(
            video_tag(&coded_x).unwrap(),
            VideoTag::Frame {
                codec: Codec::H264,
                key: false,
                composition: 0,
                data: 5
            }
        );
        let mut av1 = vec![0x90];
        av1.extend_from_slice(b"av01");
        assert!(video_tag(&av1).is_err());
        assert!(video_tag(&[0x12, 0]).is_err(), "Sorenson H.263");
    }

    #[test]
    fn legacy_and_enhanced_audio_tags() {
        assert_eq!(
            audio_tag(&[0xaf, 0, 0x12, 0x10]).unwrap(),
            AudioTag::Config(2)
        );
        assert_eq!(
            audio_tag(&[0xaf, 1, 0x21]).unwrap(),
            AudioTag::Frame(Some(Framing::Raw), "aac", 2)
        );
        assert_eq!(
            audio_tag(&[0x2f, 0xff]).unwrap(),
            AudioTag::Frame(Some(Framing::Mpeg), "mp3", 1)
        );
        let mut eac3 = vec![0x91];
        eac3.extend_from_slice(b"ec-3");
        assert_eq!(
            audio_tag(&eac3).unwrap(),
            AudioTag::Frame(Some(Framing::Dolby), "eac3", 5)
        );
        let mut opus = vec![0x91];
        opus.extend_from_slice(b"Opus");
        assert_eq!(audio_tag(&opus).unwrap(), AudioTag::Frame(None, "opus", 5));
        assert_eq!(
            audio_tag(&[0x6f, 0]).unwrap(),
            AudioTag::Frame(None, "nellymoser", 1)
        );
    }
}
