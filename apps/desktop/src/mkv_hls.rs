//! Remux indexed local MKV and WebM files into loopback fMP4 HLS for AVPlayer.
//! AVPlayer renders VP9 and AV1 with Opus or AAC through this server, including
//! after seeking across segments. Reusing HLS keeps cue-based seeks and limits
//! remuxing to the requested segments. The file descriptor, random URL and
//! cache live only as long as the player item.

// Only macOS plays through it; elsewhere it is built for its tests.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod audio;
mod codecs;
mod matroska;
mod mp4;
mod subtitles;

pub(crate) use subtitles::{SubtitleScan, SubtitleTrack};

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
use std::sync::{Arc, Mutex};
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

const NS_PER_SECOND: i64 = 1_000_000_000;
const MAX_FRAGMENT: usize = 256 * 1024 * 1024;
const MAX_CACHED_FRAGMENT: usize = 32 * 1024 * 1024;

pub struct Mkv {
    reader: Reader,
    index: Index,
    video: Video,
    hevc: Option<codecs::HevcHeaders>,
    audio: Audio,
    /// Audio AVPlayer can't play, decoded to PCM.
    decoded: Option<audio::Decoded>,
    video_track: u64,
    audio_track: u64,
    audio_start: i64,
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
        let decoder = audio::decoder(source_audio);
        ensure!(
            codecs::supported_audio(source_audio.codec_id()) || decoder.is_some(),
            "Unsupported MKV audio codec"
        );
        let video_track = source_video.track_number().get();
        let audio_track = source_audio.track_number().get();
        let mut reader = Reader::new(file)?;
        let index = Index::open(&mut reader, video_track, scale, duration_ns)?;
        let (mut first, first_video) = index.blocks(&mut reader, 0)?;
        let mut vp9_keyframe = Vec::new();
        if source_video.codec_id() == "V_VP9" {
            while let Some(block) = first.next()? {
                if block.start == first_video {
                    let mut frames = first.frames(&block)?;
                    ensure!(frames.len() == 1, "Laced video is unsupported");
                    vp9_keyframe = frames.pop().context("Missing VP9 frame")?;
                    break;
                }
            }
            (first, _) = index.blocks(&mut reader, 0)?;
        }
        let mut video = video(source_video, &vp9_keyframe)?;
        let hevc = (video.codec == *b"hvc1")
            .then(|| codecs::HevcHeaders::new(&mut video.config))
            .transpose()?;
        let (audio_ns, delay, audio) = loop {
            let block = first.next()?.context("First MKV fragment has no audio")?;
            if block.track == audio_track {
                let frame = first
                    .frames(&block)?
                    .into_iter()
                    .next()
                    .context("Missing audio frame")?;
                let (audio, delay) = audio::choose(source_audio, &frame, decoder.is_some(), scale)?;
                let pts = index
                    .nanos(block.timestamp)?
                    .checked_sub(delay)
                    .context("Invalid audio CodecDelay")?;
                break (pts, delay, audio);
            }
        };
        // tfdt uses unsigned decode times. Preserve the relative start
        // times even when CodecDelay places the first sound before zero.
        let shift = audio_ns
            .min(0)
            .checked_neg()
            .context("Invalid audio start")?;
        ensure!(
            duration_ns.checked_add(shift).is_some(),
            "Audio CodecDelay is too large"
        );
        let (audio, decoded) = match (audio, decoder) {
            (Some(audio), _) => (audio, None),
            (None, parameters) => {
                let decoded = audio::Decoded::open(
                    parameters.context("Missing audio decoder")?,
                    &mut reader,
                    &index,
                    audio_track,
                    delay,
                    shift,
                    // The first block's time: what decodes before it is
                    // priming. Some decoders (Vorbis in FFmpeg 9.0) drop
                    // it themselves; then nothing precedes it.
                    audio_ns + delay + shift,
                )?;
                (decoded.audio(), Some(decoded))
            }
        };
        let audio_start = ticks(audio_ns + shift, audio.rate)?;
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
            audio,
            decoded,
            video_track,
            audio_track,
            audio_start,
            duration_ns,
            shift,
            tracks,
            subtitles,
            chapters,
            bitrate,
        })
    }

    pub fn subtitle_scan(&self) -> SubtitleScan {
        self.index.subtitle_scan()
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

    fn playlist(&self) -> String {
        let starts = std::iter::once(0).chain(
            self.index
                .boundaries
                .iter()
                .skip(1)
                .map(|cue| cue.time + self.shift),
        );
        let ends = self
            .index
            .boundaries
            .iter()
            .skip(1)
            .map(|cue| cue.time + self.shift)
            .chain(std::iter::once(self.duration_ns + self.shift));
        let durations: Vec<_> = starts.zip(ends).map(|(start, end)| end - start).collect();
        let target = durations.iter().copied().max().unwrap_or_default() as u64;
        let target = target.div_ceil(NS_PER_SECOND as u64);
        let mut playlist = format!(
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-MAP:URI=\"init.mp4\"\n"
        );
        for (i, duration) in durations.into_iter().enumerate() {
            let _ = writeln!(
                playlist,
                "#EXTINF:{:.6},\n{i}.m4s",
                duration as f64 / NS_PER_SECOND as f64
            );
        }
        playlist.push_str("#EXT-X-ENDLIST\n");
        playlist
    }

    fn fragment(&mut self, number: usize) -> Result<Vec<u8>> {
        let start = self.index.boundaries[number].time;
        let end = self
            .index
            .boundaries
            .get(number + 1)
            .map_or(self.duration_ns, |cue| cue.time);
        let (mut blocks, first_block) = self.index.blocks(&mut self.reader, number)?;
        let (mut video, mut audio) = (Vec::<Sample>::new(), Vec::<Sample>::new());
        let mut bytes = 0;
        let mut audio_samples = self.audio.samples;
        while let Some(block) = blocks.next()? {
            if block.track != self.video_track
                && (block.track != self.audio_track || self.decoded.is_some())
            {
                continue;
            }
            let time = self.index.nanos(block.timestamp)?;
            if block.track == self.video_track {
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
            } else {
                let ns = time
                    .checked_sub(self.audio.delay)
                    .and_then(|time| time.checked_add(self.shift))
                    .context("Audio time overflow")?;
                let pts = ticks(ns, self.audio.rate)?;
                // MKV commonly stores milliseconds. Align timestamps with
                // codec frames to remove rounding jitter across fragments.
                // Opus packets can span varying multiples of 2.5 ms.
                let mut pts = audio_time(
                    pts,
                    self.audio_start,
                    if self.audio.codec == *b"Opus" {
                        120
                    } else {
                        self.audio.samples
                    },
                    self.index.nanos(1)?,
                    self.audio.rate,
                )?;
                for data in blocks.frames(&block)? {
                    bytes += data.len();
                    if self.audio.codec == *b"ec-3" {
                        let header = codecs::eac3(&data)?;
                        ensure!(header.rate == self.audio.rate, "E-AC-3 rate changed");
                        audio_samples = header.samples;
                    } else if self.audio.codec == *b"Opus" {
                        audio_samples = codecs::opus_samples(&data)?;
                    } else if let Some(samples) = audio::frame_samples(&self.audio, &data)? {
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
            video.first().is_some_and(|sample| sample.key),
            "Fragment must start with a keyframe"
        );
        if let Some(decoded) = &mut self.decoded {
            // Decoded audio starts with the video, even in the first
            // segment: AVFoundation starts each track at its own first
            // time, so tracks that start apart would play apart.
            let last = number + 1 == self.index.boundaries.len();
            (audio, audio_samples) = decoded.segment(
                &mut self.reader,
                &self.index,
                start + self.shift,
                (!last).then_some(end + self.shift),
            )?;
        }
        let end = ticks(end + self.shift, VIDEO_TIMESCALE)?;
        mp4::fragment(
            u32::try_from(number + 1)?,
            &video,
            end,
            &audio,
            audio_samples,
            self.audio.seek_preroll,
        )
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
    playlist: Bytes,
    init: Bytes,
    stream: Arc<Mutex<Stream>>,
}

struct Stream {
    mkv: Mkv,
    cached: Option<(usize, Bytes)>,
}

pub struct Server {
    url: String,
    task: JoinHandle<()>,
    runtime: Option<Runtime>,
}

impl Server {
    pub fn start(mkv: Mkv) -> Result<Self> {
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
        let state = StateData {
            playlist: Bytes::from(mkv.playlist()),
            init: Bytes::from(mp4::init(&mkv.video, &mkv.audio, mkv.audio_start)),
            stream: Arc::new(Mutex::new(Stream { mkv, cached: None })),
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("flick-mkv-hls")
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
                tracing::warn!(%error, "MKV HLS server stopped");
            }
        });
        Ok(Self {
            url: format!("http://{address}{prefix}/index.m3u8"),
            task,
            runtime: Some(runtime),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

async fn serve(State(state): State<StateData>, Path(file): Path<String>) -> Response {
    tracing::trace!(file, "MKV HLS request");
    match file.as_str() {
        "index.m3u8" => (
            [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")],
            state.playlist,
        )
            .into_response(),
        "init.mp4" => ([(header::CONTENT_TYPE, "video/mp4")], state.init).into_response(),
        file => {
            let Some(number) = file
                .strip_suffix(".m4s")
                .and_then(|stem| stem.parse::<usize>().ok())
            else {
                return StatusCode::NOT_FOUND.into_response();
            };
            match tokio::task::spawn_blocking(move || {
                let mut stream = state
                    .stream
                    .lock()
                    .map_err(|_| anyhow!("HLS stream cache is poisoned"))?;
                if number >= stream.mkv.index.boundaries.len() {
                    return Ok(None);
                }
                if let Some((cached, data)) = &stream.cached
                    && *cached == number
                {
                    return Ok(Some(data.clone()));
                }
                let data = Bytes::from(stream.mkv.fragment(number)?);
                if data.len() <= MAX_CACHED_FRAGMENT {
                    stream.cached = Some((number, data.clone()));
                }
                Ok::<_, anyhow::Error>(Some(data))
            })
            .await
            {
                Ok(Ok(Some(data))) => {
                    // Not kept by the URL loading system's cache: a segment
                    // is read once, and a film's worth would pile up.
                    (
                        [
                            (header::CONTENT_TYPE, "video/iso.segment"),
                            (header::CACHE_CONTROL, "no-store"),
                        ],
                        data,
                    )
                        .into_response()
                }
                Ok(Ok(None)) => StatusCode::NOT_FOUND.into_response(),
                error => {
                    tracing::warn!(?error, number, "Could not remux MKV segment");
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                }
            }
        }
    }
}

#[cfg(test)]
mod audio_tests;
#[cfg(test)]
mod tests;
