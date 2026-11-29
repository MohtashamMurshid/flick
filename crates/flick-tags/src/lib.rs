//! Read media properties and embedded tags, edit tags, and group tracks into
//! albums. File format support comes from Lofty; no audio is decoded.

mod library;

pub use library::{Album, AlbumTrack, albums_by_artist, artists, group_albums};

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType, TaggedFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag, TagExt, TagType};
use tempfile::NamedTempFile;

/// File extensions that identify audio when scanning a library.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "alac", "flac", "ogg", "oga", "opus", "wav", "aif", "aiff", "aifc",
    "wma", "ape", "wv", "mka", "dsf", "dff", "caf", "mpc", "tta",
];

/// Identify an audio file by its extension, without opening it.
///
/// Recognition includes formats for which Lofty cannot read tags.
pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            AUDIO_EXTENSIONS
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
        })
}

/// An embedded cover image.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cover {
    /// The MIME type, such as `image/jpeg`.
    pub mime: String,
    /// The encoded image bytes.
    pub bytes: Vec<u8>,
}

/// Embedded tags and audio properties reported for one media file.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Tags {
    /// Track title.
    pub title: Option<String>,
    /// Track artist.
    pub artist: Option<String>,
    /// Album title.
    pub album: Option<String>,
    /// Artist credited for the album.
    pub album_artist: Option<String>,
    /// Track number within the disc.
    pub track_number: Option<u32>,
    /// Number of tracks on the disc.
    pub track_total: Option<u32>,
    /// Disc number within the album.
    pub disc_number: Option<u32>,
    /// Number of discs in the album.
    pub disc_total: Option<u32>,
    /// Year from the recording date.
    pub year: Option<u32>,
    /// Genre.
    pub genre: Option<String>,
    /// Comment.
    pub comment: Option<String>,
    /// Composer.
    pub composer: Option<String>,
    /// Audio duration, or zero when unavailable.
    pub duration: Duration,
    /// Audio bitrate in kilobits per second, falling back to overall bitrate.
    pub bitrate: Option<u32>,
    /// Sample rate in hertz.
    pub sample_rate: Option<u32>,
    /// Number of audio channels.
    pub channels: Option<u8>,
    /// Bits per sample.
    pub bit_depth: Option<u8>,
    /// Front cover, or the first embedded picture if no front cover is marked.
    pub cover: Option<Cover>,
}

/// Changes to make to embedded tags.
///
/// `None` leaves a field alone, `Some(None)` clears it, and
/// `Some(Some(value))` sets it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TagEdits {
    /// Track title.
    pub title: Option<Option<String>>,
    /// Track artist.
    pub artist: Option<Option<String>>,
    /// Album title.
    pub album: Option<Option<String>>,
    /// Artist credited for the album.
    pub album_artist: Option<Option<String>>,
    /// Year from the recording date.
    pub year: Option<Option<u32>>,
    /// Genre.
    pub genre: Option<Option<String>>,
    /// Track number within the disc.
    pub track: Option<Option<u32>>,
    /// Number of tracks on the disc.
    pub track_total: Option<Option<u32>>,
    /// Disc number within the album.
    pub disc: Option<Option<u32>>,
    /// Number of discs in the album.
    pub disc_total: Option<Option<u32>>,
    /// Comment.
    pub comment: Option<Option<String>>,
    /// A new front cover, or a request to remove the picture returned by
    /// [`read`]. Other embedded pictures may become the displayed cover.
    pub cover: Option<Option<Cover>>,
}

/// Read the tags and audio properties of a local media file.
///
/// MP4, M4V, and MOV files can carry iTunes-style `ilst` tags. If Lofty
/// can read those tags without audio properties, return the tags alone.
pub fn read(path: &Path) -> Result<Tags> {
    let read_file = || -> Result<Tags> {
        ensure!(fs::metadata(path)?.is_file(), "Expected a media file");
        let mut file = File::open(path)?;
        let mut probe = Probe::new(BufReader::new(&mut file)).guess_file_type()?;
        if probe.file_type().is_none() && is_mp4_path(path) {
            probe = probe.set_file_type(FileType::Mp4);
        }
        let mp4 = probe.file_type() == Some(FileType::Mp4);
        let tagged = match lofty_call(|| Ok(probe.read()?)) {
            Err(_) if mp4 => {
                file.rewind()?;
                lofty_call(|| {
                    Ok(
                        Probe::with_file_type(BufReader::new(&mut file), FileType::Mp4)
                            .options(ParseOptions::new().read_properties(false))
                            .read()?,
                    )
                })?
            }
            result => result?,
        };
        Ok(read_tags(&tagged))
    };
    read_file().with_context(|| format!("Reading tags from {}", path.display()))
}

