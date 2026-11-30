//! The container-independent half of remuxing for containers that store
//! timed packets (MPEG-TS, AVI, FLV): a demuxer describes its streams and
//! cuts, and hands over a segment's video access units and audio packets.
//! This module turns them into MP4 samples: start codes into lengths,
//! audio byte streams into frames with exact times, and fragments for the
//! HLS server. Whether a stream passes through or needs a transcoder is
//! decided per audio track in [`passthrough`].

use super::frames::{self, Framing};
use super::mp4::{self, Audio, Sample, VIDEO_TIMESCALE, Video, ticks};
use super::nal::{self, ParameterSets};
use super::{SubtitleScan, SubtitleTrack};
use crate::playback::{Chapter, Track};
use anyhow::{Context, Result, ensure};

const NS: i64 = 1_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
}

impl VideoCodec {
    fn nal(self) -> nal::Codec {
        match self {
            Self::H264 => nal::Codec::H264,
            Self::Hevc => nal::Codec::Hevc,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
        }
    }
}

pub struct VideoStream {
    pub codec: VideoCodec,
    /// Parameter sets for the sample entry, from a configuration record
    /// or the first keyframe.
    pub sets: ParameterSets,
    /// Whether units hold start codes rather than 4-byte lengths.
    pub annexb: bool,
    pub frame_ns: Option<u64>,
}

/// An audio stream's format as its container declares it.
#[derive(Clone, Debug)]
pub enum AudioFormat {
    /// A codec these MP4 sample entries carry as is.
    Frames {
        framing: Framing,
        /// The first frame or packet, for the sample entry.
        first: Vec<u8>,
        /// AudioSpecificConfig for raw AAC.
        config: Option<Vec<u8>>,
    },
    /// Anything else, by the name libmpv gives it.
    Other,
}

pub struct AudioStream {
    pub format: AudioFormat,
    /// libmpv's name for the codec, such as `aac` or `dts`.
    pub codec: String,
    pub language: String,
    pub title: String,
    /// Presentation time of the stream's first frame, in ns.
    pub origin: i64,
}

/// What a demuxer found in a file.
pub struct Description {
    pub video: VideoStream,
    pub audio: Vec<AudioStream>,
    /// Subtitle tracks as libmpv numbers them, including ones only libmpv
    /// shows.
    pub subtitle_tracks: Vec<Track>,
    pub subtitles: Vec<SubtitleTrack>,
    pub scan: Option<SubtitleScan>,
    pub chapters: Vec<Chapter>,
    /// End of the last frame on the output timeline, in ns.
    pub duration: i64,
}

/// When a unit's frames present.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stamp {
    /// The first frame that starts in the unit presents at this time, in
    /// ns. Later frames follow it.
    Frame(i64),
    /// The unit's first byte is at this time, in ns, and the stream has
    /// this constant rate in ns per byte (CBR audio in AVI).
    Byte(i64, f64),
    /// Frames follow the previous unit's.
    Follows,
}

pub struct Unit {
    pub data: Vec<u8>,
    pub stamp: Stamp,
    pub key: bool,
}

/// A segment's media, in decode order for video and file order for audio.
#[derive(Default)]
pub struct Read {
    pub video: Vec<Unit>,
    pub audio: Vec<Unit>,
}

pub trait Demux: Send + 'static {
    /// Where segments start: the presentation time of each segment's first
    /// keyframe, in ns, increasing.
    fn cuts(&self) -> &[i64];

    /// The video access units of segment `number`, from its keyframe up to
    /// the next segment's, and packets of audio stream `audio` holding at
    /// least the frames presented between the two keyframes (from the
    /// start of the file for the first segment).
    fn read(&mut self, number: usize, audio: usize) -> Result<Read>;
}

/// Whether AVPlayer can take audio stream `stream` as it is, and how it
/// is framed. This is where a transcoder would take the other formats.
pub fn passthrough(stream: &AudioStream) -> Option<(Framing, Audio)> {
    let AudioFormat::Frames {
        framing,
        first,
        config,
    } = &stream.format
    else {
        return None;
    };
    match frames::sample_entry(*framing, first, config.as_deref()) {
        Ok(audio) => Some((*framing, audio)),
        Err(error) => {
            tracing::debug!(%error, codec = stream.codec, "Audio does not pass through");
            None
        }
    }
}

