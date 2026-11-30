//! The ISO BMFF boxes needed by an fMP4 HLS VOD. Media is copied verbatim.

use anyhow::{Context, Result, ensure};
use std::collections::HashMap;

pub const VIDEO_TIMESCALE: u32 = 90_000;

pub struct Video {
    pub codec: [u8; 4],
    pub config: Vec<u8>,
    pub width: u16,
    pub height: u16,
    pub pixel_aspect: Option<(u32, u32)>,
    pub frame_ns: Option<u64>,
    /// Interlaced: whether the top field comes first.
    pub fields: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct Audio {
    pub codec: [u8; 4],
    pub config: Vec<u8>,
    pub channels: u16,
    pub rate: u32,
    pub samples: u32,
    pub seek_preroll: Option<u32>,
    pub delay: i64,
}

pub struct Sample {
    pub data: Vec<u8>,
    pub pts: i64,
    pub key: bool,
}

#[derive(Debug, PartialEq)]
struct Timing {
    duration: u32,
    composition: i32,
}

pub fn ticks(ns: i64, rate: u32) -> Result<i64> {
    let scaled = i128::from(ns) * i128::from(rate);
    Ok(i64::try_from(
        (scaled + scaled.signum() * 500_000_000) / 1_000_000_000,
    )?)
}

/// `ticks` back to ns, rounded, in 128 bits: 90 kHz ticks times 10⁹ would
/// overflow 64 bits past 28.5 hours.
pub fn ns_of(ticks: i64, rate: u32) -> i64 {
    let rate = i128::from(rate.max(1));
    let scaled = i128::from(ticks) * 1_000_000_000;
    i64::try_from((scaled + scaled.signum() * (rate / 2)) / rate).unwrap_or(i64::MAX)
}

/// Assign presentation time slots to samples in decode order. The next
/// fragment's first slot independently supplies the end of this fragment.
/// Reordered pictures retain their PTS through signed composition offsets.
fn video_timing(pts: impl IntoIterator<Item = i64>, end: i64) -> Result<(u64, Vec<Timing>)> {
    let pts: Vec<_> = pts.into_iter().collect();
    let mut dts = pts.clone();
    dts.sort_unstable();
    let base = u64::try_from(*dts.first().context("Fragment contains no video")?)?;
    dts.push(end);
    let timing = pts
        .into_iter()
        .zip(dts.windows(2))
        .map(|(pts, dts)| {
            ensure!(dts[0] < dts[1], "Video timestamps do not advance");
            Ok(Timing {
                duration: u32::try_from(dts[1] - dts[0])?,
                composition: i32::try_from(pts - dts[0])?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((base, timing))
}

#[derive(Default)]
struct Boxes(Vec<u8>);

impl Boxes {
    fn bytes(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn zero(&mut self, len: usize) {
        self.0.resize(self.0.len() + len, 0);
    }

    fn u16(&mut self, n: u16) {
        self.bytes(&n.to_be_bytes());
    }

    fn u32(&mut self, n: u32) {
        self.bytes(&n.to_be_bytes());
    }

    fn u64(&mut self, n: u64) {
        self.bytes(&n.to_be_bytes());
    }

    fn patch_u32(&mut self, offset: usize, value: u32) {
        self.0[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn atom(&mut self, kind: &[u8; 4], write: impl FnOnce(&mut Self)) {
        let start = self.0.len();
        self.zero(4);
        self.bytes(kind);
        write(self);
        self.patch_u32(start, (self.0.len() - start) as u32);
    }

    fn full(&mut self, kind: &[u8; 4], version: u8, flags: u32, write: impl FnOnce(&mut Self)) {
        self.atom(kind, |b| {
            b.u32(u32::from(version) << 24 | flags);
            write(b);
        });
    }

    fn matrix(&mut self) {
        for item in [1 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30] {
            self.u32(item);
        }
    }
}

/// The initialization segment for video and audio in one stream.
#[cfg(test)]
pub fn init(video: &Video, audio: &Audio, audio_start: i64) -> Vec<u8> {
    init_parts(Some(video), Some((audio, audio_start)))
}

/// The initialization segment for a stream of video or of audio alone,
/// or both: track 1 is the video and track 2 the audio, in either case.
pub fn init_parts(video: Option<&Video>, audio: Option<(&Audio, i64)>) -> Vec<u8> {
    let opus = audio.is_some_and(|(audio, _)| audio.codec == *b"Opus");
    let timescale = match audio {
        Some((audio, _)) if opus => audio.rate,
        _ => 1000,
    };
    let trim = audio.filter(|_| opus).map(|(audio, start)| {
        let pre_skip = u16::from_be_bytes([audio.config[2], audio.config[3]]);
        start as u64 + u64::from(pre_skip)
    });
    let mut b = Boxes::default();
    b.atom(b"ftyp", |b| b.bytes(b"iso6\0\0\0\0iso6mp41"));
    b.atom(b"moov", |b| {
        b.full(b"mvhd", 0, 0, |b| {
            b.zero(8);
            b.u32(timescale);
            b.u32(0);
            b.u32(1 << 16);
            b.u16(1 << 8);
            b.zero(10);
            b.matrix();
            b.zero(24);
            b.u32(3);
        });
        if let Some(video) = video {
            track(b, 1, VIDEO_TIMESCALE, Some(video), None, |b| {
                video_entry(b, video)
            });
        }
        if let Some((audio, _)) = audio {
            track(b, 2, audio.rate, None, trim, |b| audio_entry(b, audio));
        }
        b.atom(b"mvex", |b| {
            let ids = [video.map(|_| 1), audio.map(|_| 2)];
            for id in ids.into_iter().flatten() {
                b.full(b"trex", 0, 0, |b| {
                    b.u32(id);
                    b.u32(1);
                    b.zero(12);
                });
            }
        });
    });
    b.0
}

fn track(
    b: &mut Boxes,
    id: u32,
    timescale: u32,
    video: Option<&Video>,
    trim: Option<u64>,
    entry: impl FnOnce(&mut Boxes),
) {
    b.atom(b"trak", |b| {
        b.full(b"tkhd", 0, 7, |b| {
            b.zero(8);
            b.u32(id);
            b.zero(20);
            b.u16(if video.is_some() { 0 } else { 1 << 8 });
            b.zero(2);
            b.matrix();
            b.u32(video.map_or(0, |v| u32::from(v.width) << 16));
            b.u32(video.map_or(0, |v| u32::from(v.height) << 16));
        });
        if let Some(trim) = trim.filter(|&trim| trim != 0) {
            // Keep the audio and video on the same timeline while clipping
            // the Opus priming samples. Zero duration extends to the end.
            b.atom(b"edts", |b| {
                b.full(b"elst", 1, 0, |b| {
                    b.u32(2);
                    b.u64(trim);
                    b.u64(u64::MAX); // empty edit
                    b.u32(1 << 16);
                    b.u64(0);
                    b.u64(trim);
                    b.u32(1 << 16);
                });
            });
        }
        b.atom(b"mdia", |b| {
            b.full(b"mdhd", 0, 0, |b| {
                b.zero(8);
                b.u32(timescale);
                b.u32(0);
                b.u16(0x55c4); // und
                b.zero(2);
            });
            b.full(b"hdlr", 0, 0, |b| {
                b.zero(4);
                b.bytes(if video.is_some() { b"vide" } else { b"soun" });
                b.zero(13);
            });
            b.atom(b"minf", |b| {
                if video.is_some() {
                    b.full(b"vmhd", 0, 1, |b| b.zero(8));
                } else {
                    b.full(b"smhd", 0, 0, |b| b.zero(4));
                }
                b.atom(b"dinf", |b| {
                    b.full(b"dref", 0, 0, |b| {
                        b.u32(1);
                        b.full(b"url ", 0, 1, |_| {});
                    });
                });
                b.atom(b"stbl", |b| {
                    b.full(b"stsd", 0, 0, |b| {
                        b.u32(1);
                        entry(b);
                    });
                    for kind in [b"stts", b"stsc", b"stco"] {
                        b.full(kind, 0, 0, |b| b.u32(0));
                    }
                    b.full(b"stsz", 0, 0, |b| b.zero(8));
                });
            });
        });
    });
}

fn video_entry(b: &mut Boxes, video: &Video) {
    b.atom(&video.codec, |b| {
        b.zero(6);
        b.u16(1);
        b.zero(16);
        b.u16(video.width);
        b.u16(video.height);
        b.u32(72 << 16);
        b.u32(72 << 16);
        b.zero(4);
        b.u16(1);
        b.zero(32);
        b.u16(24);
        b.u16(0xffff);
        match &video.codec {
            b"hvc1" => b.atom(b"hvcC", |b| b.bytes(&video.config)),
            b"avc1" => b.atom(b"avcC", |b| b.bytes(&video.config)),
            b"av01" => b.atom(b"av1C", |b| b.bytes(&video.config)),
            b"vp09" => b.full(b"vpcC", 1, 0, |b| b.bytes(&video.config)),
            // MPEG-2 video (Main profile, as FFmpeg tags any MPEG-2) with
            // the sequence header and its extensions.
            b"mp4v" => b.full(b"esds", 0, 0, |b| {
                b.descriptor(3, |b| {
                    b.u16(1);
                    b.zero(1);
                    b.descriptor(4, |b| {
                        b.bytes(&[0x61, 0x11]);
                        b.zero(11);
                        b.descriptor(5, |b| b.bytes(&video.config));
                    });
                    b.descriptor(6, |b| b.bytes(&[2]));
                });
            }),
            _ => unreachable!(),
        }
        // Two fields, in time order: CoreMedia's TemporalTopFirst (1) or
        // TemporalBottomFirst (6), as FFmpeg writes them.
        if let Some(top_first) = video.fields {
            b.atom(b"fiel", |b| b.bytes(&[2, if top_first { 1 } else { 6 }]));
        }
        if let Some((horizontal, vertical)) = video.pixel_aspect {
            b.atom(b"pasp", |b| {
                b.u32(horizontal);
                b.u32(vertical);
            });
        }
    });
}

fn audio_entry(b: &mut Boxes, audio: &Audio) {
    let pcm = matches!(&audio.codec, b"ipcm" | b"fpcm");
    // Lossless codecs carry their own rate; above 16.16 range FFmpeg
    // writes 48 kHz in the entry, and PCM's comes in an srat box.
    let wide =
        audio.rate > u32::from(u16::MAX) && (pcm || matches!(&audio.codec, b"fLaC" | b"alac"));
    b.atom(&audio.codec, |b| {
        b.zero(6);
        b.u16(1);
        b.u16(u16::from(pcm && wide)); // AudioSampleEntryV1 for srat
        b.zero(6);
        b.u16(audio.channels);
        b.u16(16);
        b.zero(4);
        // mdhd and the codec configuration carry rates beyond 16.16 range.
        b.u32(if wide {
            48_000 << 16
        } else {
            audio.rate.checked_mul(1 << 16).unwrap_or(0)
        });
        match &audio.codec {
            b"mp4a" | b".mp3" => b.full(b"esds", 0, 0, |b| {
                // ES / DecoderConfig / DecoderSpecificInfo / SLConfig.
                b.descriptor(3, |b| {
                    b.u16(2);
                    b.zero(1);
                    b.descriptor(4, |b| {
                        // MPEG-4 Audio or MPEG-1 Audio, audio stream
                        b.bytes(&[if audio.codec == *b".mp3" { 0x6b } else { 0x40 }, 0x15]);
                        b.zero(11);
                        if !audio.config.is_empty() {
                            b.descriptor(5, |b| b.bytes(&audio.config));
                        }
                    });
                    b.descriptor(6, |b| b.bytes(&[2]));
                });
            }),
            b"ac-3" => b.atom(b"dac3", |b| b.bytes(&audio.config)),
            b"ec-3" => b.atom(b"dec3", |b| b.bytes(&audio.config)),
            b"Opus" => b.atom(b"dOps", |b| b.bytes(&audio.config)),
            // QuickTime's MPEG Layer II entry, which AVPlayer takes in fMP4
            // HLS where it refuses `mp4a` with MPEG-1 audio; `.mp3` carries
            // FFmpeg's esds above.
            b".mp2" => {}
            b"fLaC" => b.full(b"dfLa", 0, 0, |b| b.bytes(&audio.config)),
            b"alac" => b.full(b"alac", 0, 0, |b| b.bytes(&audio.config)),
            // pcmC's two bytes, then chnl's fields (see audio_transcode::Pcm).
            b"ipcm" | b"fpcm" => {
                if wide {
                    b.full(b"srat", 0, 0, |b| b.u32(audio.rate));
                }
                b.full(b"chnl", 0, 0, |b| b.bytes(&audio.config[2..]));
                b.full(b"pcmC", 0, 0, |b| b.bytes(&audio.config[..2]));
            }
            _ => unreachable!(),
        }
    });
}

impl Boxes {
    fn descriptor(&mut self, tag: u8, write: impl FnOnce(&mut Self)) {
        self.bytes(&[tag]);
        let at = self.0.len();
        self.zero(4);
        write(self);
        let size = self.0.len() - at - 4;
        for (i, shift) in [21, 14, 7, 0].into_iter().enumerate() {
            self.0[at + i] = ((size >> shift) & 127) as u8 | if shift == 0 { 0 } else { 0x80 };
        }
    }
}

#[cfg(test)]
pub fn fragment(
    sequence: u32,
    video: &[Sample],
    video_end: i64,
    audio: &[Sample],
    audio_samples: u32,
    seek_preroll: Option<u32>,
) -> Result<Vec<u8>> {
    fragment_parts(
        sequence,
        Some((video, video_end)),
        Some(AudioRun {
            samples: audio,
            last: audio_samples,
            seek_preroll,
            start: None,
        }),
    )
}

/// A fragment's audio: its samples, the last one's duration, and where
/// the fragment starts in audio ticks when it may have no samples (an
/// audio rendition past the end of its track).
pub struct AudioRun<'a> {
    pub samples: &'a [Sample],
    pub last: u32,
    pub seek_preroll: Option<u32>,
    pub start: Option<i64>,
}

/// A fragment with video, audio, or both, as track 1 and track 2.
pub fn fragment_parts(
    sequence: u32,
    video: Option<(&[Sample], i64)>,
    audio_run: Option<AudioRun<'_>>,
) -> Result<Vec<u8>> {
    let (video, video_end) = video.unwrap_or((&[], 0));
    let timings = if video.is_empty() {
        None
    } else {
        Some(video_timing(
            video.iter().map(|sample| sample.pts),
            video_end,
        )?)
    };
    let (audio, audio_samples, seek_preroll, empty_start) = match &audio_run {
        Some(run) => (run.samples, run.last, run.seek_preroll, run.start),
        None => (&[][..], 0, None, None),
    };
    let audio_base = match (audio.first(), empty_start) {
        (Some(sample), _) => Some(u64::try_from(sample.pts)?),
        (None, Some(start)) => Some(u64::try_from(start)?),
        (None, None) => None,
    };
    ensure!(
        timings.is_some() || audio_base.is_some(),
        "Fragment contains no media"
    );
    let audio_durations = audio
        .windows(2)
        .map(|pair| {
            let delta = pair[1]
                .pts
                .checked_sub(pair[0].pts)
                .context("Audio timestamp overflow")?;
            let delta = u32::try_from(delta)?;
            ensure!(delta > 0, "Audio timestamps do not advance");
            Ok(delta)
        })
        .chain(std::iter::once(Ok(audio_samples)))
        .collect::<Result<Vec<_>>>()?;
    let roll = seek_preroll
        .map(|preroll| Roll::new(&audio_durations[..audio.len()], preroll))
        .transpose()?;
    let mut b = Boxes::default();
    let mut video_offset = 0;
    let mut audio_offset = 0;
    let has_video = timings.is_some();
    b.atom(b"moof", |b| {
        b.full(b"mfhd", 0, 0, |b| b.u32(sequence));
        if let Some((video_base, timings)) = timings {
            track_fragment(b, 1, video_base, |b| {
                b.full(b"trun", 1, 0x0f01, |b| {
                    b.u32(video.len() as u32);
                    video_offset = b.0.len();
                    b.zero(4);
                    for (sample, timing) in video.iter().zip(timings) {
                        b.u32(timing.duration);
                        b.u32(sample.data.len() as u32);
                        b.u32(if sample.key { 0x0200_0000 } else { 0x0101_0000 });
                        b.bytes(&timing.composition.to_be_bytes());
                    }
                });
            });
        }
        if let Some(base) = audio_base {
            track_fragment(b, 2, base, |b| {
                b.full(b"trun", 0, 0x0301, |b| {
                    b.u32(audio.len() as u32);
                    audio_offset = b.0.len();
                    b.zero(4);
                    for (sample, duration) in audio.iter().zip(audio_durations) {
                        b.u32(duration);
                        b.u32(sample.data.len() as u32);
                    }
                });
                if let Some(roll) = &roll {
                    roll.write(b);
                }
            });
        }
    });
    let data_start = b.0.len() + 8;
    let video_bytes: usize = video.iter().map(|sample| sample.data.len()).sum();
    if has_video {
        b.patch_u32(video_offset, u32::try_from(data_start)?);
    }
    if audio_base.is_some() {
        b.patch_u32(audio_offset, u32::try_from(data_start + video_bytes)?);
    }
    b.atom(b"mdat", |b| {
        for sample in video.iter().chain(audio) {
            b.bytes(&sample.data);
        }
    });
    Ok(b.0)
}

// Opus roll distances count preceding packets, which can have different
// durations. A fragment can be requested on its own, so describe recovery
// points for which the fragment contains the required preroll.
struct Roll {
    distances: Vec<i16>,
    runs: Vec<(u32, u32)>,
}

impl Roll {
    fn new(durations: &[u32], preroll: u32) -> Result<Self> {
        let mut roll = Self {
            distances: Vec::new(),
            runs: Vec::new(),
        };
        let mut groups = HashMap::new();
        let (mut first, mut span) = (0, 0_u64);
        let preroll = u64::from(preroll);
        for (packet, &duration) in durations.iter().enumerate() {
            while first < packet && span - u64::from(durations[first]) >= preroll {
                span -= u64::from(durations[first]);
                first += 1;
            }
            let group = if span >= preroll && first < packet {
                let distance = -i16::try_from(packet - first)?;
                *groups.entry(distance).or_insert_with(|| {
                    roll.distances.push(distance);
                    // ISO BMFF reserves indices starting at 0x10001
                    // for descriptions paired with this track fragment.
                    0x10000 + roll.distances.len() as u32
                })
            } else {
                0
            };
            if let Some((count, last)) = roll.runs.last_mut()
                && *last == group
            {
                *count += 1;
            } else {
                roll.runs.push((1, group));
            }
            span += u64::from(duration);
        }
        Ok(roll)
    }

    fn write(&self, b: &mut Boxes) {
        if !self.distances.is_empty() {
            b.full(b"sgpd", 1, 0, |b| {
                b.bytes(b"roll");
                b.u32(2);
                b.u32(self.distances.len() as u32);
                for &distance in &self.distances {
                    b.bytes(&distance.to_be_bytes());
                }
            });
        }
        b.full(b"sbgp", 0, 0, |b| {
            b.bytes(b"roll");
            b.u32(self.runs.len() as u32);
            for &(count, group) in &self.runs {
                b.u32(count);
                b.u32(group);
            }
        });
    }
}

fn track_fragment(b: &mut Boxes, track: u32, base: u64, trun: impl FnOnce(&mut Boxes)) {
    b.atom(b"traf", |b| {
        b.full(b"tfhd", 0, 0x020000, |b| b.u32(track)); // default-base-is-moof
        b.full(b"tfdt", 1, 0, |b| b.u64(base));
        trun(b);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_patch_nested_lengths_and_version_flags() {
        let mut b = Boxes::default();
        b.atom(b"traf", |b| {
            b.full(b"tfdt", 1, 0x00_ab_cd, |b| b.u64(0x01_0203_0405))
        });
        assert_eq!(
            b.0,
            b"\0\0\0\x1ctraf\0\0\0\x14tfdt\x01\x00\xab\xcd\x00\x00\x00\x01\x02\x03\x04\x05"
        );
    }

    #[test]
    fn fragment_offsets_point_to_their_track_payloads() {
        let video = [Sample {
            data: vec![1, 2, 3],
            pts: 0,
            key: true,
        }];
        let audio = [Sample {
            data: vec![4, 5],
            pts: 0,
            key: true,
        }];
        let bytes = fragment(1, &video, 3600, &audio, 1024, None).unwrap();
        let runs: Vec<_> = bytes
            .windows(4)
            .enumerate()
            .filter_map(|(at, tag)| (tag == b"trun").then_some(at))
            .collect();
        assert_eq!(runs.len(), 2);
        assert_eq!(
            bytes[runs[0] + 4],
            1,
            "Video composition offsets are signed"
        );
        let offset =
            |at: usize| u32::from_be_bytes(bytes[at + 12..at + 16].try_into().unwrap()) as usize;
        let (video_at, audio_at) = (offset(runs[0]), offset(runs[1]));
        assert_eq!(&bytes[video_at - 4..video_at], b"mdat");
        assert_eq!(&bytes[video_at..audio_at], &video[0].data);
        assert_eq!(&bytes[audio_at..], &audio[0].data);
    }

    /// The box `kind` in `file`, with its header.
    fn atom<'a>(file: &'a [u8], kind: &[u8; 4]) -> &'a [u8] {
        let tag = file.windows(4).position(|bytes| bytes == kind).unwrap();
        let size = u32::from_be_bytes(file[tag - 4..tag].try_into().unwrap()) as usize;
        &file[tag - 4..tag - 4 + size]
    }

    fn audio_init(codec: &[u8; 4], config: Vec<u8>, channels: u16, rate: u32) -> Vec<u8> {
        let video = Video {
            codec: *b"avc1",
            config: vec![1, 0x64, 0, 0x1f, 0xff, 0xe0, 0],
            width: 320,
            height: 180,
            pixel_aspect: None,
            frame_ns: None,
            fields: None,
        };
        let audio = Audio {
            codec: *codec,
            config,
            channels,
            rate,
            samples: 1024,
            seek_preroll: None,
            delay: 0,
        };
        init(&video, &audio, 0)
    }

    #[test]
    fn copied_audio_sample_entries_match_ffmpeg() {
        // MP3 as `.mp3`, which AVPlayer plays from HLS (it refuses `mp4a`
        // with MPEG-1 audio): FFmpeg's esds, object type 0x6B, no config.
        let init = audio_init(b".mp3", Vec::new(), 2, 48000);
        let entry = atom(&init, b".mp3");
        assert_eq!(&entry[24..36], [0, 2, 0, 16, 0, 0, 0, 0, 0xbb, 0x80, 0, 0]);
        let esds = atom(entry, b"esds");
        assert_eq!(
            &esds[12..],
            [
                3, 0x80, 0x80, 0x80, 0x1b, 0, 2, 0, 4, 0x80, 0x80, 0x80, 0x0d, 0x6b, 0x15, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 6, 0x80, 0x80, 0x80, 1, 2
            ]
        );

        // FLAC: dfLa is a full box around the metadata blocks.
        let blocks = [&[0x80, 0, 0, 34][..], &[7; 34]].concat();
        let init = audio_init(b"fLaC", blocks.clone(), 2, 48000);
        assert_eq!(&atom(&init, b"dfLa")[8..], [&[0; 4][..], &blocks].concat());
        // ALAC: so is its alac box, inside the alac entry.
        let init = audio_init(b"alac", (0..24).collect(), 2, 44100);
        let entry = atom(&init, b"alac");
        assert_eq!(&entry[36..44], [0, 0, 0, 36, b'a', b'l', b'a', b'c']);
        assert_eq!(&entry[48..], (0..24).collect::<Vec<u8>>());

        // PCM: chnl before pcmC; a version 1 entry with srat above 65535 Hz,
        // with 48 kHz in the entry, as FFmpeg writes them.
        let config = vec![1, 24, 1, 0, 0, 1, 2, 3, 4, 5];
        let init = audio_init(b"ipcm", config.clone(), 6, 48000);
        let entry = atom(&init, b"ipcm");
        assert_eq!(&entry[16..18], [0, 0], "version 0");
        assert_eq!(
            &entry[36..],
            [
                &[0, 0, 0, 20][..],
                b"chnl",
                &[0; 4],
                &config[2..],
                &[0, 0, 0, 14],
                b"pcmC",
                &[0; 4],
                &config[..2]
            ]
            .concat()
        );
        let init = audio_init(b"fpcm", config, 6, 192000);
        let entry = atom(&init, b"fpcm");
        assert_eq!(&entry[16..18], [0, 1], "version 1");
        assert_eq!(&entry[32..36], (48000u32 << 16).to_be_bytes());
        assert_eq!(&atom(entry, b"srat")[12..], 192000u32.to_be_bytes());
        let audio_media = init.windows(4).rposition(|bytes| bytes == b"mdhd").unwrap();
        assert_eq!(
            &init[audio_media + 16..audio_media + 20],
            192000u32.to_be_bytes()
        );
    }

    #[test]
    fn opus_roll_groups_count_earlier_packets_by_their_duration() {
        let roll = Roll::new(&[960, 960, 1920, 1920, 960, 960, 960, 960], 3840).unwrap();
        assert_eq!(roll.distances, [-3, -2, -4]);
        assert_eq!(
            roll.runs,
            [
                (3, 0),
                (1, 0x10001),
                (1, 0x10002),
                (2, 0x10001),
                (1, 0x10003)
            ]
        );
    }

    #[test]
    fn reordered_video_keeps_pts_and_adjacent_decode_times_match() {
        let (base, first) = video_timing([0, 120, 40, 80], 165).unwrap();
        let (next, second) = video_timing([165, 300, 200, 240], 350).unwrap();
        assert_eq!(
            first.iter().map(|t| t.composition).collect::<Vec<_>>(),
            [0, 80, -40, -40]
        );
        assert_eq!(
            base + first.iter().map(|t| u64::from(t.duration)).sum::<u64>(),
            next
        );
        assert_eq!(second.last().unwrap().duration, 50);
        assert!(video_timing([0, 0], 40).is_err());
    }
}