fn is_mp4_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["mp4", "m4v", "mov", "m4a", "m4b"]
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
        })
}

// Keep a panic in a third-party parser or writer from escaping the file boundary.
fn lofty_call<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f))
        .map_err(|_| anyhow!("Lofty could not process the media file"))?
}

fn ordered_tags(file: &TaggedFile) -> impl Iterator<Item = &Tag> + Clone {
    let primary = file.primary_tag_type();
    file.primary_tag().into_iter().chain(
        file.tags()
            .iter()
            .filter(move |tag| tag.tag_type() != primary),
    )
}

fn preferred_picture(file: &TaggedFile) -> Option<(TagType, usize, &Picture)> {
    let pictures = ordered_tags(file).flat_map(|tag| {
        tag.pictures()
            .iter()
            .enumerate()
            .map(|(index, picture)| (tag.tag_type(), index, picture))
    });
    pictures
        .clone()
        .find(|(_, _, picture)| picture.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures.into_iter().next())
}

fn read_tags(file: &TaggedFile) -> Tags {
    let tags = ordered_tags(file);
    let text = |key| {
        tags.clone()
            .filter_map(|tag| tag.get_string(key))
            .find(|value| !value.trim().is_empty())
            .map(str::to_owned)
    };
    let number =
        |value: fn(&Tag) -> Option<u32>| tags.clone().filter_map(value).find(|number| *number > 0);
    let properties = file.properties();
    Tags {
        title: text(ItemKey::TrackTitle),
        artist: text(ItemKey::TrackArtist),
        album: text(ItemKey::AlbumTitle),
        album_artist: text(ItemKey::AlbumArtist),
        track_number: number(Tag::track),
        track_total: number(Tag::track_total),
        disc_number: number(Tag::disk),
        disc_total: number(Tag::disk_total),
        year: tags
            .clone()
            .find_map(|tag| tag.date().map(|date| u32::from(date.year))),
        genre: text(ItemKey::Genre),
        comment: text(ItemKey::Comment),
        composer: text(ItemKey::Composer),
        duration: properties.duration(),
        bitrate: properties
            .audio_bitrate()
            .or_else(|| properties.overall_bitrate()),
        sample_rate: properties.sample_rate(),
        channels: properties.channels(),
        bit_depth: properties.bit_depth(),
        cover: preferred_picture(file).map(|(_, _, picture)| Cover {
            mime: picture
                .mime_type()
                .map_or("application/octet-stream", MimeType::as_str)
                .to_owned(),
            bytes: picture.data().to_vec(),
        }),
    }
}

static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Apply tag edits to a local file, keeping fields outside the edits.
///
/// Edits in this process are serialized. The edited copy replaces the original
/// after Lofty writes it successfully. A symlink is followed to its target.
/// A field that cannot be stored or cleared returns an error.
pub fn write(path: &Path, edits: &TagEdits) -> Result<()> {
    if *edits == TagEdits::default() {
        return Ok(());
    }
    let write_file = || -> Result<()> {
        let _guard = WRITE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let destination = fs::canonicalize(path)?;
        let metadata = fs::metadata(&destination)?;
        ensure!(metadata.is_file(), "Expected a media file");
        let mut source = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&destination)?;
        let mut copy =
            NamedTempFile::new_in(destination.parent().context("Media file has no folder")?)?;
        io::copy(&mut source, copy.as_file_mut())?;
        copy.as_file_mut().rewind()?;

        let tagged = lofty_call(|| {
            let mut probe = Probe::new(BufReader::new(copy.as_file_mut()))
                .guess_file_type()?
                .options(ParseOptions::new().read_properties(false));
            if probe.file_type().is_none() && is_mp4_path(path) {
                probe = probe.set_file_type(FileType::Mp4);
            }
            Ok(probe.read()?)
        })?;
        let changed = apply_edits(&tagged, edits)?;
        if changed.is_empty() {
            return Ok(());
        }
        let options = WriteOptions::new().respect_read_only(false);
        for tag in changed {
            copy.as_file_mut().rewind()?;
            lofty_call(|| Ok(tag.save_to(copy.as_file_mut(), options)?))?;
        }

        copy.as_file().set_permissions(metadata.permissions())?;
        copy.as_file().sync_all()?;
        let current = fs::metadata(&destination)?;
        ensure!(
            current.len() == metadata.len() && current.modified()? == metadata.modified()?,
            "Media file changed while editing tags"
        );
        drop(source);
        copy.persist(&destination).map_err(|err| err.error)?;
        Ok(())
    };
    write_file().with_context(|| format!("Writing tags to {}", path.display()))
}

