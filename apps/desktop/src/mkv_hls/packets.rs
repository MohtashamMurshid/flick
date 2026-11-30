//! The container-independent half of remuxing for containers that store
//! timed packets (MPEG-TS, AVI, FLV): a demuxer describes its streams and
//! cuts, and hands over a segment's video access units and audio packets.
//! This module turns them into MP4 samples: start codes into lengths,
//! audio byte streams into frames with exact times, and fragments for the
//! HLS server. Whether a stream passes through or is decoded to PCM by
//! [`crate::audio_transcode`] is decided per audio track in [`route`],
//! after [`passthrough`]. When several audio tracks can be served, each is
//! an HLS alternate rendition, so AVPlayer switches between them itself.

use super::frames::{self, Framing};
use super::mp4::{self, Audio, AudioRun, Sample, VIDEO_TIMESCALE, Video, ns_of, ticks};
use super::mpeg2;
use super::nal::{self, ParameterSets};
use super::{Part, Rendition, SubtitleScan, SubtitleTrack};
use crate::audio_transcode::{self, CHUNK_FRAMES, Packet, Packets, Transcoder};
use crate::ffmpeg_rt::{Decoder, Parameters};
use crate::playback::{Chapter, Track};
use anyhow::{Context, Result, ensure};
use std::collections::VecDeque;

const NS: i64 = 1_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
    Mpeg2,
}

