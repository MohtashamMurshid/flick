//! Plain subtitle cues and the sidecar formats the native player can draw.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The next main-thread update needed for a selected subtitle track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wake {
    Boundary(f64),
    Seeking,
    Animated,
}

/// The picture the overlay draws into, and the libmpv settings that scale
/// and move bitmap and styled subtitles: `sub-scale`, `sub-pos`, and
/// `sub-ass-override`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The picture in device pixels.
    pub size: (u32, u32),
    pub scale: f32,
    /// 100 is the bottom; Flick lowers it to clear the controls.
    pub position: u32,
    /// The user's style replaces styled subtitles' own.
    pub restyle: bool,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            size: (0, 0),
            scale: 1.,
            position: 100,
            restyle: false,
        }
    }
}

#[derive(Default, PartialEq)]
pub struct Display {
    pub primary: Vec<Arc<Caption>>,
    pub secondary: Vec<Arc<Caption>>,
    pub bitmaps: Vec<crate::native_subtitles::bitmap::Bitmap>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Caption {
    pub text: String,
    pub spans: Vec<Span>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Span {
    pub len: usize,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Debug)]
pub struct Cue {
    start: f64,
    end: f64,
    caption: Arc<Caption>,
}

impl Cue {
    pub fn new(start: f64, end: f64, caption: Caption) -> Option<Self> {
        (start.is_finite() && end.is_finite() && start < end && !caption.text.trim().is_empty())
            .then(|| Self {
                start,
                end,
                caption: Arc::new(caption),
            })
    }
}

#[derive(Default)]
pub struct Timeline {
    cues: Vec<Cue>,
    /// Highest cue end through this index, for seeking across overlaps.
    ends: Vec<f64>,
}

impl Timeline {
    pub fn extend(&mut self, cues: Vec<Cue>) {
        self.cues.extend(cues);
        self.cues.sort_by(|a, b| a.start.total_cmp(&b.start));
        self.ends.clear();
        let mut end = f64::NEG_INFINITY;
        self.ends.extend(self.cues.iter().map(|cue| {
            end = end.max(cue.end);
            end
        }));
    }

    pub fn at(&self, position: f64, delay: f64) -> (Vec<Arc<Caption>>, Option<f64>) {
        let time = position - delay;
        let first = self.ends.partition_point(|end| *end <= time);
        let last = self.cues.partition_point(|cue| cue.start <= time);
        let mut next = self.cues.get(last).map_or(f64::INFINITY, |cue| cue.start);
        let active = self.cues[first..last]
            .iter()
            .filter(|cue| cue.end > time)
            .map(|cue| {
                next = next.min(cue.end);
                cue.caption.clone()
            })
            .collect();
        (active, next.is_finite().then_some(next + delay))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Srt,
    Vtt,
    WebmVtt,
    Ass,
    StyledAss,
    Pgs,
    VobSub,
    /// DVB bitmap subtitles, from transport streams and Matroska.
    Dvb,
}

impl Format {
    pub fn sidecar(path: &Path) -> Option<Self> {
        match extension(path).as_str() {
            "srt" | "utf" | "utf8" | "utf-8" => Some(Self::Srt),
            "vtt" => Some(Self::Vtt),
            "ass" | "ssa" => Some(Self::Ass),
            "sup" | "pgs" => Some(Self::Pgs),
            "idx" if crate::native_subtitles::vobsub::pair(path, "sub").is_some() => {
                Some(Self::VobSub)
            }
            _ => None,
        }
    }

    pub fn mkv(codec: &str, private: Option<&[u8]>) -> Option<Self> {
        match codec {
            "S_TEXT/UTF8" => Some(Self::Srt),
            "D_WEBVTT/SUBTITLES" | "D_WEBVTT/CAPTIONS" => Some(Self::WebmVtt),
            "S_TEXT/WEBVTT"
                if private.is_none_or(|data| {
                    std::str::from_utf8(data).is_ok_and(|s| vtt_header(s).is_ok())
                }) =>
            {
                Some(Self::Vtt)
            }
            "S_TEXT/ASS" | "S_TEXT/SSA"
                if private.is_some_and(|data| {
                    !data.is_empty()
                        && data.len() <= 16 * 1024 * 1024
                        && std::str::from_utf8(data).is_ok()
                }) =>
            {
                Some(if ass_header(std::str::from_utf8(private?).ok()?).is_ok() {
                    Self::Ass
                } else {
                    Self::StyledAss
                })
            }
            "S_HDMV/PGS" => Some(Self::Pgs),
            "S_DVBSUB" => Some(Self::Dvb),
            "S_VOBSUB"
                if private
                    .and_then(|data| std::str::from_utf8(data).ok())
                    .is_some_and(|text| {
                        crate::native_subtitles::vobsub::Palette::parse(text).is_ok()
                    }) =>
            {
                Some(Self::VobSub)
            }
            _ => None,
        }
    }

