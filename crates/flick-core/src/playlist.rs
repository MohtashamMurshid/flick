//! Read M3U, PLS, XSPF, ASX, WPL, and CUE playlists from bytes, and write
//! M3U8, PLS, and XSPF. Media paths are resolved without opening their files.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use encoding_rs::WINDOWS_1252;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, percent_encode};
use roxmltree::{Document, Node};

/// File extensions supported by the playlist reader.
pub const EXTENSIONS: &[&str] = &["m3u", "m3u8", "pls", "xspf", "asx", "wpl", "cue"];

/// A supported playlist file format.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    /// M3U text, which may use Windows-1252.
    M3u,
    /// UTF-8 M3U text.
    M3u8,
    /// Playlist File Format.
    Pls,
    /// XML Shareable Playlist Format.
    Xspf,
    /// Advanced Stream Redirector.
    Asx,
    /// Windows Media Player playlist.
    Wpl,
    /// A CD cue sheet.
    Cue,
}

impl Format {
    /// Recognize a playlist extension without reading the file.
    pub fn from_path(path: &Path) -> Option<Self> {
        Some(
            match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
                "m3u" => Self::M3u,
                "m3u8" => Self::M3u8,
                "pls" => Self::Pls,
                "xspf" => Self::Xspf,
                "asx" => Self::Asx,
                "wpl" => Self::Wpl,
                "cue" => Self::Cue,
                _ => return None,
            },
        )
    }
}

/// An ordered collection of media entries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playlist {
    /// The playlist name, if supplied.
    pub title: Option<String>,
    /// Media items in playlist order.
    pub entries: Vec<Entry>,
}

/// A media item with optional display and playback information.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The local file or remote URL.
    pub location: Location,
    /// The display title.
    pub title: Option<String>,
    /// The displayed artist.
    pub artist: Option<String>,
    /// The known playback duration, in seconds.
    pub duration: Option<f64>,
    /// The track start within the file, in seconds.
    pub start: Option<f64>,
    /// The track end within the file, in seconds.
    pub end: Option<f64>,
}

impl Entry {
    /// Create an entry with only its location.
    pub fn new(location: Location) -> Self {
        Self {
            location,
            title: None,
            artist: None,
            duration: None,
            start: None,
            end: None,
        }
    }
}

/// A location that a player can open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Location {
    /// A local path, based at the playlist folder if originally relative.
    File(PathBuf),
    /// A URL kept as written in the playlist.
    Url(String),
}

/// Parse a playlist using its contents and filename extension.
///
/// Recognizable headers take precedence over the extension. Relative paths
/// are based at the folder containing `path`, which need not exist.
pub fn parse(path: &Path, bytes: &[u8]) -> Result<Playlist> {
    let extension = Format::from_path(path);
    let text = decode(bytes, extension == Some(Format::M3u8))?;
    let first = text.trim_start();
    let folder = path.parent().unwrap_or(Path::new(""));
    let lines = first.lines().map(str::trim);
    if lines
        .clone()
        .next()
        .is_some_and(|line| line.eq_ignore_ascii_case("#EXTM3U"))
    {
        return parse_m3u(folder, &text);
    }
    if lines
        .clone()
        .find(|line| !line.is_empty() && !line.starts_with([';', '#']))
        .is_some_and(|line| line.eq_ignore_ascii_case("[playlist]"))
    {
        return parse_pls(folder, &text);
    }
    if looks_like_cue(&text) {
        return parse_cue(folder, &text);
    }
    if first.starts_with('<') || matches!(extension, Some(Format::Xspf | Format::Asx | Format::Wpl))
    {
        match Document::parse(&text) {
            Ok(doc) => {
                let root = doc.root_element();
                if named(root, "playlist") {
                    return parse_xspf(folder, root);
                }
                if named(root, "asx") {
                    return parse_asx(folder, root);
                }
                if named(root, "smil") {
                    return parse_wpl(folder, root);
                }
            }
            Err(err) if matches!(extension, Some(Format::Xspf | Format::Asx | Format::Wpl)) => {
                return Err(err).context("Invalid playlist XML");
            }
            Err(_) => {}
        }
    }

    if extension.is_none() && first.starts_with('<') {
        bail!("Unrecognized playlist XML");
    }
    match extension {
        Some(Format::M3u | Format::M3u8) => parse_m3u(folder, &text),
        Some(Format::Pls) => parse_pls(folder, &text),
        Some(Format::Cue) => parse_cue(folder, &text),
        _ => bail!("Unrecognized playlist format: {}", path.display()),
    }
}

