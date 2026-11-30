//! Blu-ray graphics planes. libbluray's HDMV graphics controller decodes a
//! disc's Interactive Graphics (menus) and Presentation Graphics streams
//! and sends drawing commands: palette-indexed, run-length encoded bitmaps
//! placed on a plane the size of the disc's graphics (1920 × 1080 on HD
//! discs). BD-J (Java) menus draw ARGB pixels instead, through a second
//! callback, on the same interactive plane. Flick keeps each plane as
//! premultiplied BGRA, shows a plane's contents at FLUSH, composites the
//! menu plane over the subtitle plane, and scales the result onto libmpv's
//! displayed video rectangle.

use crate::dvd_spu::{Osd, Overlay};
use std::sync::Arc;

pub const PLANE_PG: u8 = 0;
pub const PLANE_IG: u8 = 1;

/// libbluray's `bd_overlay_cmd_e`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Init,
    Close,
    Clear,
    Draw,
    Wipe,
    Hide,
    Flush,
}

impl Command {
    pub fn from_raw(raw: u8) -> Option<Self> {
        Some(match raw {
            0 => Self::Init,
            1 => Self::Close,
            2 => Self::Clear,
            3 => Self::Draw,
            4 => Self::Wipe,
            5 => Self::Hide,
            6 => Self::Flush,
            _ => return None,
        })
    }
}

/// `BD_PG_RLE_ELEM`: a run of `len` pixels of palette entry `color`. A
/// zero-length run ends a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Run {
    pub len: u16,
    pub color: u16,
}

/// `BD_PG_PALETTE_ENTRY`: limited-range Y′CrCb and opacity (0 transparent).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct PaletteEntry {
    pub y: u8,
    pub cr: u8,
    pub cb: u8,
    pub t: u8,
}

/// One drawing command, with its bitmap copied out of libbluray.
pub struct Drawing<'a> {
    pub plane: u8,
    pub command: Command,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub palette: Option<&'a [PaletteEntry; 256]>,
    pub runs: Option<&'a [Run]>,
}

/// libbluray's `bd_argb_overlay_cmd_e`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgbCommand {
    Init,
    Close,
    Draw,
    Flush,
}

impl ArgbCommand {
    pub fn from_raw(raw: u8) -> Option<Self> {
        Some(match raw {
            0 => Self::Init,
            1 => Self::Close,
            3 => Self::Draw,
            6 => Self::Flush,
            _ => return None,
        })
    }
}

/// One BD-J drawing command. For a draw, `pixels` holds `height` lines
/// `stride` pixels apart, each `width` pixels of `0xAARRGGBB`, not
/// premultiplied, as Java's ARGB images are.
pub struct ArgbDrawing<'a> {
    pub plane: u8,
    pub command: ArgbCommand,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub stride: usize,
    pub pixels: Option<&'a [u32]>,
}

/// How many pixels a BD-J drawing spans in its source buffer.
pub fn argb_len(width: u16, height: u16, stride: usize) -> usize {
    match height {
        0 => 0,
        _ => (usize::from(height) - 1) * stride + usize::from(width),
    }
}

/// Premultiplied BGRA of a Java ARGB pixel.
fn premultiply(argb: u32) -> [u8; 4] {
    let [a, r, g, b] = argb.to_be_bytes();
    let scale = |channel: u8| ((u16::from(channel) * u16::from(a) + 127) / 255) as u8;
    [scale(b), scale(g), scale(r), a]
}

