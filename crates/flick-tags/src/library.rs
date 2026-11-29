use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::{Cover, Tags};

/// An album with tracks in disc and track order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Album {
    /// The album title, or the containing folder name.
    pub title: String,
    /// The album artist, falling back to the track artist.
    pub artist: Option<String>,
    /// The first available cover in track order.
    pub cover: Option<Cover>,
    /// Tracks belonging to the album.
    pub tracks: Vec<AlbumTrack>,
}

/// A local file in an album.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AlbumTrack {
    /// Path to the media file.
    pub path: PathBuf,
    /// Track title, or the file stem when no title is tagged.
    pub title: String,
    /// The tags read from this file.
    pub tags: Tags,
}

/// Group files by album artist and title, falling back to track artist and
/// folder name. Missing disc numbers sort as disc one. Unnumbered tracks
/// follow numbered tracks on their disc.
pub fn group_albums(files: impl IntoIterator<Item = (PathBuf, Tags)>) -> Vec<Album> {
    let mut groups = BTreeMap::<_, Vec<AlbumTrack>>::new();
    for (path, tags) in files {
        let artist = nonempty(tags.album_artist.as_deref())
            .or_else(|| nonempty(tags.artist.as_deref()))
            .map(str::to_owned);
        let album = nonempty(tags.album.as_deref()).map_or_else(
            || {
                path.parent()
                    .and_then(|folder| folder.file_name())
                    .map_or_else(
                        || "Unknown Album".into(),
                        |name| name.to_string_lossy().into_owned(),
                    )
            },
            str::to_owned,
        );
        let title = nonempty(tags.title.as_deref()).map_or_else(
            || {
                path.file_stem().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                )
            },
            str::to_owned,
        );
        groups
            .entry((artist, album))
            .or_default()
            .push(AlbumTrack { path, title, tags });
    }

    groups
        .into_iter()
        .map(|((artist, title), mut tracks)| {
            tracks.sort_by(|a, b| {
                a.tags
                    .disc_number
                    .unwrap_or(1)
                    .cmp(&b.tags.disc_number.unwrap_or(1))
                    .then_with(|| {
                        a.tags
                            .track_number
                            .unwrap_or(u32::MAX)
                            .cmp(&b.tags.track_number.unwrap_or(u32::MAX))
                    })
                    .then_with(|| a.path.file_name().cmp(&b.path.file_name()))
                    .then_with(|| a.path.cmp(&b.path))
            });
            let cover = tracks.iter().find_map(|track| track.tags.cover.clone());
            Album {
                title,
                artist,
                cover,
                tracks,
            }
        })
        .collect()
}

fn nonempty(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

/// List distinct named album artists in alphabetical order.
pub fn artists(albums: &[Album]) -> Vec<&str> {
    albums
        .iter()
        .filter_map(|album| album.artist.as_deref())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Find the albums credited to an artist, preserving their input order.
pub fn albums_by_artist<'a>(
    albums: &'a [Album],
    artist: &'a str,
) -> impl Iterator<Item = &'a Album> {
    albums
        .iter()
        .filter(move |album| album.artist.as_deref() == Some(artist))
}
