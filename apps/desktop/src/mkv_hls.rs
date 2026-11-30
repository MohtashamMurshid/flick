//! Remux local files AVPlayer can't open into loopback fMP4 HLS for it.
//! AVPlayer renders VP9 and AV1 with Opus or AAC through this server, including
//! after seeking across segments. Reusing HLS keeps cue-based seeks and limits
//! remuxing to the requested segments. The file descriptor, random URL and
//! cache live only as long as the player item.
//!
//! The server takes any [`Source`]: indexed MKV and WebM through this
//! module's Matroska reader, and MPEG-TS and M2TS, AVI and FLV through
//! [`packets`], where each container's demuxer hands over timed packets
//! and the core turns them into MP4 samples.

// Only macOS plays through it; elsewhere it is built for its tests.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod audio;
mod avi;
mod codecs;
mod flv;
mod frames;
mod matroska;
mod mp4;
mod mpeg2;
mod nal;
mod packets;
mod ps;
mod subtitles;
mod ts;

pub(crate) use subtitles::SubtitleTrack;

use crate::audio_transcode::CHUNK_FRAMES;
use crate::ffmpeg_rt::Parameters;
use crate::playback::{Chapter, Track};
use anyhow::{Context, Result, anyhow, ensure};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use matroska::{Index, Reader};
use matroska_demuxer::{MatroskaFile, TrackEntry, TrackType};
use mp4::{Audio, Sample, VIDEO_TIMESCALE, Video, ticks};
use std::fmt::Write as _;
use std::fs::File;
use std::io::BufReader;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

const NS_PER_SECOND: i64 = 1_000_000_000;
const MAX_FRAGMENT: usize = 256 * 1024 * 1024;
const MAX_CACHED_FRAGMENT: usize = 32 * 1024 * 1024;

/// How a Matroska audio track is served.
enum MkvState {
    Copied(Audio),
    /// To be decoded, with this decoder, once asked for.
    Waiting(Parameters),
    Decoded(Audio, Box<audio::Decoded>),
}

/// A Matroska audio track AVPlayer can play.
struct MkvAudio {
    /// libmpv's ID for the track.
    id: i64,
    track: u64,
    language: String,
    /// Matroska's CodecDelay, rounded as block times are, in ns.
    delay: i64,
    /// The first block's time, less the delay, in ns before the shift.
    first: i64,
    state: MkvState,
}

impl MkvAudio {
    fn entry(&self) -> Option<&Audio> {
        match &self.state {
            MkvState::Copied(audio) | MkvState::Decoded(audio, _) => Some(audio),
            MkvState::Waiting(_) => None,
        }
    }
}

pub struct Mkv {
    reader: Reader,
    index: Index,
    video: Video,
    hevc: Option<codecs::HevcHeaders>,
    /// The audio tracks AVPlayer can play, in libmpv's order.
    audio: Vec<MkvAudio>,
    /// The one that plays first: the default track.
    main: usize,
    /// Whether the audio tracks are served as alternate renditions; else
    /// the main one is in the video's segments.
    renditions: bool,
    video_track: u64,
    duration_ns: i64,
    shift: i64,
    pub tracks: Vec<Track>,
    pub subtitles: Vec<SubtitleTrack>,
    pub chapters: Vec<Chapter>,
    pub bitrate: f64,
}