    pub fn parse(self, text: &str) -> Result<Vec<Cue>> {
        let text = normalize(text);
        match self {
            Self::Srt | Self::Vtt => timed_text(self, &text),
            Self::Ass => ass(&text),
            _ => bail!("This subtitle format requires a dedicated decoder"),
        }
    }

    pub fn mkv_caption(self, payload: &[u8]) -> Result<Caption> {
        let text = normalize(std::str::from_utf8(payload)?);
        if self == Self::Ass {
            // Matroska replaces the dialogue times with Block timing and
            // prefixes the remaining fields with ReadOrder and Layer.
            let fields: Vec<_> = text.splitn(9, ',').collect();
            ensure!(fields.len() == 9, "Invalid Matroska ASS dialogue");
            return ass_dialogue(fields[2], &fields[4..7], fields[7], fields[8]);
        }
        if self == Self::WebmVtt {
            // FFmpeg also uses the WebM mapping when writing .mkv. Its
            // payload leads with a cue identifier and a cue settings line.
            let mut parts = text.splitn(3, '\n');
            let _identifier = parts.next();
            let settings = parts.next().context("Missing WebM WebVTT settings line")?;
            ensure!(
                settings.trim().is_empty(),
                "WebVTT cue uses custom placement"
            );
            return markup(parts.next().context("Missing WebM WebVTT cue text")?);
        }
        markup(&text)
    }
}

pub fn decode(bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let (pairs, spare) = bytes[2..].as_chunks::<2>();
        ensure!(spare.is_empty(), "Truncated UTF-16 subtitle");
        let little = bytes[0] == 0xff;
        let units = pairs.iter().map(|&pair| {
            if little {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        });
        Ok(char::decode_utf16(units).collect::<Result<String, _>>()?)
    } else {
        Ok(std::str::from_utf8(bytes)?.to_owned())
    }
}

impl Caption {
    pub fn plain(text: &str) -> Self {
        let mut caption = Self::default();
        push(&mut caption, &normalize(text), false, false, false);
        caption
    }
}

fn normalize(text: &str) -> String {
    text.trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

#[derive(Debug)]
pub struct Sidecar {
    pub path: PathBuf,
    pub language: String,
    pub format: Option<Format>,
}

pub fn sidecars(video: &Path) -> Vec<Sidecar> {
    // libmpv 0.42's sub-auto-exts, with .sup also recognized in older builds.
    const EXTENSIONS: &[&str] = &[
        "ass", "idx", "lrc", "mks", "pgs", "rt", "sbv", "scc", "smi", "srt", "srv3", "ssa", "sub",
        "sup", "utf", "utf-8", "utf8", "vtt", "ytt",
    ];
    let Some(stem) = video
        .file_stem()
        .map(|stem| stem.to_string_lossy().trim().to_lowercase())
    else {
        return Vec::new();
    };
    if stem.is_empty() {
        return Vec::new();
    }
    let folder = video
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut found = Vec::new();
    let mut dirs = std::collections::HashSet::new();
    for path in std::iter::once(folder.to_owned()).chain(
        crate::playback::SUBTITLE_FOLDERS
            .split([':', ';'])
            .map(|name| folder.join(name)),
    ) {
        // Case-insensitive volumes can resolve both "subs" and "Subs".
        let Ok(real) = path.canonicalize() else {
            continue;
        };
        if !dirs.insert(real) {
            continue;
        }
        let Ok(entries) = path.read_dir() else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !EXTENSIONS.contains(&extension(&path).as_str()) || !path.is_file() {
                continue;
            }
            if extension(&path) == "sub"
                && crate::native_subtitles::vobsub::pair(&path, "idx").is_some()
            {
                continue;
            }
            let name = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .trim()
                .to_lowercase();
            let suffix = name.strip_prefix(&stem).unwrap_or_default();
            let language = suffix
                .trim_start_matches([' ', '.', '_', '-', '(', '['])
                .split([' ', '.', '_', ')', ']'])
                .next()
                .filter(|part| {
                    part.split('-').next().is_some_and(|lang| {
                        (2..=3).contains(&lang.len())
                            && lang.bytes().all(|c| c.is_ascii_alphabetic())
                    })
                })
                .unwrap_or_default()
                .to_owned();
            let priority = if name == stem {
                3
            } else if !language.is_empty() {
                2
            } else if name.contains(&stem) {
                1
            } else {
                continue;
            };
            found.push((
                priority,
                Sidecar {
                    format: Format::sidecar(&path),
                    path,
                    language,
                },
            ));
        }
    }
    found.sort_by(|(a, left), (b, right)| b.cmp(a).then_with(|| left.path.cmp(&right.path)));
    found.into_iter().map(|(_, file)| file).collect()
}

fn timestamp(value: &str) -> Option<f64> {
    let (clock, fraction) = value.rsplit_once([',', '.'])?;
    if fraction.is_empty() || fraction.len() > 3 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut parts = clock.rsplit(':');
    let seconds = parts.next()?.parse::<u32>().ok()?;
    let minutes = parts.next()?.parse::<u32>().ok()?;
    let hours = parts
        .next()
        .map_or(Some(0), |value| value.parse::<u32>().ok())?;
    (seconds < 60 && minutes < 60 && parts.next().is_none()).then_some(
        f64::from(hours) * 3600.
            + f64::from(minutes * 60 + seconds)
            + fraction.parse::<f64>().ok()? / 10f64.powi(fraction.len() as i32),
    )
}

fn vtt_header(text: &str) -> Result<()> {
    ensure!(
        !text.lines().any(|line| {
            let line = line.trim();
            matches!(line, "STYLE" | "REGION")
                || line.starts_with("Region:")
                || line.starts_with("X-TIMESTAMP-MAP")
        }),
        "WebVTT uses custom styling, regions or a timestamp map"
    );
    Ok(())
}

fn timed_text(format: Format, text: &str) -> Result<Vec<Cue>> {
    let mut lines = text.lines().peekable();
    if format == Format::Vtt {
        let signature = lines.next().context("Missing WebVTT header")?;
        ensure!(
            signature.split_whitespace().next() == Some("WEBVTT"),
            "Invalid WebVTT header"
        );
        let header = lines
            .by_ref()
            .take_while(|line| !line.trim().is_empty())
            .collect::<Vec<_>>();
        vtt_header(&header.join("\n"))?;
    }
    let mut cues = Vec::new();
    while let Some(line) = lines.next() {
        if line.trim().is_empty() {
            continue;
        }
        if format == Format::Vtt {
            ensure!(
                !matches!(line.trim(), "STYLE" | "REGION"),
                "WebVTT uses styles or regions"
            );
            if line == "NOTE" || line.starts_with("NOTE ") || line.starts_with("NOTE\t") {
                lines
                    .by_ref()
                    .take_while(|line| !line.trim().is_empty())
                    .for_each(drop);
                continue;
            }
        }
        let timing = if line.contains("-->") {
            line
        } else {
            lines.next().context("Missing subtitle timing")?
        };
        let (start, end) = timing
            .split_once("-->")
            .context("Missing subtitle timing")?;
        let mut end_parts = end.split_whitespace();
        let start = timestamp(start.trim()).context("Invalid subtitle start")?;
        let end = end_parts
            .next()
            .and_then(timestamp)
            .context("Invalid subtitle end")?;
        ensure!(
            end_parts.next().is_none(),
            "Subtitle cue uses custom placement"
        );
        let content = lines
            .by_ref()
            .take_while(|line| !line.trim().is_empty())
            .collect::<Vec<_>>();
        if let Some(cue) = Cue::new(start, end, markup(&content.join("\n"))?) {
            cues.push(cue);
        }
    }
    Ok(cues)
}

fn markup(mut text: &str) -> Result<Caption> {
    let mut caption = Caption::default();
    let (mut bold, mut italic, mut underline) = (false, false, false);
    while !text.is_empty() {
        if let Some(tag) = text.strip_prefix('<').and_then(|text| text.split_once('>')) {
            match tag.0.to_ascii_lowercase().as_str() {
                "b" => bold = true,
                "/b" => bold = false,
                "i" => italic = true,
                "/i" => italic = false,
                "u" => underline = true,
                "/u" => underline = false,
                "br" | "br/" | "br /" => push(&mut caption, "\n", bold, italic, underline),
                "/c" | "/v" | "/lang" | "c" => {}
                name if name.starts_with("c.")
                    || name.starts_with("v ")
                    || name.starts_with("lang ") => {}
                _ => bail!("Subtitle cue uses unsupported markup"),
            }
            text = tag.1;
            continue;
        }
        if let Some((entity, rest)) = text.strip_prefix('&').and_then(|text| text.split_once(';'))
            && let Some(character) = entity_char(entity)
        {
            push(
                &mut caption,
                character.encode_utf8(&mut [0; 4]),
                bold,
                italic,
                underline,
            );
            text = rest;
            continue;
        }
        let first = text.chars().next().unwrap();
        let end = text[first.len_utf8()..]
            .find(['<', '&'])
            .map_or(text.len(), |i| i + first.len_utf8());
        push(&mut caption, &text[..end], bold, italic, underline);
        text = &text[end..];
    }
    Ok(caption)
}

fn entity_char(entity: &str) -> Option<char> {
    Some(match entity {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "lrm" => '\u{200e}',
        "rlm" => '\u{200f}',
        _ => {
            let number = entity.strip_prefix('#')?;
            let code = if let Some(hex) = number.strip_prefix(['x', 'X']) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                number.parse().ok()?
            };
            char::from_u32(code)?
        }
    })
}

fn push(caption: &mut Caption, text: &str, bold: bool, italic: bool, underline: bool) {
    if text.is_empty() {
        return;
    }
    caption.text.push_str(text);
    if let Some(last) = caption.spans.last_mut()
        && (last.bold, last.italic, last.underline) == (bold, italic, underline)
    {
        last.len += text.len();
    } else {
        caption.spans.push(Span {
            len: text.len(),
            bold,
            italic,
            underline,
        });
    }
}

fn ass_header(text: &str) -> Result<()> {
    // Accept unstyled ASS (including the default FFmpeg SRT conversion)
    // and SSA's original Default style. Any custom style goes to libass.
    let mut styles = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("Style:"));
    if let Some(style) = styles.next() {
        let fields: Vec<_> = style.split(',').map(str::trim).collect();
        ensure!(
            styles.next().is_none() && default_ass_style(&fields),
            "ASS uses custom styles"
        );
    }
    ensure!(
        !text.lines().any(|line| {
            matches!(line.trim(), "[Fonts]" | "[Graphics]")
                || line.trim().starts_with("WrapStyle:")
                    && line
                        .trim()
                        .strip_prefix("WrapStyle:")
                        .is_some_and(|value| value.trim() != "0")
        }),
        "ASS uses custom fonts, graphics or wrapping"
    );
    Ok(())
}

