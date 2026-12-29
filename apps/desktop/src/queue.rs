//! Flick's play queue, including local files, streams, and CUE tracks.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use flick_core::playlist::{Entry, Location, Playlist};

#[derive(Clone, Debug)]
pub struct Item {
    pub id: u64,
    pub entry: Entry,
}

impl Item {
    pub fn path(&self) -> Option<&Path> {
        match &self.entry.location {
            Location::File(path) => Some(path),
            Location::Url(_) => None,
        }
    }

    pub fn title(&self) -> String {
        self.entry
            .title
            .clone()
            .unwrap_or_else(|| match &self.entry.location {
                Location::File(path) => crate::model::file_title(path),
                Location::Url(url) => url.clone(),
            })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Queue {
    items: Vec<Item>,
    current: Option<usize>,
    /// The order before shuffling, restored when shuffle is turned off.
    ordered: Vec<u64>,
    sequence: u64,
    shuffle: bool,
    /// An explicitly played album or playlist advances without a countdown.
    pub continuous: bool,
    pub repeat: bool,
}

impl Queue {
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    pub fn playing(&self) -> Option<&Item> {
        self.items.get(self.current?)
    }

    pub fn shuffled(&self) -> bool {
        self.shuffle
    }

    fn item(&mut self, entry: Entry) -> Item {
        self.sequence += 1;
        Item {
            id: self.sequence,
            entry,
        }
    }

    fn set_items(&mut self, entries: impl IntoIterator<Item = Entry>) {
        self.items = entries.into_iter().map(|entry| self.item(entry)).collect();
        self.ordered = self.items.iter().map(|item| item.id).collect();
        self.current = None;
    }

    /// Starts a regular file queue. Shuffle and repeat stay as they were.
    pub fn replace(&mut self, mut paths: Vec<PathBuf>, playing: &Path, seed: u64) {
        if !paths.iter().any(|path| path == playing) {
            paths.insert(0, playing.to_path_buf());
        }
        paths.dedup();
        self.continuous = false;
        self.set_items(
            paths
                .into_iter()
                .map(|path| Entry::new(Location::File(path))),
        );
        self.select(playing);
        if self.shuffle {
            self.shuffle_rest(seed);
        }
    }

    /// Keep the supplied order and allow repeated URLs or paths.
    pub fn replace_entries(&mut self, entries: Vec<Entry>) {
        self.shuffle = false;
        self.continuous = true;
        self.set_items(entries);
    }

    pub fn as_playlist(&self) -> Playlist {
        Playlist {
            title: None,
            entries: self.items.iter().map(|item| item.entry.clone()).collect(),
        }
    }

    pub fn select(&mut self, path: &Path) -> bool {
        self.current = self.items.iter().position(|item| {
            item.path() == Some(path) && item.entry.start.is_none() && item.entry.end.is_none()
        });
        self.current.is_some()
    }

    pub fn select_url(&mut self, url: &str) -> bool {
        self.current = self.items.iter().position(|item| {
            matches!(&item.entry.location, Location::Url(existing) if existing == url)
                && item.entry.start.is_none()
                && item.entry.end.is_none()
        });
        self.current.is_some()
    }

    /// Starts a regular stream queue with `url` selected. Shuffle and repeat
    /// stay as they were.
    pub fn replace_url(&mut self, url: String) {
        self.continuous = false;
        self.set_items([Entry::new(Location::Url(url))]);
        self.current = Some(0);
    }

    pub fn select_id(&mut self, id: u64) -> bool {
        self.current = self.items.iter().position(|item| item.id == id);
        self.current.is_some()
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.ordered.clear();
        self.current = None;
        self.continuous = false;
    }

    pub fn next(&self) -> Option<usize> {
        let current = self.current?;
        if current + 1 < self.items.len() {
            Some(current + 1)
        } else if self.repeat && self.items.len() > 1 {
            Some(0)
        } else {
            None
        }
    }

    pub fn previous(&self) -> Option<usize> {
        let current = self.current?;
        current
            .checked_sub(1)
            .or_else(|| (self.repeat && self.items.len() > 1).then(|| self.items.len() - 1))
    }

    /// Queues a local file right after the playing item, moving it if queued.
    pub fn play_next(&mut self, path: &Path) {
        if self.playing().and_then(Item::path) == Some(path) {
            return;
        }
        // Leave separate tracks within a CUE file in the queue.
        if let Some(index) = self.items.iter().position(|item| {
            item.path() == Some(path) && item.entry.start.is_none() && item.entry.end.is_none()
        }) {
            self.remove(index);
        }
        let at = self.current.map_or(0, |current| current + 1);
        let item = self.item(Entry::new(Location::File(path.to_path_buf())));
        self.ordered.push(item.id);
        self.items.insert(at, item);
    }

    pub fn add(&mut self, path: &Path) {
        if !self.items.iter().any(|item| item.path() == Some(path)) {
            let item = self.item(Entry::new(Location::File(path.to_path_buf())));
            self.ordered.push(item.id);
            self.items.push(item);
        }
    }

    #[cfg(test)]
    pub fn add_url(&mut self, url: String) {
        if !self
            .items
            .iter()
            .any(|item| matches!(&item.entry.location, Location::Url(existing) if existing == &url))
        {
            let item = self.item(Entry::new(Location::Url(url)));
            self.ordered.push(item.id);
            self.items.push(item);
        }
    }

    /// Queues an explicit batch of entries (e.g. remaining launch/Open With
    /// arguments).
    ///
    /// - For a continuous playlist (`self.continuous == true`), unique entries
    ///   are appended at the end so the loaded playlist stays intact.
    /// - For a regular file/stream queue (`self.continuous == false`), entries
    ///   are inserted immediately after `self.current` in argument order,
    ///   ahead of any automatically inferred episodes or folder neighbors.
    pub fn queue_batch(&mut self, entries: impl IntoIterator<Item = Entry>) {
        let is_whole = |entry: &Entry| entry.start.is_none() && entry.end.is_none();
        if self.continuous {
            for entry in entries {
                if is_whole(&entry)
                    && self
                        .items
                        .iter()
                        .any(|item| item.entry.location == entry.location && is_whole(&item.entry))
                {
                    continue;
                }
                let item = self.item(entry);
                self.ordered.push(item.id);
                self.items.push(item);
            }
            return;
        }

        let mut start_at = self.current.map_or(0, |current| current + 1);
        let mut at = start_at;
        for entry in entries {
            let whole = is_whole(&entry);
            if whole
                && self.playing().is_some_and(|item| {
                    item.entry.location == entry.location && is_whole(&item.entry)
                })
            {
                continue;
            }
            if whole
                && self.items[start_at..at]
                    .iter()
                    .any(|item| item.entry.location == entry.location && is_whole(&item.entry))
            {
                continue;
            }
            if whole {
                while let Some(index) = self.items.iter().enumerate().position(|(i, item)| {
                    self.current != Some(i)
                        && item.entry.location == entry.location
                        && is_whole(&item.entry)
                }) {
                    self.remove(index);
                    if index < start_at {
                        start_at -= 1;
                    }
                    if index < at {
                        at -= 1;
                    }
                }
            }
            let item = self.item(entry);
            let ordered_at = at
                .checked_sub(1)
                .and_then(|prev| self.items.get(prev))
                .and_then(|prev| self.ordered.iter().position(|id| *id == prev.id))
                .map_or(0, |pos| pos + 1);
            self.ordered.insert(ordered_at, item.id);
            self.items.insert(at, item);
            at += 1;
        }
    }

    pub fn remove(&mut self, index: usize) {
        if index >= self.items.len() || self.current == Some(index) {
            return;
        }
        let item = self.items.remove(index);
        self.ordered.retain(|id| *id != item.id);
        if let Some(current) = self.current.filter(|current| *current > index) {
            self.current = Some(current - 1);
        }
    }

    /// Moves an item one place up (`step` −1) or down (1).
    pub fn move_item(&mut self, index: usize, step: isize) {
        let Some(target) = index.checked_add_signed(step) else {
            return;
        };
        if index >= self.items.len() || target >= self.items.len() {
            return;
        }
        self.items.swap(index, target);
        self.current = self.current.map(|current| match current {
            c if c == index => target,
            c if c == target => index,
            c => c,
        });
    }

    pub fn set_shuffle(&mut self, on: bool, seed: u64) {
        if on == self.shuffle {
            return;
        }
        self.shuffle = on;
        if on {
            self.shuffle_rest(seed);
        } else {
            let playing = self.playing().map(|item| item.id);
            let order: HashMap<_, _> = self
                .ordered
                .iter()
                .enumerate()
                .map(|(index, id)| (*id, index))
                .collect();
            self.items.sort_by_key(|item| order[&item.id]);
            if let Some(playing) = playing {
                self.select_id(playing);
            }
        }
    }

    fn shuffle_rest(&mut self, seed: u64) {
        if let Some(current) = self.current {
            let playing = self.items.remove(current);
            self.items.insert(0, playing);
            self.current = Some(0);
        }
        let start = self.current.map_or(0, |_| 1);
        // Fisher–Yates with xorshift; a shuffle needs no stronger random.
        let mut state = seed | 1;
        for i in (start + 1..self.items.len()).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let j = start + (state % (i - start + 1) as u64) as usize;
            self.items.swap(i, j);
        }
    }
}

/// Compares file names as people read them: `Part 2` before `Part 10`,
/// ignoring case.
pub fn natural_order(a: &Path, b: &Path) -> Ordering {
    let key = |path: &Path| {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let mut parts = Vec::new();
        let mut chars = name.chars().peekable();
        while let Some(&c) = chars.peek() {
            let digit = c.is_ascii_digit();
            let mut part = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_digit() != digit {
                    break;
                }
                part.push(c);
                chars.next();
            }
            parts.push(if digit {
                // Leading zeros and length decide numbers before text.
                let trimmed = part.trim_start_matches('0');
                (0, format!("{:0>20}", trimmed))
            } else {
                (1, part)
            });
        }
        parts
    };
    key(a).cmp(&key(b)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn queue_paths(queue: &Queue) -> Vec<PathBuf> {
        queue
            .items()
            .iter()
            .map(|item| item.path().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn playlist_queue_keeps_streams_and_separate_tracks_in_one_file() -> anyhow::Result<()> {
        let playlist = flick_core::playlist::parse(
            Path::new("/music/mix.cue"),
            b"FILE \"album.flac\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 01:15:00\n",
        )?;
        let mut entries = playlist.entries;
        let stream = flick_core::playlist::parse(
            Path::new("/music/streams.m3u8"),
            b"#EXTM3U\n#EXTINF:25,Live stream\nhttps://example.com/live\n",
        )?;
        entries.extend(stream.entries);
        let mut queue = Queue::default();
        queue.replace_entries(entries.clone());
        assert_ne!(queue.items()[0].id, queue.items()[1].id);
        assert_eq!(queue.items()[0].entry.end, Some(75.));
        assert_eq!(queue.items()[1].entry.start, Some(75.));
        assert_eq!(queue.as_playlist().entries, entries);
        assert_eq!(queue.items()[2].title(), "Live stream");
        assert_eq!(queue.items()[2].entry.duration, Some(25.));
        let second = queue.items()[1].id;
        queue.select_id(second);
        queue.set_shuffle(true, 17);
        queue.set_shuffle(false, 17);
        assert_eq!(queue.current(), Some(1));
        queue.remove(0);
        assert_eq!(queue.playing().unwrap().entry.start, Some(75.));
        assert_eq!(queue.next(), Some(1));
        Ok(())
    }

    #[test]
    fn next_and_previous_follow_the_order_and_wrap_with_repeat() {
        let mut queue = Queue::default();
        queue.replace(paths(&["a", "b", "c"]), Path::new("b"), 1);
        assert_eq!(queue.next(), Some(2));
        assert_eq!(queue.previous(), Some(0));
        queue.select(Path::new("c"));
        assert_eq!(queue.next(), None);
        queue.repeat = true;
        assert_eq!(queue.next(), Some(0));
        queue.select(Path::new("a"));
        assert_eq!(queue.previous(), Some(2));
        // A missing video starts the queue.
        queue.replace(paths(&["x"]), Path::new("new"), 1);
        assert_eq!(queue_paths(&queue), paths(&["new", "x"]));
        assert_eq!(queue.current(), Some(0));
    }

    #[test]
    fn play_next_add_remove_and_move() {
        let mut queue = Queue::default();
        queue.replace(paths(&["a", "b", "c"]), Path::new("a"), 1);
        queue.play_next(Path::new("c"));
        assert_eq!(queue_paths(&queue), paths(&["a", "c", "b"]));
        queue.add(Path::new("d"));
        queue.add(Path::new("d"));
        assert_eq!(queue_paths(&queue), paths(&["a", "c", "b", "d"]));
        queue.remove(0);
        assert_eq!(queue.items().len(), 4, "the playing video stays");
        queue.remove(1);
        assert_eq!(queue_paths(&queue), paths(&["a", "b", "d"]));
        queue.move_item(0, 1);
        assert_eq!(queue_paths(&queue), paths(&["b", "a", "d"]));
        assert_eq!(queue.current(), Some(1));
        queue.move_item(2, 1);
        queue.move_item(0, -1);
        assert_eq!(queue_paths(&queue), paths(&["b", "a", "d"]));
        queue.play_next(Path::new("a"));
        assert_eq!(queue_paths(&queue), paths(&["b", "a", "d"]));
    }

    #[test]
    fn shuffle_keeps_every_video_and_restores_the_order() {
        let names: Vec<String> = (0..20).map(|n| format!("v{n:02}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut queue = Queue::default();
        queue.replace(paths(&names), Path::new("v05"), 7);
        queue.set_shuffle(true, 12345);
        assert_eq!(queue.items()[0].path(), Some(Path::new("v05")));
        assert_eq!(queue.current(), Some(0));
        let mut sorted = queue_paths(&queue);
        sorted.sort();
        assert_eq!(sorted, paths(&names));
        assert_ne!(queue_paths(&queue), paths(&names));
        queue.set_shuffle(false, 0);
        assert_eq!(queue_paths(&queue), paths(&names));
        assert_eq!(queue.current(), Some(5));
    }

    #[test]
    fn names_sort_as_people_read_them() {
        let mut names = paths(&[
            "Part 10.mkv",
            "part 2.mkv",
            "Part 1.mkv",
            "Extra.mkv",
            "Part 02b.mkv",
        ]);
        names.sort_by(|a, b| natural_order(a, b));
        assert_eq!(
            names,
            paths(&[
                "Extra.mkv",
                "Part 1.mkv",
                "part 2.mkv",
                "Part 02b.mkv",
                "Part 10.mkv"
            ])
        );
    }

    #[test]
    fn add_url_queues_unique_streams() {
        let mut queue = Queue::default();
        queue.add(Path::new("/videos/a.mkv"));
        queue.add_url("https://example.com/one.mp4".into());
        queue.add_url("https://example.com/one.mp4".into());
        queue.add_url("http://example.com/two.mp4".into());
        let locations: Vec<_> = queue
            .items()
            .iter()
            .map(|item| &item.entry.location)
            .collect();
        assert_eq!(
            locations,
            vec![
                &Location::File(PathBuf::from("/videos/a.mkv")),
                &Location::Url("https://example.com/one.mp4".into()),
                &Location::Url("http://example.com/two.mp4".into()),
            ]
        );
    }

    #[test]
    fn replace_url_selects_initial_stream_so_next_reaches_queued_media() {
        let mut queue = Queue::default();
        queue.replace_url("https://example.com/one.mp4".into());
        assert_eq!(queue.current(), Some(0));
        assert!(!queue.continuous);
        assert_eq!(queue.next(), None);

        queue.add_url("https://example.com/one.mp4".into());
        queue.add_url("https://example.com/two.mp4".into());
        assert_eq!(queue.items().len(), 2);
        assert_eq!(queue.current(), Some(0));
        assert_eq!(queue.next(), Some(1));
        assert!(queue.select_url("https://example.com/two.mp4"));
        assert_eq!(queue.current(), Some(1));
        assert_eq!(queue.next(), None);
        assert!(!queue.select_url("https://example.com/missing.mp4"));
    }

    #[test]
    fn queue_batch_places_explicit_items_before_inferred_episodes() {
        let mut queue = Queue::default();
        queue.replace(
            paths(&["Show.S01E01.mkv", "Show.S01E02.mkv", "Show.S01E03.mkv"]),
            Path::new("Show.S01E01.mkv"),
            1,
        );
        queue.queue_batch([
            Entry::new(Location::Url("https://example.com/next.mp4".into())),
            Entry::new(Location::File(PathBuf::from("Show.S01E03.mkv"))),
            Entry::new(Location::File(PathBuf::from("Show.S01E01.mkv"))),
            Entry::new(Location::Url("https://example.com/next.mp4".into())),
            Entry::new(Location::File(PathBuf::from("bonus.mkv"))),
        ]);

        let locations: Vec<_> = queue
            .items()
            .iter()
            .map(|item| &item.entry.location)
            .collect();
        assert_eq!(
            locations,
            vec![
                &Location::File(PathBuf::from("Show.S01E01.mkv")),
                &Location::Url("https://example.com/next.mp4".into()),
                &Location::File(PathBuf::from("Show.S01E03.mkv")),
                &Location::File(PathBuf::from("bonus.mkv")),
                &Location::File(PathBuf::from("Show.S01E02.mkv")),
            ]
        );
        assert_eq!(queue.current(), Some(0));
        assert_eq!(queue.next(), Some(1));

        // Toggling shuffle restores the exact post-batch queue order.
        let expected: Vec<_> = queue
            .items()
            .iter()
            .map(|item| item.entry.location.clone())
            .collect();
        queue.set_shuffle(true, 42);
        queue.set_shuffle(false, 42);
        let restored: Vec<_> = queue
            .items()
            .iter()
            .map(|item| item.entry.location.clone())
            .collect();
        assert_eq!(restored, expected);
        assert_eq!(queue.current(), Some(0));
    }

    #[test]
    fn queue_batch_moves_earlier_items_and_deduplicates_within_batch() {
        let mut queue = Queue::default();
        queue.replace(
            paths(&["Show.S01E01.mkv", "Show.S01E02.mkv", "Show.S01E03.mkv"]),
            Path::new("Show.S01E02.mkv"),
            1,
        );
        assert_eq!(queue.current(), Some(1));

        queue.queue_batch([
            Entry::new(Location::Url("https://example.com/first.mp4".into())),
            Entry::new(Location::File(PathBuf::from("Show.S01E01.mkv"))),
            Entry::new(Location::Url("https://example.com/first.mp4".into())),
        ]);

        let locations: Vec<_> = queue
            .items()
            .iter()
            .map(|item| &item.entry.location)
            .collect();
        assert_eq!(
            locations,
            vec![
                &Location::File(PathBuf::from("Show.S01E02.mkv")),
                &Location::Url("https://example.com/first.mp4".into()),
                &Location::File(PathBuf::from("Show.S01E01.mkv")),
                &Location::File(PathBuf::from("Show.S01E03.mkv")),
            ]
        );
        assert_eq!(queue.current(), Some(0));

        let expected: Vec<_> = queue
            .items()
            .iter()
            .map(|item| item.entry.location.clone())
            .collect();
        queue.set_shuffle(true, 99);
        queue.set_shuffle(false, 99);
        let restored: Vec<_> = queue
            .items()
            .iter()
            .map(|item| item.entry.location.clone())
            .collect();
        assert_eq!(restored, expected);
        assert_eq!(queue.current(), Some(0));
    }

    #[test]
    fn queue_batch_appends_unique_entries_to_continuous_playlist() {
        let mut queue = Queue::default();
        queue.replace_entries(vec![
            Entry::new(Location::File(PathBuf::from("track1.flac"))),
            Entry::new(Location::File(PathBuf::from("track2.flac"))),
        ]);
        queue.select(Path::new("track1.flac"));
        assert!(queue.continuous);

        queue.queue_batch([
            Entry::new(Location::File(PathBuf::from("track2.flac"))),
            Entry::new(Location::Url("https://example.com/after.mp4".into())),
            Entry::new(Location::Url("https://example.com/after.mp4".into())),
            Entry::new(Location::File(PathBuf::from("extra.mkv"))),
        ]);

        let locations: Vec<_> = queue
            .items()
            .iter()
            .map(|item| &item.entry.location)
            .collect();
        assert_eq!(
            locations,
            vec![
                &Location::File(PathBuf::from("track1.flac")),
                &Location::File(PathBuf::from("track2.flac")),
                &Location::Url("https://example.com/after.mp4".into()),
                &Location::File(PathBuf::from("extra.mkv")),
            ]
        );
        assert_eq!(queue.current(), Some(0));
        assert_eq!(queue.next(), Some(1));
    }
}
