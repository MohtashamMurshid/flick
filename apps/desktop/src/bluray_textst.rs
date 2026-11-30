//! Blu-ray text subtitles (TextST). A TextST stream is a small transport
//! stream of its own, on PID 0x1800 in a sub-path clip, that the player
//! loads whole before the title plays: one dialog style segment (region
//! styles, user styles, and a palette), then one dialog presentation
//! segment per subtitle, each with its start and end time, one or two
//! regions, and text with inline style codes.
//!
//! libbluray can draw TextST itself, but only as the disc is read, which
//! runs ahead of playback, without anti-aliasing, outlines, or a second
//! region, and it misses the dialog already on screen when subtitles are
//! turned on. Flick reads the stream itself instead, finds the dialog at
//! the playing position, and draws it with the disc's own fonts from
//! `BDMV/AUXDATA`, so turning subtitles on or off, or switching streams,
//! takes effect at once. The picture goes over the video as the menus do.

use crate::bluray_overlay::{self, PaletteEntry, Picture, Rect};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use swash::{
    FontRef,
    scale::{Render, ScaleContext, Source},
    shape::{Direction, ShapeContext},
    text::{Codepoint, Script},
    zeno::{Angle, Format, Stroke, Transform, Vector},
};

pub const PID: u16 = 0x1800;
/// The coding type of a text subtitle stream in a stream table.
pub const CODING_TYPE: u8 = 0x92;
const SEGMENT_STYLE: u8 = 0x81;
const SEGMENT_DIALOG: u8 = 0x82;
/// TextST graphics are always 1920 × 1080.
const PLANE: (u16, u16) = (1920, 1080);

/// Big-endian reads that fail instead of panicking on short data.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    fn bytes(&mut self, count: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(count).context("Length overflow")?;
        let bytes = self
            .data
            .get(self.at..end)
            .context("The structure ends early")?;
        self.at = end;
        Ok(bytes)
    }

    fn skip(&mut self, count: usize) -> Result<()> {
        self.bytes(count).map(|_| ())
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.bytes(2)?.try_into()?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.bytes(4)?.try_into()?))
    }

    /// A length-prefixed block, and a reader for its contents.
    fn block8(&mut self) -> Result<Reader<'a>> {
        let length = usize::from(self.u8()?);
        Ok(Reader::new(self.bytes(length)?))
    }

    fn block16(&mut self) -> Result<Reader<'a>> {
        let length = usize::from(self.u16()?);
        Ok(Reader::new(self.bytes(length)?))
    }

    fn block32(&mut self) -> Result<Reader<'a>> {
        let length = self.u32()? as usize;
        Ok(Reader::new(self.bytes(length)?))
    }

    fn seek(&mut self, at: usize) -> Result<()> {
        ensure!(at <= self.data.len(), "Offset {at} is past the end");
        self.at = at;
        Ok(())
    }

    fn string(&mut self, count: usize) -> Result<String> {
        Ok(String::from_utf8_lossy(self.bytes(count)?).into_owned())
    }
}

/// One subtitle entry of a play item's stream table: PG or TextST.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubtitleEntry {
    pub coding_type: u8,
    /// For a stream in a sub-path: the sub-path, and its sub play item.
    pub sub_path: Option<(u8, u8)>,
    pub pid: u16,
    pub char_code: u8,
    /// ISO 639-2, or empty.
    pub language: String,
}

impl SubtitleEntry {
    pub fn text(&self) -> bool {
        self.coding_type == CODING_TYPE
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct PlayItem {
    /// 45 kHz clip times.
    in_time: u32,
    out_time: u32,
    /// Where the item starts in the title, in seconds.
    start: f64,
    subtitles: Vec<SubtitleEntry>,
}

/// The parts of a playlist (`.mpls`) that place text subtitles: each play
/// item's times and subtitle streams, and the clips of its sub-paths.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playlist {
    items: Vec<PlayItem>,
    /// Each sub-path's sub play items: the clip, and the play item it is
    /// synchronized with.
    sub_paths: Vec<Vec<(String, usize)>>,
}

impl Playlist {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut file = Reader::new(data);
        ensure!(file.bytes(4)? == b"MPLS", "Not a playlist");
        file.skip(4)?;
        let list = file.u32()? as usize;
        file.seek(list)?;
        let mut list = file.block32()?;
        list.skip(2)?;
        let item_count = list.u16()?;
        let sub_count = list.u16()?;
        let mut items = Vec::with_capacity(usize::from(item_count));
        let mut start = 0.;
        for _ in 0..item_count {
            let mut item = list.block16()?;
            item.skip(9)?; // clip name and codec
            let multi_angle = item.u16()? & 0x10 != 0;
            item.skip(1)?; // STC id
            let in_time = item.u32()?;
            let out_time = item.u32()?;
            item.skip(8 + 1 + 1 + 2)?; // UO mask, random access, still
            if multi_angle {
                let angles = item.u8()?;
                item.skip(1)?;
                item.skip(usize::from(angles.saturating_sub(1)) * 10)?;
            }
            let subtitles = stream_table(&mut item.block16()?)?;
            items.push(PlayItem {
                in_time,
                out_time,
                start,
                subtitles,
            });
            start += f64::from(out_time.saturating_sub(in_time)) / 45_000.;
        }
        let mut sub_paths = Vec::with_capacity(usize::from(sub_count));
        for _ in 0..sub_count {
            let mut path = list.block32()?;
            path.skip(5)?; // reserved, type, repeat flag, reserved
            let count = path.u8()?;
            let mut clips = Vec::with_capacity(usize::from(count));
            for _ in 0..count {
                let mut item = path.block16()?;
                let clip = item.string(5)?;
                item.skip(4 + 4 + 1 + 4 + 4)?; // codec, flags, STC, in, out
                clips.push((clip, usize::from(item.u16()?)));
            }
            sub_paths.push(clips);
        }
        Ok(Self { items, sub_paths })
    }