fn decode(bytes: &[u8], utf8_only: bool) -> Result<Cow<'_, str>> {
    if !utf8_only {
        for (bom, encoding) in [
            (b"\xff\xfe", encoding_rs::UTF_16LE),
            (b"\xfe\xff", encoding_rs::UTF_16BE),
        ] {
            if let Some(body) = bytes.strip_prefix(bom) {
                return encoding
                    .decode_without_bom_handling_and_without_replacement(body)
                    .context("Invalid UTF-16 playlist");
            }
        }
    }
    let body = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match std::str::from_utf8(body) {
        Ok(text) => Ok(Cow::Borrowed(text)),
        Err(err) if utf8_only => Err(err).context("M3U8 playlists must be UTF-8"),
        Err(_) => Ok(WINDOWS_1252.decode_without_bom_handling(body).0),
    }
}

fn parse_m3u(folder: &Path, text: &str) -> Result<Playlist> {
    let mut playlist = Playlist::default();
    let mut pending = None;
    for line in text
        .lines()
        .map(str::trim_start)
        .filter(|line| !line.is_empty())
    {
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            let (duration, label) = info.split_once(',').unwrap_or((info, ""));
            let (artist, title) = label
                .split_once(" - ")
                .map_or((None, nonempty(label)), |(artist, title)| {
                    (nonempty(artist), nonempty(title))
                });
            pending = Some((seconds(duration.trim()), artist, title));
        } else if let Some(title) = line.strip_prefix("#PLAYLIST:") {
            playlist.title = nonempty(title);
        } else if !line.starts_with('#') {
            let mut entry = Entry::new(location(folder, line.trim_end(), false)?);
            if let Some((duration, artist, title)) = pending.take() {
                entry.duration = duration;
                entry.artist = artist;
                entry.title = title;
            }
            playlist.entries.push(entry);
        }
    }
    Ok(playlist)
}

#[derive(Default)]
struct PlsEntry<'a> {
    file: Option<&'a str>,
    title: Option<String>,
    duration: Option<f64>,
}

fn parse_pls(folder: &Path, text: &str) -> Result<Playlist> {
    // NumberOfEntries is advisory. Some files have gaps or a stale count.
    let mut rows = BTreeMap::<u32, PlsEntry<'_>>::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with([';', '#']) {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let field = key.trim_end_matches(|c: char| c.is_ascii_digit());
        let Ok(index) = key[field.len()..].parse::<u32>() else {
            continue;
        };
        if index == 0 {
            continue;
        }
        let value = value.trim();
        match field {
            "file" => rows.entry(index).or_default().file = Some(value),
            "title" => rows.entry(index).or_default().title = nonempty(value),
            "length" => rows.entry(index).or_default().duration = seconds(value),
            _ => {}
        }
    }
    let entries = rows
        .into_values()
        .filter_map(|row| Some((row.file.filter(|file| !file.is_empty())?, row)))
        .map(|(file, row)| {
            let mut entry = Entry::new(location(folder, file, false)?);
            entry.title = row.title;
            entry.duration = row.duration;
            Ok(entry)
        })
        .collect::<Result<_>>()?;
    Ok(Playlist {
        title: None,
        entries,
    })
}

