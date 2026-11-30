//! Read subtitle blocks independently of the on-demand video remuxer.

use super::matroska::{Blocks, Reader, subtitle_fonts};
use crate::native_subtitles::{Update, ass, bitmap, dvb, pgs, vobsub};
use crate::subtitles::{Cue, Format};
use anyhow::{Context, Result, ensure};
use matroska_demuxer::{ContentCompAlgo, ContentEncodingValue, TrackEntry, TrackType};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
pub struct SubtitleTrack {
    pub id: i64,
    number: u64,
    pub format: Option<Format>,
    private: Arc<[u8]>,
    compression: Option<Compression>,
    pub default: bool,
    pub forced: bool,
}

/// How a track's frames are compressed. mkvmerge compresses VobSub and
/// PGS frames with zlib unless told not to.
#[derive(Clone, Debug, PartialEq)]
enum Compression {
    Zlib,
    /// Header stripping: every frame starts with these bytes.
    Prefix(Arc<[u8]>),
}

impl Compression {
    /// Frame compression this reader undoes, or Err for any other content
    /// encoding: encryption, or compression of the codec private data.
    fn of(track: &TrackEntry) -> std::result::Result<Option<Self>, ()> {
        let Some(encodings) = track.content_encodings() else {
            return Ok(None);
        };
        let [encoding] = encodings else {
            return Err(());
        };
        match encoding.encoding() {
            ContentEncodingValue::Compression(compression) if encoding.scope() == 1 => {
                match compression.algo() {
                    ContentCompAlgo::Zlib => Ok(Some(Self::Zlib)),
                    ContentCompAlgo::Stripping => Ok(Some(Self::Prefix(
                        compression.settings().unwrap_or_default().into(),
                    ))),
                    _ => Err(()),
                }
            }
            _ => Err(()),
        }
    }

    fn expand(compression: Option<&Self>, data: Vec<u8>) -> Result<Vec<u8>> {
        const MAX_FRAME: u64 = 16 * 1024 * 1024;
        Ok(match compression {
            None => data,
            Some(Self::Prefix(prefix)) => [prefix, data.as_slice()].concat(),
            Some(Self::Zlib) => {
                let mut expanded = Vec::new();
                flate2::read::ZlibDecoder::new(data.as_slice())
                    .take(MAX_FRAME + 1)
                    .read_to_end(&mut expanded)?;
                ensure!(
                    expanded.len() as u64 <= MAX_FRAME,
                    "Subtitle frame exceeds size limit"
                );
                expanded
            }
        })
    }
}

impl SubtitleTrack {
    /// A track from another container: `number` is how its packets are
    /// found there, such as a transport stream PID.
    pub fn new(id: i64, number: u64, format: Option<Format>, private: &[u8]) -> Self {
        Self {
            id,
            number,
            format,
            private: private.into(),
            compression: None,
            default: false,
            forced: false,
        }
    }

    pub fn number(&self) -> u64 {
        self.number
    }

    pub fn private(&self) -> &[u8] {
        &self.private
    }
}

pub fn tracks(tracks: &[TrackEntry]) -> Result<Vec<SubtitleTrack>> {
    tracks
        .iter()
        .filter(|track| track.track_type() == TrackType::Subtitle)
        .enumerate()
        .map(|(index, track)| {
            let compression = Compression::of(track);
            let format = if track.flag_enabled() && compression.is_ok() {
                Format::mkv(track.codec_id(), track.codec_private())
            } else {
                None
            };
            let default = track.flag_enabled() && track.flag_default();
            let forced = track.flag_enabled() && track.flag_forced();
            ensure!(
                !(default || forced) || format.is_some(),
                "MKV selects an unsupported subtitle track"
            );
            Ok(SubtitleTrack {
                id: i64::try_from(index + 1)?,
                number: track.track_number().get(),
                format,
                private: track.codec_private().unwrap_or_default().into(),
                compression: compression.ok().flatten(),
                default,
                forced,
            })
        })
        .collect()
}

pub struct SubtitleScan {
    pub(super) scale: u64,
    pub(super) first_cluster: u64,
    pub(super) segment_data: u64,
    pub(super) end: u64,
}