impl Mkv {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mkv = MatroskaFile::open(BufReader::new(file.try_clone()?))?;
        let scale = mkv.info().timestamp_scale().get();
        let duration_ns =
            (mkv.info().duration().context("Missing MKV duration")? * scale as f64).round() as i64;
        ensure!(
            duration_ns > 0 && duration_ns < i64::MAX / 2,
            "Invalid MKV duration"
        );
        ensure!(
            mkv.tracks()
                .iter()
                .all(|track| track.track_type() == TrackType::Subtitle
                    || track.content_encodings().is_none()),
            "MKV uses ContentEncodings"
        );
        let mut videos = mkv
            .tracks()
            .iter()
            .filter(|track| track.track_type() == TrackType::Video);
        let source_video = videos
            .next()
            .filter(|track| track.flag_enabled())
            .context("Missing video track")?;
        ensure!(
            videos.next().is_none(),
            "MKV contains multiple video tracks"
        );
        let subtitles = subtitles::tracks(mkv.tracks())?;
        let audio_tracks = || {
            mkv.tracks()
                .iter()
                .filter(|track| track.track_type() == TrackType::Audio && track.flag_enabled())
        };
        let source_audio = audio_tracks()
            .find(|track| track.flag_default())
            .or_else(|| audio_tracks().next())
            .context("Missing audio track")?;
        ensure!(
            codecs::supported_audio(source_audio.codec_id())
                || audio::decoder(source_audio).is_some(),
            "Unsupported MKV audio codec"
        );
        let video_track = source_video.track_number().get();
        let audio_track = source_audio.track_number().get();
        let mut reader = Reader::new(file)?;
        let index = Index::open(&mut reader, video_track, scale, duration_ns)?;
        let mut vp9_keyframe = Vec::new();
        if source_video.codec_id() == "V_VP9" {
            let (mut first, first_video) = index.blocks(&mut reader, 0)?;
            while let Some(block) = first.next()? {
                if block.start == first_video {
                    let mut frames = first.frames(&block)?;
                    ensure!(frames.len() == 1, "Laced video is unsupported");
                    vp9_keyframe = frames.pop().context("Missing VP9 frame")?;
                    break;
                }
            }
        }
        let mut video = video(source_video, &vp9_keyframe)?;
        let hevc = (video.codec == *b"hvc1")
            .then(|| codecs::HevcHeaders::new(&mut video.config))
            .transpose()?;
        // Each playable track's first block, and so how it is served.
        let candidates: Vec<&TrackEntry> = audio_tracks()
            .filter(|track| {
                codecs::supported_audio(track.codec_id()) || audio::decoder(track).is_some()
            })
            .collect();
        let numbers: Vec<u64> = candidates
            .iter()
            .map(|track| track.track_number().get())
            .collect();
        let firsts = first_blocks(&mut reader, &index, &numbers)?;
        ensure!(
            firsts.contains_key(&audio_track),
            "First MKV fragment has no audio"
        );
        let mut audio = Vec::new();
        let mut shift = 0;
        // The default track first: its start sets the shift the others use.
        let ordered = candidates
            .iter()
            .filter(|track| track.track_number().get() == audio_track)
            .chain(
                candidates
                    .iter()
                    .filter(|track| track.track_number().get() != audio_track),
            );
        for track in ordered {
            let number = track.track_number().get();
            let main = number == audio_track;
            let Some((timestamp, frame)) = firsts.get(&number) else {
                tracing::debug!(track = number, "An MKV audio track has no early block");
                continue;
            };
            let decoder = audio::decoder(track);
            let chosen = audio::choose(track, frame, decoder.is_some(), scale);
            let (entry, delay) = match chosen {
                Ok(chosen) => chosen,
                Err(error) if !main => {
                    tracing::debug!(%error, track = number, "An MKV audio track can't be served");
                    continue;
                }
                Err(error) => return Err(error),
            };
            let first = index
                .nanos(*timestamp)?
                .checked_sub(delay)
                .context("Invalid audio CodecDelay")?;
            if main {
                // tfdt uses unsigned decode times. Preserve the relative
                // start times even when CodecDelay places the first sound
                // before zero.
                shift = first.min(0).checked_neg().context("Invalid audio start")?;
                ensure!(
                    duration_ns.checked_add(shift).is_some(),
                    "Audio CodecDelay is too large"
                );
            } else if first + shift < 0 {
                tracing::debug!(track = number, "An MKV audio track starts too early");
                continue;
            }
            let state = match (entry, decoder) {
                (Some(entry), _) => MkvState::Copied(entry),
                (None, Some(parameters)) if main => {
                    let decoded = audio::Decoded::open(
                        parameters,
                        &mut reader,
                        &index,
                        number,
                        delay,
                        shift,
                        // The first block's time: what decodes before it is
                        // priming. Some decoders (Vorbis in FFmpeg 9.0) drop
                        // it themselves; then nothing precedes it.
                        first + delay + shift,
                    )?;
                    MkvState::Decoded(decoded.audio(), Box::new(decoded))
                }
                (None, Some(parameters)) => {
                    if crate::ffmpeg_rt::Decoder::new(&parameters).is_err() {
                        continue;
                    }
                    MkvState::Waiting(parameters)
                }
                (None, None) => anyhow::bail!("Missing audio decoder"),
            };
            let id = mkv
                .tracks()
                .iter()
                .filter(|other| other.track_type() == TrackType::Audio)
                .position(|other| other.track_number().get() == number)
                .context("Missing audio track")?;
            audio.push(MkvAudio {
                id: i64::try_from(id + 1)?,
                track: number,
                language: track
                    .language_bcp47()
                    .or_else(|| track.language())
                    .unwrap_or("")
                    .into(),
                delay,
                first,
                state,
            });
        }
        // In libmpv's order, as AVPlayer lists the renditions.
        audio.sort_by_key(|track| track.id);
        let main = audio
            .iter()
            .position(|track| track.track == audio_track)
            .context("Missing audio track")?;
        let mut chapters = mkv
            .chapters()
            .and_then(|editions| editions.first())
            .into_iter()
            .flat_map(|edition| edition.chapter_atoms().iter())
            .map(|chapter| Chapter {
                title: chapter
                    .displays()
                    .first()
                    .map_or("", |display| display.string())
                    .to_owned(),
                time: chapter.time_start() as f64 / NS_PER_SECOND as f64,
            })
            .collect::<Vec<_>>();
        chapters.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut tracks = Vec::new();
        for (type_, kind) in [
            (TrackType::Video, "video"),
            (TrackType::Audio, "audio"),
            (TrackType::Subtitle, "sub"),
        ] {
            for (number, track) in mkv
                .tracks()
                .iter()
                .filter(|track| track.track_type() == type_)
                .enumerate()
            {
                let track_number = track.track_number().get();
                let selected = track_number == video_track || track_number == audio_track;
                tracks.push(Track {
                    id: i64::try_from(number + 1)?,
                    kind: kind.into(),
                    title: track.name().unwrap_or("").into(),
                    language: track
                        .language_bcp47()
                        .or_else(|| track.language())
                        .unwrap_or("")
                        .into(),
                    codec: Some(track_codec(track).to_owned()),
                    selected,
                    width: track
                        .video()
                        .map_or(0, |video| video.pixel_width().get() as u32),
                    height: track
                        .video()
                        .map_or(0, |video| video.pixel_height().get() as u32),
                    ..Default::default()
                });
            }
        }
        let bitrate = size as f64 * 8. * NS_PER_SECOND as f64 / duration_ns as f64;
        Ok(Self {
            reader,
            index,
            video,
            hevc,
            renditions: audio.len() > 1,
            audio,
            main,
            video_track,
            duration_ns,
            shift,
            tracks,
            subtitles,
            chapters,
            bitrate,
        })
    }

    pub fn subtitle_scan(&self) -> SubtitleScan {
        SubtitleScan::Matroska(self.index.subtitle_scan())
    }

    pub fn duration(&self) -> f64 {
        self.duration_ns as f64 / NS_PER_SECOND as f64
    }

    pub fn time_offset(&self) -> f64 {
        self.shift as f64 / NS_PER_SECOND as f64
    }

    pub fn video_codec(&self) -> u32 {
        u32::from_be_bytes(self.video.codec)
    }

    pub fn pixel_aspect(&self) -> f64 {
        self.video
            .pixel_aspect
            .map_or(1., |(w, h)| f64::from(w) / f64::from(h))
    }

    pub fn fps(&self) -> f64 {
        self.video
            .frame_ns
            .map_or(0., |ns| NS_PER_SECOND as f64 / ns as f64)
    }

    /// The default track's sample entry.
    #[cfg(test)]
    fn main_audio(&self) -> &Audio {
        self.audio[self.main]
            .entry()
            .expect("The main audio track opens with the file")
    }

    /// Whether the default track is decoded.
    #[cfg(test)]
    fn main_decoded(&self) -> bool {
        matches!(self.audio[self.main].state, MkvState::Decoded(..))
    }

    /// Where the audio track starts, in its ticks on the shifted timeline.
    fn audio_start(&self, track: &MkvAudio) -> Result<i64> {
        let entry = track.entry().context("Audio is open")?;
        ticks(track.first + self.shift, entry.rate)
    }

    /// The main init segment of a single-track stream, as for the tests.
    #[cfg(test)]
    fn main_init(&self) -> Vec<u8> {
        let track = &self.audio[self.main];
        mp4::init(
            &self.video,
            self.main_audio(),
            self.audio_start(track).unwrap_or_default(),
        )
    }

    /// Opens audio track `index` for serving, once.
    fn open_audio(&mut self, index: usize) -> Result<()> {
        let track = &mut self.audio[index];
        let MkvState::Waiting(parameters) = &track.state else {
            return Ok(());
        };
        let decoded = audio::Decoded::open(
            parameters.clone(),
            &mut self.reader,
            &self.index,
            track.track,
            track.delay,
            self.shift,
            track.first + track.delay + self.shift,
        )?;
        track.state = MkvState::Decoded(decoded.audio(), Box::new(decoded));
        Ok(())
    }

    /// The track a part's audio comes from.
    fn audio_index(&self, part: Part) -> Result<Option<usize>> {
        Ok(match part {
            Part::Main if self.renditions => None,
            Part::Main => Some(self.main),
            Part::Audio(index) => {
                ensure!(
                    self.renditions && index < self.audio.len(),
                    "No such audio rendition"
                );
                Some(index)
            }
        })
    }

    fn renditions(&self) -> Vec<Rendition> {
        if !self.renditions {
            return Vec::new();
        }
        self.audio
            .iter()
            .enumerate()
            .map(|(index, track)| Rendition {
                id: track.id,
                language: track.language.clone(),
                default: index == self.main,
            })
            .collect()
    }

    fn timeline(&self) -> (Vec<i64>, i64) {
        (
            self.index
                .boundaries
                .iter()
                .skip(1)
                .map(|cue| cue.time + self.shift)
                .collect(),
            self.duration_ns + self.shift,
        )
    }

    fn init(&mut self, part: Part) -> Result<Vec<u8>> {
        let audio = self.audio_index(part)?;
        if let Some(index) = audio {
            self.open_audio(index)?;
        }
        let audio = match audio {
            Some(index) => {
                let track = &self.audio[index];
                Some((
                    track.entry().context("Audio is open")?,
                    self.audio_start(track)?,
                ))
            }
            None => None,
        };
        let video = (part == Part::Main).then_some(&self.video);
        Ok(mp4::init_parts(video, audio))
    }

    /// The main fragment of a single-track stream, as for the tests.
    #[cfg(test)]
    fn fragment(&mut self, number: usize) -> Result<Vec<u8>> {
        self.fragment_part(Part::Main, number)
    }

    fn fragment_part(&mut self, part: Part, number: usize) -> Result<Vec<u8>> {
        ensure!(number < self.index.boundaries.len(), "No such segment");
        let audio_index = self.audio_index(part)?;
        if let Some(index) = audio_index {
            self.open_audio(index)?;
        }
        let with_video = part == Part::Main;
        let start = self.index.boundaries[number].time;
        let end = self
            .index
            .boundaries
            .get(number + 1)
            .map_or(self.duration_ns, |cue| cue.time);
        let audio_track = audio_index.map(|index| &self.audio[index]);
        let copied = audio_track.and_then(|track| match &track.state {
            MkvState::Copied(entry) => Some((track.track, entry)),
            _ => None,
        });
        let audio_start = audio_track
            .map(|track| self.audio_start(track))
            .transpose()?;
        let (mut blocks, first_block) = self.index.blocks(&mut self.reader, number)?;
        let (mut video, mut audio) = (Vec::<Sample>::new(), Vec::<Sample>::new());
        let mut bytes = 0;
        let mut audio_samples = copied.map_or(CHUNK_FRAMES as u32, |(_, entry)| entry.samples);
        let audio_delay = audio_track.map_or(0, |track| track.delay);
        while let Some(block) = blocks.next()? {
            let is_video = with_video && block.track == self.video_track;
            let copied = copied.filter(|(track, _)| block.track == *track);
            if !is_video && copied.is_none() {
                continue;
            }
            let time = self.index.nanos(block.timestamp)?;
            if is_video {
                // Pictures preceding the random access point in presentation
                // order can reference the previous GOP (HEVC RASL). Leave
                // these out at HLS cuts, retaining them within a segment.
                if time < start || block.start < first_block {
                    continue;
                }
                let mut frames = blocks.frames(&block)?;
                ensure!(frames.len() == 1, "Laced video is unsupported");
                let mut data = frames.pop().context("Missing video sample")?;
                if let Some(hevc) = &self.hevc {
                    hevc.strip_repeated(&self.video.config, &mut data)?;
                }
                bytes += data.len();
                video.push(Sample {
                    data,
                    pts: ticks(
                        time.checked_add(self.shift)
                            .context("Video time overflow")?,
                        VIDEO_TIMESCALE,
                    )?,
                    key: block.key,
                });
            } else if let Some((_, entry)) = copied {
                let ns = time
                    .checked_sub(audio_delay)
                    .and_then(|time| time.checked_add(self.shift))
                    .context("Audio time overflow")?;
                let pts = ticks(ns, entry.rate)?;
                // MKV commonly stores milliseconds. Align timestamps with
                // codec frames to remove rounding jitter across fragments.
                // Opus packets can span varying multiples of 2.5 ms.
                let mut pts = audio_time(
                    pts,
                    audio_start.unwrap_or_default(),
                    if entry.codec == *b"Opus" {
                        120
                    } else {
                        entry.samples
                    },
                    self.index.nanos(1)?,
                    entry.rate,
                )?;
                for data in blocks.frames(&block)? {
                    bytes += data.len();
                    if entry.codec == *b"ec-3" {
                        let header = codecs::eac3(&data)?;
                        ensure!(header.rate == entry.rate, "E-AC-3 rate changed");
                        audio_samples = header.samples;
                    } else if entry.codec == *b"Opus" {
                        audio_samples = codecs::opus_samples(&data)?;
                    } else if let Some(samples) = audio::frame_samples(entry, &data)? {
                        audio_samples = samples;
                    }
                    audio.push(Sample {
                        data,
                        pts,
                        key: true,
                    });
                    pts = pts
                        .checked_add(i64::from(audio_samples))
                        .context("Audio time overflow")?;
                }
            }
            ensure!(bytes <= MAX_FRAGMENT, "MKV fragment is too large");
        }
        ensure!(
            !with_video || video.first().is_some_and(|sample| sample.key),
            "Fragment must start with a keyframe"
        );
        let last = number + 1 == self.index.boundaries.len();
        if let Some(index) = audio_index
            && let MkvState::Decoded(_, decoded) = &mut self.audio[index].state
        {
            // Decoded audio starts with the video, even in the first
            // segment: AVFoundation starts each track at its own first
            // time, so tracks that start apart would play apart.
            (audio, audio_samples) = decoded.segment(
                &mut self.reader,
                &self.index,
                start + self.shift,
                (!last).then_some(end + self.shift),
            )?;
        }
        let seek_preroll = audio_index.and_then(|index| {
            self.audio[index]
                .entry()
                .and_then(|entry| entry.seek_preroll)
        });
        let rate = audio_index
            .and_then(|index| self.audio[index].entry())
            .map(|entry| entry.rate);
        let empty_start = match rate {
            Some(rate) if !with_video => Some(ticks(start + self.shift, rate)?),
            _ => None,
        };
        let end = ticks(end + self.shift, VIDEO_TIMESCALE)?;
        mp4::fragment_parts(
            u32::try_from(number + 1)?,
            with_video.then_some((video.as_slice(), end)),
            audio_index.map(|_| mp4::AudioRun {
                samples: &audio,
                last: audio_samples,
                seek_preroll,
                start: empty_start,
            }),
        )
    }
}