pub struct Remux {
    demux: Box<dyn Demux>,
    codec: VideoCodec,
    sets: ParameterSets,
    annexb: bool,
    pub video: Video,
    pub audio: Audio,
    framing: Framing,
    /// LATM's mux configuration, which frames can leave out.
    latm: Option<frames::Latm>,
    audio_stream: usize,
    /// The first audio frame's time in audio ticks, which frame times
    /// snap to.
    audio_origin: i64,
    duration: i64,
    pub tracks: Vec<Track>,
    pub subtitles: Vec<SubtitleTrack>,
    pub scan: Option<SubtitleScan>,
    pub chapters: Vec<Chapter>,
    pub bitrate: f64,
}

impl Remux {
    pub fn new(description: Description, demux: Box<dyn Demux>, size: u64) -> Result<Self> {
        let Description {
            video,
            audio,
            subtitle_tracks,
            subtitles,
            scan,
            chapters,
            duration,
        } = description;
        ensure!(duration > 0 && duration < i64::MAX / 4, "Invalid duration");
        ensure!(!demux.cuts().is_empty(), "No video keyframes");
        // libmpv starts with the first audio track; play it or nothing.
        let first = audio.first().context("Missing audio track")?;
        let (framing, entry) = passthrough(first).context("Unsupported audio codec")?;
        let latm = match (&first.format, framing) {
            (AudioFormat::Frames { first, .. }, Framing::Latm) => Some(frames::latm_config(first)?),
            _ => None,
        };
        let codec = video.codec.nal();
        let picture = video.sets.picture(codec)?;
        let config = video.sets.config(codec)?;
        let width = u16::try_from(picture.width)?;
        let height = u16::try_from(picture.height)?;
        let frame_ns = video.frame_ns.or(picture.frame_ns);
        let pixel_aspect = picture.aspect;
        let video_entry = Video {
            codec: match video.codec {
                VideoCodec::H264 => *b"avc1",
                VideoCodec::Hevc => *b"hvc1",
            },
            config,
            width,
            height,
            pixel_aspect,
            frame_ns,
        };
        let mut tracks = vec![Track {
            id: 1,
            kind: "video".into(),
            codec: Some(video.codec.name().into()),
            selected: true,
            width: picture.width,
            height: picture.height,
            ..Default::default()
        }];
        for (index, stream) in audio.iter().enumerate() {
            tracks.push(Track {
                id: i64::try_from(index + 1)?,
                kind: "audio".into(),
                title: stream.title.clone(),
                language: stream.language.clone(),
                codec: Some(stream.codec.clone()),
                selected: index == 0,
                ..Default::default()
            });
        }
        tracks.extend(subtitle_tracks);
        Ok(Self {
            demux,
            codec: video.codec,
            sets: video.sets,
            annexb: video.annexb,
            video: video_entry,
            audio_origin: ticks(first.origin, entry.rate)?,
            audio: entry,
            framing,
            latm,
            audio_stream: 0,
            duration,
            tracks,
            subtitles,
            scan,
            chapters,
            bitrate: size as f64 * 8. * NS as f64 / duration as f64,
        })
    }

    pub fn duration(&self) -> f64 {
        self.duration as f64 / NS as f64
    }

    pub fn fps(&self) -> f64 {
        self.video.frame_ns.map_or(0., |ns| NS as f64 / ns as f64)
    }

    pub fn video_codec(&self) -> u32 {
        u32::from_be_bytes(self.video.codec)
    }

    pub fn pixel_aspect(&self) -> f64 {
        self.video
            .pixel_aspect
            .map_or(1., |(w, h)| f64::from(w) / f64::from(h))
    }

    pub fn segments(&self) -> usize {
        self.demux.cuts().len()
    }

    pub fn playlist(&self) -> String {
        super::playlist(self.demux.cuts().iter().skip(1).copied(), self.duration)
    }

    pub fn init(&self) -> Vec<u8> {
        mp4::init(&self.video, &self.audio, 0)
    }