fn default_ass_style(fields: &[&str]) -> bool {
    match fields {
        [
            name,
            "Arial",
            "16" | "20",
            primary,
            secondary,
            outline,
            back,
            "0",
            "0",
            "0",
            "0",
            "100",
            "100",
            "0",
            "0",
            "1",
            "1" | "2",
            "0" | "2",
            "2",
            "10",
            "10",
            "10",
            "1",
        ] => {
            name.eq_ignore_ascii_case("Default")
                && [primary, secondary].iter().all(|value| {
                    matches!(
                        value.to_ascii_lowercase().as_str(),
                        "&hffffff" | "&h00ffffff"
                    )
                })
                && [outline, back].iter().all(|value| {
                    matches!(value.to_ascii_lowercase().as_str(), "&h0" | "&h00000000")
                })
        }
        [
            name,
            "Arial",
            "20",
            "16777215",
            "65535",
            "0",
            "0",
            "0",
            "0",
            "1",
            "2",
            "2",
            "2",
            "10",
            "10",
            "10",
            "0",
            "1",
        ] => name.eq_ignore_ascii_case("Default"),
        _ => false,
    }
}

fn ass(text: &str) -> Result<Vec<Cue>> {
    ass_header(text)?;
    let mut cues = Vec::new();
    let mut events = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            events = line.eq_ignore_ascii_case("[Events]");
        }
        if !events {
            continue;
        }
        if let Some(format) = line.strip_prefix("Format:") {
            let fields: Vec<_> = format.split(',').map(str::trim).collect();
            ensure!(
                matches!(
                    fields.as_slice(),
                    [
                        "Layer" | "Marked",
                        "Start",
                        "End",
                        "Style",
                        "Name" | "Actor",
                        "MarginL",
                        "MarginR",
                        "MarginV",
                        "Effect",
                        "Text"
                    ]
                ),
                "ASS uses a custom dialogue format"
            );
        }
        let Some(line) = line.strip_prefix("Dialogue:") else {
            continue;
        };
        let fields: Vec<_> = line.splitn(10, ',').collect();
        ensure!(fields.len() == 10, "Invalid ASS dialogue");
        let start = timestamp(fields[1].trim()).context("Invalid ASS start")?;
        let end = timestamp(fields[2].trim()).context("Invalid ASS end")?;
        let caption = ass_dialogue(fields[3], &fields[5..8], fields[8], fields[9])?;
        if let Some(cue) = Cue::new(start, end, caption) {
            cues.push(cue);
        }
    }
    ensure!(!cues.is_empty(), "No ASS dialogue");
    Ok(cues)
}