/// The first block of each of `tracks`, with its first frame, from the
/// first few segments.
fn first_blocks(
    reader: &mut Reader,
    index: &Index,
    tracks: &[u64],
) -> Result<std::collections::HashMap<u64, (i64, Vec<u8>)>> {
    let mut found = std::collections::HashMap::new();
    for number in 0..index.boundaries.len().min(3) {
        let (mut blocks, _) = index.blocks(reader, number)?;
        while let Some(block) = blocks.next()? {
            if tracks.contains(&block.track) && !found.contains_key(&block.track) {
                let frame = blocks
                    .frames(&block)?
                    .into_iter()
                    .next()
                    .context("Missing audio frame")?;
                found.insert(block.track, (block.timestamp, frame));
                if found.len() == tracks.len() {
                    return Ok(found);
                }
            }
        }
    }
    Ok(found)
}

/// A VOD playlist of segments starting at 0 and at each of `cuts` (ns),
/// ending at `end`, named `{prefix}init.mp4` and `{prefix}{n}.m4s`.
fn playlist(cuts: &[i64], end: i64, prefix: &str) -> String {
    let starts = std::iter::once(0).chain(cuts.iter().copied());
    let ends = cuts.iter().copied().chain(std::iter::once(end));
    let durations: Vec<_> = starts.zip(ends).map(|(start, end)| end - start).collect();
    let target = durations.iter().copied().max().unwrap_or_default() as u64;
    let target = target.div_ceil(NS_PER_SECOND as u64);
    let mut playlist = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-MAP:URI=\"{prefix}init.mp4\"\n"
    );
    for (i, duration) in durations.into_iter().enumerate() {
        let _ = writeln!(
            playlist,
            "#EXTINF:{:.6},\n{prefix}{i}.m4s",
            duration as f64 / NS_PER_SECOND as f64
        );
    }
    playlist.push_str("#EXT-X-ENDLIST\n");
    playlist
}