    /// The subtitle streams of play item `item`, numbered from 1 as
    /// libbluray numbers them.
    pub fn subtitles(&self, item: usize) -> &[SubtitleEntry] {
        self.items
            .get(item)
            .map_or(&[], |item| item.subtitles.as_slice())
    }

    /// The clip holding text stream `number` of play item `item`, and the
    /// play item its times start in.
    pub fn text_clip(&self, item: usize, number: u32) -> Option<(&str, usize)> {
        let index = usize::try_from(number).ok()?.checked_sub(1)?;
        let entry = self.subtitles(item).get(index).filter(|e| e.text())?;
        let (path, clip) = entry.sub_path?;
        // libbluray reads a TextST stream's sub-clip id as the index of
        // the sub-path's play item.
        self.sub_paths
            .get(usize::from(path))?
            .get(usize::from(clip))
            .map(|(name, sync)| (name.as_str(), *sync))
    }

    /// The title time, in seconds, of a 90 kHz presentation time in the
    /// clips of the play items from `from` on.
    fn title_time(&self, pts: i64, from: usize) -> Option<f64> {
        let item = self.items.iter().skip(from).find(|item| {
            (i64::from(item.in_time) * 2..i64::from(item.out_time) * 2).contains(&pts)
        })?;
        Some(item.start + (pts - i64::from(item.in_time) * 2) as f64 / 90_000.)
    }
}

/// The primary video, audio, and PG/TextST entries of a stream table.
fn stream_table(table: &mut Reader) -> Result<Vec<SubtitleEntry>> {
    table.skip(2)?;
    let video = table.u8()?;
    let audio = table.u8()?;
    let pg = table.u8()?;
    table.skip(3)?; // IG, secondary audio, secondary video
    let pip_pg = table.u8()?;
    table.skip(5)?; // Dolby Vision, reserved
    for _ in 0..u16::from(video) + u16::from(audio) {
        table.block8()?;
        table.block8()?;
    }
    (0..u16::from(pg) + u16::from(pip_pg))
        .map(|_| {
            let mut entry = table.block8()?;
            let kind = entry.u8()?;
            let (sub_path, pid) = match kind {
                1 => (None, entry.u16()?),
                2 => {
                    let path = entry.u8()?;
                    let clip = entry.u8()?;
                    (Some((path, clip)), entry.u16()?)
                }
                3 | 4 => {
                    let path = entry.u8()?;
                    (Some((path, 0)), entry.u16()?)
                }
                _ => (None, 0),
            };
            let mut attributes = table.block8()?;
            let coding_type = attributes.u8()?;
            let char_code = if coding_type == CODING_TYPE {
                attributes.u8()?
            } else {
                0
            };
            let code = attributes.bytes(3).unwrap_or_default();
            let language = if code.len() == 3 && code.iter().all(u8::is_ascii_alphabetic) {
                code.to_ascii_lowercase()
                    .into_iter()
                    .map(char::from)
                    .collect()
            } else {
                String::new()
            };
            Ok(SubtitleEntry {
                coding_type,
                sub_path,
                pid,
                char_code,
                language,
            })
        })
        .collect()
}

