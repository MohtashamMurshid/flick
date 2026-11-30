//! Subtitle selection and work shared by both local AVPlayer inputs.

pub mod ass;
pub mod bitmap;
pub mod mov;
pub mod pgs;
pub mod vobsub;

use crate::mkv_hls::{SubtitleScan, SubtitleTrack};
use crate::playback::Track;
use crate::subtitles::{Cue, Display, Format, Timeline, sidecars};
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

type ResultSender = mpsc::Sender<(i64, Result<Vec<Cue>>)>;

struct Entry {
    track: Track,
    supported: bool,
    manual: bool,
    timeline: Timeline,
}

pub struct Subtitles {
    entries: Vec<Entry>,
    primary: Option<i64>,
    automatic: Option<i64>,
    explicit_primary: bool,
    secondary: Option<i64>,
    pub delay: f64,
    send: ResultSender,
    receive: mpsc::Receiver<(i64, Result<Vec<Cue>>)>,
    cancelled: Arc<AtomicBool>,
}

impl Subtitles {
    pub fn new(
        path: &Path,
        embedded: Vec<Track>,
        mkv: Option<(SubtitleScan, Vec<SubtitleTrack>)>,
        mov: Vec<mov::TextTrack>,
    ) -> Self {
        let (send, receive) = mpsc::channel();
        let mkv_tracks = mkv
            .as_ref()
            .map_or(&[][..], |(_, tracks)| tracks.as_slice());
        let automatic = mkv_tracks
            .iter()
            .find(|track| track.forced)
            .or_else(|| mkv_tracks.iter().find(|track| track.default))
            .map(|track| track.id)
            .or_else(|| mov.iter().find(|track| track.enabled).map(|track| track.id));
        let entries = embedded
            .into_iter()
            .map(|track| {
                let supported = mkv_tracks
                    .iter()
                    .any(|source| source.id == track.id && source.format.is_some())
                    || mov.iter().any(|source| source.id == track.id);
                Entry {
                    track,
                    supported,
                    manual: false,
                    timeline: Timeline::default(),
                }
            })
            .collect();
        let mut this = Self {
            entries,
            primary: automatic,
            explicit_primary: false,
            automatic,
            secondary: None,
            delay: 0.,
            send,
            receive,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        let sidecars = sidecars(path);
        let jobs: Vec<_> = sidecars
            .into_iter()
            .map(|file| {
                let id = this.add_sidecar(&file.path, file.language, file.format, false);
                (id, file.path, file.format)
            })
            .collect();
        if let Some((id, _, _)) = jobs.first() {
            this.automatic = Some(*id);
            this.primary = Some(*id);
        }
        if !jobs.is_empty()
            || mkv
                .as_ref()
                .is_some_and(|(_, tracks)| tracks.iter().any(|track| track.format.is_some()))
            || !mov.is_empty()
        {
            let send = this.send.clone();
            let cancelled = this.cancelled.clone();
            let path = path.to_owned();
            std::thread::spawn(move || {
                for (id, path, format) in jobs {
                    if cancelled.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Some(format) = format {
                        let _ = send.send((id, format.file(&path)));
                    }
                }
                if let Some((scan, tracks)) = mkv
                    && let Err(error) = scan.read(&path, &tracks, &cancelled, |id, result| {
                        let _ = send.send((id, result));
                    })
                {
                    tracing::debug!(%error, "Could not scan Matroska subtitles");
                    for track in tracks.iter().filter(|track| track.format.is_some()) {
                        let _ = send.send((track.id, Err(anyhow::anyhow!("{error:#}"))));
                    }
                }
                for track in mov {
                    if cancelled.load(Ordering::Relaxed) {
                        return;
                    }
                    let _ = send.send((track.id, mov::read(&path, &track, &cancelled)));
                }
            });
        }
        this
    }

    fn add_sidecar(
        &mut self,
        path: &Path,
        language: String,
        format: Option<Format>,
        manual: bool,
    ) -> i64 {
        if let Some(entry) = self
            .entries
            .iter()
            .find(|entry| entry.track.external_path.as_deref() == Some(path))
        {
            return entry.track.id;
        }
        let id = self.entries.last().map_or(1, |entry| entry.track.id + 1);
        let track = Track {
            id,
            kind: "sub".into(),
            title: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            external_path: Some(path.to_owned()),
            language,
            ..Default::default()
        };
        self.entries.push(Entry {
            track,
            supported: format.is_some(),
            manual,
            timeline: Timeline::default(),
        });
        id
    }

    pub fn load(&mut self, path: &Path) -> bool {
        let Some(format) = Format::sidecar(path) else {
            return false;
        };
        if let Some(entry) = self
            .entries
            .iter()
            .find(|entry| entry.track.external_path.as_deref() == Some(path))
        {
            let id = entry.track.id.to_string();
            return self.select("sid", &id);
        }
        let id = self.add_sidecar(path, String::new(), Some(format), true);
        self.explicit_primary = true;
        self.primary = Some(id);
        if self.primary == self.secondary {
            self.secondary = None;
        }
        let path = path.to_owned();
        let send = self.send.clone();
        std::thread::spawn(move || {
            let _ = send.send((id, format.file(&path)));
        });
        true
    }

    pub fn select(&mut self, name: &str, value: &str) -> bool {
        let primary = name == "sid";
        let id = match value {
            "no" => None,
            "auto" if primary => self.automatic,
            "auto" => None,
            _ => match value.parse::<i64>() {
                Ok(id)
                    if self
                        .entries
                        .iter()
                        .any(|entry| entry.track.id == id && entry.supported) =>
                {
                    Some(id)
                }
                _ => return false,
            },
        };
        if primary {
            self.explicit_primary = value != "auto";
            self.primary = id;
            if id == self.secondary {
                self.secondary = None;
            }
        } else {
            self.secondary = id.filter(|id| Some(*id) != self.primary);
        }
        true
    }

    pub fn selected(&self) -> bool {
        self.primary.is_some() || self.secondary.is_some()
    }

    pub fn secondary(&self) -> Option<i64> {
        self.secondary
    }

    pub fn tracks(&self) -> impl Iterator<Item = Track> + '_ {
        self.entries.iter().map(|entry| Track {
            selected: Some(entry.track.id) == self.primary
                || Some(entry.track.id) == self.secondary,
            ..entry.track.clone()
        })
    }