/// A multivariant playlist: the video, and each audio track as an
/// alternate rendition AVPlayer can switch to, in order. Without video,
/// the variant is the default rendition's own playlist, as Apple's HLS
/// authoring specification allows for audio-only streams.
fn master(renditions: &[Rendition], bitrate: f64, video: bool) -> String {
    let mut playlist = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    for (index, rendition) in renditions.iter().enumerate() {
        // A language tag only when it names one: letters, digits and
        // hyphens, and not "undetermined".
        let language = Some(rendition.language.as_str())
            .filter(|language| {
                !language.is_empty()
                    && *language != "und"
                    && language
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-')
            })
            .map(|language| format!("LANGUAGE=\"{language}\","))
            .unwrap_or_default();
        let default = if rendition.default { "YES" } else { "NO" };
        let _ = writeln!(
            playlist,
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"{}\",{language}DEFAULT={default},AUTOSELECT={default},URI=\"a{index}.m3u8\"",
            rendition.id
        );
    }
    let variant = if video {
        "video.m3u8".to_owned()
    } else {
        let default = renditions
            .iter()
            .position(|rendition| rendition.default)
            .unwrap_or_default();
        format!("a{default}.m3u8")
    };
    let _ = writeln!(
        playlist,
        "#EXT-X-STREAM-INF:BANDWIDTH={},AUDIO=\"audio\"\n{variant}",
        (bitrate.max(1.) as u64).max(1)
    );
    playlist
}