fn apply_edits(file: &TaggedFile, edits: &TagEdits) -> Result<Vec<Tag>> {
    let primary = file.primary_tag_type();
    let mut changes = Vec::new();
    for (key, value) in edited_fields(edits)? {
        if let Some(value) = value {
            if primary == TagType::Mp4Ilst && key.is_numeric() {
                ensure!(
                    value.parse::<u16>().is_ok(),
                    "{key:?} exceeds the MP4 tag range"
                );
            }
            let tag = editable_tag(file, &mut changes, primary)?;
            if key == ItemKey::RecordingDate {
                tag.remove_key(ItemKey::Year);
            }
            ensure!(
                tag.insert_text(key, value),
                "{key:?} cannot be stored in this tag format"
            );
        } else {
            for tag in file.tags().iter().filter(|tag| tag.contains(key)) {
                editable_tag(file, &mut changes, tag.tag_type())?.remove_key(key);
            }
        }
    }

    if let Some(cover) = &edits.cover {
        if let Some(cover) = cover {
            let mut picture = Picture::from_reader(&mut cover.bytes.as_slice())?;
            ensure!(
                picture
                    .mime_type()
                    .is_some_and(|mime| mime.as_str().eq_ignore_ascii_case(&cover.mime)),
                "Cover MIME type does not match the image bytes"
            );
            if primary == TagType::Mp4Ilst {
                ensure!(
                    matches!(
                        picture.mime_type(),
                        Some(MimeType::Png | MimeType::Jpeg | MimeType::Bmp | MimeType::Gif)
                    ),
                    "This cover image format cannot be stored in MP4"
                );
            }
            picture.set_pic_type(PictureType::CoverFront);
            let tag = editable_tag(file, &mut changes, primary)?;
            let index = if primary == TagType::Mp4Ilst {
                0
            } else {
                tag.pictures()
                    .iter()
                    .position(|picture| picture.pic_type() == PictureType::CoverFront)
                    .unwrap_or(tag.pictures().len())
            };
            tag.set_picture(index, picture);
        } else if let Some((tag_type, index, _)) = preferred_picture(file) {
            editable_tag(file, &mut changes, tag_type)?.remove_picture(index);
        }
    }
    Ok(changes)
}

fn editable_tag<'a>(
    file: &TaggedFile,
    changes: &'a mut Vec<Tag>,
    tag_type: TagType,
) -> Result<&'a mut Tag> {
    ensure!(
        file.tag_support(tag_type).is_writable(),
        "Cannot edit {tag_type:?} tags in this file"
    );
    let index = changes
        .iter()
        .position(|tag| tag.tag_type() == tag_type)
        .unwrap_or_else(|| {
            let index = changes.len();
            changes.push(
                file.tag(tag_type)
                    .cloned()
                    .unwrap_or_else(|| Tag::new(tag_type)),
            );
            index
        });
    Ok(&mut changes[index])
}

fn edited_fields(edits: &TagEdits) -> Result<Vec<(ItemKey, Option<String>)>> {
    let text = [
        (ItemKey::TrackTitle, &edits.title),
        (ItemKey::TrackArtist, &edits.artist),
        (ItemKey::AlbumTitle, &edits.album),
        (ItemKey::AlbumArtist, &edits.album_artist),
        (ItemKey::Genre, &edits.genre),
        (ItemKey::Comment, &edits.comment),
    ];
    let mut fields: Vec<_> = text
        .into_iter()
        .filter_map(|(key, edit)| edit.as_ref().map(|value| (key, value.clone())))
        .collect();

    let numbers = [
        (ItemKey::TrackNumber, edits.track),
        (ItemKey::TrackTotal, edits.track_total),
        (ItemKey::DiscNumber, edits.disc),
        (ItemKey::DiscTotal, edits.disc_total),
    ];
    for (key, edit) in numbers {
        if let Some(value) = edit {
            ensure!(value != Some(0), "{key:?} must be positive");
            fields.push((key, value.map(|number| number.to_string())));
        }
    }
    if let Some(year) = edits.year {
        ensure!(
            year.is_none_or(|year| (1..=9999).contains(&year)),
            "Year must be between 1 and 9999"
        );
        if year.is_none() {
            fields.push((ItemKey::Year, None));
        }
        fields.push((
            ItemKey::RecordingDate,
            year.map(|year| format!("{year:04}")),
        ));
    }
    Ok(fields)
}

#[cfg(test)]
mod tests;
