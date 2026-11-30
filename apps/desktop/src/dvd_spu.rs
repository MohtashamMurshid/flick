//! DVD subpictures are 2-bit indexed bitmaps with separate even and odd
//! fields. Their display commands and menu highlight colors use the DVD VM's
//! program-chain palette, which a raw MPEG program stream doesn't convey.

use serde::Deserialize;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub right: u16, // Inclusive DVD coordinates.
    pub bottom: u16,
}

impl Rect {
    fn size(self) -> (usize, usize) {
        (
            usize::from(self.right - self.x) + 1,
            usize::from(self.bottom - self.y) + 1,
        )
    }

    fn contains(self, x: u16, y: u16) -> bool {
        (self.x..=self.right).contains(&x) && (self.y..=self.bottom).contains(&y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub rect: Rect,
    pub colors: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Bitmap {
    rect: Rect,
    pixels: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
struct LineColors {
    top: u16,
    bottom: u16,
    columns: Vec<(u16, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    bitmap: Arc<Bitmap>,
    colors: u32,
    line_colors: Arc<[LineColors]>,
    pub forced: bool,
}

pub struct DisplayChange {
    pub ticks: u32,
    pub picture: Option<Picture>,
}

fn word(bytes: &[u8], offset: usize) -> Option<usize> {
    Some(u16::from_be_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?).into())
}

fn coordinates(bytes: &[u8]) -> (u16, u16) {
    (
        u16::from(bytes[0]) << 4 | u16::from(bytes[1] >> 4),
        u16::from(bytes[1] & 15) << 8 | u16::from(bytes[2]),
    )
}

fn decode_rle(data: &[u8], offsets: [usize; 2], width: usize, height: usize) -> Option<Vec<u8>> {
    let mut offsets = offsets.map(|offset| offset * 2);
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let offset = &mut offsets[y % 2];
        let mut remaining = width;
        while remaining > 0 {
            let mut code = 0;
            for minimum in [1, 4, 16, 64] {
                if code >= minimum {
                    break;
                }
                let byte = *data.get(*offset / 2)?;
                let nibble = if (*offset).is_multiple_of(2) {
                    byte >> 4
                } else {
                    byte & 15
                };
                *offset += 1;
                code = code * 16 + usize::from(nibble);
            }
            let run = if code < 4 { remaining } else { code >> 2 };
            if run > remaining {
                return None;
            }
            pixels.resize(pixels.len() + run, (code & 3) as u8);
            remaining -= run;
        }
        *offset += *offset % 2;
    }
    Some(pixels)
}

/// Read the line-control and pixel-control tables of CHG_COLCON. Each
/// column entry applies to the next column entry or the right edge.
fn line_colors(mut bytes: &[u8]) -> Option<Arc<[LineColors]>> {
    let mut lines: Vec<LineColors> = Vec::new();
    while bytes != [0x0f, 0xff, 0xff, 0xff] {
        let top = (word(bytes, 0)? & 0xfff) as u16;
        let control = word(bytes, 2)?;
        let bottom = (control & 0xfff) as u16;
        let count = control >> 12;
        if top > bottom || bottom >= 576 || lines.last().is_some_and(|line| line.bottom >= top) {
            return None;
        }
        let mut columns = Vec::with_capacity(count);
        for entry in bytes.get(4..4 + count * 6)?.as_chunks::<6>().0 {
            let x = word(entry, 0)? as u16;
            if x >= 720 || columns.last().is_some_and(|&(last, _)| last >= x) {
                return None;
            }
            let colors = u32::from_be_bytes(entry[2..].try_into().ok()?);
            columns.push((x, colors));
        }
        lines.push(LineColors {
            top,
            bottom,
            columns,
        });
        bytes = bytes.get(4 + count * 6..)?;
    }
    Some(lines.into())
}

/// Parse the display-control sequences and emit bitmap/palette changes at
/// their dates (units of 1024 ticks of the 90 kHz MPEG clock).
pub fn decode(bytes: &[u8]) -> Option<Vec<DisplayChange>> {
    let bytes = bytes.get(..word(bytes, 0)?)?;
    let first = word(bytes, 2)?;
    if first < 4 {
        return None;
    }
    let rle = bytes.get(..first)?;
    let mut sequence = first;
    let mut colors = 0;
    let mut regions = Arc::from([]);
    let mut rect = None;
    let mut offsets = None;
    let mut bitmap = None;
    let mut forced = false;
    let mut show = false;
    let mut changes = Vec::new();
    loop {
        let ticks = word(bytes, sequence)? as u32 * 1024;
        let next = word(bytes, sequence + 2)?;
        let limit = if next == sequence {
            bytes.len()
        } else if next > sequence + 4 {
            next
        } else {
            return None;
        };
        let commands = bytes.get(sequence + 4..limit)?;
        let mut pos = 0;
        loop {
            let command = *commands.get(pos)?;
            pos += 1;
            match command {
                0x00 | 0x01 => {
                    forced = command == 0;
                    show = true;
                }
                0x02 => show = false,
                0x03 => {
                    colors = (colors & 0xffff) | ((word(commands, pos)? as u32) << 16);
                    pos += 2;
                }
                0x04 => {
                    colors = (colors & 0xffff_0000) | word(commands, pos)? as u32;
                    pos += 2;
                }
                0x05 => {
                    let (x, right) = coordinates(commands.get(pos..pos + 3)?);
                    let (y, bottom) = coordinates(commands.get(pos + 3..pos + 6)?);
                    if x > right || y > bottom || right >= 720 || bottom >= 576 {
                        return None;
                    }
                    rect = Some(Rect {
                        x,
                        y,
                        right,
                        bottom,
                    });
                    bitmap = None;
                    pos += 6;
                }
                0x06 => {
                    offsets = Some([word(commands, pos)?, word(commands, pos + 2)?]);
                    bitmap = None;
                    pos += 4;
                }
                0x07 => {
                    let length = word(commands, pos)?;
                    if length < 2 {
                        return None;
                    }
                    regions = line_colors(commands.get(pos + 2..pos + length)?)?;
                    pos += length;
                }
                0xff => break,
                _ => return None,
            }
        }
        let picture = if show {
            if bitmap.is_none() {
                let rect: Rect = rect?;
                let offsets: [usize; 2] = offsets?;
                let (width, height) = rect.size();
                if offsets.iter().any(|&offset| offset < 4) {
                    return None;
                }
                bitmap = Some(Arc::new(Bitmap {
                    rect,
                    pixels: decode_rle(rle, offsets, width, height)?,
                }));
            }
            Some(Picture {
                bitmap: bitmap.clone()?,
                colors,
                line_colors: regions.clone(),
                forced,
            })
        } else {
            None
        };
        changes.push(DisplayChange { ticks, picture });
        if next == sequence {
            return Some(changes);
        }
        sequence = next;
    }
}

/// DVD CLUT words are stored in host order as 0x00YYCrCb. Convert limited
/// range BT.601 and premultiply for libmpv's BGRA overlay.
fn bgra(ycrcb: u32, alpha: u32) -> [u8; 4] {
    let y = ((ycrcb >> 16) & 255) as i32 - 16;
    let cr = ((ycrcb >> 8) & 255) as i32 - 128;
    let cb = (ycrcb & 255) as i32 - 128;
    let channel = |c: i32| ((((c + 128) >> 8).clamp(0, 255) as u32 * alpha + 7) / 15) as u8;
    [
        channel(298 * y + 516 * cb),
        channel(298 * y - 100 * cb - 208 * cr),
        channel(298 * y + 409 * cr),
        (alpha * 17) as u8,
    ]
}

fn palette(clut: &[u32; 16], colors: u32, color: impl Fn(u32, u32) -> [u8; 4]) -> [[u8; 4]; 4] {
    std::array::from_fn(|index| {
        let shift = index * 4;
        color(
            clut[((colors >> (16 + shift)) & 15) as usize],
            (colors >> shift) & 15,
        )
    })
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub struct Osd {
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) ml: i32,
    pub(crate) mr: i32,
    pub(crate) mt: i32,
    pub(crate) mb: i32,
}

impl Osd {
    pub(crate) fn video(self) -> (i32, i32) {
        (self.w - self.ml - self.mr, self.h - self.mt - self.mb)
    }

    /// Invert mpv's actual displayed video rectangle. Fractional positions
    /// measured across Flick's video surface also work on a HiDPI window.
    pub fn dvd_point(self, x: f32, y: f32, size: (u32, u32)) -> Option<(i32, i32)> {
        let (w, h) = self.video();
        if w <= 0 || h <= 0 || !(0. ..1.).contains(&x) || !(0. ..1.).contains(&y) {
            return None;
        }
        let x = (x * self.w as f32 - self.ml as f32) / w as f32;
        let y = (y * self.h as f32 - self.mt as f32) / h as f32;
        ((0. ..1.).contains(&x) && (0. ..1.).contains(&y))
            .then_some(((x * size.0 as f32) as i32, (y * size.1 as f32) as i32))
    }
}

pub struct Overlay {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub bytes: Vec<u8>,
}

impl Picture {
    pub fn overlay(
        &self,
        clut: &[u32; 16],
        highlight: Option<Highlight>,
        size: (u32, u32),
        osd: Osd,
    ) -> Option<Overlay> {
        self.draw(clut, highlight, size, osd, bgra)
    }

    pub fn indexed_size(&self) -> usize {
        self.bitmap.pixels.len()
    }

    pub fn subtitle(&self, rgb: &[u32; 16], size: (u32, u32)) -> Option<Overlay> {
        let (w, h) = (i32::try_from(size.0).ok()?, i32::try_from(size.1).ok()?);
        self.draw(
            rgb,
            None,
            size,
            Osd {
                w,
                h,
                ml: 0,
                mr: 0,
                mt: 0,
                mb: 0,
            },
            |rgb, alpha| {
                let channel = |shift: u32| ((((rgb >> shift) & 255) * alpha + 7) / 15) as u8;
                [channel(0), channel(8), channel(16), (alpha * 17) as u8]
            },
        )
    }

    fn draw(
        &self,
        clut: &[u32; 16],
        highlight: Option<Highlight>,
        size: (u32, u32),
        osd: Osd,
        color: impl Fn(u32, u32) -> [u8; 4] + Copy,
    ) -> Option<Overlay> {
        let rect = self.bitmap.rect;
        let (video_w, video_h) = osd.video();
        if video_w <= 0 || video_h <= 0 || size.0 == 0 || size.1 == 0 {
            return None;
        }
        let x_scale = f64::from(video_w) / f64::from(size.0);
        let y_scale = f64::from(video_h) / f64::from(size.1);
        let left = (f64::from(rect.x) * x_scale).round() as i32 + osd.ml;
        let top = (f64::from(rect.y) * y_scale).round() as i32 + osd.mt;
        let x = left.max(0);
        let y = top.max(0);
        let right = ((f64::from(rect.right) + 1.) * x_scale).round() as i32 + osd.ml;
        let bottom = ((f64::from(rect.bottom) + 1.) * y_scale).round() as i32 + osd.mt;
        let width = right.min(osd.w) - x;
        let height = bottom.min(osd.h) - y;
        if width <= 0 || height <= 0 {
            return None;
        }
        let base = palette(clut, self.colors, color);
        let selected = highlight.map(|h| (h.rect, palette(clut, h.colors, color)));
        let (source_w, source_h) = rect.size();
        let mut bytes = Vec::with_capacity(width as usize * height as usize * 4);
        for row in y..y + height {
            let src_y = (((f64::from(row - top) + 0.5) / y_scale) as usize).min(source_h - 1);
            let dvd_y = rect.y + src_y as u16;
            let columns = self
                .line_colors
                .iter()
                .find(|line| (line.top..=line.bottom).contains(&dvd_y))
                .map(|line| {
                    line.columns
                        .iter()
                        .map(|&(x, colors)| (x, palette(clut, colors, color)))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for col in x..x + width {
                let src_x = (((f64::from(col - left) + 0.5) / x_scale) as usize).min(source_w - 1);
                let dvd_x = rect.x + src_x as u16;
                let colors = if let Some((area, colors)) = &selected
                    && area.contains(dvd_x, dvd_y)
                {
                    colors
                } else {
                    let column = columns.partition_point(|(x, _)| *x <= dvd_x);
                    column.checked_sub(1).map_or(&base, |i| &columns[i].1)
                };
                bytes.extend_from_slice(
                    &colors[self.bitmap.pixels[src_y * source_w + src_x] as usize],
                );
            }
        }
        Some(Overlay {
            x,
            y,
            width,
            height,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet() -> Vec<u8> {
        vec![
            0, 37, 0, 7, // header
            0x56, 0, 3, // even: 1 of color 1, 1 of color 2; odd: fill color 3
            0, 0, 0, 31, // first display command sequence
            0, 3, 0x32, 0x10, 4, 0, 0, // forced display, palette, transparent
            5, 0, 0, 1, 0, 0, 1, // 2 x 2 at origin
            6, 0, 4, 0, 5, 255, // field offsets, end
            0, 10, 0, 31, 2, 255, // hide and end
        ]
    }

    #[test]
    fn parses_display_changes_and_interlaced_rle() {
        let packet = packet();
        let changes = decode(&packet).unwrap();
        assert_eq!(changes.len(), 2);
        let picture = changes[0].picture.as_ref().unwrap();
        assert!(picture.forced);
        assert_eq!(picture.bitmap.pixels, [1, 2, 3, 3]);
        assert_eq!(picture.colors, 0x3210_0000);
        assert_eq!(changes[1].ticks, 10240);
        assert!(changes[1].picture.is_none());
        assert!(decode(&packet[..34]).is_none());
        assert_eq!(decode_rle(&[0x12, 0, 0x45], [0, 0], 20, 1), None);
    }

    #[test]
    fn vobsub_uses_the_idx_rgb_palette_with_dvd_alpha() {
        let mut bytes = packet();
        bytes[16] = 0x0f;
        bytes[17] = 0x80;
        let changes = decode(&bytes).unwrap();
        let picture = changes[0].picture.as_ref().unwrap();
        let mut palette = [0; 16];
        palette[1] = 0xff0000;
        palette[2] = 0x0080ff;
        let overlay = picture.subtitle(&palette, (720, 480)).unwrap();
        assert_eq!(&overlay.bytes[..8], &[0, 0, 136, 136, 255, 128, 0, 255]);
        assert!(changes[1].picture.is_none());
    }

    #[test]
    fn converts_bt601_and_composites_only_inside_highlight() {
        assert_eq!(bgra(0x0010_8080, 15), [0, 0, 0, 255]);
        assert_eq!(bgra(0x00eb_8080, 8), [136, 136, 136, 136]);
        assert_eq!(bgra(0x0051_f05a, 15), [0, 0, 255, 255]);
        let picture = decode(&packet()).unwrap()[0].picture.clone().unwrap();
        let mut clut = [0; 16];
        clut[1] = 0x00eb_8080;
        let highlight = Highlight {
            rect: Rect {
                x: 0,
                y: 0,
                right: 0,
                bottom: 1,
            },
            colors: 0x1111_ffff,
        };
        let osd = Osd {
            w: 2,
            h: 2,
            ml: 0,
            mr: 0,
            mt: 0,
            mb: 0,
        };
        let overlay = picture
            .overlay(&clut, Some(highlight), (2, 2), osd)
            .unwrap();
        assert_eq!(
            (overlay.x, overlay.y, overlay.width, overlay.height),
            (0, 0, 2, 2)
        );
        assert_eq!(
            overlay.bytes,
            [
                255, 255, 255, 255, 0, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0
            ]
        );
    }

    #[test]
    fn decodes_spatial_color_and_contrast_changes() {
        let mut packet = packet();
        let command = [
            7, 0, 16, // change colors, including the length word
            0, 0, 0x10, 0, // line zero, one column entry
            0, 1, 0x11, 0x11, 0xff, 0xff, // from column one, opaque CLUT entry one
            0x0f, 0xff, 0xff, 0xff,
        ];
        packet.splice(30..30, command);
        packet[1] += command.len() as u8;
        packet[10] += command.len() as u8;
        packet[34 + command.len()] += command.len() as u8;
        let picture = decode(&packet).unwrap()[0].picture.clone().unwrap();
        let mut clut = [0; 16];
        clut[1] = 0x00eb_8080;
        let osd = Osd {
            w: 2,
            h: 2,
            ml: 0,
            mr: 0,
            mt: 0,
            mb: 0,
        };
        let overlay = picture.overlay(&clut, None, (2, 2), osd).unwrap();
        assert_eq!(
            overlay.bytes,
            [0, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn inverts_letterboxed_and_pillarboxed_anamorphic_video() {
        let wide = Osd {
            w: 800,
            h: 600,
            ml: 0,
            mr: 0,
            mt: 75,
            mb: 75,
        };
        assert_eq!(wide.dvd_point(0.5, 0.5, (720, 480)), Some((360, 240)));
        assert_eq!(wide.dvd_point(0.25, 0.125, (720, 480)), Some((180, 0)));
        assert_eq!(wide.dvd_point(0.5, 0.1, (720, 480)), None);
        let standard = Osd {
            w: 960,
            h: 540,
            ml: 120,
            mr: 120,
            mt: 0,
            mb: 0,
        };
        assert_eq!(standard.dvd_point(0.125, 0.5, (720, 576)), Some((0, 288)));
        assert_eq!(standard.dvd_point(0.9, 0.5, (720, 576)), None);
    }
}