#[cfg(test)]
#[test]
fn renditions_make_a_multivariant_playlist() {
    let renditions = [
        Rendition {
            id: 1,
            language: "en-US".into(),
            default: false,
        },
        Rendition {
            id: 3,
            language: "und".into(),
            default: true,
        },
        Rendition {
            id: 4,
            language: "x\",URI=\"evil".into(),
            default: false,
        },
    ];
    assert_eq!(
        master(&renditions, 4_000_000.4, true),
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"1\",LANGUAGE=\"en-US\",DEFAULT=NO,AUTOSELECT=NO,URI=\"a0.m3u8\"\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"3\",DEFAULT=YES,AUTOSELECT=YES,URI=\"a1.m3u8\"\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"4\",DEFAULT=NO,AUTOSELECT=NO,URI=\"a2.m3u8\"\n\
         #EXT-X-STREAM-INF:BANDWIDTH=4000000,AUDIO=\"audio\"\nvideo.m3u8\n"
    );
    // Without video, the variant is the default rendition's playlist.
    assert!(
        master(&renditions, 128_000., false)
            .ends_with("#EXT-X-STREAM-INF:BANDWIDTH=128000,AUDIO=\"audio\"\na1.m3u8\n")
    );
    let audio = playlist(&[4_000_000_000], 9_500_000_000, "a1-");
    assert!(audio.contains(
        "#EXT-X-MAP:URI=\"a1-init.mp4\"\n#EXTINF:4.000000,\na1-0.m4s\n#EXTINF:5.500000,\na1-1.m4s\n"
    ));
    assert_eq!(request("index.m3u8"), Some(Request::Index));
    assert_eq!(request("video.m3u8"), Some(Request::Video));
    assert_eq!(request("a2.m3u8"), Some(Request::Playlist(2)));
    assert_eq!(request("init.mp4"), Some(Request::Init(Part::Main)));
    assert_eq!(request("a1-init.mp4"), Some(Request::Init(Part::Audio(1))));
    assert_eq!(request("7.m4s"), Some(Request::Fragment(Part::Main, 7)));
    assert_eq!(
        request("a0-12.m4s"),
        Some(Request::Fragment(Part::Audio(0), 12))
    );
    for bad in [
        "a.m3u8",
        "a1-x.m4s",
        "x.m4s",
        "a1-2.mp4",
        "../init.mp4",
        "a-1-2.m4s",
    ] {
        assert_eq!(request(bad), None, "{bad}");
    }
}

/// What a request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// The video, with the audio when there are no renditions.
    Main,
    /// Audio rendition `n`, in the order [`Source::renditions`] gives.
    Audio(usize),
}

/// An audio track served as an HLS alternate rendition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendition {
    /// libmpv's ID for the track.
    pub id: i64,
    pub language: String,
    /// Whether it plays first.
    pub default: bool,
}

/// What the HLS server serves: playlists, initialization segments, and
/// fragments made on request.
pub trait Source: Send + 'static {
    /// Where segments after the first start, and where the last ends, in
    /// ns.
    fn timeline(&self) -> (Vec<i64>, i64);
    fn segments(&self) -> usize;
    /// Audio tracks served as alternate renditions; none when the one
    /// track is in the video's segments.
    fn renditions(&self) -> Vec<Rendition>;
    fn bitrate(&self) -> f64;
    /// Whether the main playlist carries video.
    fn has_video(&self) -> bool {
        true
    }
    fn init(&mut self, part: Part) -> Result<Vec<u8>>;
    fn fragment(&mut self, part: Part, number: usize) -> Result<Vec<u8>>;
}

impl Source for Mkv {
    fn timeline(&self) -> (Vec<i64>, i64) {
        Mkv::timeline(self)
    }

    fn segments(&self) -> usize {
        self.index.boundaries.len()
    }

    fn renditions(&self) -> Vec<Rendition> {
        Mkv::renditions(self)
    }

    fn bitrate(&self) -> f64 {
        self.bitrate
    }

    fn init(&mut self, part: Part) -> Result<Vec<u8>> {
        Mkv::init(self, part)
    }

    fn fragment(&mut self, part: Part, number: usize) -> Result<Vec<u8>> {
        self.fragment_part(part, number)
    }
}

impl Source for packets::Remux {
    fn timeline(&self) -> (Vec<i64>, i64) {
        packets::Remux::timeline(self)
    }

    fn segments(&self) -> usize {
        packets::Remux::segments(self)
    }

    fn renditions(&self) -> Vec<Rendition> {
        packets::Remux::renditions(self)
    }

    fn bitrate(&self) -> f64 {
        self.bitrate
    }

    fn init(&mut self, part: Part) -> Result<Vec<u8>> {
        packets::Remux::init(self, part)
    }

    fn fragment(&mut self, part: Part, number: usize) -> Result<Vec<u8>> {
        packets::Remux::fragment(self, part, number)
    }
}

/// Subtitles read in the background, by container.
pub enum SubtitleScan {
    Matroska(subtitles::SubtitleScan),
    Ts(ts::Subtitles),
}

impl SubtitleScan {
    pub fn read(
        self,
        path: &std::path::Path,
        tracks: &[SubtitleTrack],
        cancelled: &std::sync::atomic::AtomicBool,
        publish: impl Fn(i64, Result<crate::native_subtitles::Update>),
    ) -> Result<()> {
        match self {
            Self::Matroska(scan) => scan.read(path, tracks, cancelled, publish),
            Self::Ts(scan) => scan.read(path, tracks, cancelled, publish),
        }
    }
}

/// Whether `path` is a container this module remuxes, by its extension.
pub fn remuxes(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "mkv"
                    | "webm"
                    | "ts"
                    | "m2ts"
                    | "mts"
                    | "m2t"
                    | "tp"
                    | "trp"
                    | "avi"
                    | "flv"
                    | "mpg"
                    | "mpeg"
                    | "m2p"
                    | "vob"
                    | "mod"
            )
        })
}

