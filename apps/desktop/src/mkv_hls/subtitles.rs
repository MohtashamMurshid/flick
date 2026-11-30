//! Read text BlockGroups independently of the on-demand video remuxer.

use super::matroska::{Blocks, Reader};
use crate::subtitles::{Cue, Format};
use anyhow::{Result, ensure};
use matroska_demuxer::{TrackEntry, TrackType};
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
pub struct SubtitleTrack {
    pub id: i64,
    number: u64,
    pub format: Option<Format>,
    pub default: bool,
    pub forced: bool,
}

pub fn tracks(tracks: &[TrackEntry]) -> Result<Vec<SubtitleTrack>> {
    tracks
        .iter()
        .filter(|track| track.track_type() == TrackType::Subtitle)
        .enumerate()
        .map(|(index, track)| {
            let format = if track.flag_enabled() && track.content_encodings().is_none() {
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
                default,
                forced,
            })
        })
        .collect()
}

pub struct SubtitleScan {
    pub(super) scale: u64,
    pub(super) first_cluster: u64,
    pub(super) end: u64,
}

impl SubtitleScan {
    pub fn read(
        self,
        path: &Path,
        tracks: &[SubtitleTrack],
        cancelled: &AtomicBool,
        publish: impl Fn(i64, Result<Vec<Cue>>),
    ) -> Result<()> {
        let mut pending: HashMap<_, _> = tracks
            .iter()
            .filter_map(|track| Some((track.number, (track.id, track.format?, Vec::new()))))
            .collect();
        if pending.is_empty() {
            return Ok(());
        }
        let mut reader = Reader::new(File::open(path)?)?;
        let mut blocks = Blocks::new(&mut reader, self.first_cluster, self.end)?;
        let scale = self.scale as f64 / 1_000_000_000.;
        // Publish the first few seconds before scanning the rest. Use a
        // separate reader and skip all audio/video payloads.
        let mut publish_at = 5.;
        while !cancelled.load(Ordering::Relaxed) {
            let Some(block) = blocks.next()? else { break };
            let start = block.timestamp as f64 * scale;
            if let Some((id, format, cues)) = pending.get_mut(&block.track) {
                let read = blocks.subtitle(&block, *format == Format::Vtt).and_then(
                    |(duration, payload)| {
                        let text = format.mkv_caption(&payload)?;
                        Ok(Cue::new(start, start + duration as f64 * scale, text))
                    },
                );
                match read {
                    Ok(cue) => cues.extend(cue),
                    Err(error) => {
                        publish(*id, Err(error));
                        pending.remove(&block.track);
                    }
                }
            }
            if pending.is_empty() {
                return Ok(());
            }
            if start >= publish_at {
                for (id, _, cues) in pending.values_mut() {
                    if !cues.is_empty() {
                        publish(*id, Ok(std::mem::take(cues)));
                    }
                }
                publish_at = start + 60.;
            }
        }
        for (id, _, cues) in pending.into_values() {
            if !cues.is_empty() {
                publish(id, Ok(cues));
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
                    |id, cues| {
                        timelines
                            .borrow_mut()
                            .entry(id)
                            .or_default()
                            .extend(cues.unwrap());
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