fn parse_xspf(folder: &Path, root: Node<'_, '_>) -> Result<Playlist> {
    let mut playlist = Playlist {
        title: child_text(root, "title"),
        ..Playlist::default()
    };
    let Some(tracks) = root.children().find(|node| named(*node, "trackList")) else {
        return Ok(playlist);
    };
    for track in tracks.children().filter(|node| named(*node, "track")) {
        let Some(source) = child_text(track, "location") else {
            continue;
        };
        let mut entry = Entry::new(location(folder, &source, true)?);
        entry.title = child_text(track, "title");
        entry.artist = child_text(track, "creator");
        entry.duration = child_text(track, "duration")
            .and_then(|value| value.parse::<u64>().ok())
            .map(|ms| ms as f64 / 1_000.0);
        playlist.entries.push(entry);
    }
    Ok(playlist)
}

fn parse_asx(folder: &Path, root: Node<'_, '_>) -> Result<Playlist> {
    let mut playlist = Playlist {
        title: child_text(root, "title"),
        ..Playlist::default()
    };
    for node in root.descendants().filter(|node| named(*node, "entry")) {
        let Some(source) = node
            .children()
            .filter(|child| named(*child, "ref"))
            .find_map(|child| attribute(child, "href"))
        else {
            continue;
        };
        let mut entry = Entry::new(location(folder, source, false)?);
        entry.title = child_text(node, "title");
        playlist.entries.push(entry);
    }
    Ok(playlist)
}

fn parse_wpl(folder: &Path, root: Node<'_, '_>) -> Result<Playlist> {
    let mut playlist = Playlist {
        title: root
            .children()
            .find(|node| named(*node, "head"))
            .and_then(|head| child_text(head, "title")),
        ..Playlist::default()
    };
    for node in root.descendants().filter(|node| named(*node, "media")) {
        if let Some(source) = attribute(node, "src") {
            playlist
                .entries
                .push(Entry::new(location(folder, source, false)?));
        }
    }
    Ok(playlist)
}

fn named(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element() && node.tag_name().name().eq_ignore_ascii_case(name)
}

fn child_text(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.children()
        .filter(|child| named(*child, name))
        .find_map(|child| {
            let value: String = child
                .children()
                .filter(Node::is_text)
                .filter_map(|text| text.text())
                .collect();
            nonempty(&value)
        })
}

fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attr| attr.name().eq_ignore_ascii_case(name))
        .map(|attr| attr.value().trim())
        .filter(|value| !value.is_empty())
}

#[derive(Default)]
struct CueTrack {
    audio: bool,
    title: Option<String>,
    artist: Option<String>,
    start: Option<f64>,
}

fn cue_command(line: &str) -> (&str, &str) {
    let line = line.trim();
    line.split_once(char::is_whitespace)
        .map_or((line, ""), |(command, value)| (command, value.trim_start()))
}

fn looks_like_cue(text: &str) -> bool {
    let mut file = false;
    for line in text.lines() {
        let (command, value) = cue_command(line);
        if command.eq_ignore_ascii_case("FILE") {
            file = cue_file(value).is_some();
        } else if file && command.eq_ignore_ascii_case("TRACK") && cue_track_mode(value).is_some() {
            return true;
        }
    }
    false
}

fn parse_cue(folder: &Path, text: &str) -> Result<Playlist> {
    let mut playlist = Playlist::default();
    let mut album_artist = None;
    let mut file = None;
    let mut tracks = Vec::<CueTrack>::new();
    let mut seen_track = false;
    for line in text.lines() {
        let (command, value) = cue_command(line);
        match command.to_ascii_uppercase().as_str() {
            "FILE" => {
                append_cue_tracks(
                    &mut playlist,
                    file.as_ref(),
                    album_artist.as_deref(),
                    &tracks,
                );
                tracks.clear();
                file = cue_file(value)
                    .map(|name| location(folder, name, false))
                    .transpose()?;
            }
            "TRACK" => {
                seen_track = true;
                let audio =
                    cue_track_mode(value).is_some_and(|mode| mode.eq_ignore_ascii_case("AUDIO"));
                tracks.push(CueTrack {
                    audio,
                    ..CueTrack::default()
                });
            }
            "TITLE" => {
                if let Some(track) = tracks.last_mut() {
                    track.title = cue_text(value);
                } else if !seen_track {
                    playlist.title = cue_text(value);
                }
            }
            "PERFORMER" => {
                if let Some(track) = tracks.last_mut() {
                    track.artist = cue_text(value);
                } else if !seen_track {
                    album_artist = cue_text(value);
                }
            }
            "INDEX" => {
                let mut parts = value.split_whitespace();
                if parts.next() == Some("01")
                    && let Some(track) = tracks.last_mut()
                {
                    track.start = parts.next().and_then(cue_time);
                }
            }
            _ => {}
        }
    }
    append_cue_tracks(
        &mut playlist,
        file.as_ref(),
        album_artist.as_deref(),
        &tracks,
    );
    Ok(playlist)
}