/// How many elements a bitmap of `width` × `height` uses, read the way
/// VLC's overlay code does: each line ends once it is full, and an
/// end-of-line marker that follows is a zero-length run. Returns `None`
/// for a bitmap that never fills, so a caller reading native memory stops.
pub fn run_count(width: u16, height: u16, mut run: impl FnMut(usize) -> Run) -> Option<usize> {
    let (width, height) = (usize::from(width), usize::from(height));
    let limit = width * height + 2 * height + 1;
    let mut count = 0;
    for _ in 0..height {
        let mut x = 0;
        while x < width {
            if count >= limit {
                return None;
            }
            x += usize::from(run(count).len);
            count += 1;
        }
    }
    Some(count)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Rect {
    fn right(self) -> u16 {
        self.x + self.width
    }

    fn bottom(self) -> u16 {
        self.y + self.height
    }

    pub(crate) fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }

    fn clip(self, width: u16, height: u16) -> Option<Self> {
        let x = self.x.min(width);
        let y = self.y.min(height);
        let right = self.x.saturating_add(self.width).min(width);
        let bottom = self.y.saturating_add(self.height).min(height);
        (right > x && bottom > y).then_some(Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }
}

/// Convert a palette to premultiplied BGRA. HD graphics use BT.709 and SD
/// graphics BT.601, as their video does.
pub(crate) fn bgra(palette: &[PaletteEntry; 256], hd: bool) -> [[u8; 4]; 256] {
    let (rv, gu, gv, bu) = if hd {
        (1.793, 0.213, 0.533, 2.112)
    } else {
        (1.596, 0.392, 0.813, 2.017)
    };
    std::array::from_fn(|index| {
        let entry = palette[index];
        let y = 1.164 * (f32::from(entry.y) - 16.);
        let cb = f32::from(entry.cb) - 128.;
        let cr = f32::from(entry.cr) - 128.;
        let alpha = f32::from(entry.t) / 255.;
        let channel = |value: f32| (value.clamp(0., 255.) * alpha).round() as u8;
        [
            channel(y + bu * cb),
            channel(y - gu * cb - gv * cr),
            channel(y + rv * cr),
            entry.t,
        ]
    })
}

struct Plane {
    width: u16,
    height: u16,
    pixels: Vec<[u8; 4]>,
    /// Everything drawn since the plane was last cleared.
    extent: Option<Rect>,
}

impl Plane {
    fn new(width: u16, height: u16) -> Self {
        Self {
            width,
            height,
            pixels: vec![[0; 4]; usize::from(width) * usize::from(height)],
            extent: None,
        }
    }

    fn clear(&mut self) {
        self.pixels.fill([0; 4]);
        self.extent = None;
    }

    fn wipe(&mut self, rect: Rect) {
        let Some(rect) = rect.clip(self.width, self.height) else {
            return;
        };
        for row in rect.y..rect.bottom() {
            let start = usize::from(row) * usize::from(self.width) + usize::from(rect.x);
            self.pixels[start..start + usize::from(rect.width)].fill([0; 4]);
        }
    }

    fn draw(&mut self, rect: Rect, colors: &[[u8; 4]; 256], runs: &[Run]) {
        let mut runs = runs.iter();
        for row in 0..rect.height {
            let y = rect.y + row;
            let mut x = 0;
            while x < rect.width {
                let Some(run) = runs.next() else {
                    break;
                };
                let end = x.saturating_add(run.len).min(rect.width);
                if y < self.height {
                    let color = colors[usize::from(run.color & 0xff)];
                    let from = rect.x.saturating_add(x).min(self.width);
                    let to = rect.x.saturating_add(end).min(self.width);
                    let line = usize::from(y) * usize::from(self.width);
                    self.pixels[line + usize::from(from)..line + usize::from(to)].fill(color);
                }
                x = end;
            }
        }
        if let Some(rect) = rect.clip(self.width, self.height) {
            self.extent = Some(self.extent.map_or(rect, |extent| extent.union(rect)));
        }
    }

    fn draw_argb(&mut self, rect: Rect, stride: usize, argb: &[u32]) {
        let Some(clipped) = rect.clip(self.width, self.height) else {
            return;
        };
        for row in 0..clipped.height {
            let source =
                usize::from(row + clipped.y - rect.y) * stride + usize::from(clipped.x - rect.x);
            let Some(line) = argb.get(source..source + usize::from(clipped.width)) else {
                break;
            };
            let start =
                usize::from(clipped.y + row) * usize::from(self.width) + usize::from(clipped.x);
            for (pixel, &value) in self.pixels[start..start + line.len()].iter_mut().zip(line) {
                *pixel = premultiply(value);
            }
        }
        self.extent = Some(self.extent.map_or(clipped, |extent| extent.union(clipped)));
    }

    /// The drawn part of the plane, if any of it is visible.
    fn snapshot(&self) -> Option<Layer> {
        let rect = self.extent?;
        let mut pixels = Vec::with_capacity(usize::from(rect.width) * usize::from(rect.height));
        for row in rect.y..rect.bottom() {
            let start = usize::from(row) * usize::from(self.width) + usize::from(rect.x);
            pixels.extend_from_slice(&self.pixels[start..start + usize::from(rect.width)]);
        }
        pixels
            .iter()
            .any(|pixel| pixel[3] != 0)
            .then_some(Layer { rect, pixels })
    }
}

struct Layer {
    rect: Rect,
    pixels: Vec<[u8; 4]>,
}

impl Layer {
    fn at(&self, x: u16, y: u16) -> [u8; 4] {
        if x < self.rect.x || y < self.rect.y || x >= self.rect.right() || y >= self.rect.bottom() {
            return [0; 4];
        }
        self.pixels[usize::from(y - self.rect.y) * usize::from(self.rect.width)
            + usize::from(x - self.rect.x)]
    }
}

/// The composited graphics shown over the video.
#[derive(Debug)]
pub struct Picture {
    pub id: u64,
    /// The graphics plane, in disc pixels.
    pub size: (u16, u16),
    pub rect: Rect,
    pixels: Vec<[u8; 4]>,
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Picture {
    /// A picture of `rect` on a plane of `size`, from premultiplied BGRA.
    pub fn new(id: u64, size: (u16, u16), rect: Rect, pixels: Vec<[u8; 4]>) -> Self {
        debug_assert_eq!(
            pixels.len(),
            usize::from(rect.width) * usize::from(rect.height)
        );
        Self {
            id,
            size,
            rect,
            pixels,
        }
    }

    #[cfg(test)]
    pub(crate) fn pixel(&self, x: u16, y: u16) -> [u8; 4] {
        let rect = self.rect;
        if x < rect.x || y < rect.y || x >= rect.right() || y >= rect.bottom() {
            return [0; 4];
        }
        self.pixels[usize::from(y - rect.y) * usize::from(rect.width) + usize::from(x - rect.x)]
    }

    /// Scale onto libmpv's displayed video. Each output pixel averages the
    /// disc pixels it covers, so downscaled menu text stays legible.
    pub fn overlay(&self, osd: Osd) -> Option<Overlay> {
        let (video_w, video_h) = osd.video();
        if video_w <= 0 || video_h <= 0 || self.size.0 == 0 || self.size.1 == 0 {
            return None;
        }
        let sx = f64::from(video_w) / f64::from(self.size.0);
        let sy = f64::from(video_h) / f64::from(self.size.1);
        let rect = self.rect;
        let left = (f64::from(rect.x) * sx).floor() as i32 + osd.ml;
        let top = (f64::from(rect.y) * sy).floor() as i32 + osd.mt;
        let right = (f64::from(rect.right()) * sx).ceil() as i32 + osd.ml;
        let bottom = (f64::from(rect.bottom()) * sy).ceil() as i32 + osd.mt;
        let (x, y) = (left.max(0), top.max(0));
        let (width, height) = (right.min(osd.w) - x, bottom.min(osd.h) - y);
        if width <= 0 || height <= 0 {
            return None;
        }
        // Source spans, in plane pixels, clipped to the picture.
        let span = |out: i32, offset: i32, scale: f64, start: u16, end: u16| {
            let from = f64::from(out - offset) / scale;
            let to = f64::from(out + 1 - offset) / scale;
            let mut a = from.floor().max(f64::from(start)) as u16;
            let b = (to.ceil().min(f64::from(end)) as u16).max(a);
            if a == b {
                // Upscaling: the nearest disc pixel.
                a = (((from + to) / 2.).floor() as i64).clamp(i64::from(start), i64::from(end) - 1)
                    as u16;
                return (a, a + 1);
            }
            (a, b)
        };
        let columns: Vec<_> = (x..x + width)
            .map(|col| span(col, osd.ml, sx, rect.x, rect.right()))
            .collect();
        let mut bytes = Vec::with_capacity(width as usize * height as usize * 4);
        for row in y..y + height {
            let (y0, y1) = span(row, osd.mt, sy, rect.y, rect.bottom());
            for &(x0, x1) in &columns {
                let mut sum = [0u32; 4];
                for yy in y0..y1 {
                    let line = usize::from(yy - rect.y) * usize::from(rect.width);
                    for xx in x0..x1 {
                        let pixel = self.pixels[line + usize::from(xx - rect.x)];
                        for (total, channel) in sum.iter_mut().zip(pixel) {
                            *total += u32::from(channel);
                        }
                    }
                }
                let count = u32::from(y1 - y0) * u32::from(x1 - x0);
                bytes.extend(sum.map(|total| ((total + count / 2) / count.max(1)) as u8));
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

/// The PG and IG planes and what each last flushed.
#[derive(Default)]
pub struct Planes {
    planes: [Option<Plane>; 2],
    shown: [Option<Layer>; 2],
    next_id: u64,
    picture: Option<Arc<Picture>>,
}

impl Planes {
    pub fn picture(&self) -> Option<Arc<Picture>> {
        self.picture.clone()
    }

    /// Applies a command. Returns whether the shown picture changed.
    pub fn apply(&mut self, drawing: &Drawing) -> bool {
        let index = match drawing.plane {
            PLANE_PG => 0,
            PLANE_IG => 1,
            _ => return false, // The background plane is BD-J only.
        };
        let rect = Rect {
            x: drawing.x,
            y: drawing.y,
            width: drawing.width,
            height: drawing.height,
        };
        match drawing.command {
            Command::Init => {
                self.planes[index] = Some(Plane::new(drawing.width, drawing.height));
                self.shown[index] = None;
                return self.composite();
            }
            Command::Close => {
                self.planes[index] = None;
                self.shown[index] = None;
                return self.composite();
            }
            Command::Hide => {
                self.shown[index] = None;
                return self.composite();
            }
            Command::Flush => {
                self.shown[index] = self.planes[index].as_ref().and_then(Plane::snapshot);
                return self.composite();
            }
            Command::Clear => {
                if let Some(plane) = &mut self.planes[index] {
                    plane.clear();
                }
            }
            Command::Wipe => {
                if let Some(plane) = &mut self.planes[index] {
                    plane.wipe(rect);
                }
            }
            Command::Draw => {
                if let Some(plane) = &mut self.planes[index] {
                    match (drawing.palette, drawing.runs) {
                        (Some(palette), Some(runs)) => {
                            plane.draw(rect, &bgra(palette, plane.height > 576), runs);
                        }
                        // VLC drops the region of a drawing without a bitmap.
                        _ => plane.wipe(rect),
                    }
                }
            }
        }
        false
    }

    /// Applies a BD-J command. BD-J draws only on the interactive plane;
    /// its background plane would be behind the video, which an overlay
    /// can't reach. Returns whether the shown picture changed.
    pub fn apply_argb(&mut self, drawing: &ArgbDrawing) -> bool {
        if drawing.plane != PLANE_IG {
            return false;
        }
        let index = 1;
        match drawing.command {
            ArgbCommand::Init => {
                self.planes[index] = Some(Plane::new(drawing.width, drawing.height));
                self.shown[index] = None;
                self.composite()
            }
            ArgbCommand::Close => {
                self.planes[index] = None;
                self.shown[index] = None;
                self.composite()
            }
            ArgbCommand::Draw => {
                if let (Some(plane), Some(pixels)) = (&mut self.planes[index], drawing.pixels) {
                    let rect = Rect {
                        x: drawing.x,
                        y: drawing.y,
                        width: drawing.width,
                        height: drawing.height,
                    };
                    plane.draw_argb(rect, drawing.stride, pixels);
                }
                false
            }
            ArgbCommand::Flush => {
                self.shown[index] = self.planes[index].as_ref().and_then(Plane::snapshot);
                self.composite()
            }
        }
    }

    /// Composite IG over PG into the smallest rectangle holding both.
    fn composite(&mut self) -> bool {
        let layers: Vec<&Layer> = self.shown.iter().flatten().collect();
        let size = self
            .planes
            .iter()
            .flatten()
            .map(|plane| (plane.width, plane.height))
            .max()
            .unwrap_or((1920, 1080));
        let Some(rect) = layers.iter().map(|layer| layer.rect).reduce(Rect::union) else {
            let changed = self.picture.is_some();
            self.picture = None;
            return changed;
        };
        let mut pixels = Vec::with_capacity(usize::from(rect.width) * usize::from(rect.height));
        for y in rect.y..rect.bottom() {
            for x in rect.x..rect.right() {
                let mut out = [0u8; 4];
                // Back to front: PG, then IG.
                for layer in &layers {
                    let top = layer.at(x, y);
                    let keep = 255 - u16::from(top[3]);
                    out = std::array::from_fn(|channel| {
                        (u16::from(top[channel]) + (u16::from(out[channel]) * keep + 127) / 255)
                            .min(255) as u8
                    });
                }
                pixels.push(out);
            }
        }
        self.next_id += 1;
        self.picture = Some(Arc::new(Picture {
            id: self.next_id,
            size,
            rect,
            pixels,
        }));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> [PaletteEntry; 256] {
        let mut palette = [PaletteEntry::default(); 256];
        // Opaque white, opaque BT.709 red, half-transparent white.
        palette[1] = PaletteEntry {
            y: 235,
            cr: 128,
            cb: 128,
            t: 255,
        };
        palette[2] = PaletteEntry {
            y: 63,
            cr: 240,
            cb: 102,
            t: 255,
        };
        palette[3] = PaletteEntry {
            y: 235,
            cr: 128,
            cb: 128,
            t: 128,
        };
        palette
    }

    fn draw(planes: &mut Planes, plane: u8, rect: Rect, runs: &[Run]) {
        let palette = palette();
        planes.apply(&Drawing {
            plane,
            command: Command::Draw,
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            palette: Some(&palette),
            runs: Some(runs),
        });
    }

    fn command(planes: &mut Planes, plane: u8, command: Command, width: u16, height: u16) -> bool {
        planes.apply(&Drawing {
            plane,
            command,
            x: 0,
            y: 0,
            width,
            height,
            palette: None,
            runs: None,
        })
    }

    const fn run(len: u16, color: u16) -> Run {
        Run { len, color }
    }

    #[test]
    fn counts_runs_with_and_without_end_of_line_markers() {
        let marked = [run(2, 1), run(0, 0), run(1, 2), run(1, 0), run(0, 0)];
        assert_eq!(run_count(2, 2, |i| marked[i]), Some(4));
        let bare = [run(2, 1), run(2, 2)];
        assert_eq!(run_count(2, 2, |i| bare[i]), Some(2));
        // A bitmap of zero-length runs never fills: stop reading.
        assert_eq!(run_count(4, 4, |_| run(0, 0)), None);
    }

    #[test]
    fn decodes_runs_converts_bt709_and_shows_only_at_flush() {
        let mut planes = Planes::default();
        assert!(!command(&mut planes, PLANE_IG, Command::Init, 1920, 1080));
        let rect = Rect {
            x: 10,
            y: 20,
            width: 3,
            height: 2,
        };
        // Line one: white, white, red. Line two: transparent, then half white.
        draw(
            &mut planes,
            PLANE_IG,
            rect,
            &[
                run(2, 1),
                run(1, 2),
                run(0, 0),
                run(1, 0),
                run(2, 3),
                run(0, 0),
            ],
        );
        assert!(planes.picture().is_none(), "nothing shows before FLUSH");
        assert!(command(&mut planes, PLANE_IG, Command::Flush, 0, 0));
        let picture = planes.picture().unwrap();
        assert_eq!((picture.size, picture.rect), ((1920, 1080), rect));
        assert_eq!(picture.pixel(10, 20), [255, 255, 255, 255]);
        let red = picture.pixel(12, 20);
        assert!(red[2] > 240 && red[1] < 15 && red[0] < 15, "{red:?}");
        assert_eq!(picture.pixel(10, 21), [0; 4]);
        assert_eq!(picture.pixel(11, 21), [128, 128, 128, 128]);
        assert_eq!(picture.pixel(9, 20), [0; 4]);
    }

    #[test]
    fn wipes_hides_and_closes_planes() {
        let mut planes = Planes::default();
        command(&mut planes, PLANE_IG, Command::Init, 8, 8);
        let rect = Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 1,
        };
        draw(&mut planes, PLANE_IG, rect, &[run(4, 1)]);
        planes.apply(&Drawing {
            plane: PLANE_IG,
            command: Command::Wipe,
            x: 0,
            y: 0,
            width: 2,
            height: 1,
            palette: None,
            runs: None,
        });
        command(&mut planes, PLANE_IG, Command::Flush, 0, 0);
        let picture = planes.picture().unwrap();
        assert_eq!(picture.pixel(1, 0), [0; 4]);
        assert_eq!(picture.pixel(2, 0), [255; 4]);
        assert!(command(&mut planes, PLANE_IG, Command::Hide, 0, 0));
        assert!(planes.picture().is_none());
        command(&mut planes, PLANE_IG, Command::Flush, 0, 0);
        assert!(planes.picture().is_some());
        command(&mut planes, PLANE_IG, Command::Clear, 0, 0);
        command(&mut planes, PLANE_IG, Command::Flush, 0, 0);
        assert!(planes.picture().is_none(), "a cleared plane shows nothing");
        draw(&mut planes, PLANE_IG, rect, &[run(4, 1)]);
        command(&mut planes, PLANE_IG, Command::Flush, 0, 0);
        assert!(command(&mut planes, PLANE_IG, Command::Close, 0, 0));
        assert!(planes.picture().is_none());
        // Drawing on a closed plane is ignored.
        draw(&mut planes, PLANE_IG, rect, &[run(4, 1)]);
        assert!(!command(&mut planes, PLANE_IG, Command::Flush, 0, 0));
    }

    #[test]
    fn clips_runs_that_overflow_the_bitmap_or_the_plane() {
        let mut planes = Planes::default();
        command(&mut planes, PLANE_IG, Command::Init, 4, 2);
        let rect = Rect {
            x: 2,
            y: 1,
            width: 3,
            height: 2,
        };
        draw(&mut planes, PLANE_IG, rect, &[run(500, 1), run(500, 2)]);
        command(&mut planes, PLANE_IG, Command::Flush, 0, 0);
        let picture = planes.picture().unwrap();
        assert_eq!(
            picture.rect,
            Rect {
                x: 2,
                y: 1,
                width: 2,
                height: 1
            }
        );
        assert_eq!(picture.pixel(3, 1), [255; 4]);
    }

    #[test]
    fn composites_the_menu_over_subtitles() {
        let mut planes = Planes::default();
        command(&mut planes, PLANE_PG, Command::Init, 4, 4);
        command(&mut planes, PLANE_IG, Command::Init, 4, 4);
        let pg = Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 1,
        };
        draw(&mut planes, PLANE_PG, pg, &[run(2, 2)]);
        command(&mut planes, PLANE_PG, Command::Flush, 0, 0);
        let ig = Rect {
            x: 1,
            y: 0,
            width: 2,
            height: 1,
        };
        draw(&mut planes, PLANE_IG, ig, &[run(1, 3), run(1, 1)]);
        command(&mut planes, PLANE_IG, Command::Flush, 0, 0);
        let picture = planes.picture().unwrap();
        assert_eq!(picture.rect, pg.union(ig));
        let red = picture.pixel(0, 0);
        let mixed = picture.pixel(1, 0);
        assert_eq!(red[3], 255);
        // Half-transparent white over red: alpha stays opaque, red mixes.
        assert_eq!(mixed[3], 255);
        assert!(mixed[0] > 100 && mixed[2] > 240, "{mixed:?}");
        assert_eq!(picture.pixel(2, 0), [255; 4]);
    }

    fn argb(
        planes: &mut Planes,
        command: ArgbCommand,
        rect: Rect,
        stride: usize,
        pixels: Option<&[u32]>,
    ) -> bool {
        planes.apply_argb(&ArgbDrawing {
            plane: PLANE_IG,
            command,
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            stride,
            pixels,
        })
    }

    #[test]
    fn draws_bdj_argb_with_alpha_and_shows_it_at_flush() {
        let mut planes = Planes::default();
        let full = Rect {
            x: 0,
            y: 0,
            width: 8,
            height: 4,
        };
        assert!(!argb(&mut planes, ArgbCommand::Init, full, 0, None));
        // libbluray passes the dirty rectangle's first pixel and the
        // plane's stride: a 2 × 2 region at (5, 1) of an 8-pixel-wide
        // plane, with the plane's remaining pixels between its lines.
        let source = [
            0xff_ff_00_00, // opaque red
            0x80_ff_ff_ff, // half-transparent white
            9,
            9,
            9,
            9,
            9,
            9,
            0x00_12_34_56, // fully transparent, whatever its color
            0xff_00_00_ff, // opaque blue
        ];
        let rect = Rect {
            x: 5,
            y: 1,
            width: 2,
            height: 2,
        };
        assert_eq!(argb_len(2, 2, 8), source.len());
        assert!(!argb(
            &mut planes,
            ArgbCommand::Draw,
            rect,
            8,
            Some(&source)
        ));
        assert!(planes.picture().is_none(), "nothing shows before FLUSH");
        assert!(argb(&mut planes, ArgbCommand::Flush, full, 0, None));
        let picture = planes.picture().unwrap();
        assert_eq!((picture.size, picture.rect), ((8, 4), rect));
        assert_eq!(picture.pixel(5, 1), [0, 0, 255, 255]);
        assert_eq!(picture.pixel(6, 1), [128, 128, 128, 128], "premultiplied");
        assert_eq!(picture.pixel(5, 2), [0; 4]);
        assert_eq!(picture.pixel(6, 2), [255, 0, 0, 255]);

        // Drawing past the plane's edge is clipped.
        let edge = Rect {
            x: 7,
            y: 3,
            width: 3,
            height: 1,
        };
        argb(
            &mut planes,
            ArgbCommand::Draw,
            edge,
            3,
            Some(&[0xff_ff_ff_ff; 3]),
        );
        argb(&mut planes, ArgbCommand::Flush, full, 0, None);
        let picture = planes.picture().unwrap();
        assert_eq!(picture.pixel(7, 3), [255; 4]);

        // Over subtitles, scaled like the HDMV menus.
        command(&mut planes, PLANE_PG, Command::Init, 8, 4);
        draw(
            &mut planes,
            PLANE_PG,
            Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            &[run(1, 1)],
        );
        command(&mut planes, PLANE_PG, Command::Flush, 0, 0);
        assert_eq!(planes.picture().unwrap().rect, full);
        let overlay = planes.picture().unwrap().overlay(osd(16, 8, 0, 0)).unwrap();
        assert_eq!((overlay.width, overlay.height), (16, 8));

        // Erasing everything hides the picture; CLOSE drops the plane.
        let clear = [0u32; 32];
        argb(&mut planes, ArgbCommand::Draw, full, 8, Some(&clear));
        argb(&mut planes, ArgbCommand::Flush, full, 0, None);
        assert_eq!(planes.picture().unwrap().rect.width, 1, "only the subtitle");
        assert!(argb(&mut planes, ArgbCommand::Close, full, 0, None));
        // The background plane, behind the video, is ignored.
        assert!(!planes.apply_argb(&ArgbDrawing {
            plane: 2,
            command: ArgbCommand::Init,
            x: 0,
            y: 0,
            width: 8,
            height: 4,
            stride: 0,
            pixels: None,
        }));
    }

    fn osd(w: i32, h: i32, ml: i32, mt: i32) -> Osd {
        Osd {
            w,
            h,
            ml,
            mr: ml,
            mt,
            mb: mt,
        }
    }

    #[test]
    fn scales_onto_the_letterboxed_video_by_averaging() {
        let mut planes = Planes::default();
        command(&mut planes, PLANE_IG, Command::Init, 4, 2);
        let rect = Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 2,
        };
        // Two white columns, two transparent columns, on both lines.
        draw(
            &mut planes,
            PLANE_IG,
            rect,
            &[run(2, 1), run(2, 0), run(2, 1), run(2, 0)],
        );
        command(&mut planes, PLANE_IG, Command::Flush, 0, 0);
        let picture = planes.picture().unwrap();
        // Half size inside a window with 3-pixel bars above and below.
        let overlay = picture.overlay(osd(2, 7, 0, 3)).unwrap();
        assert_eq!(
            (overlay.x, overlay.y, overlay.width, overlay.height),
            (0, 3, 2, 1)
        );
        assert_eq!(overlay.bytes, [255, 255, 255, 255, 0, 0, 0, 0]);
        // One output pixel averages the whole plane: half of it is white.
        let overlay = picture.overlay(osd(1, 1, 0, 0)).unwrap();
        assert_eq!(overlay.bytes, [128, 128, 128, 128]);
        // Doubling repeats disc pixels.
        let overlay = picture.overlay(osd(8, 4, 0, 0)).unwrap();
        assert_eq!((overlay.width, overlay.height), (8, 4));
        assert_eq!(&overlay.bytes[12..20], &[255, 255, 255, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn maps_window_points_to_the_graphics_plane() {
        // 1920 × 1080 graphics in a 4:3 window: bars above and below.
        let boxed = osd(800, 600, 0, 75);
        assert_eq!(boxed.dvd_point(0.5, 0.5, (1920, 1080)), Some((960, 540)));
        assert_eq!(boxed.dvd_point(0.25, 0.125, (1920, 1080)), Some((480, 0)));
        assert_eq!(boxed.dvd_point(0.5, 0.05, (1920, 1080)), None);
        // A wide window: bars at the sides.
        let pillar = osd(1600, 600, 266, 0);
        assert_eq!(pillar.dvd_point(0.1, 0.5, (1920, 1080)), None);
        assert_eq!(pillar.dvd_point(0.5, 0.5, (1920, 1080)), Some((960, 540)));
    }
}