    pub fn fragment(&mut self, number: usize) -> Result<Vec<u8>> {
        let cuts = self.demux.cuts();
        let start = cuts[number];
        let end = cuts.get(number + 1).copied().unwrap_or(self.duration);
        // The first segment takes the sound from the start of the file.
        let (low, high) = (
            if number == 0 { 0 } else { start },
            if number + 1 == cuts.len() {
                i64::MAX
            } else {
                end
            },
        );
        let read = self.demux.read(number, self.audio_stream)?;
        let mut video = Vec::with_capacity(read.video.len());
        let mut keyed = false;
        for unit in read.video {
            let Stamp::Frame(pts) = unit.stamp else {
                anyhow::bail!("Video unit without a presentation time");
            };
            // Pictures before the cut in presentation order may reference
            // the previous segment (open GOPs, HEVC RASL).
            if pts < start || (!keyed && !unit.key) {
                continue;
            }
            keyed = true;
            let data = nal::sample(self.codec.nal(), &self.sets, &unit.data, self.annexb)?;
            video.push(Sample {
                data,
                pts: ticks(pts, VIDEO_TIMESCALE)?,
                key: unit.key,
            });
        }
        ensure!(
            video.first().is_some_and(|sample| sample.key),
            "Fragment must start with a keyframe"
        );
        let audio = audio_frames(
            self.framing,
            &self.audio,
            read.audio,
            self.audio_origin,
            self.latm.clone(),
        )?
        .into_iter()
        .filter(|(ns, _)| (low..high).contains(ns))
        .map(|(_, sample)| sample)
        .collect::<Vec<_>>();
        mp4::fragment(
            u32::try_from(number + 1)?,
            &video,
            ticks(end, VIDEO_TIMESCALE)?,
            &audio,
            self.audio.samples,
            None,
        )
    }
}

/// Splits audio units into frames with times: (ns, sample in audio ticks).
fn audio_frames(
    framing: Framing,
    entry: &Audio,
    units: Vec<Unit>,
    origin: i64,
    mut latm: Option<frames::Latm>,
) -> Result<Vec<(i64, Sample)>> {
    let rate = i64::from(entry.rate);
    let mut out = Vec::new();
    let mut time: Option<f64> = None;
    // Appends a frame and returns when the next one starts.
    let mut push = |ns: f64, data: Vec<u8>, samples: u32| -> Result<f64> {
        let at = ns.round() as i64;
        let pts = snap(ticks(at, entry.rate)?, origin, entry.samples, rate);
        out.push((
            at,
            Sample {
                data,
                pts,
                key: true,
            },
        ));
        Ok(ns + f64::from(samples) * NS as f64 / rate as f64)
    };
    if framing == Framing::Raw {
        for unit in units {
            let ns = match unit.stamp {
                Stamp::Frame(ns) | Stamp::Byte(ns, _) => ns as f64,
                Stamp::Follows => match time {
                    Some(ns) => ns,
                    None => continue,
                },
            };
            if !unit.data.is_empty() {
                time = Some(push(ns, unit.data, entry.samples)?);
            }
        }
        return Ok(out);
    }
    // Byte offsets in `data` where each unit starts, with its stamp.
    let mut data = Vec::with_capacity(units.iter().map(|unit| unit.data.len()).sum());
    let mut marks = Vec::with_capacity(units.len());
    for unit in units {
        marks.push((data.len(), unit.stamp));
        data.extend_from_slice(&unit.data);
    }
    let mut at = frames::resync(framing, &data).unwrap_or(data.len());
    let mut last_unit = usize::MAX;
    while at < data.len() {
        let frame = match frames::frame(framing, &data[at..]) {
            Ok(frame) if frame.rate == entry.rate || framing == Framing::Latm => frame,
            _ => {
                // Corrupt or foreign data: find the next frame.
                at += 1 + frames::resync(framing, &data[at + 1..]).unwrap_or(data.len());
                continue;
            }
        };
        if at + frame.len > data.len() {
            break;
        }
        let unit = marks.partition_point(|(start, _)| *start <= at) - 1;
        let ns = match marks[unit].1 {
            Stamp::Frame(ns) if unit != last_unit => Some(ns as f64),
            Stamp::Byte(ns, per_byte) => Some(ns as f64 + (at - marks[unit].0) as f64 * per_byte),
            _ => time,
        };
        last_unit = unit;
        let payload = if framing == Framing::Latm {
            match frames::latm_payload(&data[at..at + frame.len], &mut latm) {
                Ok(payload) => payload,
                Err(_) => {
                    at += frame.len;
                    continue;
                }
            }
        } else {
            data[at + frame.skip..at + frame.len].to_vec()
        };
        at += frame.len;
        if framing == Framing::Dolby && is_dependent_substream(&payload) {
            anyhow::bail!("E-AC-3 dependent substreams are unsupported");
        }
        if let Some(ns) = ns {
            time = Some(push(ns, payload, frame.samples)?);
        }
    }
    Ok(out)
}

