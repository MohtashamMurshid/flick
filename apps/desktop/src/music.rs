use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use flick_core::library::{is_video, scan_folder_matching};
use flick_tags::{Album, Tags, is_audio};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MediaKind {
    Video,
    Audio,
}

fn media_kind(path: &Path) -> Option<MediaKind> {
    if is_audio(path) {
        Some(MediaKind::Audio)
    } else if is_video(path) {
        Some(MediaKind::Video)
    } else {
        None
    }
}

pub fn canonical_media(path: &Path) -> Result<PathBuf> {
    ensure!(
        media_kind(path).is_some(),
        "Not a supported video or audio file"
    );
    let path = path.canonicalize().context("Resolve media path")?;
    ensure!(
        path.is_file() && media_kind(&path).is_some(),
        "Choose a supported video or audio file"
    );
    Ok(path)
}

pub fn scan_media(folder: &Path) -> Result<Vec<PathBuf>> {
    scan_folder_matching(folder, |path| media_kind(path).is_some())
}

#[derive(Default)]
pub struct MediaImport {
    pub videos: Vec<PathBuf>,
    pub songs: Vec<Song>,
}

impl MediaImport {
    pub fn read(paths: Vec<PathBuf>, cache: Option<&Path>) -> Self {
        let mut media = Self::default();
        for path in paths {
            match media_kind(&path) {
                Some(MediaKind::Audio) => {
                    let tags = flick_tags::read(&path).unwrap_or_else(|error| {
                        tracing::debug!(path = %path.display(), %error, "No audio tags");
                        Tags::default()
                    });
                    media.songs.push(Song::from_tags(path, tags, cache));
                }
                Some(MediaKind::Video) => media.videos.push(path),
                None => {}
            }
        }
        media
    }

    pub fn len(&self) -> usize {
        self.videos.len() + self.songs.len()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Song {
    pub path: PathBuf,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track: Option<u32>,
    pub disc: Option<u32>,
    pub duration: Duration,
    pub poster: Option<PathBuf>,
}

impl Song {
    pub fn from_tags(path: PathBuf, tags: Tags, cache: Option<&Path>) -> Self {
        let poster = cache.zip(tags.cover).and_then(|(cache, cover)| {
            crate::thumbnails::save_cover(cache, &path, &cover)
                .map_err(|error| tracing::debug!(path = %path.display(), %error, "No cover"))
                .ok()
        });
        Self {
            path,
            title: tags.title,
            artist: tags.artist,
            album: tags.album,
            album_artist: tags.album_artist,
            track: tags.track_number,
            disc: tags.disc_number,
            duration: tags.duration,
            poster,
        }
    }

    fn tags(&self) -> Tags {
        Tags {
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            album_artist: self.album_artist.clone(),
            track_number: self.track,
            disc_number: self.disc,
            duration: self.duration,
            ..Tags::default()
        }
    }
}

pub fn albums(songs: &[Song]) -> Vec<Album> {
    flick_tags::group_albums(songs.iter().map(|song| (song.path.clone(), song.tags())))
}

pub fn album_entries(album: &Album) -> Vec<flick_core::playlist::Entry> {
    use flick_core::playlist::{Entry, Location};
    album
        .tracks
        .iter()
        .map(|track| Entry {
            title: Some(track.title.clone()),
            artist: track.tags.artist.clone().or_else(|| album.artist.clone()),
            duration: (!track.tags.duration.is_zero()).then_some(track.tags.duration.as_secs_f64()),
            ..Entry::new(Location::File(track.path.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flick_core::playlist::Location;

    #[test]
    fn mixed_import_classifies_audio_and_video_and_preserves_video_scan() -> Result<()> {
        let root = tempfile::tempdir()?;
        let video = root.path().join("A.MOV");
        let audio = root.path().join("B.FLAC");
        let text = root.path().join("C.txt");
        for path in [&video, &audio, &text] {
            std::fs::write(path, [])?;
        }
        let found = scan_media(root.path())?;
        let import = MediaImport::read(found, None);
        assert_eq!(import.videos, [video.canonicalize()?]);
        assert_eq!(import.songs[0].path, audio.canonicalize()?);
        assert_eq!(canonical_media(&audio)?, audio.canonicalize()?);
        assert!(canonical_media(&text).is_err());
        assert_eq!(
            flick_core::library::scan_folder(root.path())?,
            import.videos
        );
        Ok(())
    }

    #[test]
    fn album_queue_follows_disc_and_track_order() {
        let songs =
            [(2, 1, "three"), (1, 2, "two"), (1, 1, "one")].map(|(disc, track, title)| Song {
                path: PathBuf::from(format!("{title}.mp3")),
                title: Some(title.into()),
                album: Some("Album".into()),
                disc: Some(disc),
                track: Some(track),
                ..Song::default()
            });
        let albums = albums(&songs);
        let entries = album_entries(&albums[0]);
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.title.as_deref())
                .collect::<Vec<_>>(),
            [Some("one"), Some("two"), Some("three")]
        );
        assert_eq!(entries[1].location, Location::File(songs[1].path.clone()));
    }
}