fn cue_file(value: &str) -> Option<&str> {
    let name = if let Some(quoted) = value.strip_prefix('"') {
        quoted.split_once('"')?.0
    } else {
        value.split_whitespace().next()?
    };
    (!name.is_empty()).then_some(name)
}

fn cue_track_mode(value: &str) -> Option<&str> {
    let mut parts = value.split_whitespace();
    parts.next()?.parse::<u32>().ok()?;
    parts.next()
}

fn cue_text(value: &str) -> Option<String> {
    nonempty(
        value
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
            .unwrap_or(value),
    )
}

fn cue_time(value: &str) -> Option<f64> {
    let (minutes, rest) = value.split_once(':')?;
    let (seconds, frames) = rest.split_once(':')?;
    let (minutes, seconds, frames) = (
        minutes.parse::<u32>().ok()?,
        seconds.parse::<u32>().ok()?,
        frames.parse::<u32>().ok()?,
    );
    (seconds < 60 && frames < 75)
        .then(|| f64::from(minutes) * 60.0 + f64::from(seconds) + f64::from(frames) / 75.0)
}

fn append_cue_tracks(
    playlist: &mut Playlist,
    file: Option<&Location>,
    album_artist: Option<&str>,
    tracks: &[CueTrack],
) {
    let Some(file) = file else { return };
    let mut next_start = None;
    let mut entries = Vec::new();
    for track in tracks.iter().rev() {
        let Some(start) = track.start else { continue };
        if track.audio {
            let end = next_start.filter(|end| *end >= start);
            entries.push(Entry {
                location: file.clone(),
                title: track.title.clone(),
                artist: track
                    .artist
                    .clone()
                    .or_else(|| album_artist.map(str::to_owned)),
                duration: end.map(|end| end - start),
                start: Some(start),
                end,
            });
        }
        next_start = Some(start);
    }
    playlist.entries.extend(entries.into_iter().rev());
}

fn nonempty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn duration_value(value: f64) -> Option<f64> {
    (value.is_finite() && value >= 0.0).then_some(value)
}

fn seconds(value: &str) -> Option<f64> {
    duration_value(value.parse().ok()?)
}

fn drive_letter(text: &str) -> Option<u8> {
    match text.as_bytes() {
        [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic() => {
            Some(letter.to_ascii_uppercase())
        }
        _ => None,
    }
}

fn url_parts(text: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = text.split_once("://")?;
    let mut bytes = scheme.bytes();
    (bytes.next()?.is_ascii_alphabetic()
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte)))
    .then_some((scheme, rest))
}

fn location(folder: &Path, text: &str, uri_reference: bool) -> Result<Location> {
    ensure!(!text.contains('\0'), "NUL byte in a playlist location");
    let path = if let Some((scheme, rest)) = url_parts(text) {
        if !scheme.eq_ignore_ascii_case("file") {
            return Ok(Location::Url(text.to_owned()));
        }
        file_url_path(rest)?
    } else if uri_reference {
        decode_path(text)?
    } else if cfg!(not(windows)) {
        PathBuf::from(text.replace('\\', "/"))
    } else {
        PathBuf::from(text)
    };
    ensure!(
        !path.as_os_str().as_encoded_bytes().contains(&0),
        "NUL byte in a playlist path"
    );
    Ok(Location::File(
        if drive_letter(&path.to_string_lossy()).is_some() {
            path
        } else {
            folder.join(path)
        },
    ))
}