    /// Apply finished reads before looking up cues or reporting tracks.
    /// A selected track that contains something we can't draw goes to libmpv.
    pub fn poll(&mut self) -> bool {
        for (id, result) in self.receive.try_iter() {
            let Some(entry) = self.entries.iter_mut().find(|entry| entry.track.id == id) else {
                continue;
            };
            match result {
                Ok(cues) => entry.timeline.extend(cues),
                Err(error) => {
                    tracing::info!(id, %error, "Subtitle track requires libmpv");
                    entry.supported = false;
                }
            }
        }
        self.entries.iter().any(|entry| {
            !entry.supported
                && (Some(entry.track.id) == self.primary || Some(entry.track.id) == self.secondary)
        })
    }

    pub fn at(&self, position: f64) -> (Display, Option<f64>) {
        let find = |id| {
            self.entries
                .iter()
                .find(|entry| Some(entry.track.id) == id && entry.supported)
                .map(|entry| entry.timeline.at(position, self.delay))
                .unwrap_or_default()
        };
        let (primary, primary_next) = find(self.primary);
        let (secondary, secondary_next) = find(self.secondary);
        let next = primary_next
            .into_iter()
            .chain(secondary_next)
            .min_by(f64::total_cmp);
        (Display { primary, secondary }, next)
    }

    pub fn libmpv_selection(&self, name: &str, value: &str) -> Vec<String> {
        if name == "sid"
            && let Ok(id) = value.parse::<i64>()
            && let Some(path) = self
                .entries
                .iter()
                .find(|entry| entry.track.id == id)
                .and_then(|entry| path_arg(&entry.track.external_path))
        {
            return vec!["sub-add".into(), path.into(), "cached".into()];
        }
        vec!["set".into(), name.into(), value.into()]
    }

    pub fn replay(&self) -> Vec<Vec<String>> {
        let mut replay = Vec::new();
        for entry in self.entries.iter().filter(|entry| entry.manual) {
            if let Some(path) = path_arg(&entry.track.external_path) {
                replay.push(vec!["sub-add".into(), path.into(), "auto".into()]);
            }
        }
        let primary = self
            .entries
            .iter()
            .find(|entry| Some(entry.track.id) == self.primary);
        if let Some(path) = primary.and_then(|entry| path_arg(&entry.track.external_path)) {
            replay.push(vec!["sub-add".into(), path.into(), "cached".into()]);
        } else if self.primary.is_some() || self.explicit_primary {
            replay.push(vec![
                "set".into(),
                "sid".into(),
                self.primary
                    .map_or_else(|| "no".into(), |id| id.to_string()),
            ]);
        }
        if let Some(id) = self.secondary {
            replay.push(vec!["set".into(), "secondary-sid".into(), id.to_string()]);
        }
        replay.push(vec![
            "set".into(),
            "sub-delay".into(),
            self.delay.to_string(),
        ]);
        replay
    }
}

fn path_arg(path: &Option<PathBuf>) -> Option<&str> {
    path.as_ref()?.to_str()
}

impl Drop for Subtitles {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_text_tracks_and_rejects_bitmap_selection() {
        let (send, receive) = mpsc::channel();
        let entry = |id, supported| Entry {
            track: Track {
                id,
                kind: "sub".into(),
                ..Default::default()
            },
            supported,
            manual: false,
            timeline: Timeline::default(),
        };
        let mut subtitles = Subtitles {
            entries: vec![entry(1, true), entry(2, true), entry(3, false)],
            primary: Some(1),
            automatic: Some(1),
            explicit_primary: false,
            secondary: None,
            delay: 0.,
            send,
            receive,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        assert!(subtitles.select("secondary-sid", "2"));
        assert_eq!(subtitles.secondary(), Some(2));
        assert!(!subtitles.select("sid", "3"));
        assert!(subtitles.select("sid", "2"));
        assert_eq!(subtitles.secondary(), None);
        assert!(subtitles.select("sid", "no"));
        assert!(!subtitles.selected());
        assert!(subtitles.select("sid", "auto"));
        assert_eq!(
            subtitles.tracks().find(|track| track.selected).unwrap().id,
            1
        );
    }
}