fn is_dependent_substream(frame: &[u8]) -> bool {
    frame.len() > 5 && frame[5] >> 3 > 10 && frame[2] >> 6 == 1
}

/// Snaps a frame time to whole frames from the stream's first, when it is
/// within a millisecond: container clocks (90 kHz, milliseconds) don't
/// divide audio rates, and rounding would jitter sample durations.
fn snap(pts: i64, origin: i64, samples: u32, rate: i64) -> i64 {
    let samples = i64::from(samples);
    let delta = pts - origin;
    let nearest = (delta + delta.signum() * samples / 2) / samples * samples;
    if (nearest - delta).abs() <= rate / 1000 {
        origin + nearest
    } else {
        pts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adts(payload: u8) -> Vec<u8> {
        let len = 7 + 4;
        let mut frame = vec![
            0xff,
            0xf1,
            (1 << 6) | (3 << 2),
            (2 << 6),
            (len >> 3) as u8,
            ((len as u8 & 7) << 5) | 0x1f,
            0xfc,
        ];
        frame.extend_from_slice(&[payload; 4]);
        frame
    }

    #[test]
    fn audio_frames_take_unit_times_and_follow_them_across_units() {
        let entry = frames::sample_entry(Framing::Adts, &adts(0), None).unwrap();
        let frame_ns = 1024. * 1e9 / 48000.;
        let units = vec![
            // A unit starting mid-frame: its tail belongs to an earlier one.
            Unit {
                data: [&[1, 2, 3][..], &adts(1), &adts(2)].concat(),
                stamp: Stamp::Frame(1_000_000_000),
                key: true,
            },
            Unit {
                data: adts(3),
                stamp: Stamp::Follows,
                key: true,
            },
            Unit {
                data: [adts(4), adts(5)].concat(),
                stamp: Stamp::Frame(1_000_000_000 + (3. * frame_ns) as i64),
                key: true,
            },
        ];
        let origin = ticks(1_000_000_000, 48000).unwrap();
        let found = audio_frames(Framing::Adts, &entry, units, origin, None).unwrap();
        assert_eq!(
            found.iter().map(|(_, s)| s.data[0]).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        let pts: Vec<_> = found.iter().map(|(_, s)| s.pts - origin).collect();
        assert_eq!(pts, [0, 1024, 2048, 3072, 4096]);
        assert!(found.iter().all(|(_, s)| s.data.len() == 4));
    }

    #[test]
    fn byte_stamped_units_time_frames_by_position() {
        let entry = frames::sample_entry(Framing::Adts, &adts(0), None).unwrap();
        // 11-byte frames at a byte rate making each frame 1024 samples.
        let per_byte = 1024. * 1e9 / 48000. / 11.;
        let units = vec![Unit {
            data: [&[9; 5][..], &adts(1), &adts(2)].concat(),
            stamp: Stamp::Byte(0, per_byte),
            key: true,
        }];
        let found = audio_frames(Framing::Adts, &entry, units, 0, None).unwrap();
        // The first frame starts 5 bytes in, so it is not on the grid.
        assert_eq!(
            found.iter().map(|(_, s)| s.pts).collect::<Vec<_>>(),
            [465, 1489]
        );
    }

    #[test]
    fn snapping_keeps_gaps_and_removes_rounding() {
        assert_eq!(snap(1025, 0, 1024, 48000), 1024);
        assert_eq!(snap(2046, 0, 1024, 48000), 2048);
        assert_eq!(snap(2200, 0, 1024, 48000), 2200);
        assert_eq!(snap(-1023, 1, 1024, 48000), -1023);
    }
}