enum Decoder {
    Text(Format, Vec<Cue>),
    Ass {
        source: Arc<ass::Source>,
        packets: Vec<ass::Packet>,
        styled: bool,
        text: Vec<Cue>,
    },
    Pgs(pgs::Decoder, Vec<bitmap::Change>),
    VobSub(vobsub::Palette, Vec<bitmap::Change>, usize),
    Dvb(Box<dvb::Decoder>, Vec<bitmap::Change>),
}

impl Decoder {
    fn new(track: &SubtitleTrack, fonts: &Arc<[ass::Font]>) -> Result<Option<Self>> {
        let Some(format) = track.format else {
            return Ok(None);
        };
        Ok(Some(match format {
            Format::Pgs => Self::Pgs(pgs::Decoder::default(), Vec::new()),
            Format::Dvb => {
                // CodecPrivate: composition and ancillary page IDs.
                let page = |at: usize| {
                    track
                        .private
                        .get(at..at + 2)
                        .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
                };
                Self::Dvb(Box::new(dvb::Decoder::new(page(0), page(2))), Vec::new())
            }
            Format::VobSub => Self::VobSub(
                vobsub::Palette::parse(std::str::from_utf8(&track.private)?)?,
                Vec::new(),
                0,
            ),
            Format::Ass | Format::StyledAss => Self::Ass {
                source: Arc::new(ass::Source::Matroska {
                    header: track.private.clone(),
                    fonts: fonts.clone(),
                }),
                packets: Vec::new(),
                styled: format == Format::StyledAss,
                text: Vec::new(),
            },
            format => Self::Text(format, Vec::new()),
        }))
    }

    fn packet(&mut self, start: f64, end: Option<f64>, data: Vec<u8>) -> Result<()> {
        match self {
            Self::Pgs(decoder, changes) => decoder.packet(&data, start, end, changes),
            Self::Dvb(decoder, changes) => decoder.packet(&data, start, changes),
            Self::VobSub(palette, changes, rendered) => {
                vobsub::packet(palette, &data, start, end, changes, rendered)
            }
            Self::Text(format, cues) => {
                let end = end.context("Missing text subtitle block duration")?;
                cues.extend(Cue::new(start, end, format.mkv_caption(&data)?));
                Ok(())
            }
            Self::Ass {
                packets,
                styled,
                text,
                ..
            } => {
                let end = end.context("Missing ASS subtitle block duration")?;
                if !*styled {
                    match Format::Ass.mkv_caption(&data) {
                        Ok(caption) => text.extend(Cue::new(start, end, caption)),
                        Err(_) => {
                            *styled = true;
                            text.clear();
                        }
                    }
                }
                packets.push(ass::Packet::new(start, end, data)?);
                Ok(())
            }
        }
    }

    fn take(&mut self) -> Option<Update> {
        match self {
            Self::Text(_, text)
            | Self::Ass {
                styled: false,
                text,
                ..
            } if !text.is_empty() => Some(Update::Text(std::mem::take(text))),
            Self::Ass {
                source,
                packets,
                styled: true,
                ..
            } if !packets.is_empty() => Some(Update::Ass(source.clone(), std::mem::take(packets))),
            Self::Pgs(_, changes) | Self::VobSub(_, changes, _) | Self::Dvb(_, changes)
                if !changes.is_empty() =>
            {
                Some(Update::Bitmap(std::mem::take(changes)))
            }
            _ => None,
        }
    }
}