fn file_url_path(rest: &str) -> Result<PathBuf> {
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    if drive_letter(rest).is_some() {
        return decode_path(rest);
    }
    let (host, tail) = rest.split_once('/').context("File URL has no path")?;
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return decode_path(&format!("//{rest}"));
    }
    let tail = decode_path(tail)?;
    if drive_letter(&tail.to_string_lossy()).is_some() {
        Ok(tail)
    } else {
        Ok(Path::new("/").join(tail))
    }
}

fn decode_path(text: &str) -> Result<PathBuf> {
    let bytes = percent_decode_str(text);
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Ok(std::ffi::OsString::from_vec(bytes.collect()).into())
    }
    #[cfg(not(unix))]
    {
        Ok(PathBuf::from(
            bytes
                .decode_utf8()
                .context("Invalid UTF-8 in playlist path")?
                .as_ref(),
        ))
    }
}

fn export_path<'a>(path: &'a Path, relative_to: Option<&Path>) -> Cow<'a, Path> {
    let path = portable_file_path(path);
    let relative = relative_to.map(portable_file_path).and_then(|base| {
        if drive_letter(&path.to_string_lossy()) != drive_letter(&base.to_string_lossy()) {
            return None;
        }
        pathdiff::diff_paths(path.as_ref(), base.as_ref())
    });
    relative.map_or(path, Cow::Owned)
}

fn portable_file_path(path: &Path) -> Cow<'_, Path> {
    // Windows canonicalization uses verbatim prefixes, which have no file
    // URI equivalent. Write drive and share paths in their usual form.
    let text = path.to_string_lossy();
    let Some(tail) = text
        .strip_prefix(r"\\?\")
        .or_else(|| text.strip_prefix("//?/"))
    else {
        return Cow::Borrowed(path);
    };
    if drive_letter(tail).is_some() {
        Cow::Owned(PathBuf::from(tail.replace('\\', "/")))
    } else if let Some(unc) = tail
        .strip_prefix(r"UNC\")
        .or_else(|| tail.strip_prefix("UNC/"))
    {
        Cow::Owned(PathBuf::from(format!("//{}", unc.replace('\\', "/"))))
    } else {
        Cow::Borrowed(path)
    }
}

fn line_value(value: &str) -> Cow<'_, str> {
    if value.contains(['\r', '\n']) {
        Cow::Owned(value.replace(['\r', '\n'], " "))
    } else {
        Cow::Borrowed(value)
    }
}

fn line_location(location: &Location, relative_to: Option<&Path>, m3u: bool) -> String {
    match location {
        Location::Url(url) => line_value(url).into_owned(),
        Location::File(path) => {
            let path = export_path(path, relative_to);
            let display = path.to_string_lossy();
            if (m3u && display.trim_start().starts_with('#')) || url_parts(&display).is_some() {
                format!("./{}", line_value(&display))
            } else {
                line_value(&display).into_owned()
            }
        }
    }
}

fn exported_duration(entry: &Entry) -> Option<f64> {
    entry.duration.and_then(duration_value)
}

/// Write an extended UTF-8 M3U playlist.
///
/// Pass the destination folder to write relative paths where possible. M3U
/// stores duration and a display label, but has no field for CUE start or end.
pub fn write_m3u8(playlist: &Playlist, relative_to: Option<&Path>) -> String {
    let mut out = String::from("#EXTM3U\n");
    if let Some(title) = &playlist.title {
        let _ = writeln!(out, "#PLAYLIST:{}", line_value(title));
    }
    for entry in &playlist.entries {
        if entry.title.is_some() || entry.artist.is_some() || exported_duration(entry).is_some() {
            let title = line_value(entry.title.as_deref().unwrap_or(""));
            let duration = exported_duration(entry).unwrap_or(-1.0);
            let _ = write!(out, "#EXTINF:{duration},");
            if let Some(artist) = &entry.artist {
                let _ = write!(out, "{} - ", line_value(artist));
            }
            let _ = writeln!(out, "{title}");
        }
        let _ = writeln!(out, "{}", line_location(&entry.location, relative_to, true));
    }
    out
}