/// The font files a TextST clip's information (`.clpi`) names, as
/// `BDMV/AUXDATA/<name>.otf`, in font id order.
pub fn clip_fonts(data: &[u8]) -> Result<Vec<String>> {
    let mut file = Reader::new(data);
    ensure!(file.bytes(4)? == b"HDMV", "Not clip information");
    file.seek(40)?;
    let mut clip = file.block32()?;
    clip.skip(3)?;
    let application_type = clip.u8()?;
    let atc_delta = clip.u32()? & 1 != 0;
    clip.skip(4 + 4 + 128)?;
    clip.block16()?; // TS type information
    if atc_delta {
        clip.skip(1)?;
        let count = clip.u8()?;
        clip.skip(usize::from(count) * 10)?;
    }
    // Sub TS for a text subtitle sub-path.
    if application_type != 6 {
        return Ok(Vec::new());
    }
    clip.skip(1)?;
    let count = clip.u8()?;
    (0..count)
        .map(|_| {
            let name = clip.string(5)?;
            clip.skip(1)?;
            Ok(name)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FontStyle {
    bold: bool,
    italic: bool,
    outline: bool,
}

impl FontStyle {
    fn from_bits(bits: u8) -> Self {
        Self {
            bold: bits & 1 != 0,
            italic: bits & 2 != 0,
            outline: bits & 4 != 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    LeftToRight,
    RightToLeft,
    TopToBottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Align {
    Start,
    Center,
    End,
}

impl Align {
    fn from_raw(raw: u8) -> Self {
        match raw {
            2 => Self::Center,
            3 => Self::End,
            _ => Self::Start,
        }
    }
}

/// The text settings that inline codes change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TextStyle {
    font: u8,
    style: FontStyle,
    size: u8,
    color: u8,
    outline_color: u8,
    /// 1 thin, 2 medium, 3 thick.
    outline_thickness: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RegionStyle {
    id: u8,
    region: Rect,
    background: u8,
    /// Relative to the region.
    text_box: Rect,
    flow: Flow,
    halign: Align,
    valign: Align,
    line_space: u8,
    text: TextStyle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Inline {
    Text(String),
    Font(u8),
    Style {
        style: FontStyle,
        outline_color: u8,
        outline_thickness: u8,
    },
    Size(u8),
    Color(u8),
    Newline,
    Reset,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DialogRegion {
    forced: bool,
    style: u8,
    content: Vec<Inline>,
}

#[derive(Clone, Debug, PartialEq)]
struct Dialog {
    /// 90 kHz presentation times on the main path's clock.
    start: i64,
    end: i64,
    palette: Option<Box<[PaletteEntry; 256]>>,
    regions: Vec<DialogRegion>,
}

/// A decoded TextST stream.
#[derive(Debug, PartialEq)]
pub struct Stream {
    regions: Vec<RegionStyle>,
    palette: Box<[PaletteEntry; 256]>,
    dialogs: Vec<Dialog>,
}

fn rect(reader: &mut Reader) -> Result<Rect> {
    Ok(Rect {
        x: reader.u16()?,
        y: reader.u16()?,
        width: reader.u16()?,
        height: reader.u16()?,
    })
}

fn palette(reader: &mut Reader, into: &mut [PaletteEntry; 256]) -> Result<()> {
    let mut entries = reader.block16()?;
    while entries.at + 5 <= entries.data.len() {
        let index = entries.u8()?;
        into[usize::from(index)] = PaletteEntry {
            y: entries.u8()?,
            cr: entries.u8()?,
            cb: entries.u8()?,
            t: entries.u8()?,
        };
    }
    Ok(())
}

/// A 33-bit time after 7 reserved bits.
fn pts(reader: &mut Reader) -> Result<i64> {
    let high = i64::from(reader.u8()? & 1);
    Ok(high << 32 | i64::from(reader.u32()?))
}

fn decode_text(bytes: &[u8], char_code: u8) -> String {
    match char_code {
        // UTF-16 big-endian.
        2 => {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_be_bytes(pair))
                .collect();
            String::from_utf16_lossy(&units)
        }
        // UTF-8, and the others libbluray also reads as UTF-8.
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

impl Stream {
    /// Decodes a TextST clip: 192-byte source packets of a transport
    /// stream with the segments in PES packets on [`PID`].
    pub fn parse(clip: &[u8], char_code: u8) -> Result<Self> {
        let mut style = None;
        let mut dialogs = Vec::new();
        for segment in segments(clip) {
            let Some((&kind, body)) = segment.split_first() else {
                continue;
            };
            let mut reader = Reader::new(body);
            let length = usize::from(reader.u16()?);
            let mut reader = Reader::new(reader.bytes(length.min(body.len() - 2))?);
            match kind {
                SEGMENT_STYLE => style = Some(Self::parse_style(&mut reader)?),
                SEGMENT_DIALOG => dialogs.push(Self::parse_dialog(&mut reader, char_code)?),
                _ => {}
            }
        }
        let (regions, palette) = style.context("The text subtitles have no style segment")?;
        dialogs.sort_by_key(|dialog: &Dialog| dialog.start);
        Ok(Self {
            regions,
            palette,
            dialogs,
        })
    }

    fn parse_style(reader: &mut Reader) -> Result<(Vec<RegionStyle>, Box<[PaletteEntry; 256]>)> {
        reader.skip(2)?; // player style flag
        let regions = reader.u8()?;
        let user_styles = reader.u8()?;
        let regions = (0..regions)
            .map(|_| {
                let id = reader.u8()?;
                let region = rect(reader)?;
                let background = reader.u8()?;
                reader.skip(1)?;
                let text_box = rect(reader)?;
                let flow = match reader.u8()? {
                    2 => Flow::RightToLeft,
                    3 => Flow::TopToBottom,
                    _ => Flow::LeftToRight,
                };
                let halign = Align::from_raw(reader.u8()?);
                let valign = Align::from_raw(reader.u8()?);
                let line_space = reader.u8()?;
                let font = reader.u8()?;
                let style = FontStyle::from_bits(reader.u8()?);
                let size = reader.u8()?;
                let color = reader.u8()?;
                let outline_color = reader.u8()?;
                let outline_thickness = reader.u8()?;
                Ok(RegionStyle {
                    id,
                    region,
                    background,
                    text_box,
                    flow,
                    halign,
                    valign,
                    line_space,
                    text: TextStyle {
                        font,
                        style,
                        size,
                        color,
                        outline_color,
                        outline_thickness,
                    },
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // Viewers' style variants, which Flick doesn't offer.
        reader.skip(usize::from(user_styles) * 15)?;
        let mut entries = Box::new([PaletteEntry::default(); 256]);
        palette(reader, &mut entries)?;
        Ok((regions, entries))
    }

    fn parse_dialog(reader: &mut Reader, char_code: u8) -> Result<Dialog> {
        let start = pts(reader)?;
        let end = pts(reader)?;
        let palette = if reader.u8()? & 0x80 != 0 {
            let mut entries = Box::new([PaletteEntry::default(); 256]);
            self::palette(reader, &mut entries)?;
            Some(entries)
        } else {
            None
        };
        let count = reader.u8()?;
        ensure!(count <= 2, "A dialog has {count} regions");
        let regions = (0..count)
            .map(|_| {
                let flags = reader.u8()?;
                let style = reader.u8()?;
                let mut data = reader.block16()?;
                let mut content = Vec::new();
                while data.at < data.data.len() {
                    if data.u8()? != 0x1b {
                        continue;
                    }
                    let kind = data.u8()?;
                    let mut value = data.block8()?;
                    content.push(match kind {
                        1 => Inline::Text(decode_text(value.data, char_code)),
                        2 => Inline::Font(value.u8()?),
                        3 => Inline::Style {
                            style: FontStyle::from_bits(value.u8()?),
                            outline_color: value.u8()?,
                            outline_thickness: value.u8()?,
                        },
                        4 => Inline::Size(value.u8()?),
                        5 => Inline::Color(value.u8()?),
                        0x0a => Inline::Newline,
                        0x0b => Inline::Reset,
                        _ => continue,
                    });
                }
                Ok(DialogRegion {
                    forced: flags & 0x40 != 0,
                    style,
                    content,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Dialog {
            start,
            end,
            palette,
            regions,
        })
    }
}

/// The payloads of the PES packets on [`PID`] in BDAV source packets, or
/// in plain 188-byte transport packets.
fn segments(clip: &[u8]) -> Vec<Vec<u8>> {
    let (size, offset) = if clip.first() == Some(&0x47) {
        (188, 0)
    } else {
        (192, 4)
    };
    let mut out = Vec::new();
    let mut pes: Option<(Vec<u8>, usize)> = None;
    let mut finish = |pes: &mut Option<(Vec<u8>, usize)>| {
        if let Some((data, header)) = pes.take()
            && data.len() > header
        {
            let length = usize::from(u16::from_be_bytes([data[4], data[5]]));
            let end = if length == 0 {
                data.len()
            } else {
                (6 + length).min(data.len())
            };
            if end > header {
                out.push(data[header..end].to_vec());
            }
        }
    };
    for packet in clip.chunks_exact(size) {
        let packet = &packet[offset..];
        if packet[0] != 0x47 {
            continue;
        }
        let pid = u16::from_be_bytes([packet[1] & 0x1f, packet[2]]);
        if pid != PID || packet[3] & 0x10 == 0 {
            continue;
        }
        let mut payload = 4;
        if packet[3] & 0x20 != 0 {
            payload += 1 + usize::from(packet[4]);
        }
        let Some(data) = packet.get(payload..) else {
            continue;
        };
        if packet[1] & 0x40 != 0 {
            finish(&mut pes);
            if data.len() < 6 || data[..3] != [0, 0, 1] {
                continue;
            }
            // Private stream 2 has no PES header extension.
            let header = if data[3] == 0xbf || data.len() < 9 {
                6
            } else {
                9 + usize::from(data[8])
            };
            pes = Some((data.to_vec(), header));
        } else if let Some((buffer, _)) = &mut pes {
            buffer.extend_from_slice(data);
        }
        if let Some((data, _)) = &pes {
            let length = usize::from(u16::from_be_bytes([data[4], data[5]]));
            if length != 0 && data.len() >= 6 + length {
                finish(&mut pes);
            }
        }
    }
    finish(&mut pes);
    out
}

/// The disc's fonts, by font id.
#[derive(Default)]
pub struct Fonts {
    fonts: Vec<Option<Arc<[u8]>>>,
}

impl Fonts {
    pub fn new(fonts: Vec<Option<Vec<u8>>>) -> Self {
        Self {
            fonts: fonts
                .into_iter()
                .map(|font| {
                    font.filter(|data| FontRef::from_index(data, 0).is_some())
                        .map(Arc::from)
                })
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fonts.iter().all(Option::is_none)
    }

    /// The font with `id`, or the first one, as libbluray falls back.
    fn get(&self, id: u8) -> Option<FontRef<'_>> {
        self.fonts
            .get(usize::from(id))
            .and_then(Option::as_ref)
            .or_else(|| self.fonts.iter().flatten().next())
            .and_then(|data| FontRef::from_index(data, 0))
    }
}

/// A run of text in one style, laid out.
struct Run {
    style: TextStyle,
    glyphs: Vec<(u16, f32)>,
    width: f32,
}

#[derive(Default)]
struct Line {
    runs: Vec<Run>,
    width: f32,
    ascent: f32,
}

fn script(text: &str) -> Script {
    text.chars()
        .map(|ch| ch.script())
        .find(|script| !matches!(script, Script::Common | Script::Inherited | Script::Unknown))
        .unwrap_or(Script::Latin)
}

struct Painter<'a> {
    fonts: &'a Fonts,
    colors: [[u8; 4]; 256],
    shape: ShapeContext,
    scale: ScaleContext,
}

impl Painter<'_> {
    fn layout(&mut self, style: &RegionStyle, content: &[Inline]) -> Vec<Line> {
        let mut lines = vec![Line::default()];
        let mut text = style.text;
        for item in content {
            match item {
                Inline::Text(string) => {
                    let Some(font) = self.fonts.get(text.font) else {
                        continue;
                    };
                    let size = f32::from(text.size.max(1));
                    let direction = if style.flow == Flow::RightToLeft {
                        Direction::RightToLeft
                    } else {
                        Direction::LeftToRight
                    };
                    let mut shaper = self
                        .shape
                        .builder(font)
                        .size(size)
                        .script(script(string))
                        .direction(direction)
                        .build();
                    shaper.add_str(string);
                    let mut glyphs = Vec::new();
                    let mut width = 0.;
                    shaper.shape_with(|cluster| {
                        for glyph in cluster.glyphs {
                            glyphs.push((glyph.id, width + glyph.x));
                            width += glyph.advance;
                        }
                    });
                    let metrics = font.metrics(&[]).scale(size);
                    let line = lines.last_mut().expect("a line");
                    line.ascent = line.ascent.max(metrics.ascent);
                    line.width += width;
                    line.runs.push(Run {
                        style: text,
                        glyphs,
                        width,
                    });
                }
                Inline::Font(font) => text.font = *font,
                Inline::Style {
                    style: font_style,
                    outline_color,
                    outline_thickness,
                } => {
                    text.style = *font_style;
                    text.outline_color = *outline_color;
                    text.outline_thickness = *outline_thickness;
                }
                Inline::Size(size) => text.size = *size,
                Inline::Color(color) => text.color = *color,
                Inline::Newline => lines.push(Line::default()),
                Inline::Reset => text = style.text,
            }
        }
        lines
    }

    /// Draws a region, background and text, into `pixels`, a buffer for
    /// `area` of the plane.
    fn region(
        &mut self,
        style: &RegionStyle,
        content: &[Inline],
        area: Rect,
        pixels: &mut [[u8; 4]],
    ) {
        let region = style.region;
        let width = usize::from(area.width);
        let background = self.colors[usize::from(style.background)];
        for y in region.y..region.y + region.height {
            let row = usize::from(y - area.y) * width;
            let from = row + usize::from(region.x - area.x);
            pixels[from..from + usize::from(region.width)].fill(background);
        }
        let lines = self.layout(style, content);
        let text_box = style.text_box;
        let line_space = f32::from(style.line_space);
        let height = line_space * lines.len() as f32;
        let mut top = match style.valign {
            Align::Start => 0.,
            Align::Center => (f32::from(text_box.height) - height) / 2.,
            Align::End => f32::from(text_box.height) - height,
        };
        // The text box, clipped to the region, in plane pixels.
        let clip = Rect {
            x: region.x + text_box.x.min(region.width),
            y: region.y + text_box.y.min(region.height),
            width: text_box.width.min(region.width.saturating_sub(text_box.x)),
            height: text_box
                .height
                .min(region.height.saturating_sub(text_box.y)),
        };
        for line in &lines {
            let mut x = match style.halign {
                Align::Start if style.flow == Flow::RightToLeft => {
                    f32::from(text_box.width) - line.width
                }
                Align::Start => 0.,
                Align::Center => (f32::from(text_box.width) - line.width) / 2.,
                Align::End => f32::from(text_box.width) - line.width,
            };
            let baseline = top + line.ascent.max(line_space * 0.8);
            for run in &line.runs {
                let origin = (f32::from(clip.x) + x, f32::from(clip.y) + baseline);
                self.run(run, origin, clip, area, pixels);
                x += run.width;
            }
            top += line_space;
        }
    }

    fn run(
        &mut self,
        run: &Run,
        origin: (f32, f32),
        clip: Rect,
        area: Rect,
        pixels: &mut [[u8; 4]],
    ) {
        let Some(font) = self.fonts.get(run.style.font) else {
            return;
        };
        let size = f32::from(run.style.size.max(1));
        let attributes = font.attributes();
        let embolden = (run.style.style.bold && attributes.weight().0 < 600).then_some(size / 28.);
        let skew = (run.style.style.italic && attributes.style() == swash::Style::Normal)
            .then(|| Transform::skew(Angle::from_degrees(12.), Angle::ZERO));
        let mut scaler = self.scale.builder(font).size(size).hint(true).build();
        let fill = self.colors[usize::from(run.style.color)];
        let outline = self.colors[usize::from(run.style.outline_color)];
        let stroke = run.style.style.outline.then(|| {
            // Thin, medium, and thick, measured outside the glyph.
            2. * f32::from(run.style.outline_thickness.clamp(1, 3))
        });
        for &(glyph, at) in &run.glyphs {
            let x = origin.0 + at;
            let offset = Vector::new(x.fract(), origin.1.fract());
            let (left, base) = (x.floor() as i32, origin.1.floor() as i32);
            let passes = stroke
                .map(|width| (Some(width), outline))
                .into_iter()
                .chain([(None, fill)]);
            for (width, color) in passes {
                let mut render = Render::new(&[Source::Outline]);
                render.format(Format::Alpha).offset(offset).transform(skew);
                if let Some(strength) = embolden {
                    render.embolden(strength);
                }
                if let Some(width) = width {
                    render.style(Stroke::new(width));
                }
                let Some(image) = render.render(&mut scaler, glyph) else {
                    continue;
                };
                blend(
                    &image.data,
                    image.placement.width as usize,
                    (left + image.placement.left, base - image.placement.top),
                    color,
                    clip,
                    area,
                    pixels,
                );
            }
        }
    }
}

/// Draws an alpha mask in `color` (premultiplied BGRA) over `pixels`,
/// within `clip`.
fn blend(
    mask: &[u8],
    width: usize,
    (x0, y0): (i32, i32),
    color: [u8; 4],
    clip: Rect,
    area: Rect,
    pixels: &mut [[u8; 4]],
) {
    if width == 0 {
        return;
    }
    for (row, line) in mask.chunks_exact(width).enumerate() {
        let y = y0 + row as i32;
        if y < i32::from(clip.y) || y >= i32::from(clip.y) + i32::from(clip.height) {
            continue;
        }
        for (column, &coverage) in line.iter().enumerate() {
            let x = x0 + column as i32;
            if coverage == 0
                || x < i32::from(clip.x)
                || x >= i32::from(clip.x) + i32::from(clip.width)
            {
                continue;
            }
            let at = (y as usize - usize::from(area.y)) * usize::from(area.width)
                + (x as usize - usize::from(area.x));
            let pixel = &mut pixels[at];
            let coverage = u32::from(coverage);
            let alpha = u32::from(color[3]) * coverage / 255;
            *pixel = std::array::from_fn(|channel| {
                let top = u32::from(color[channel]) * coverage / 255;
                (top + u32::from(pixel[channel]) * (255 - alpha) / 255).min(255) as u8
            });
        }
    }
}

static NEXT_PICTURE: AtomicU64 = AtomicU64::new(1 << 48);

/// A text stream placed on a title's timeline, with the fonts that draw it.
pub struct Track {
    stream: Stream,
    fonts: Fonts,
    /// Each dialog's start and end in title seconds.
    times: Vec<(f64, f64)>,
    drawn: Mutex<HashMap<usize, Option<Arc<Picture>>>>,
}

impl Track {
    /// Places a stream played with `playlist`, whose sub play item is
    /// synchronized with play item `sync_item`.
    pub fn new(
        stream: Stream,
        fonts: Fonts,
        playlist: &Playlist,
        sync_item: usize,
    ) -> Result<Self> {
        if fonts.is_empty() {
            bail!("The disc has no fonts for its text subtitles");
        }
        let times = stream
            .dialogs
            .iter()
            .map(|dialog| {
                let start = playlist
                    .title_time(dialog.start, sync_item)
                    .or_else(|| playlist.title_time(dialog.start, 0))
                    .unwrap_or(f64::INFINITY);
                let end = playlist
                    .title_time(dialog.end, sync_item)
                    .unwrap_or(start + (dialog.end - dialog.start) as f64 / 90_000.);
                (start, end)
            })
            .collect();
        Ok(Self {
            stream,
            fonts,
            times,
            drawn: Mutex::default(),
        })
    }

    /// The dialog showing at `position`, in title seconds. With subtitles
    /// off, only a dialog the disc forces on.
    fn dialog_at(&self, position: f64, shown: bool) -> Option<usize> {
        let index = self
            .times
            .partition_point(|&(start, _)| start <= position + 1e-3)
            .checked_sub(1)?;
        let (_, end) = self.times[index];
        (position < end
            && (shown
                || self.stream.dialogs[index]
                    .regions
                    .iter()
                    .any(|region| region.forced)))
        .then_some(index)
    }

    /// The picture at `position`, drawn on first use.
    pub fn picture(&self, position: f64, shown: bool) -> Option<Arc<Picture>> {
        let index = self.dialog_at(position, shown)?;
        let mut drawn = self.drawn.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(picture) = drawn.get(&index) {
            return picture.clone();
        }
        let picture = self.draw(index, shown).map(Arc::new);
        if drawn.len() > 8 {
            drawn.clear();
        }
        drawn.insert(index, picture.clone());
        picture
    }

    fn draw(&self, index: usize, shown: bool) -> Option<Picture> {
        let dialog = &self.stream.dialogs[index];
        let regions: Vec<_> = dialog
            .regions
            .iter()
            .filter(|region| shown || region.forced)
            .filter_map(|region| {
                let style = self.stream.regions.iter().find(|s| s.id == region.style)?;
                let rect = Rect {
                    x: style.region.x.min(PLANE.0),
                    y: style.region.y.min(PLANE.1),
                    width: style
                        .region
                        .width
                        .min(PLANE.0.saturating_sub(style.region.x)),
                    height: style
                        .region
                        .height
                        .min(PLANE.1.saturating_sub(style.region.y)),
                };
                (rect.width > 0 && rect.height > 0).then_some((
                    RegionStyle {
                        region: rect,
                        ..*style
                    },
                    &region.content,
                ))
            })
            .collect();
        let area = regions
            .iter()
            .map(|(style, _)| style.region)
            .reduce(Rect::union)?;
        let palette = dialog.palette.as_deref().unwrap_or(&self.stream.palette);
        let mut painter = Painter {
            fonts: &self.fonts,
            colors: bluray_overlay::bgra(palette, true),
            shape: ShapeContext::new(),
            scale: ScaleContext::new(),
        };
        let mut pixels = vec![[0u8; 4]; usize::from(area.width) * usize::from(area.height)];
        for (style, content) in &regions {
            painter.region(style, content, area, &mut pixels);
        }
        Some(Picture::new(
            NEXT_PICTURE.fetch_add(1, Ordering::Relaxed),
            PLANE,
            area,
            pixels,
        ))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Writes TextST segments as the fixture script does: one PES packet
    /// on PID 0x1800 per segment, private stream 2.
    pub(crate) fn clip(segments: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        for segment in segments {
            let mut pes = vec![0, 0, 1, 0xbf];
            pes.extend_from_slice(&(segment.len() as u16).to_be_bytes());
            pes.extend_from_slice(segment);
            for (index, chunk) in pes.chunks(184).enumerate() {
                let mut packet = vec![0u8; 4];
                packet.extend_from_slice(&[0x47, (if index == 0 { 0x40 } else { 0 }) | 0x18, 0x00]);
                if chunk.len() < 184 {
                    let stuffing = 184 - chunk.len() - 1;
                    packet.push(0x30);
                    packet.push(stuffing as u8);
                    if stuffing > 0 {
                        packet.push(0);
                        packet.extend(std::iter::repeat_n(0xff, stuffing - 1));
                    }
                } else {
                    packet.push(0x10);
                }
                packet.extend_from_slice(chunk);
                assert_eq!(packet.len(), 192);
                out.extend(packet);
            }
        }
        out
    }

    fn segment(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        out.extend_from_slice(&(body.len() as u16).to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn rect_bytes(x: u16, y: u16, w: u16, h: u16) -> Vec<u8> {
        [x, y, w, h].iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    /// A style with one region at the bottom of the picture: white text
    /// with a black outline on a transparent background, and one user
    /// style.
    pub(crate) fn style_segment(dialogs: u16) -> Vec<u8> {
        let mut body = vec![0x80, 0, 1, 1];
        body.push(0); // region style 0
        body.extend(rect_bytes(160, 860, 1600, 200));
        body.extend([0, 0]); // background: entry 0, transparent
        body.extend(rect_bytes(0, 20, 1600, 160));
        body.extend([1, 2, 3, 70, 0, 4, 56, 1, 2, 2]);
        // A user style: 15 bytes.
        body.extend([0; 15]);
        // Palette: transparent, white, black, yellow.
        let entries: [[u8; 5]; 3] = [
            [1, 235, 128, 128, 255],
            [2, 16, 128, 128, 255],
            [3, 210, 146, 16, 255],
        ];
        body.extend(((entries.len() * 5) as u16).to_be_bytes());
        body.extend(entries.iter().flatten());
        body.extend(dialogs.to_be_bytes());
        segment(SEGMENT_STYLE, &body)
    }

    fn pts_bytes(pts: i64) -> [u8; 5] {
        let [_, _, _, high, a, b, c, d] = pts.to_be_bytes();
        [high & 1, a, b, c, d]
    }

    pub(crate) fn dialog_segment(start: i64, end: i64, content: &[u8], forced: bool) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend(pts_bytes(start));
        body.extend(pts_bytes(end));
        body.push(0); // no palette update
        body.push(1);
        body.push(if forced { 0x40 } else { 0 });
        body.push(0);
        body.extend((content.len() as u16).to_be_bytes());
        body.extend_from_slice(content);
        segment(SEGMENT_DIALOG, &body)
    }

    pub(crate) fn text(text: &str) -> Vec<u8> {
        let mut out = vec![0x1b, 1, text.len() as u8];
        out.extend_from_slice(text.as_bytes());
        out
    }

    fn playlist() -> Playlist {
        Playlist {
            items: vec![
                PlayItem {
                    in_time: 45_000,
                    out_time: 45_000 * 3,
                    start: 0.,
                    subtitles: vec![
                        SubtitleEntry {
                            coding_type: 0x90,
                            sub_path: None,
                            pid: 0x1200,
                            char_code: 0,
                            language: "eng".into(),
                        },
                        SubtitleEntry {
                            coding_type: CODING_TYPE,
                            sub_path: Some((0, 0)),
                            pid: PID,
                            char_code: 1,
                            language: "fra".into(),
                        },
                    ],
                },
                PlayItem {
                    in_time: 45_000 * 10,
                    out_time: 45_000 * 12,
                    start: 2.,
                    subtitles: Vec::new(),
                },
            ],
            sub_paths: vec![vec![("00003".into(), 0)]],
        }
    }

    #[test]
    fn decodes_style_dialogs_and_inline_codes() {
        let mut content = text("Bonjour");
        content.extend([0x1b, 0x0a, 0]); // newline
        content.extend([0x1b, 5, 1, 3]); // yellow
        content.extend([0x1b, 3, 3, 3, 2, 3]); // bold, italic; outline 2, thick
        content.extend([0x1b, 4, 1, 40]); // size 40
        content.extend([0x1b, 2, 1, 0]); // font 0
        content.extend(text("monde"));
        content.extend([0x1b, 0x0b, 0]); // reset
        content.extend([0x1b, 0x99, 2, 0, 0]); // unknown, skipped
        let stream = Stream::parse(
            &clip(&[
                style_segment(2),
                dialog_segment(180_000, 270_000, &content, false),
                dialog_segment(90_000, 150_000, &text("Un"), true),
            ]),
            1,
        )
        .unwrap();
        assert_eq!(stream.regions.len(), 1);
        let region = stream.regions[0];
        assert_eq!(
            region.region,
            Rect {
                x: 160,
                y: 860,
                width: 1600,
                height: 200
            }
        );
        assert_eq!((region.halign, region.valign), (Align::Center, Align::End));
        assert_eq!((region.flow, region.line_space), (Flow::LeftToRight, 70));
        assert_eq!(
            region.text,
            TextStyle {
                font: 0,
                style: FontStyle {
                    bold: false,
                    italic: false,
                    outline: true
                },
                size: 56,
                color: 1,
                outline_color: 2,
                outline_thickness: 2,
            }
        );
        assert_eq!(stream.palette[3].y, 210);
        // Sorted by start time.
        assert_eq!(
            stream.dialogs.iter().map(|d| d.start).collect::<Vec<_>>(),
            [90_000, 180_000]
        );
        assert!(stream.dialogs[0].regions[0].forced);
        assert_eq!(
            stream.dialogs[1].regions[0].content,
            [
                Inline::Text("Bonjour".into()),
                Inline::Newline,
                Inline::Color(3),
                Inline::Style {
                    style: FontStyle {
                        bold: true,
                        italic: true,
                        outline: false
                    },
                    outline_color: 2,
                    outline_thickness: 3
                },
                Inline::Size(40),
                Inline::Font(0),
                Inline::Text("monde".into()),
                Inline::Reset,
            ]
        );
    }

    #[test]
    fn decodes_utf16_and_long_segments_across_packets() {
        let long = "x".repeat(250);
        let mut content = text(&long);
        content.extend([0x1b, 1, 4, 0, b'H', 0, b'i']);
        let stream = Stream::parse(
            &clip(&[style_segment(1), dialog_segment(0, 90_000, &content, false)]),
            2,
        )
        .unwrap();
        let Inline::Text(first) = &stream.dialogs[0].regions[0].content[0] else {
            panic!("text");
        };
        assert_eq!(first.chars().count(), 125, "UTF-16 pairs of 'x'");
        assert_eq!(
            stream.dialogs[0].regions[0].content[1],
            Inline::Text("Hi".into())
        );
        assert!(Stream::parse(&clip(&[dialog_segment(0, 1, &[], false)]), 1).is_err());
    }

    #[test]
    fn finds_text_streams_and_places_dialogs_on_the_title() {
        let playlist = playlist();
        assert_eq!(playlist.text_clip(0, 2), Some(("00003", 0)));
        assert_eq!(playlist.text_clip(0, 1), None, "a PG stream");
        assert_eq!(playlist.text_clip(0, 3), None);
        assert_eq!(playlist.text_clip(1, 2), None);
        // Item 1 starts at 1 s of its clip; item 2 at 10 s of its own.
        assert_eq!(playlist.title_time(90_000, 0), Some(0.));
        assert_eq!(playlist.title_time(180_000, 0), Some(1.));
        assert_eq!(playlist.title_time(90_000 * 11, 0), Some(3.));
        assert_eq!(playlist.title_time(0, 0), None);
    }

    fn font() -> Option<Vec<u8>> {
        let path = [
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
        ]
        .into_iter()
        .find(|path| std::path::Path::new(path).is_file())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            let brand = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packages/brand/fonts/Inter.ttf");
            brand.is_file().then_some(brand)
        })?;
        std::fs::read(path).ok()
    }

    #[test]
    fn shows_the_dialog_at_the_position_and_draws_it_with_the_discs_font() {
        let Some(font) = font() else {
            println!("No font to draw with");
            return;
        };
        let mut content = text("Bonjour");
        content.extend([0x1b, 0x0a, 0]);
        content.extend([0x1b, 5, 1, 3]);
        content.extend(text("monde"));
        let stream = Stream::parse(
            &clip(&[
                style_segment(2),
                dialog_segment(90_000, 135_000, &text("Un"), true),
                dialog_segment(180_000, 270_000, &content, false),
            ]),
            1,
        )
        .unwrap();
        assert!(
            Track::new(
                Stream::parse(&clip(&[style_segment(0)]), 1).unwrap(),
                Fonts::default(),
                &playlist(),
                0
            )
            .is_err(),
            "no fonts, nothing to draw with"
        );
        let track = Track::new(stream, Fonts::new(vec![Some(font)]), &playlist(), 0).unwrap();
        assert_eq!(track.times, [(0., 0.5), (1., 2.)]);
        assert_eq!(track.dialog_at(0.2, true), Some(0));
        assert_eq!(track.dialog_at(0.7, true), None, "between dialogs");
        assert_eq!(track.dialog_at(1.5, true), Some(1));
        assert_eq!(track.dialog_at(2., true), None, "the end is exclusive");
        // Off: only the forced dialog.
        assert_eq!(track.dialog_at(0.2, false), Some(0));
        assert_eq!(track.dialog_at(1.5, false), None);

        let picture = track.picture(1.5, true).expect("a picture");
        assert!(
            Arc::ptr_eq(&picture, &track.picture(1.6, true).unwrap()),
            "drawn once"
        );
        assert_eq!(picture.size, (1920, 1080));
        assert_eq!(
            picture.rect,
            Rect {
                x: 160,
                y: 860,
                width: 1600,
                height: 200
            }
        );
        // Two lines centered at the bottom of the text box (y 880 to
        // 1040, 70 pixels each): white with a black outline, then yellow.
        let rows = |from: u16, to: u16| {
            let mut white = 0;
            let mut yellow = 0;
            let mut black = 0;
            let mut columns = (u16::MAX, 0);
            for y in from..to {
                for x in 160..1760 {
                    let [b, g, r, a] = picture.pixel(x, y);
                    if a < 250 {
                        continue;
                    }
                    if r > 240 && g > 240 && b > 240 {
                        white += 1;
                        columns = (columns.0.min(x), columns.1.max(x));
                    } else if r > 200 && g > 180 && b < 80 {
                        yellow += 1;
                        columns = (columns.0.min(x), columns.1.max(x));
                    } else if r < 20 && g < 20 && b < 20 {
                        black += 1;
                    }
                }
            }
            (white, yellow, black, columns)
        };
        let (white, yellow, black, columns) = rows(900, 970);
        assert!(
            white > 300 && yellow == 0 && black > 300,
            "{white} {yellow} {black}"
        );
        let middle = (columns.0 + columns.1) / 2;
        assert!((940..=980).contains(&middle), "centered: {columns:?}");
        let (white, yellow, _, _) = rows(970, 1040);
        assert!(yellow > 300 && white == 0, "{white} {yellow}");
        // Above the text and in the transparent background.
        assert_eq!(picture.pixel(170, 870), [0; 4]);

        // A forced dialog drawn with subtitles off.
        assert!(track.picture(0.2, false).is_some());
        assert!(track.picture(1.5, false).is_none());
    }
}