/// A local file opened for remuxing: Matroska, or a container of timed
/// packets.
pub enum Local {
    Mkv(Box<Mkv>),
    Packets(Box<packets::Remux>),
}

impl Local {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let started = std::time::Instant::now();
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let size = std::fs::metadata(path)?.len();
        let local = match extension.as_str() {
            "mkv" | "webm" => Self::Mkv(Box::new(Mkv::open(path)?)),
            "ts" | "m2ts" | "mts" | "m2t" | "tp" | "trp" => {
                let (demux, description) = ts::Ts::open(path)?;
                Self::Packets(Box::new(packets::Remux::new(
                    description,
                    Box::new(demux),
                    size,
                )?))
            }
            "flv" => {
                let (demux, description) = flv::Flv::open(path)?;
                Self::Packets(Box::new(packets::Remux::new(
                    description,
                    Box::new(demux),
                    size,
                )?))
            }
            "mpg" | "mpeg" | "m2p" | "vob" | "mod" => {
                let (demux, description) = ps::Ps::open(path)?;
                Self::Packets(Box::new(packets::Remux::new(
                    description,
                    Box::new(demux),
                    size,
                )?))
            }
            "avi" => {
                let (demux, description) = avi::Avi::open(path)?;
                Self::Packets(Box::new(packets::Remux::new(
                    description,
                    Box::new(demux),
                    size,
                )?))
            }
            _ => anyhow::bail!("Not a container Flick remuxes"),
        };
        tracing::debug!(
            elapsed_ms = started.elapsed().as_millis(),
            bytes = size,
            segments = local.segments(),
            "Indexed a file for remuxing"
        );
        Ok(local)
    }

    pub fn duration(&self) -> f64 {
        match self {
            Self::Mkv(mkv) => mkv.duration(),
            Self::Packets(remux) => remux.duration(),
        }
    }

    pub fn time_offset(&self) -> f64 {
        match self {
            Self::Mkv(mkv) => mkv.time_offset(),
            Self::Packets(_) => 0.,
        }
    }

    pub fn video_codec(&self) -> u32 {
        match self {
            Self::Mkv(mkv) => mkv.video_codec(),
            Self::Packets(remux) => remux.video_codec(),
        }
    }

    pub fn pixel_aspect(&self) -> f64 {
        match self {
            Self::Mkv(mkv) => mkv.pixel_aspect(),
            Self::Packets(remux) => remux.pixel_aspect(),
        }
    }

    pub fn fps(&self) -> f64 {
        match self {
            Self::Mkv(mkv) => mkv.fps(),
            Self::Packets(remux) => remux.fps(),
        }
    }

    /// Whether the video is interlaced and AVPlayer gets it as fields.
    pub fn interlaced(&self) -> bool {
        match self {
            Self::Mkv(_) => false,
            Self::Packets(remux) => remux.interlaced(),
        }
    }

    /// Serves sound alone, for video Flick decodes itself; see
    /// `packets::Remux::without_video`. Matroska keeps its video.
    pub fn without_video(&mut self) {
        if let Self::Packets(remux) = self {
            remux.without_video();
        }
    }

    /// Where each segment starts, in ns; none for Matroska, whose video
    /// the hardware always decodes.
    pub fn cuts(&self) -> &[i64] {
        match self {
            Self::Mkv(_) => &[],
            Self::Packets(remux) => remux.cuts(),
        }
    }

    /// libavcodec's decoder for the video and its extradata, for video
    /// Flick can decode itself.
    pub fn video_decoder(&self) -> Option<(&'static str, Vec<u8>)> {
        match self {
            Self::Mkv(_) => None,
            Self::Packets(remux) => remux.video_decoder(),
        }
    }

    /// Segment `number`'s video samples in decode order with their
    /// presentation times in ns, as AVPlayer gets them.
    pub fn video_frames(&mut self, number: usize) -> Result<Vec<(i64, Vec<u8>)>> {
        match self {
            Self::Mkv(_) => anyhow::bail!("Matroska video isn't decoded by Flick"),
            Self::Packets(remux) => remux.video_frames(number),
        }
    }

    pub fn bitrate(&self) -> f64 {
        match self {
            Self::Mkv(mkv) => mkv.bitrate,
            Self::Packets(remux) => remux.bitrate,
        }
    }

    pub fn tracks(&mut self) -> &mut Vec<Track> {
        match self {
            Self::Mkv(mkv) => &mut mkv.tracks,
            Self::Packets(remux) => &mut remux.tracks,
        }
    }

    pub fn take_chapters(&mut self) -> Vec<Chapter> {
        match self {
            Self::Mkv(mkv) => std::mem::take(&mut mkv.chapters),
            Self::Packets(remux) => std::mem::take(&mut remux.chapters),
        }
    }

    /// The subtitle tracks AVFoundation's overlay draws, and how to read
    /// them in the background.
    pub fn take_subtitles(&mut self) -> Option<(SubtitleScan, Vec<SubtitleTrack>)> {
        match self {
            Self::Mkv(mkv) => Some((mkv.subtitle_scan(), std::mem::take(&mut mkv.subtitles))),
            Self::Packets(remux) => {
                let tracks = std::mem::take(&mut remux.subtitles);
                Some((remux.scan.take()?, tracks))
            }
        }
    }
}

impl Source for Local {
    fn timeline(&self) -> (Vec<i64>, i64) {
        match self {
            Self::Mkv(mkv) => Source::timeline(mkv.as_ref()),
            Self::Packets(remux) => Source::timeline(remux.as_ref()),
        }
    }

    fn segments(&self) -> usize {
        match self {
            Self::Mkv(mkv) => Source::segments(mkv.as_ref()),
            Self::Packets(remux) => Source::segments(remux.as_ref()),
        }
    }

    fn renditions(&self) -> Vec<Rendition> {
        match self {
            Self::Mkv(mkv) => Source::renditions(mkv.as_ref()),
            Self::Packets(remux) => Source::renditions(remux.as_ref()),
        }
    }