/// Write a PLS version 2 playlist with whole-second durations.
///
/// Pass the destination folder to write relative paths where possible. PLS
/// stores an entry title but has no playlist title or artist field.
pub fn write_pls(playlist: &Playlist, relative_to: Option<&Path>) -> String {
    let mut out = String::from("[playlist]\n");
    for (index, entry) in (1_usize..).zip(&playlist.entries) {
        let _ = writeln!(
            out,
            "File{index}={}",
            line_location(&entry.location, relative_to, false)
        );
        if let Some(title) = &entry.title {
            let _ = writeln!(out, "Title{index}={}", line_value(title));
        }
        let duration = exported_duration(entry).map_or(-1.0, f64::round);
        let _ = writeln!(out, "Length{index}={duration}");
    }
    let _ = writeln!(out, "NumberOfEntries={}\nVersion=2", playlist.entries.len());
    out
}

const PATH_ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

fn xspf_location(location: &Location, relative_to: Option<&Path>) -> String {
    let path = match location {
        Location::File(path) => export_path(path, relative_to),
        Location::Url(url) => return url.clone(),
    };
    let is_drive = drive_letter(&path.to_string_lossy()).is_some();
    let normalized;
    let bytes = if cfg!(windows) || is_drive {
        normalized = path.to_string_lossy().replace('\\', "/");
        normalized.as_bytes()
    } else {
        path.as_os_str().as_encoded_bytes()
    };
    if is_drive {
        format!(
            "file:///{}:{}",
            char::from(bytes[0]),
            percent_encode(&bytes[2..], PATH_ESCAPE)
        )
    } else if bytes.starts_with(b"//") {
        format!("file:{}", percent_encode(bytes, PATH_ESCAPE))
    } else if bytes.starts_with(b"/") {
        format!("file://{}", percent_encode(bytes, PATH_ESCAPE))
    } else {
        percent_encode(bytes, PATH_ESCAPE).to_string()
    }
}

fn xml_value(out: &mut String, element: &str, value: &str) {
    let _ = write!(out, "<{element}>");
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' => out.push_str("&#13;"),
            '\t'
            | '\n'
            | ' '..='\u{d7ff}'
            | '\u{e000}'..='\u{fffd}'
            | '\u{10000}'..='\u{10ffff}' => out.push(ch),
            _ => out.push('\u{fffd}'),
        }
    }
    let _ = writeln!(out, "</{element}>");
}

/// Write an XSPF version 1 playlist with millisecond durations.
///
/// Pass the destination folder to write relative URI references where
/// possible. Absolute files are written as percent-encoded file URLs.
pub fn write_xspf(playlist: &Playlist, relative_to: Option<&Path>) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<playlist version=\"1\" xmlns=\"http://xspf.org/ns/0/\">\n",
    );
    if let Some(title) = &playlist.title {
        xml_value(&mut out, "title", title);
    }
    out.push_str("<trackList>\n");
    for entry in &playlist.entries {
        out.push_str("<track>\n");
        xml_value(
            &mut out,
            "location",
            &xspf_location(&entry.location, relative_to),
        );
        if let Some(title) = &entry.title {
            xml_value(&mut out, "title", title);
        }
        if let Some(artist) = &entry.artist {
            xml_value(&mut out, "creator", artist);
        }
        if let Some(seconds) = exported_duration(entry) {
            let millis = (seconds * 1_000.0).round() as u64;
            let _ = writeln!(out, "<duration>{millis}</duration>");
        }
        out.push_str("</track>\n");
    }
    out.push_str("</trackList>\n</playlist>\n");
    out
}

#[cfg(test)]
mod tests;