fn ass_dialogue(style: &str, margins: &[&str], effect: &str, text: &str) -> Result<Caption> {
    ensure!(
        style
            .trim()
            .trim_start_matches('*')
            .eq_ignore_ascii_case("Default")
            && margins
                .iter()
                .all(|margin| margin.trim().parse::<u32>() == Ok(0))
            && effect.trim().is_empty(),
        "ASS dialogue uses custom styling"
    );
    let mut caption = Caption::default();
    let (mut bold, mut italic) = (false, false);
    for (index, part) in text.split('{').enumerate() {
        let content = if index == 0 {
            part
        } else {
            let (tags, content) = part.split_once('}').context("Unterminated ASS override")?;
            ensure!(tags.starts_with('\\'), "Unsupported ASS override");
            for tag in tags[1..].split('\\') {
                match tag {
                    "b1" => bold = true,
                    "b0" => bold = false,
                    "i1" => italic = true,
                    "i0" => italic = false,
                    "r" | "rDefault" => {
                        bold = false;
                        italic = false;
                    }
                    _ => bail!("ASS dialogue uses custom overrides"),
                }
            }
            content
        };
        push(
            &mut caption,
            &content
                .replace("\\N", "\n")
                .replace("\\n", "\n")
                .replace("\\h", "\u{a0}"),
            bold,
            italic,
            false,
        );
    }
    Ok(caption)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_reads_bom_crlf_multiline_tags_and_overlaps() {
        let cues = Format::Srt.parse(concat!(
            "\u{feff}1\r\n00:01:02,050 --> 00:01:04,550\r\n<b>أهلاً</b> &amp; <i>世界</i>\r\nnext line\r\n\r\n",
            "2\r\n00:01:03,000 --> 00:01:03,750\r\n<u>second</u>\r\n"
        )).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[0].start, cues[0].end), (62.05, 64.55));
        assert_eq!(cues[0].caption.text, "أهلاً & 世界\nnext line");
        assert!(cues[0].caption.spans[0].bold);
        assert!(cues[0].caption.spans[2].italic);
        assert!(cues[1].caption.spans[0].underline);
    }

    #[test]
    fn webvtt_reads_short_and_long_clocks_and_skips_notes() {
        let cues = Format::Vtt.parse(concat!(
            "\u{feff}WEBVTT example\r\n\r\nNOTE comment\r\nnot a cue\r\n\r\n",
            "identifier\r\n00:01.500 --> 00:03.750\r\n<v Speaker><c.film>Hello</c> <i>there</i>\r\nline &lt;two&gt;\r\n\r\n",
            "01:10:00.000 --> 01:10:02.125\r\nlast"
        )).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[0].start, cues[0].end), (1.5, 3.75));
        assert_eq!(cues[0].caption.text, "Hello there\nline <two>");
        assert!(cues[0].caption.spans[1].italic);
        assert_eq!((cues[1].start, cues[1].end), (4200., 4202.125));
        assert!(
            Format::Vtt
                .parse("WEBVTT\n\nSTYLE\n::cue {color: red}\n")
                .is_err()
        );
    }

    #[test]
    fn ass_reads_plain_dialogue_and_leaves_custom_styles_to_libass() {
        let content = concat!(
            "\u{feff}[Script Info]\r\nScriptType: v4.00+\r\n[V4+ Styles]\r\n",
            "Style: Default,Arial,16,&Hffffff,&Hffffff,&H0,&H0,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,1\r\n",
            "[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
            "Dialogue: 0,0:00:01.05,0:00:04.50,Default,,0,0,0,,{\\i1}one, two{\\i0}\\Nthree\\hfour\r\n",
        );
        let cues = Format::Ass.parse(content).unwrap();
        assert_eq!((cues[0].start, cues[0].end), (1.05, 4.5));
        assert_eq!(cues[0].caption.text, "one, two\nthree\u{a0}four");
        assert!(cues[0].caption.spans[0].italic);
        assert!(
            Format::Ass
                .parse(&content.replace("Arial", "Custom Font"))
                .is_err()
        );
        assert!(
            Format::Ass
                .parse(&content.replace("\\i1", "\\pos(500,30)"))
                .is_err()
        );
        let ssa = "[Events]\nFormat: Marked, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: Marked=0,0:00:00.01,0:00:01.25,*Default,,0000,0000,0000,,line";
        assert_eq!(Format::Ass.parse(ssa).unwrap()[0].start, 0.01);
    }

    #[test]
    fn timeline_handles_seeks_endpoints_overlaps_and_delay() {
        let cues = Format::Srt
            .parse(concat!(
                "1\n00:00:01,000 --> 00:00:06,000\nouter\n\n",
                "2\n00:00:02,000 --> 00:00:04,000\ninner\n\n",
                "3\n00:00:07,000 --> 00:00:08,000\nlast\n",
            ))
            .unwrap();
        let mut timeline = Timeline::default();
        timeline.extend(cues);
        let check = |position, delay, expected: &[&str], boundary| {
            let (shown, next) = timeline.at(position, delay);
            assert_eq!(
                shown
                    .iter()
                    .map(|cue| cue.text.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(next, boundary);
        };
        check(2., 1., &["outer"], Some(3.));
        check(3., 1., &["outer", "inner"], Some(5.));
        check(5., 1., &["outer"], Some(7.));
        check(7., 1., &[], Some(8.));
        check(8., 0., &[], None);
        check(1., -1., &["outer", "inner"], Some(3.));
    }

    #[test]
    fn discovers_fuzzy_sidecars_in_configured_folders_and_classifies_formats() {
        let root = tempfile::tempdir().unwrap();
        let subs = root.path().join("Subtitles");
        std::fs::create_dir(&subs).unwrap();
        for path in [
            root.path().join("Film.srt"),
            root.path().join("Film.sup"),
            subs.join("Film.es.vtt"),
            subs.join("Release - Film.ass"),
            subs.join("Other.srt"),
        ] {
            std::fs::write(path, []).unwrap();
        }
        let found = sidecars(&root.path().join("Film.mp4"));
        assert_eq!(
            found.iter().map(|file| file.format).collect::<Vec<_>>(),
            [
                Some(Format::Srt),
                Some(Format::Pgs),
                Some(Format::Vtt),
                Some(Format::Ass),
            ]
        );
        assert_eq!(found[2].language, "es");

        for (codec, private, expected) in [
            ("S_TEXT/UTF8", None, Some(Format::Srt)),
            ("S_TEXT/WEBVTT", None, Some(Format::Vtt)),
            ("D_WEBVTT/SUBTITLES", None, Some(Format::WebmVtt)),
            (
                "S_TEXT/ASS",
                Some(b"[Script Info]" as &[u8]),
                Some(Format::Ass),
            ),
            (
                "S_TEXT/ASS",
                Some(b"Style: Custom,Arial,16"),
                Some(Format::StyledAss),
            ),
            ("S_HDMV/PGS", None, Some(Format::Pgs)),
            ("S_VOBSUB", None, None),
            ("S_DVBSUB", None, Some(Format::Dvb)),
        ] {
            assert_eq!(Format::mkv(codec, private), expected, "{codec}");
        }
    }
}