impl SubtitleScan {
    pub fn read(
        self,
        path: &Path,
        tracks: &[SubtitleTrack],
        cancelled: &AtomicBool,
        publish: impl Fn(i64, Result<Update>),
    ) -> Result<()> {
        let mut reader = Reader::new(File::open(path)?)?;
        let fonts: Arc<[ass::Font]> = if tracks
            .iter()
            .any(|track| matches!(track.format, Some(Format::Ass | Format::StyledAss)))
        {
            subtitle_fonts(&mut reader, self.segment_data, self.end)?.into()
        } else {
            Arc::default()
        };
        let mut pending = HashMap::new();
        for track in tracks {
            if let Some(decoder) = Decoder::new(track, &fonts)? {
                pending.insert(
                    track.number,
                    (track.id, decoder, track.compression.as_ref()),
                );
            }
        }
        if pending.is_empty() {
            return Ok(());
        }
        let mut blocks = Blocks::new(&mut reader, self.first_cluster, self.end)?;
        let scale = self.scale as f64 / 1_000_000_000.;
        // Publish the first few seconds before scanning the rest. Use a
        // separate reader and skip all audio/video payloads.
        let mut publish_at = 5.;
        while !cancelled.load(Ordering::Relaxed) {
            let Some(block) = blocks.next()? else { break };
            let start = block.timestamp as f64 * scale;
            if let Some((id, decoder, compression)) = pending.get_mut(&block.track) {
                let webvtt = matches!(decoder, Decoder::Text(Format::Vtt, _));
                let result = blocks
                    .subtitle(&block, webvtt)
                    .and_then(|(duration, payload)| {
                        let payload = Compression::expand(*compression, payload)?;
                        decoder.packet(start, duration.map(|d| start + d as f64 * scale), payload)
                    });
                if let Err(error) = result {
                    publish(*id, Err(error));
                    pending.remove(&block.track);
                }
            }
            if pending.is_empty() {
                return Ok(());
            }
            if start >= publish_at {
                for (id, decoder, _) in pending.values_mut() {
                    if let Some(update) = decoder.take() {
                        publish(*id, Ok(update));
                    }
                }
                publish_at = start + 60.;
            }
        }
        for (id, mut decoder, _) in pending.into_values() {
            if let Some(update) = decoder.take() {
                publish(id, Ok(update));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::process::Command;

    /// An EBML element with an 8-byte size.
    fn element(id: u32, body: &[u8]) -> Vec<u8> {
        let id = id.to_be_bytes();
        let start = id.iter().position(|&byte| byte != 0).unwrap_or(3);
        let mut size = (body.len() as u64).to_be_bytes();
        size[0] = 1;
        [&id[start..], &size, body].concat()
    }

    fn uint(id: u32, value: u64) -> Vec<u8> {
        element(id, &value.to_be_bytes())
    }

    #[test]
    fn expands_zlib_and_stripped_pgs_frames_and_refuses_other_encodings() -> Result<()> {
        use std::io::Write;
        // One display set: a 2×1 white object at (4, 8) on a 32×24 plane.
        let mut pgs = Vec::new();
        for (kind, bytes) in [
            (
                0x16,
                &[
                    0, 32, 0, 24, 0x10, 0, 0, 0x80, 0, 0, 1, 0, 0, 0, 0, 0, 4, 0, 8,
                ][..],
            ),
            (0x17, &[1, 0, 0, 0, 0, 0, 0, 32, 0, 24]),
            (0x14, &[0, 0, 1, 235, 128, 128, 255]),
            (0x15, &[0, 0, 0, 0xc0, 0, 0, 8, 0, 2, 0, 1, 1, 1, 0, 0]),
            (0x80, &[]),
        ] {
            pgs.push(kind);
            pgs.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
            pgs.extend_from_slice(bytes);
        }
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        zlib.write_all(&pgs)?;
        let zlib = zlib.finish()?;
        let (prefix, stripped) = pgs.split_at(3);

        let track = |number: u64, default: u64, scope: u64, algo: u64, settings: &[u8]| {
            let compression = [uint(0x4254, algo), element(0x4255, settings)].concat();
            let encoding = [
                uint(0x5031, 0),
                uint(0x5032, scope),
                uint(0x5033, 0),
                element(0x5034, &compression),
            ]
            .concat();
            element(
                0xae,
                &[
                    uint(0xd7, number),
                    uint(0x73c5, number),
                    uint(0x83, 0x11),
                    element(0x86, b"S_HDMV/PGS"),
                    uint(0x88, default),
                    element(0x6d80, &element(0x6240, &encoding)),
                ]
                .concat(),
            )
        };
        let block = |number: u8, data: &[u8]| {
            element(
                0xa0,
                &[
                    element(0xa1, &[&[0x80 | number, 0, 0, 0][..], data].concat()),
                    uint(0x9b, 3000),
                ]
                .concat(),
            )
        };
        let header = element(
            0x1a45_dfa3,
            &[
                uint(0x4286, 1),
                uint(0x42f7, 1),
                uint(0x42f2, 4),
                uint(0x42f3, 8),
                element(0x4282, b"matroska"),
                uint(0x4287, 4),
                uint(0x4285, 2),
            ]
            .concat(),
        );
        let info = element(
            0x1549_a966,
            &[
                uint(0x2a_d7b1, 1_000_000),
                element(0x4489, &10_000f64.to_be_bytes()),
                element(0x4d80, b"flick"),
                element(0x5741, b"flick"),
            ]
            .concat(),
        );
        let tracks = element(
            0x1654_ae6b,
            &[
                track(1, 1, 1, 0, &[]),
                track(2, 0, 1, 3, prefix),
                // Compressed codec private data, which this reader leaves to libmpv.
                track(3, 0, 3, 0, &[]),
            ]
            .concat(),
        );
        let cluster = element(
            0x1f43_b675,
            &[
                uint(0xe7, 0),
                block(1, &zlib),
                block(2, stripped),
                block(3, &zlib),
            ]
            .concat(),
        );
        let body = [info, tracks].concat();
        let segment = element(0x1853_8067, &[body.as_slice(), &cluster].concat());
        let file = [header.as_slice(), &segment].concat();
        let segment_data = (header.len() + 12) as u64;

        let fixture = tempfile::NamedTempFile::new()?;
        std::fs::write(fixture.path(), &file)?;
        let mkv = matroska_demuxer::MatroskaFile::open(std::io::Cursor::new(file.clone()))?;
        let tracks = super::tracks(mkv.tracks())?;
        assert_eq!(
            tracks.iter().map(|track| track.format).collect::<Vec<_>>(),
            [Some(Format::Pgs), Some(Format::Pgs), None]
        );
        assert_eq!(
            tracks[1].compression,
            Some(Compression::Prefix(prefix.into()))
        );
        let scan = SubtitleScan {
            scale: 1_000_000,
            first_cluster: segment_data + body.len() as u64,
            segment_data,
            end: file.len() as u64,
        };
        let updates = RefCell::new(Vec::new());
        scan.read(
            fixture.path(),
            &tracks,
            &AtomicBool::new(false),
            |id, update| updates.borrow_mut().push((id, update)),
        )?;
        let mut shown = Vec::new();
        for (id, update) in updates.into_inner() {
            let Update::Bitmap(changes) = update? else {
                panic!("expected bitmaps")
            };
            let mut timeline = bitmap::Timeline::default();
            timeline.extend(changes);
            let (images, next) = timeline.at(1.);
            let [image] = images.as_slice() else {
                panic!("expected one image")
            };
            assert_eq!((image.x, image.y, image.width, next), (4, 8, 2, Some(3.)));
            shown.push(id);
        }
        shown.sort_unstable();
        assert_eq!(shown, [1, 2]);
        Ok(())
    }

    #[test]
    fn matroska_ass_event_promotes_a_plain_header() -> Result<()> {
        let source = Arc::new(ass::Source::Script(Vec::new()));
        let mut decoder = Decoder::Ass {
            source,
            packets: Vec::new(),
            styled: false,
            text: Vec::new(),
        };
        decoder.packet(0., Some(1.), b"0,0,Default,,0,0,0,,Plain".to_vec())?;
        assert!(matches!(decoder.take(), Some(Update::Text(_))));
        decoder.packet(
            1.,
            Some(2.),
            br"1,0,Default,,0,0,0,,{\pos(10,20)}Styled, comma".to_vec(),
        )?;
        assert!(matches!(decoder.take(), Some(Update::Ass(_, packets)) if packets.len() == 2));
        Ok(())
    }

    #[test]
    #[ignore = "requires local PGS, VobSub and ASS fixture MKVs plus libass"]
    fn reads_bitmap_and_styled_mkv_fixtures() -> Result<()> {
        let dir = std::path::PathBuf::from(
            std::env::var_os("FLICK_TEST_BITMAP_MKV_DIR").context("Missing fixture directory")?,
        );
        for kind in ["pgs", "vob", "ass"] {
            let path = dir.join(format!("{kind}.mkv"));
            let mkv = super::super::Mkv::open(&path)?;
            let updates = RefCell::new(Vec::new());
            mkv.subtitle_scan().read(
                &path,
                &mkv.subtitles,
                &AtomicBool::new(false),
                |id, update| {
                    if id == 1 {
                        updates.borrow_mut().push(update);
                    }
                },
            )?;
            let updates = updates.into_inner();
            assert!(!updates.is_empty(), "{kind}");
            let mut timeline = bitmap::Timeline::default();
            let mut renderer = None;
            for update in updates {
                match update? {
                    Update::Bitmap(changes) => timeline.extend(changes),
                    Update::Ass(source, events) => {
                        if renderer.is_none() {
                            let ass::Source::Matroska { fonts, .. } = &*source else {
                                panic!("Expected Matroska")
                            };
                            assert_eq!(fonts.len(), 1);
                            assert!(!fonts[0].data.is_empty());
                            renderer = Some(ass::Renderer::new(&source, Some((1920, 1080)))?);
                        }
                        renderer.as_mut().unwrap().append(events);
                    }
                    Update::Text(_) => panic!("Expected {kind}"),
                }
            }
            if let Some(mut renderer) = renderer {
                let frame = crate::subtitles::Frame {
                    size: (960, 540),
                    ..Default::default()
                };
                let (a, boundary, moving) = renderer.at(2., frame);
                let (b, _, _) = renderer.at(2.5, frame);
                assert!(!a.is_empty() && !b.is_empty() && a != b && moving);
                assert_eq!(boundary, Some(3.));
                assert_eq!(renderer.secondary(2.).0.len(), 3);
            } else {
                let (images, _) = timeline.at(2.);
                assert!(!images.is_empty(), "{kind}");
                let gap = if kind == "pgs" { 4.5 } else { 5.5 };
                assert!(timeline.at(gap).0.is_empty(), "{kind} clear");
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires FFmpeg with H.264 and AAC encoders"]
    fn generated_mkv_extracts_default_and_secondary_tracks() {
        let fixture = tempfile::tempdir().unwrap();
        let dir = fixture.path();
        std::fs::write(
            dir.join("one.srt"),
            "1\n00:00:00,500 --> 00:00:02,000\nfirst line\nsecond line\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("two.srt"),
            "1\n00:00:01,000 --> 00:00:02,500\nsecondary\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("three.vtt"),
            "WEBVTT\n\n00:01.250 --> 00:02.000\n<i>WebVTT</i>\n",
        )
        .unwrap();
        let source = Command::new("ffmpeg")
            .current_dir(dir)
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=size=64x64:rate=24",
                "-f",
                "lavfi",
                "-i",
                "anullsrc",
                "-t",
                "3",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
                "video.mp4",
            ])
            .status()
            .unwrap();
        assert!(source.success());
        for (path, codec, inputs) in [
            ("captions.mkv", "srt", ["one.srt", "two.srt"]),
            ("plain-ass.mkv", "ass", ["one.srt", "two.srt"]),
            ("web.vtt.mkv", "webvtt", ["three.vtt", "three.vtt"]),
        ] {
            let remux = Command::new("ffmpeg")
                .current_dir(dir)
                .args([
                    "-nostdin",
                    "-loglevel",
                    "error",
                    "-i",
                    "video.mp4",
                    "-i",
                    inputs[0],
                    "-i",
                    inputs[1],
                    "-map",
                    "0",
                    "-map",
                    "1:s",
                    "-map",
                    "2:s",
                    "-c",
                    "copy",
                    "-c:s",
                    codec,
                    "-disposition:s:0",
                    "default",
                    "-disposition:s:1",
                    "0",
                    path,
                ])
                .status()
                .unwrap();
            assert!(remux.success());
            let path = dir.join(path);
            let mkv = super::super::Mkv::open(&path).unwrap();
            assert_eq!(mkv.subtitles.len(), 2);
            assert!(mkv.subtitles[0].default);
            assert!(!mkv.subtitles[1].default);
            let timelines =
                RefCell::new(std::collections::BTreeMap::<i64, crate::subtitles::Timeline>::new());
            mkv.subtitle_scan()
                .read(
                    &path,
                    &mkv.subtitles,
                    &AtomicBool::new(false),
                    |id, update| {
                        let Update::Text(cues) = update.unwrap() else {
                            panic!("expected text")
                        };
                        timelines.borrow_mut().entry(id).or_default().extend(cues);
                    },
                )
                .unwrap();
            let timelines = timelines.into_inner();
            let (one, end) = timelines[&1].at(1.5, 0.);
            assert_eq!(
                one[0].text,
                if codec != "webvtt" {
                    "first line\nsecond line"
                } else {
                    "WebVTT"
                }
            );
            assert!((end.unwrap() - 2.).abs() < 0.025);
            let (two, _) = timelines[&2].at(1.5, 0.);
            assert_eq!(
                two[0].text,
                if codec != "webvtt" {
                    "secondary"
                } else {
                    "WebVTT"
                }
            );
        }
    }
}
