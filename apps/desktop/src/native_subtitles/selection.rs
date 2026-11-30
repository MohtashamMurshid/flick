//! Subtitle selection and work shared by both local AVPlayer inputs.

use super::{Update, ass, bitmap, mov, pgs, vobsub};

use crate::mkv_hls::{SubtitleScan, SubtitleTrack};
use crate::playback::Track;
use crate::subtitles::{Display, Format, Frame, Timeline, sidecars};
use anyhow::{Result, ensure};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

type ResultSender = mpsc::Sender<(i64, Result<Update>)>;

enum Content {
    Text(Timeline),
    Bitmap(bitmap::Timeline),
    AssPending(Arc<ass::Source>, Vec<ass::Packet>),
    Ass(Box<ass::Renderer>),
}

impl Default for Content {
    fn default() -> Self {
        Self::Text(Timeline::default())
    }
}

impl Content {
    fn update(&mut self, update: Update) {
        match (self, update) {
            (Self::Text(timeline), Update::Text(cues)) => timeline.extend(cues),
            (Self::Bitmap(timeline), Update::Bitmap(changes)) => timeline.extend(changes),
            (this, Update::Bitmap(changes)) => {
                let mut timeline = bitmap::Timeline::default();
                timeline.extend(changes);
                *this = Self::Bitmap(timeline);
            }
            (Self::AssPending(_, packets), Update::Ass(_, more)) => packets.extend(more),
            (Self::Ass(renderer), Update::Ass(_, packets)) => renderer.append(packets),
            (this, Update::Ass(source, packets)) => *this = Self::AssPending(source, packets),
            (_, Update::Text(_)) => {}
        }
    }
}

fn read_sidecar(path: &Path, format: Format) -> Result<Update> {
    let file = std::fs::File::open(path)?;
    if format == Format::Pgs {
        ensure!(
            file.metadata()?.len() <= 256 * 1024 * 1024,
            "SUP file exceeds size limit"
        );
        return Ok(Update::Bitmap(pgs::read(BufReader::new(file))?));
    }
    const MAX_SIDECAR: u64 = 16 * 1024 * 1024;
    let mut bytes = Vec::new();
    file.take(MAX_SIDECAR + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_SIDECAR,
        "Subtitle file exceeds size limit"
    );
    let text = crate::subtitles::decode(&bytes)?;
    match format {
        Format::VobSub => Ok(Update::Bitmap(vobsub::read(path, &text)?)),
        Format::Ass => match format.parse(&text) {
            Ok(cues) => Ok(Update::Text(cues)),
            Err(_) => Ok(Update::Ass(
                Arc::new(ass::Source::Script(text.into_bytes())),
                Vec::new(),
            )),
        },
        _ => Ok(Update::Text(format.parse(&text)?)),
    }
}

struct Entry {
    track: Track,
    supported: bool,
    manual: bool,
    content: Content,
}

pub struct Subtitles {
    entries: Vec<Entry>,
    primary: Option<i64>,
    automatic: Option<i64>,
    explicit_primary: bool,
    secondary: Option<i64>,
    pub delay: f64,
    storage: Option<(u32, u32)>,
    send: ResultSender,
    receive: mpsc::Receiver<(i64, Result<Update>)>,
    cancelled: Arc<AtomicBool>,
}