    fn bitrate(&self) -> f64 {
        Local::bitrate(self)
    }

    fn has_video(&self) -> bool {
        match self {
            Self::Mkv(_) => true,
            Self::Packets(remux) => remux.has_video(),
        }
    }

    fn init(&mut self, part: Part) -> Result<Vec<u8>> {
        match self {
            Self::Mkv(mkv) => Source::init(mkv.as_mut(), part),
            Self::Packets(remux) => Source::init(remux.as_mut(), part),
        }
    }

    fn fragment(&mut self, part: Part, number: usize) -> Result<Vec<u8>> {
        match self {
            Self::Mkv(mkv) => Source::fragment(mkv.as_mut(), part, number),
            Self::Packets(remux) => Source::fragment(remux.as_mut(), part, number),
        }
    }
}

fn audio_time(pts: i64, start: i64, samples: u32, scale: i64, rate: u32) -> Result<i64> {
    let samples = i128::from(samples);
    let delta = i128::from(pts) - i128::from(start);
    let nearest = ((delta + delta.signum() * (samples / 2)) / samples) * samples;
    if (nearest - delta).abs() <= i128::from(ticks(scale, rate)?.max(1)) {
        Ok(i64::try_from(i128::from(start) + nearest)?)
    } else {
        Ok(pts)
    }
}

fn video(track: &TrackEntry, first: &[u8]) -> Result<Video> {
    let (codec, min_config) = match track.codec_id() {
        "V_MPEG4/ISO/AVC" => (*b"avc1", 7),
        "V_MPEGH/ISO/HEVC" => (*b"hvc1", 23),
        "V_VP9" => (*b"vp09", 0),
        "V_AV1" => (*b"av01", 4),
        _ => anyhow::bail!("Unsupported MKV video codec"),
    };
    let config = if codec == *b"vp09" {
        codecs::vp9_config(track, first)?
    } else {
        let version = if codec == *b"av01" { 0x81 } else { 1 };
        track
            .codec_private()
            .filter(|config| config.len() >= min_config && config[0] == version)
            .context("Missing or invalid video codec configuration")?
            .to_vec()
    };
    let info = track.video().context("Missing video settings")?;
    let width = u16::try_from(info.pixel_width().get())?;
    let height = u16::try_from(info.pixel_height().get())?;
    ensure!(
        [
            info.pixel_crop_top(),
            info.pixel_crop_bottom(),
            info.pixel_crop_left(),
            info.pixel_crop_right()
        ]
        .into_iter()
        .flatten()
        .all(|crop| crop == 0),
        "MKV video specifies cropping"
    );
    let display_width = info
        .display_width()
        .map_or(u64::from(width), std::num::NonZeroU64::get);
    let display_height = info
        .display_height()
        .map_or(u64::from(height), std::num::NonZeroU64::get);
    let horizontal = u32::try_from(display_width)?
        .checked_mul(u32::from(height))
        .context("Video aspect overflow")?;
    let vertical = u32::try_from(display_height)?
        .checked_mul(u32::from(width))
        .context("Video aspect overflow")?;
    Ok(Video {
        codec,
        config,
        width,
        height,
        pixel_aspect: (horizontal != vertical).then_some((horizontal, vertical)),
        frame_ns: track.default_duration().map(std::num::NonZeroU64::get),
        fields: None,
    })
}

fn track_codec(track: &TrackEntry) -> &str {
    if let Some(name) = audio::codec_name(track) {
        return name;
    }
    match track.codec_id() {
        "V_MPEG4/ISO/AVC" => "h264",
        "V_MPEGH/ISO/HEVC" => "hevc",
        "V_VP9" => "vp9",
        "V_AV1" => "av1",
        "A_AC3" => "ac3",
        "A_EAC3" => "eac3",
        "A_DTS" => "dts",
        "A_OPUS" => "opus",
        "A_FLAC" => "flac",
        "A_VORBIS" => "vorbis",
        "S_TEXT/UTF8" => "subrip",
        "S_TEXT/WEBVTT" | "D_WEBVTT/SUBTITLES" | "D_WEBVTT/CAPTIONS" => "webvtt",
        "S_TEXT/ASS" => "ass",
        "S_TEXT/SSA" => "ssa",
        "S_HDMV/PGS" => "hdmv_pgs_subtitle",
        "S_VOBSUB" => "dvd_subtitle",
        "S_DVBSUB" => "dvb_subtitle",
        id if id.starts_with("A_AAC") => "aac",
        id => track.codec_name().unwrap_or(id),
    }
}

#[derive(Clone)]
struct StateData {
    /// The playlist AVPlayer opens: the media playlist, or with
    /// renditions, the multivariant one.
    index: Bytes,
    /// With renditions, the video's media playlist and each audio one's.
    video: Bytes,
    audio: Arc<Vec<Bytes>>,
    /// Fragments asked for of each audio rendition.
    requests: Arc<Vec<AtomicUsize>>,
    init: Bytes,
    stream: Arc<Mutex<Stream>>,
}

struct Stream {
    source: Box<dyn Source>,
    /// The last fragment served of the video and of audio.
    cached: [Option<((Part, usize), Bytes)>; 2],
}

/// A request's file, by name.
#[derive(Debug, PartialEq, Eq)]
enum Request {
    Index,
    Video,
    Playlist(usize),
    Init(Part),
    Fragment(Part, usize),
}

/// Names: `index.m3u8`, and with renditions `video.m3u8`; `init.mp4` and
/// `{n}.m4s` for the video (and muxed audio); `a{k}.m3u8`, `a{k}-init.mp4`
/// and `a{k}-{n}.m4s` for audio rendition `k`.
fn request(name: &str) -> Option<Request> {
    match name {
        "index.m3u8" => return Some(Request::Index),
        "video.m3u8" => return Some(Request::Video),
        "init.mp4" => return Some(Request::Init(Part::Main)),
        _ => {}
    }
    if let Some(rest) = name.strip_prefix('a') {
        if let Some(stem) = rest.strip_suffix(".m3u8") {
            return stem.parse().ok().map(Request::Playlist);
        }
        let (track, rest) = rest.split_once('-')?;
        let part = Part::Audio(track.parse().ok()?);
        if rest == "init.mp4" {
            return Some(Request::Init(part));
        }
        return Some(Request::Fragment(
            part,
            rest.strip_suffix(".m4s")?.parse().ok()?,
        ));
    }
    Some(Request::Fragment(
        Part::Main,
        name.strip_suffix(".m4s")?.parse().ok()?,
    ))
}