impl VideoCodec {
    /// The NAL unit syntax, for H.264 and HEVC.
    pub fn nal(self) -> Option<nal::Codec> {
        match self {
            Self::H264 => Some(nal::Codec::H264),
            Self::Hevc => Some(nal::Codec::Hevc),
            Self::Mpeg2 => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Mpeg2 => "mpeg2video",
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
    /// MPEG-2's sequence header, for the sample entry.
    pub sequence: Option<mpeg2::Sequence>,
    /// Interlaced video: whether the top field comes first.
    pub fields: Option<bool>,
}

/// An audio stream's format as its container declares it.
#[derive(Clone, Debug)]
pub enum AudioFormat {
    /// Frames in a byte stream: copied when an MP4 sample entry carries
    /// them, else decoded.
    Frames {
        framing: Framing,
        /// The first frame or packet, for the sample entry; for Dolby,
        /// with the dependent substreams that follow it.
        first: Vec<u8>,
        /// AudioSpecificConfig for raw AAC.
        config: Option<Vec<u8>>,
    },
    /// One packet per container unit, decoded only (Blu-ray LPCM, PCM).
    Units,
    /// Anything else, by the name libmpv gives it.
    Other,
}

pub struct AudioStream {
    pub format: AudioFormat,
    /// libavcodec's decoder and parameters, for a stream it can decode.
    pub decoder: Option<Parameters>,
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
    /// Audio streams as libmpv numbers them.
    pub audio: Vec<AudioStream>,
    /// Subtitle tracks as libmpv numbers them, including ones only libmpv
    /// shows.
    pub subtitle_tracks: Vec<Track>,
    pub subtitles: Vec<SubtitleTrack>,
    pub scan: Option<SubtitleScan>,
    pub chapters: Vec<Chapter>,
    /// End of the last frame on the output timeline, in ns.
    pub duration: i64,
    /// How finely the container stores times, in ns.
    pub precision: i64,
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

impl Stamp {
    /// When the unit starts, when it says.
    fn start(self) -> Option<i64> {
        match self {
            Self::Frame(ns) | Self::Byte(ns, _) => Some(ns),
            Self::Follows => None,
        }
    }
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

    /// For segment `number`: its video access units, when `video`, from
    /// its keyframe up to the next segment's; and packets of audio stream
    /// `audio`, when given, holding at least the frames presented between
    /// the two keyframes (from the start of the file for the first
    /// segment).
    fn read(&mut self, number: usize, video: bool, audio: Option<usize>) -> Result<Read>;
}

/// Whether AVPlayer can take audio stream `stream` as it is, and how it
/// is framed.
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

/// How an audio stream reaches AVPlayer.
#[derive(Clone, Debug)]
pub enum Route {
    /// Copied frame by frame under this sample entry.
    Copy(Framing, Audio),
    /// Decoded to PCM from packets split by the framing, or one packet
    /// per unit without one.
    Decode(Option<Framing>, Parameters),
}

/// How AVPlayer can take audio stream `stream`: as it is where it plays
/// the codec, else decoded where libavcodec has a decoder for it.
pub fn route(stream: &AudioStream) -> Option<Route> {
    if let Some((framing, entry)) = passthrough(stream) {
        return Some(Route::Copy(framing, entry));
    }
    let parameters = stream.decoder.clone()?;
    let framing = match &stream.format {
        AudioFormat::Frames {
            framing: Framing::Raw,
            ..
        }
        | AudioFormat::Units => None,
        AudioFormat::Frames { framing, .. } => Some(*framing),
        AudioFormat::Other => return None,
    };
    Some(Route::Decode(framing, parameters))
}

/// One audio stream as served, once it has been asked for.
enum Output {
    Copy {
        framing: Framing,
        entry: Audio,
        /// LATM's mux configuration, which frames can leave out.
        latm: Option<frames::Latm>,
        /// The first audio frame's time in audio ticks, which frame times
        /// snap to.
        origin: i64,
    },
    Decode {
        framing: Option<Framing>,
        entry: Audio,
        transcoder: Box<Transcoder>,
        cursor: Cursor,
    },
}

impl Output {
    fn entry(&self) -> &Audio {
        match self {
            Self::Copy { entry, .. } | Self::Decode { entry, .. } => entry,
        }
    }
}

pub struct Remux {
    demux: Box<dyn Demux>,
    codec: VideoCodec,
    sets: ParameterSets,
    annexb: bool,
    pub video: Video,
    streams: Vec<AudioStream>,
    routes: Vec<Option<Route>>,
    outputs: Vec<Option<Output>>,
    /// The streams served as alternate renditions, when there are several;
    /// otherwise the first stream is in the video's segments.
    renditions: Vec<usize>,
    precision: i64,
    duration: i64,
    pub tracks: Vec<Track>,
    pub subtitles: Vec<SubtitleTrack>,
    pub scan: Option<SubtitleScan>,
    pub chapters: Vec<Chapter>,
    pub bitrate: f64,
    /// AVPlayer gets the video; see [`Remux::without_video`].
    video_out: bool,
    /// Without video, when the sound stops a segment or more before the
    /// picture: the segments served, and where the last ends, in ns.
    sound_end: Option<(usize, i64)>,
}

/// Whether libavcodec opens the decoder these parameters name.
fn decodable(parameters: &Parameters) -> bool {
    match Decoder::new(parameters) {
        Ok(_) => true,
        Err(error) => {
            tracing::debug!(%error, decoder = parameters.decoder, "Audio can't be decoded");
            false
        }
    }
}

/// Which audio streams can be served, from their routes: decoded ones
/// only where the decoder opens.
fn served(routes: &[Option<Route>]) -> Vec<usize> {
    (0..routes.len())
        .filter(|&index| routes[index].is_some())
        .collect()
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
            precision,
        } = description;
        ensure!(duration > 0 && duration < i64::MAX / 4, "Invalid duration");
        ensure!(!demux.cuts().is_empty(), "No video keyframes");
        // libmpv starts with the first audio track; play it or nothing.
        ensure!(!audio.is_empty(), "Missing audio track");
        let routes: Vec<Option<Route>> = audio
            .iter()
            .map(|stream| {
                route(stream).filter(|route| match route {
                    Route::Copy(..) => true,
                    Route::Decode(_, parameters) => decodable(parameters),
                })
            })
            .collect();
        ensure!(routes[0].is_some(), "Unsupported audio codec");
        let served = served(&routes);
        let (codec, config, width, height, pixel_aspect, frame_ns) =
            match (video.codec.nal(), &video.sequence) {
                (Some(codec), _) => {
                    let picture = video.sets.picture(codec)?;
                    (
                        match codec {
                            nal::Codec::H264 => *b"avc1",
                            nal::Codec::Hevc => *b"hvc1",
                        },
                        video.sets.config(codec)?,
                        picture.width,
                        picture.height,
                        picture.aspect,
                        video.frame_ns.or(picture.frame_ns),
                    )
                }
                (None, Some(sequence)) => {
                    ensure!(
                        sequence.chroma_format == 1,
                        "Only 4:2:0 MPEG-2 video is decoded by VideoToolbox"
                    );
                    (
                        *b"mp4v",
                        sequence.config.clone(),
                        sequence.width,
                        sequence.height,
                        sequence.aspect,
                        video.frame_ns.or(sequence.frame_ns),
                    )
                }
                (None, None) => anyhow::bail!("Missing MPEG-2 sequence header"),
            };
        let video_entry = Video {
            codec,
            config,
            width: u16::try_from(width)?,
            height: u16::try_from(height)?,
            pixel_aspect,
            frame_ns,
            fields: video.fields,
        };
        let mut tracks = vec![Track {
            id: 1,
            kind: "video".into(),
            codec: Some(video.codec.name().into()),
            selected: true,
            width,
            height,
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
        let mut remux = Self {
            demux,
            codec: video.codec,
            sets: video.sets,
            annexb: video.annexb,
            video: video_entry,
            outputs: audio.iter().map(|_| None).collect(),
            streams: audio,
            routes,
            renditions: if served.len() > 1 { served } else { Vec::new() },
            precision: precision.max(1),
            duration,
            tracks,
            subtitles,
            scan,
            chapters,
            bitrate: size as f64 * 8. * NS as f64 / duration as f64,
            video_out: true,
            sound_end: None,
        };
        // The first track plays first: opening it checks it decodes.
        remux.output(0)?;
        Ok(remux)
    }

    pub fn duration(&self) -> f64 {
        self.sound_end.map_or(self.duration, |(_, end)| end) as f64 / NS as f64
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

    /// Whether the video is interlaced, for deinterlacing.
    pub fn interlaced(&self) -> bool {
        self.video.fields.is_some()
    }

    pub fn segments(&self) -> usize {
        self.sound_end
            .map_or(self.demux.cuts().len(), |(segments, _)| segments)
    }

    /// Segment starts after the first, and the end, in ns.
    pub fn timeline(&self) -> (Vec<i64>, i64) {
        let (segments, end) = self
            .sound_end
            .unwrap_or((self.demux.cuts().len(), self.duration));
        (self.demux.cuts()[1..segments].to_vec(), end)
    }

    /// Serves no video, for files whose video Flick decodes itself
    /// (`av_software_video`): AVPlayer decodes any video it gets, track
    /// off or not. The main playlist then carries the first audio stream
    /// alone, as an audio rendition does, and the HLS server's
    /// multivariant playlist points at the default rendition.
    pub fn without_video(&mut self) {
        self.video_out = false;
        // A recording's sound can stop before its picture, and AVPlayer
        // stalls where its sound runs out before the playlist ends, so the
        // playlists end where the sound does: segments without any are
        // left out, and the last ends with its last frame. Alternate
        // renditions share that timeline, as HLS has every rendition of a
        // group do; a broadcast's tracks end together.
        let cuts = self.demux.cuts().to_vec();
        let (segments, end) =
            sound_timeline(&cuts, self.duration, |number| self.sound_until(number));
        if (segments, end) != (cuts.len(), self.duration) {
            tracing::info!(
                segments,
                end_s = end as f64 / NS as f64,
                picture_s = self.duration as f64 / NS as f64,
                "The sound stops before the picture; playing to where it stops"
            );
            self.sound_end = Some((segments, end));
        }
    }

    /// Where the first audio stream's sound in segment `number` ends, in
    /// ns, read as the main part reads it: `Some(None)` when it has none,
    /// `None` when it can't be read.
    fn sound_until(&mut self, number: usize) -> Option<Option<i64>> {
        self.output(0).ok()?;
        let read = self.demux.read(number, true, Some(0)).ok()?;
        if let Some(Output::Copy { entry, .. }) = &self.outputs[0] {
            let rate = entry.rate;
            let (samples, last) = self.audio_samples(0, number, Some(read.audio)).ok()?;
            return Some(
                samples
                    .last()
                    .map(|sample| ns_of(sample.pts + i64::from(last), rate)),
            );
        }
        // Decoded sound's decoder only runs forward, so its packets stand
        // in; see `packets_end`. Their rate comes from the segment before
        // when this one has too few timed packets to measure it.
        let cuts = self.demux.cuts();
        let span = cuts[number]..cuts.get(number + 1).copied().unwrap_or(i64::MAX);
        let rate = packet_rate(&read.audio).or_else(|| {
            let previous = number.checked_sub(1)?;
            packet_rate(&self.demux.read(previous, true, Some(0)).ok()?.audio)
        });
        packets_end(&read.audio, span, rate)
    }

    pub fn has_video(&self) -> bool {
        self.video_out
    }

    /// Where each segment starts, in ns: its first keyframe's presentation
    /// time.
    pub fn cuts(&self) -> &[i64] {
        self.demux.cuts()
    }

    /// libavcodec's decoder for the video, with the sample entry's
    /// configuration as its extradata: `avcC`, or MPEG-2's sequence header.
    pub fn video_decoder(&self) -> Option<(&'static str, Vec<u8>)> {
        match self.codec {
            VideoCodec::H264 => Some(("h264", self.video.config.clone())),
            VideoCodec::Mpeg2 => Some(("mpeg2video", self.video.config.clone())),
            VideoCodec::Hevc => None,
        }
    }

    /// Segment `number`'s video as its fragment carries it, in decode
    /// order, each sample with its presentation time in ns: for Flick's own
    /// decoder, where VideoToolbox has no hardware one.
    pub fn video_frames(&mut self, number: usize) -> Result<Vec<(i64, Vec<u8>)>> {
        let cuts = self.demux.cuts();
        ensure!(number < cuts.len(), "No such segment");
        let start = cuts[number];
        let read = self.demux.read(number, true, None)?;
        Ok(self
            .video_samples(start, read.video)?
            .into_iter()
            .map(|sample| (ns_of(sample.pts, VIDEO_TIMESCALE), sample.data))
            .collect())
    }

    /// The audio tracks AVPlayer can switch between, when there are
    /// several.
    pub fn renditions(&self) -> Vec<Rendition> {
        self.renditions
            .iter()
            .map(|&index| Rendition {
                id: index as i64 + 1,
                language: self.streams[index].language.clone(),
                default: index == 0,
            })
            .collect()
    }

    /// Opens audio stream `index` for serving, once.
    fn output(&mut self, index: usize) -> Result<()> {
        if self.outputs[index].is_some() {
            return Ok(());
        }
        let route = self.routes[index]
            .clone()
            .context("The audio track can't be served")?;
        let stream = &self.streams[index];
        let output = match route {
            Route::Copy(framing, entry) => Output::Copy {
                latm: match (&stream.format, framing) {
                    (AudioFormat::Frames { first, .. }, Framing::Latm) => {
                        Some(frames::latm_config(first)?)
                    }
                    _ => None,
                },
                origin: ticks(stream.origin, entry.rate)?,
                framing,
                entry,
            },
            Route::Decode(framing, parameters) => {
                let mut cursor = Cursor::default();
                let transcoder = Transcoder::open(
                    parameters,
                    self.precision,
                    stream.origin,
                    &mut DemuxPackets {
                        demux: self.demux.as_mut(),
                        stream: index,
                        framing,
                        cursor: &mut cursor,
                    },
                )?;
                Output::Decode {
                    entry: super::audio::pcm_audio(transcoder.pcm(), CHUNK_FRAMES as u32, 0),
                    framing,
                    transcoder: Box::new(transcoder),
                    cursor,
                }
            }
        };
        self.outputs[index] = Some(output);
        Ok(())
    }

    /// The stream a part's audio comes from.
    fn audio_stream(&self, part: Part) -> Result<Option<usize>> {
        Ok(match part {
            Part::Main if self.renditions.is_empty() => Some(0),
            Part::Main => None,
            Part::Audio(rendition) => Some(
                *self
                    .renditions
                    .get(rendition)
                    .context("No such audio rendition")?,
            ),
        })
    }

    pub fn init(&mut self, part: Part) -> Result<Vec<u8>> {
        let audio = self.audio_stream(part)?;
        if let Some(index) = audio {
            self.output(index)?;
        }
        let entry = audio.and_then(|index| self.outputs[index].as_ref().map(Output::entry));
        let video = (part == Part::Main && self.video_out).then_some(&self.video);
        Ok(mp4::init_parts(video, entry.map(|entry| (entry, 0))))
    }

    pub fn fragment(&mut self, part: Part, number: usize) -> Result<Vec<u8>> {
        let cuts = self.demux.cuts();
        ensure!(number < cuts.len(), "No such segment");
        let start = cuts[number];
        let last = number + 1 == cuts.len();
        let end = cuts.get(number + 1).copied().unwrap_or(self.duration);
        let audio = self.audio_stream(part)?;
        if let Some(index) = audio {
            self.output(index)?;
        }
        let copied = audio
            .filter(|&index| matches!(self.outputs[index], Some(Output::Copy { .. })))
            .filter(|_| part == Part::Main);
        let sequence = u32::try_from(number + 1)?;
        let with_video = part == Part::Main && self.video_out;
        // Without video too, the main part reads the segment as it would
        // with it: a transport stream's sound read on its own came out
        // 0.64 s late on a DVB-T recording with LATM.
        let mut read = if part == Part::Main {
            self.demux.read(number, true, copied)?
        } else {
            Read::default()
        };
        let video = if with_video {
            Some(self.video_samples(start, std::mem::take(&mut read.video))?)
        } else {
            None
        };
        let samples = match audio {
            Some(index) => Some(self.audio_samples(
                index,
                number,
                copied.map(|_| std::mem::take(&mut read.audio)),
            )?),
            None => None,
        };
        let audio_start = match audio {
            Some(index) => Some(ticks(
                start,
                self.outputs[index]
                    .as_ref()
                    .context("Audio is open")?
                    .entry()
                    .rate,
            )?),
            None => None,
        };
        let video_end = ticks(if last { self.duration } else { end }, VIDEO_TIMESCALE)?;
        mp4::fragment_parts(
            sequence,
            video.as_deref().map(|video| (video, video_end)),
            samples.as_ref().map(|(samples, last)| AudioRun {
                samples,
                last: *last,
                seek_preroll: None,
                start: audio_start.filter(|_| !with_video),
            }),
        )
    }

    fn video_samples(&self, start: i64, units: Vec<Unit>) -> Result<Vec<Sample>> {
        let mut video = Vec::with_capacity(units.len());
        let mut keyed = false;
        for unit in units {
            let Stamp::Frame(pts) = unit.stamp else {
                anyhow::bail!("Video unit without a presentation time");
            };
            // Pictures before the cut in presentation order may reference
            // the previous segment (open GOPs, HEVC RASL).
            if pts < start || (!keyed && !unit.key) {
                continue;
            }
            keyed = true;
            let data = match self.codec.nal() {
                Some(codec) => nal::sample(codec, &self.sets, &unit.data, self.annexb)?,
                // MPEG-2 pictures go in as they are, with their headers.
                None => unit.data,
            };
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
        Ok(video)
    }

    /// Segment `number` of audio stream `index`, with the last sample's
    /// duration. Copied audio comes from `units` when the video's read
    /// brought them.
    fn audio_samples(
        &mut self,
        index: usize,
        number: usize,
        units: Option<Vec<Unit>>,
    ) -> Result<(Vec<Sample>, u32)> {
        let Self {
            demux,
            outputs,
            duration,
            ..
        } = self;
        let cuts = demux.cuts();
        let start = cuts[number];
        let last = number + 1 == cuts.len();
        let end = cuts.get(number + 1).copied().unwrap_or(*duration);
        match outputs[index].as_mut().context("Audio is open")? {
            Output::Copy {
                framing,
                entry,
                latm,
                origin,
            } => {
                let units = match units {
                    Some(units) => units,
                    None => demux.read(number, false, Some(index))?.audio,
                };
                // The first segment takes the sound from the start of the
                // file.
                let (low, high) = (
                    if number == 0 { 0 } else { start },
                    if last { i64::MAX } else { end },
                );
                let samples = audio_frames(*framing, entry, units, *origin, latm.clone())?
                    .into_iter()
                    .filter(|(ns, _)| (low..high).contains(ns))
                    .map(|(_, sample)| sample)
                    .collect();
                Ok((samples, entry.samples))
            }
            Output::Decode {
                framing,
                transcoder,
                cursor,
                ..
            } => {
                // Decoded audio starts with the video, even in the first
                // segment: AVFoundation starts each track at its own
                // first time, so tracks that start apart would play apart.
                let rate = transcoder.pcm().rate;
                let chunks = transcoder.range(
                    audio_transcode::ticks(start, rate),
                    (!last).then(|| audio_transcode::ticks(end, rate)),
                    &mut DemuxPackets {
                        demux: demux.as_mut(),
                        stream: index,
                        framing: *framing,
                        cursor,
                    },
                )?;
                let last = chunks.last().map_or(CHUNK_FRAMES, |chunk| chunk.frames);
                Ok((
                    chunks
                        .into_iter()
                        .map(|chunk| Sample {
                            data: chunk.data,
                            pts: chunk.pts,
                            key: true,
                        })
                        .collect(),
                    u32::try_from(last)?,
                ))
            }
        }
    }
}

/// Where a decoding run reads: the next segment, packets split from those
/// read, the last packet (held until the next shows nothing continues it),
/// and the start of a frame the last segment cut off.
#[derive(Default)]
struct Cursor {
    segment: usize,
    buffered: VecDeque<Packet>,
    pending: Option<Packet>,
    tail: Vec<u8>,
    /// Where each unit in `tail` starts, with its stamp.
    tail_marks: Vec<(usize, Stamp)>,
    /// Whether reading starts afresh, where frames must be found first.
    fresh: bool,
}

impl Cursor {
    fn restart(&mut self, segment: usize) {
        *self = Self {
            segment,
            fresh: true,
            ..Self::default()
        };
    }

    /// Hands out `packet` after the one before, or joins it to that one
    /// when it continues it.
    fn push(&mut self, framing: Option<Framing>, packet: Packet) {
        if let Some(framing) = framing
            && let Some(pending) = &mut self.pending
            && frames::continues(framing, &pending.data, &packet.data)
        {
            pending.data.extend_from_slice(&packet.data);
            return;
        }
        if let Some(done) = self.pending.replace(packet) {
            self.buffered.push_back(done);
        }
    }

    /// Splits a segment's units into packets: one per unit without a
    /// framing, else whole frames, timed as [`audio_frames`] times them.
    fn split(&mut self, framing: Option<Framing>, units: Vec<Unit>) {
        let Some(framing) = framing else {
            for unit in units.into_iter().filter(|unit| !unit.data.is_empty()) {
                let pts = unit.stamp.start();
                self.push(
                    None,
                    Packet {
                        pts,
                        data: unit.data,
                        discard: 0,
                    },
                );
            }
            return;
        };
        let mut data = std::mem::take(&mut self.tail);
        let mut marks = std::mem::take(&mut self.tail_marks);
        for unit in units {
            marks.push((data.len(), unit.stamp));
            data.extend_from_slice(&unit.data);
        }
        if marks.is_empty() {
            return;
        }
        let resync = |from: usize| {
            from + frames::resync(framing, &data[from..]).unwrap_or(data.len() - from)
        };
        let mut at = if std::mem::take(&mut self.fresh) {
            resync(0)
        } else {
            0
        };
        let mut last_unit = usize::MAX;
        let time = |unit: usize, at: usize| match marks[unit].1 {
            Stamp::Byte(ns, per_byte) => Some(Stamp::Byte(
                ns + ((at - marks[unit].0) as f64 * per_byte).round() as i64,
                per_byte,
            )),
            stamp => Some(stamp),
        };
        while at < data.len() {
            let frame = match frames::frame(framing, &data[at..]) {
                Ok(frame) => frame,
                // A header cut off: the rest comes with the next segment.
                Err(_) if data.len() - at < 16 => break,
                Err(_) => {
                    at = resync(at + 1);
                    continue;
                }
            };
            if at + frame.len > data.len() {
                break;
            }
            // A dependent substream whose frame came before the start.
            if self.pending.is_none()
                && self.buffered.is_empty()
                && framing == Framing::Dolby
                && frames::is_dependent(&data[at..])
            {
                at += frame.len;
                continue;
            }
            let unit = marks.partition_point(|(start, _)| *start <= at) - 1;
            let pts = match time(unit, at) {
                Some(Stamp::Frame(ns)) if unit != last_unit => Some(ns),
                Some(Stamp::Byte(ns, _)) => Some(ns),
                _ => None,
            };
            last_unit = unit;
            self.push(
                Some(framing),
                Packet {
                    pts,
                    data: data[at..at + frame.len].to_vec(),
                    discard: 0,
                },
            );
            at += frame.len;
        }
        if at < data.len() {
            let unit = marks.partition_point(|(start, _)| *start <= at) - 1;
            let first = match time(unit, at) {
                Some(Stamp::Frame(ns)) if unit != last_unit => Stamp::Frame(ns),
                Some(Stamp::Byte(ns, per_byte)) => Stamp::Byte(ns, per_byte),
                _ => Stamp::Follows,
            };
            self.tail_marks = std::iter::once((0, first))
                .chain(
                    marks[unit + 1..]
                        .iter()
                        .map(|&(start, stamp)| (start - at, stamp)),
                )
                .collect();
            self.tail = data[at..].to_vec();
        }
    }
}

/// The units of a segment that are its own: those that start at or after
/// its cut (all of the first segment's), so that consecutive segments
/// read for decoding neither repeat nor miss a unit.
fn own_units(units: Vec<Unit>, from: Option<i64>) -> Vec<Unit> {
    let Some(from) = from else {
        return units;
    };
    let mut keep = false;
    units
        .into_iter()
        .filter(|unit| {
            if let Some(start) = unit.stamp.start() {
                keep = start >= from;
            }
            keep
        })
        .collect()
}

/// One audio stream's packets for the transcoder, read a segment at a
/// time from the demuxer.
struct DemuxPackets<'a> {
    demux: &'a mut dyn Demux,
    stream: usize,
    framing: Option<Framing>,
    cursor: &'a mut Cursor,
}

impl Packets for DemuxPackets<'_> {
    fn seek(&mut self, ns: i64) -> Result<()> {
        let segment = self.demux.cuts().partition_point(|&cut| cut <= ns);
        self.cursor.restart(segment.saturating_sub(1));
        Ok(())
    }

    fn next(&mut self) -> Result<Option<Packet>> {
        loop {
            if let Some(packet) = self.cursor.buffered.pop_front() {
                return Ok(Some(packet));
            }
            let number = self.cursor.segment;
            let cuts = self.demux.cuts();
            if number >= cuts.len() {
                return Ok(self.cursor.pending.take());
            }
            let from = (number > 0).then(|| cuts[number]);
            self.cursor.segment += 1;
            let units = self.demux.read(number, false, Some(self.stream))?.audio;
            self.cursor.split(self.framing, own_units(units, from));
        }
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
        if framing == Framing::Dolby && frames::is_dependent(&payload) {
            anyhow::bail!("E-AC-3 dependent substreams are decoded, not copied");
        }
        if let Some(ns) = ns {
            time = Some(push(ns, payload, frame.samples)?);
        }
    }
    Ok(out)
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

/// The segments to serve and where the last ends, in ns, when the sound
/// may stop before the picture: segments that `sound_until` finds silent
/// are left out from the end, and the last kept ends where its sound does.
/// An answer of `None` (can't tell) keeps that segment whole.
fn sound_timeline(
    cuts: &[i64],
    duration: i64,
    mut sound_until: impl FnMut(usize) -> Option<Option<i64>>,
) -> (usize, i64) {
    let (mut segments, mut end) = (cuts.len(), duration);
    while segments > 0 {
        match sound_until(segments - 1) {
            Some(None) if segments > 1 => {
                segments -= 1;
                end = cuts[segments];
            }
            Some(Some(until)) => {
                if until < end - NS / 10 {
                    end = until.max(cuts[segments - 1] + 1);
                }
                break;
            }
            _ => break,
        }
    }
    (segments, end)
}

/// Where a segment's sound ends, in ns, from its audio packets alone, for
/// sound whose decoder only runs forward: `Some(None)` when none of it
/// plays in `span`, `None` when the packets can't tell. Packets without a
/// time of their own (a PES without a PTS) continue the last timed one,
/// and last as long as their bytes take at `rate`, in ns per byte (see
/// `packet_rate`); without it their length is unknown. With no packets
/// after the last timed one and no rate, its start is the end, leaving out
/// at most that packet.
fn packets_end(
    units: &[Unit],
    span: std::ops::Range<i64>,
    rate: Option<f64>,
) -> Option<Option<i64>> {
    if units.is_empty() {
        return Some(None);
    }
    // The last timed packet's start, where its bytes begin, and whether
    // untimed packets follow it.
    let mut offset = 0;
    let mut last = None;
    let mut followed = false;
    for unit in units {
        match unit.stamp {
            Stamp::Frame(ns) | Stamp::Byte(ns, _) => {
                last = Some((offset, ns));
                followed = false;
            }
            Stamp::Follows => followed = true,
        }
        offset += unit.data.len();
    }
    let (last_offset, last) = last?;
    let (end, sounding) = match rate {
        Some(per_byte) => {
            let end = last + ((offset - last_offset) as f64 * per_byte) as i64;
            (end, end > span.start)
        }
        // Untimed packets of unknown length: can't tell where it ends.
        None if followed => return None,
        // A packet starting at the cut still sounds in the segment.
        None => (last, last >= span.start),
    };
    Some(sounding.then_some(end))
}

/// A stream's rate in ns per byte, from its packets: the constant rate of
/// byte-timed ones, or the time between the first and last timed packets
/// over the bytes between them.
fn packet_rate(units: &[Unit]) -> Option<f64> {
    let (mut offset, mut first, mut last) = (0, None, None);
    for unit in units {
        match unit.stamp {
            Stamp::Byte(_, per_byte) => return Some(per_byte),
            Stamp::Frame(ns) => {
                first.get_or_insert((offset, ns));
                last = Some((offset, ns));
            }
            Stamp::Follows => {}
        }
        offset += unit.data.len();
    }
    let ((first_offset, first), (last_offset, last)) = (first?, last?);
    (last_offset > first_offset && last > first)
        .then(|| (last - first) as f64 / (last_offset - first_offset) as f64)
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

    fn stream(format: AudioFormat, codec: &str, decoder: Option<&'static str>) -> AudioStream {
        AudioStream {
            format,
            decoder: decoder.map(|decoder| Parameters {
                decoder,
                rate: 48000,
                channels: 6,
                ..Parameters::default()
            }),
            codec: codec.into(),
            language: String::new(),
            title: String::new(),
            origin: 0,
        }
    }

    fn frames_of(framing: Framing, first: Vec<u8>) -> AudioFormat {
        AudioFormat::Frames {
            framing,
            first,
            config: None,
        }
    }

    /// A DTS core frame of `len` bytes (512 samples at 48 kHz) whose bytes
    /// after the header are `fill`.
    fn dts_core(len: usize, fill: u8) -> Vec<u8> {
        let size = len - 1;
        let mut frame = vec![
            0x7f,
            0xfe,
            0x80,
            0x01,
            0xfc,
            0x3c | (size >> 12) as u8,
            (size >> 4) as u8,
            ((size & 15) << 4) as u8 | 0x02,
            0x74,
        ];
        frame.resize(len, fill);
        frame
    }

    /// A DTS-HD extension substream of `len` bytes.
    fn dts_hd(len: usize, fill: u8) -> Vec<u8> {
        let size = len - 1;
        let mut frame = vec![
            0x64,
            0x58,
            0x20,
            0x25,
            0,
            0x01,
            0xe0 | (size >> 11) as u8,
            (size >> 3) as u8,
            ((size & 7) << 5) as u8,
        ];
        frame.resize(len, fill);
        frame
    }

    #[test]
    fn each_codec_is_copied_decoded_or_left_to_libmpv() {
        let copy = |stream: &AudioStream| matches!(route(stream), Some(Route::Copy(..)));
        let decode = |stream: &AudioStream, want: Option<Framing>, name: &str| {
            matches!(route(stream), Some(Route::Decode(framing, parameters))
                if framing == want && parameters.decoder == name)
        };
        // AVPlayer's own codecs pass through, decoder or not.
        let aac = stream(frames_of(Framing::Adts, adts(0)), "aac", Some("aac"));
        assert!(copy(&aac));
        let mut ac3 = vec![0x0b, 0x77, 0, 0, 30, 8 << 3, 0, 0];
        ac3.resize(1792, 0);
        assert!(copy(&stream(
            frames_of(Framing::Dolby, ac3.clone()),
            "ac3",
            Some("eac3")
        )));
        // DTS (with or without DTS-HD) and TrueHD are decoded from frames.
        let dts = [dts_core(1006, 0), dts_hd(400, 0)].concat();
        assert!(decode(
            &stream(frames_of(Framing::Dts, dts), "dts", Some("dca")),
            Some(Framing::Dts),
            "dca"
        ));
        let mut thd = vec![0x50, 0x20, 0, 0, 0xf8, 0x72, 0x6f, 0xba, 0, 0];
        thd.resize(64, 0);
        assert!(decode(
            &stream(frames_of(Framing::TrueHd, thd), "truehd", Some("truehd")),
            Some(Framing::TrueHd),
            "truehd"
        ));
        // E-AC-3 7.1: the dependent substream is decoded with its frame.
        let mut dependent = vec![0x0b, 0x77, 0x41, 0x7f, 0x30, 16 << 3];
        dependent.resize(768, 0);
        assert!(decode(
            &stream(
                frames_of(Framing::Dolby, [ac3, dependent].concat()),
                "eac3",
                Some("eac3")
            ),
            Some(Framing::Dolby),
            "eac3"
        ));
        // Blu-ray LPCM: one packet per PES.
        assert!(decode(
            &stream(AudioFormat::Units, "pcm_bluray", Some("pcm_bluray")),
            None,
            "pcm_bluray"
        ));
        // Raw AAC that can't be copied goes one packet per unit.
        let raw = AudioFormat::Frames {
            framing: Framing::Raw,
            first: vec![1, 2, 3],
            config: Some(vec![0xf8, 0]),
        };
        assert!(decode(&stream(raw, "aac", Some("aac")), None, "aac"));
        // Without a decoder, or a format, it stays with libmpv.
        assert!(
            route(&stream(
                frames_of(Framing::Dts, dts_core(1006, 0)),
                "dts",
                None
            ))
            .is_none()
        );
        assert!(route(&stream(AudioFormat::Other, "ac4", Some("ac4"))).is_none());
    }

    fn unit(data: Vec<u8>, stamp: Stamp) -> Unit {
        Unit {
            data,
            stamp,
            key: true,
        }
    }

    fn drain(cursor: &mut Cursor) -> Vec<Packet> {
        let mut out: Vec<Packet> = cursor.buffered.drain(..).collect();
        out.extend(cursor.pending.take());
        out
    }

    #[test]
    fn dts_frames_split_across_units_and_keep_their_substreams() {
        let mut cursor = Cursor {
            fresh: true,
            ..Cursor::default()
        };
        let first = [dts_core(1006, 1), dts_hd(400, 2)].concat();
        let second = [dts_core(1006, 3), dts_hd(400, 4)].concat();
        let third = [dts_core(1006, 5), dts_hd(400, 6)].concat();
        // A unit that starts mid-frame, then a frame cut across units and
        // across segments.
        let mut units = vec![
            unit([&[9; 7][..], &first].concat(), Stamp::Frame(1_000_000)),
            unit(second[..700].to_vec(), Stamp::Frame(11_666_667)),
        ];
        cursor.split(Some(Framing::Dts), std::mem::take(&mut units));
        cursor.split(
            Some(Framing::Dts),
            vec![
                unit(second[700..].to_vec(), Stamp::Follows),
                unit(third.clone(), Stamp::Frame(22_333_333)),
            ],
        );
        let packets = drain(&mut cursor);
        assert_eq!(packets.len(), 3);
        assert_eq!(packets[0].data, first);
        assert_eq!(packets[1].data, second);
        assert_eq!(packets[2].data, third);
        assert_eq!(
            packets.iter().map(|p| p.pts).collect::<Vec<_>>(),
            [Some(1_000_000), Some(11_666_667), Some(22_333_333)]
        );
    }

    #[test]
    fn eac3_dependent_frames_join_their_independent_frame() {
        let frame = |kind: u8, fill: u8| {
            let mut frame = vec![0x0b, 0x77, (kind << 6) | 0x01, 0x7f, 0x30, 16 << 3];
            frame.resize(768, fill);
            frame
        };
        let mut cursor = Cursor {
            fresh: true,
            ..Cursor::default()
        };
        // A run that starts on a dependent frame leaves it out.
        let data = [
            frame(1, 0),
            frame(0, 1),
            frame(1, 2),
            frame(0, 3),
            frame(1, 4),
        ]
        .concat();
        cursor.split(Some(Framing::Dolby), vec![unit(data, Stamp::Frame(0))]);
        let packets = drain(&mut cursor);
        assert_eq!(packets.len(), 2);
        assert_eq!(packets[0].data, [frame(0, 1), frame(1, 2)].concat());
        assert_eq!(packets[1].data, [frame(0, 3), frame(1, 4)].concat());
        assert_eq!(packets[0].pts, Some(0));
        assert_eq!(packets[1].pts, None, "follows the first");
    }

    #[test]
    fn units_become_packets_and_byte_times_follow_the_bytes() {
        let mut cursor = Cursor::default();
        cursor.split(
            None,
            vec![
                unit(vec![1; 10], Stamp::Frame(5)),
                unit(Vec::new(), Stamp::Frame(6)),
                unit(vec![2; 10], Stamp::Follows),
            ],
        );
        let packets = drain(&mut cursor);
        assert_eq!(
            packets
                .iter()
                .map(|p| (p.pts, p.data[0]))
                .collect::<Vec<_>>(),
            [(Some(5), 1), (None, 2)]
        );
        // DTS in AVI at a constant rate: each frame's time from its byte.
        let mut cursor = Cursor {
            fresh: true,
            ..Cursor::default()
        };
        let frames = [dts_core(1000, 1), dts_core(1000, 2)].concat();
        cursor.split(
            Some(Framing::Dts),
            vec![unit([&[0; 500][..], &frames].concat(), Stamp::Byte(7, 10.))],
        );
        let times: Vec<_> = drain(&mut cursor).iter().map(|p| p.pts).collect();
        assert_eq!(times, [Some(5007), Some(15007)]);
    }

    #[test]
    fn segments_own_the_units_that_start_in_them() {
        let units = [
            unit(vec![1], Stamp::Frame(90)),
            unit(vec![2], Stamp::Follows),
            unit(vec![3], Stamp::Frame(100)),
            unit(vec![4], Stamp::Follows),
            unit(vec![5], Stamp::Byte(120, 1.)),
        ];
        let kept = |from| {
            own_units(
                units
                    .iter()
                    .map(|u| unit(u.data.clone(), u.stamp))
                    .collect(),
                from,
            )
            .iter()
            .map(|u| u.data[0])
            .collect::<Vec<_>>()
        };
        assert_eq!(kept(Some(100)), [3, 4, 5]);
        assert_eq!(kept(None), [1, 2, 3, 4, 5]);
        assert_eq!(kept(Some(121)), Vec::<u8>::new());
    }

    #[test]
    fn decoded_sound_ends_after_its_untimed_packets() {
        let unit = |stamp, bytes: usize| Unit {
            data: vec![0; bytes],
            stamp,
            key: true,
        };
        let ms = |ms: i64| ms * 1_000_000;
        // 1 KB a packet, 10 ms apart: two untimed packets after the last
        // timed one carry the sound 30 ms past its start.
        let units = [
            unit(Stamp::Frame(ms(4000)), 1000),
            unit(Stamp::Frame(ms(4010)), 1000),
            unit(Stamp::Follows, 1000),
            unit(Stamp::Follows, 1000),
        ];
        assert_eq!(
            packets_end(&units, ms(4000)..ms(8000), packet_rate(&units)),
            Some(Some(ms(4040)))
        );
        // Sound that stopped before the segment.
        assert_eq!(
            packets_end(&units, ms(4100)..ms(8000), packet_rate(&units)),
            Some(None)
        );
        // No packets at all: no sound.
        assert_eq!(packets_end(&[], ms(0)..ms(4000), None), Some(None));
        // Only untimed packets: can't tell.
        assert_eq!(
            packets_end(&[unit(Stamp::Follows, 1000)], ms(0)..ms(4000), None),
            None
        );
        // One timed packet at the cut, untimed ones after it, and no rate:
        // can't tell, rather than silent.
        let at_cut = [
            unit(Stamp::Frame(ms(4000)), 1000),
            unit(Stamp::Follows, 1000),
            unit(Stamp::Follows, 1000),
        ];
        assert_eq!(packets_end(&at_cut, ms(4000)..ms(8000), None), None);
        // One timed packet at the cut and nothing after: it sounds there.
        assert_eq!(
            packets_end(&at_cut[..1], ms(4000)..ms(8000), None),
            Some(Some(ms(4000)))
        );
        // The same with the rate measured in the segment before (1 ms a
        // byte): the untimed packets run on 3 s past the cut.
        assert_eq!(
            packets_end(&at_cut, ms(4000)..ms(8000), Some(1e6)),
            Some(Some(ms(7000)))
        );
        // Constant-rate AVI: to the end of the last packet's bytes.
        let avi = [unit(Stamp::Byte(ms(6000), 10_000.), 1000)];
        assert_eq!(
            packets_end(&avi, ms(4000)..ms(8000), packet_rate(&avi)),
            Some(Some(ms(6010)))
        );
    }

    #[test]
    fn playlists_keep_segments_whose_sound_end_is_unknown() {
        let unit = |stamp, bytes: usize| Unit {
            data: vec![0; bytes],
            stamp,
            key: true,
        };
        let s = |seconds: i64| seconds * NS;
        let cuts = [0, s(4), s(8)];
        let ends = |segments: [Vec<Unit>; 3]| {
            sound_timeline(&cuts, s(12), |number| {
                let span = cuts[number]..cuts.get(number + 1).copied().unwrap_or(i64::MAX);
                packets_end(&segments[number], span, packet_rate(&segments[number]))
            })
        };
        let sounding = || {
            vec![
                unit(Stamp::Frame(s(4)), 1000),
                unit(Stamp::Frame(s(5)), 1000),
            ]
        };
        // The last segment starts with a timed packet at its cut and goes
        // on untimed: kept whole, not dropped as silent.
        assert_eq!(
            ends([
                sounding(),
                sounding(),
                vec![
                    unit(Stamp::Frame(s(8)), 1000),
                    unit(Stamp::Follows, 1000),
                    unit(Stamp::Follows, 1000),
                ],
            ]),
            (3, s(12))
        );
        // Silent last segment: left out, and the one before ends with its
        // sound (two 1000-byte packets 1 s apart: 6 s).
        assert_eq!(ends([sounding(), sounding(), Vec::new()]), (2, s(6)));
    }

    #[test]
    fn ticks_turn_back_into_ns_past_a_day() {
        // 30 hours at 90 kHz: 9.72 billion ticks, whose ns overflow 64 bits
        // if multiplied first.
        let ticks = 30 * 3600 * 90_000;
        assert_eq!(ns_of(ticks, VIDEO_TIMESCALE), 30 * 3600 * NS);
        assert_eq!(ns_of(1, VIDEO_TIMESCALE), 11_111);
        assert_eq!(ns_of(-1, 48_000), -20_833);
        for ns in [0, 33_366_667, 30 * 3600 * NS + 40_000_000] {
            let back = ns_of(mp4::ticks(ns, VIDEO_TIMESCALE).unwrap(), VIDEO_TIMESCALE);
            assert!((back - ns).abs() < 6_000, "{ns} came back as {back}");
        }
    }
}