impl Subtitles {
    pub fn new(
        path: &Path,
        embedded: Vec<Track>,
        mkv: Option<(SubtitleScan, Vec<SubtitleTrack>)>,
        mov: Vec<mov::TextTrack>,
        storage: Option<(u32, u32)>,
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
                    content: Content::default(),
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
            storage,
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
                        let _ = send.send((id, read_sidecar(&path, format)));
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
                    let _ = send.send((
                        track.id,
                        mov::read(&path, &track, &cancelled).map(Update::Text),
                    ));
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
            content: Content::default(),
        });
        id
    }

    pub fn load(&mut self, path: &Path) -> bool {
        let idx = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("sub"))
            .then(|| vobsub::pair(path, "idx"))
            .flatten();
        let path = idx.as_deref().unwrap_or(path);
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
            let _ = send.send((id, read_sidecar(&path, format)));
        });
        true
    }

    /// Adds a subtitle file as a track without selecting it, as libmpv's
    /// `sub-add FILE auto TITLE LANG` does: how Flick adds a recording's
    /// teletext pages.
    pub fn add(&mut self, path: &Path, title: &str, language: &str) -> bool {
        let Some(format) = Format::sidecar(path) else {
            return false;
        };
        if self
            .entries
            .iter()
            .any(|entry| entry.track.external_path.as_deref() == Some(path))
        {
            return true;
        }
        let id = self.add_sidecar(path, language.to_owned(), Some(format), true);
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.track.id == id) {
            entry.track.title = title.to_owned();
        }
        let path = path.to_owned();
        let send = self.send.clone();
        std::thread::spawn(move || {
            let _ = send.send((id, read_sidecar(&path, format)));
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
    /// A selected track that contains something we can't draw goes to
    /// libmpv, as does a styled primary track the user's style replaces.
    pub fn poll(&mut self, restyle: bool) -> bool {
        for (id, result) in self.receive.try_iter() {
            let Some(entry) = self.entries.iter_mut().find(|entry| entry.track.id == id) else {
                continue;
            };
            match result {
                Ok(update) => entry.content.update(update),
                Err(error) => {
                    tracing::info!(id, %error, "Subtitle track requires libmpv");
                    entry.supported = false;
                }
            }
        }
        for entry in self.entries.iter_mut().filter(|entry| {
            Some(entry.track.id) == self.primary || Some(entry.track.id) == self.secondary
        }) {
            if !entry.supported {
                return true;
            }
            if restyle
                && Some(entry.track.id) == self.primary
                && matches!(entry.content, Content::AssPending(..) | Content::Ass(_))
            {
                tracing::info!(
                    id = entry.track.id,
                    "Styled subtitles in the user's style require libmpv"
                );
                return true;
            }
            if let Content::AssPending(source, packets) = &mut entry.content {
                match ass::Renderer::new(source, self.storage) {
                    Ok(mut renderer) => {
                        renderer.append(std::mem::take(packets));
                        entry.content = Content::Ass(Box::new(renderer));
                    }
                    Err(error) => {
                        tracing::info!(id = entry.track.id, %error, "Subtitle track requires libmpv");
                        entry.supported = false;
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn at(&mut self, position: f64, frame: Frame) -> (Display, Option<f64>, bool) {
        let time = position - self.delay;
        let mut display = Display::default();
        let mut boundary = None::<f64>;
        let mut animated = false;
        for (id, secondary) in [(self.primary, false), (self.secondary, true)] {
            let Some(entry) = self
                .entries
                .iter_mut()
                .find(|entry| Some(entry.track.id) == id && entry.supported)
            else {
                continue;
            };
            let captions = if secondary {
                &mut display.secondary
            } else {
                &mut display.primary
            };
            let next = match &mut entry.content {
                Content::Text(timeline) => {
                    let (active, next) = timeline.at(time, 0.);
                    *captions = active;
                    next
                }
                Content::Bitmap(timeline) => {
                    let (images, next) = timeline.at(time);
                    display.bitmaps.extend(images);
                    next
                }
                Content::Ass(renderer) if secondary => {
                    let (active, next) = renderer.secondary(time);
                    *captions = active;
                    next
                }
                Content::Ass(renderer) => {
                    let (image, next, moving) = renderer.at(time, frame);
                    display.bitmaps.extend(image);
                    animated |= moving;
                    next
                }
                Content::AssPending(..) => None,
            };
            if let Some(next) = next {
                boundary = Some(boundary.map_or(next, |before| before.min(next)));
            }
        }
        (display, boundary.map(|time| time + self.delay), animated)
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
                let mut command = vec!["sub-add".into(), path.into(), "auto".into()];
                if !entry.track.language.is_empty() {
                    command.extend([entry.track.title.clone(), entry.track.language.clone()]);
                }
                replay.push(command);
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
    fn switches_native_tracks_and_rejects_unsupported_selection() {
        let (send, receive) = mpsc::channel();
        let entry = |id, supported| Entry {
            track: Track {
                id,
                kind: "sub".into(),
                ..Default::default()
            },
            supported,
            manual: false,
            content: Content::default(),
        };
        let mut subtitles = Subtitles {
            entries: vec![entry(1, true), entry(2, true), entry(3, false)],
            primary: Some(1),
            automatic: Some(1),
            explicit_primary: false,
            secondary: None,
            delay: 0.,
            storage: None,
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

    #[test]
    fn styled_primary_goes_to_libmpv_when_the_user_style_replaces_it() {
        let (send, receive) = mpsc::channel();
        let pending = || Content::AssPending(Arc::new(ass::Source::Script(Vec::new())), Vec::new());
        let entry = |id, content| Entry {
            track: Track {
                id,
                kind: "sub".into(),
                ..Default::default()
            },
            supported: true,
            manual: false,
            content,
        };
        let mut subtitles = Subtitles {
            entries: vec![entry(1, pending()), entry(2, Content::default())],
            primary: Some(2),
            automatic: Some(2),
            explicit_primary: false,
            secondary: None,
            delay: 0.,
            storage: None,
            send,
            receive,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        assert!(!subtitles.poll(true));
        assert!(subtitles.select("sid", "1"));
        assert!(subtitles.poll(true));
    }
}