pub struct Server {
    url: String,
    renditions: Vec<Rendition>,
    requests: Arc<Vec<AtomicUsize>>,
    task: JoinHandle<()>,
    runtime: Option<Runtime>,
}

impl Server {
    pub fn start(mut source: impl Source) -> Result<Self> {
        let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let mut token = [0_u8; 24];
        getrandom::fill(&mut token)
            .map_err(|err| anyhow!("Could not generate HLS token: {err}"))?;
        let mut prefix = String::from("/");
        for byte in token {
            let _ = write!(prefix, "{byte:02x}");
        }
        let (cuts, end) = source.timeline();
        let renditions = source.renditions();
        let video = Bytes::from(playlist(&cuts, end, ""));
        let requests: Arc<Vec<AtomicUsize>> =
            Arc::new(renditions.iter().map(|_| AtomicUsize::new(0)).collect());
        let state = StateData {
            requests: requests.clone(),
            index: if renditions.is_empty() {
                video.clone()
            } else {
                Bytes::from(master(&renditions, source.bitrate(), source.has_video()))
            },
            video,
            audio: Arc::new(
                (0..renditions.len())
                    .map(|index| Bytes::from(playlist(&cuts, end, &format!("a{index}-"))))
                    .collect(),
            ),
            init: Bytes::from(source.init(Part::Main)?),
            stream: Arc::new(Mutex::new(Stream {
                source: Box::new(source),
                cached: [None, None],
            })),
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("flick-hls")
            .enable_io()
            .build()?;
        let listener = {
            let _entered = runtime.enter();
            tokio::net::TcpListener::from_std(listener)?
        };
        let router = Router::new()
            .route(&format!("{prefix}/{{file}}"), get(serve))
            .with_state(state);
        let task = runtime.spawn(async move {
            if let Err(error) = axum::serve(listener, router).await {
                tracing::warn!(%error, "HLS server stopped");
            }
        });
        Ok(Self {
            url: format!("http://{address}{prefix}/index.m3u8"),
            renditions,
            requests,
            task,
            runtime: Some(runtime),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// The audio tracks served as alternate renditions, in the order
    /// AVPlayer lists them; none when one track is muxed with the video.
    pub fn renditions(&self) -> &[Rendition] {
        &self.renditions
    }

    /// How many fragments of each rendition AVPlayer has asked for.
    pub fn audio_requests(&self) -> Vec<usize> {
        self.requests
            .iter()
            .map(|count| count.load(Ordering::Relaxed))
            .collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if !self.renditions.is_empty() {
            tracing::debug!(
                fragments = ?self.audio_requests(),
                "Audio renditions served"
            );
        }
        self.task.abort();
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

async fn serve(State(state): State<StateData>, Path(name): Path<String>) -> Response {
    tracing::trace!(name, "HLS request");
    let playlist = |data: Bytes| {
        (
            [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")],
            data,
        )
            .into_response()
    };
    let request = match request(&name) {
        Some(Request::Index) => return playlist(state.index),
        Some(Request::Video) if !state.audio.is_empty() => return playlist(state.video),
        Some(Request::Playlist(index)) if index < state.audio.len() => {
            return playlist(state.audio[index].clone());
        }
        Some(Request::Init(Part::Main)) => {
            return ([(header::CONTENT_TYPE, "video/mp4")], state.init).into_response();
        }
        Some(request @ (Request::Init(Part::Audio(_)) | Request::Fragment(..))) => {
            if let Request::Fragment(Part::Audio(index), _) = request
                && let Some(count) = state.requests.get(index)
            {
                count.fetch_add(1, Ordering::Relaxed);
            }
            request
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let init = matches!(request, Request::Init(_));
    match tokio::task::spawn_blocking(move || {
        let mut stream = state
            .stream
            .lock()
            .map_err(|_| anyhow!("HLS stream cache is poisoned"))?;
        let (part, number) = match request {
            Request::Init(part) => {
                return stream.source.init(part).map(|data| Some(Bytes::from(data)));
            }
            Request::Fragment(part, number) => (part, number),
            _ => unreachable!(),
        };
        if number >= stream.source.segments()
            || matches!(part, Part::Audio(index) if index >= state.audio.len())
        {
            return Ok(None);
        }
        let slot = usize::from(part != Part::Main);
        if let Some((cached, data)) = &stream.cached[slot]
            && *cached == (part, number)
        {
            return Ok(Some(data.clone()));
        }
        let data = Bytes::from(stream.source.fragment(part, number)?);
        if data.len() <= MAX_CACHED_FRAGMENT {
            stream.cached[slot] = Some(((part, number), data.clone()));
        }
        Ok::<_, anyhow::Error>(Some(data))
    })
    .await
    {
        Ok(Ok(Some(data))) => {
            // Not kept by the URL loading system's cache: a segment is
            // read once, and a film's worth would pile up.
            (
                [
                    (
                        header::CONTENT_TYPE,
                        if init {
                            "video/mp4"
                        } else {
                            "video/iso.segment"
                        },
                    ),
                    (header::CACHE_CONTROL, "no-store"),
                ],
                data,
            )
                .into_response()
        }
        Ok(Ok(None)) => StatusCode::NOT_FOUND.into_response(),
        error => {
            tracing::warn!(?error, name, "Could not remux an HLS segment");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod audio_tests;
#[cfg(test)]
mod container_tests;
#[cfg(test)]
mod tests;
