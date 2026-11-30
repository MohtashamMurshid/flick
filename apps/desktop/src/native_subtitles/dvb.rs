//! DVB subtitles (ETSI EN 300 743), as broadcast recordings and Matroska
//! carry them: a page of regions, each a pixel buffer that objects are
//! run-length coded into and that a CLUT colors. Each display set becomes
//! one change on the bitmap timeline, as FFmpeg's decoder gives libmpv.

use super::bitmap::{self, Bitmap, Change, Fit, premultiply};
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;
use std::sync::Arc;

const MAX_REGION_PIXELS: usize = 4096 * 2160;

type Palette = Arc<[[u8; 4]; 256]>;

/// A region's pixel indices, run-length coded to keep a long recording's
/// subtitles small.
#[derive(Clone, Debug)]
struct Runs(Vec<(u16, u8)>);

impl Runs {
    fn encode(pixels: &[u8]) -> Self {
        let mut runs: Vec<(u16, u8)> = Vec::new();
        for &pixel in pixels {
            match runs.last_mut() {
                Some((count, value)) if *value == pixel && *count < u16::MAX => *count += 1,
                _ => runs.push((1, pixel)),
            }
        }
        Self(runs)
    }

    fn decode(&self, into: &mut Vec<u8>) {
        for &(count, value) in &self.0 {
            into.extend(std::iter::repeat_n(value, usize::from(count)));
        }
    }
}

#[derive(Clone, Debug)]
struct Image {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    runs: Runs,
    palette: Palette,
}

/// One display set's regions on the display plane.
#[derive(Clone, Debug)]
pub struct Picture {
    plane: (u32, u32),
    images: Vec<Image>,
}

impl Picture {
    pub fn render(&self) -> Vec<Bitmap> {
        let mut indices = Vec::new();
        self.images
            .iter()
            .filter_map(|image| {
                indices.clear();
                image.runs.decode(&mut indices);
                let mut bgra = Vec::with_capacity(indices.len() * 4);
                for &index in &indices {
                    bgra.extend_from_slice(&image.palette[usize::from(index)]);
                }
                Bitmap::new(
                    self.plane,
                    (image.x, image.y, image.width, image.height),
                    Fit::Stretch,
                    bgra,
                )
            })
            .collect()
    }
}

/// The three tables a CLUT holds, for 2-, 4- and 8-bit regions, as
/// premultiplied BGRA.
#[derive(Clone)]
struct Clut {
    tables: [Palette; 3],
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
    premultiply([b, g, r], a)
}

impl Default for Clut {
    /// The default CLUTs of EN 300 743 section 10.
    fn default() -> Self {
        let mut two = [[0u8; 4]; 256];
        two[1] = rgba(255, 255, 255, 255);
        two[2] = rgba(0, 0, 0, 255);
        two[3] = rgba(127, 127, 127, 255);
        let mut four = [[0u8; 4]; 256];
        for (i, entry) in four.iter_mut().enumerate().take(16).skip(1) {
            let level = if i < 8 { 255 } else { 127 };
            let on = |bit: usize| if i & bit != 0 { level } else { 0 };
            *entry = rgba(on(1), on(2), on(4), 255);
        }
        let mut eight = [[0u8; 4]; 256];
        for (i, entry) in eight.iter_mut().enumerate().skip(1) {
            let bit = |mask: usize, value: u8| if i & mask != 0 { value } else { 0 };
            *entry = if i < 8 {
                rgba(bit(1, 255), bit(2, 255), bit(4, 255), 63)
            } else {
                match i & 0x88 {
                    0x00 => rgba(
                        bit(1, 85) + bit(0x10, 170),
                        bit(2, 85) + bit(0x20, 170),
                        bit(4, 85) + bit(0x40, 170),
                        255,
                    ),
                    0x08 => rgba(
                        bit(1, 85) + bit(0x10, 170),
                        bit(2, 85) + bit(0x20, 170),
                        bit(4, 85) + bit(0x40, 170),
                        127,
                    ),
                    0x80 => rgba(
                        127 + bit(1, 43) + bit(0x10, 85),
                        127 + bit(2, 43) + bit(0x20, 85),
                        127 + bit(4, 43) + bit(0x40, 85),
                        255,
                    ),
                    _ => rgba(
                        bit(1, 43) + bit(0x10, 85),
                        bit(2, 43) + bit(0x20, 85),
                        bit(4, 43) + bit(0x40, 85),
                        255,
                    ),
                }
            };
        }
        Self {
            tables: [Arc::new(two), Arc::new(four), Arc::new(eight)],
        }
    }
}

/// Y'CbCr with transparency, in the limited range of BT.601 as FFmpeg's
/// decoder reads it. Y' of zero is fully transparent.
fn color(y: u8, cr: u8, cb: u8, transparency: u8) -> [u8; 4] {
    let alpha = if y == 0 { 0 } else { 255 - transparency };
    let y = (i32::from(y) - 16) * 298;
    let cr = i32::from(cr) - 128;
    let cb = i32::from(cb) - 128;
    let channel = |value: i32| ((value + 128) >> 8).clamp(0, 255) as u8;
    let r = channel(y + 409 * cr);
    let g = channel(y - 100 * cb - 208 * cr);
    let b = channel(y + 516 * cb);
    rgba(r, g, b, alpha)
}

#[derive(Clone)]
struct ObjectPlace {
    id: u16,
    x: usize,
    y: usize,
}

struct Region {
    width: usize,
    height: usize,
    /// Bits per pixel: 2, 4 or 8.
    depth: u8,
    clut: u8,
    pixels: Vec<u8>,
    objects: Vec<ObjectPlace>,
}

struct Page {
    timeout: u8,
    regions: Vec<(u8, u32, u32)>,
}

pub struct Decoder {
    composition: u16,
    ancillary: u16,
    plane: (u32, u32),
    window: (u32, u32),
    page: Option<Page>,
    regions: HashMap<u8, Region>,
    cluts: HashMap<u8, Clut>,
    /// A page composition arrived and its display set hasn't been shown.
    pending: Option<f64>,
    /// The stream marks display sets' ends; until it does, each packet
    /// ends one.
    marked: bool,
}

impl Decoder {
    pub fn new(composition: u16, ancillary: u16) -> Self {
        Self {
            composition,
            ancillary,
            plane: (720, 576),
            window: (0, 0),
            page: None,
            regions: HashMap::new(),
            cluts: HashMap::new(),
            pending: None,
            marked: false,
        }
    }

    /// Decodes one PES payload or Matroska block of segments that starts
    /// at `start` seconds, adding a change for each display set it ends.
    pub fn packet(&mut self, data: &[u8], start: f64, changes: &mut Vec<Change>) -> Result<()> {
        // PES payloads lead with data_identifier 0x20 and stream id 0.
        let mut data = data.strip_prefix(&[0x20, 0x00][..]).unwrap_or(data);
        while data.len() >= 6 && data[0] == 0x0f {
            let kind = data[1];
            let page = u16::from_be_bytes([data[2], data[3]]);
            let len = usize::from(u16::from_be_bytes([data[4], data[5]]));
            let body = data.get(6..6 + len).context("Truncated DVB segment")?;
            data = &data[6 + len..];
            if page != self.composition && page != self.ancillary && self.composition != 0 {
                continue;
            }
            match kind {
                0x10 => self.page(body, start)?,
                0x11 => self.region(body)?,
                0x12 => self.clut(body)?,
                0x13 => self.object(body)?,
                0x14 => self.display(body)?,
                0x80 => {
                    self.marked = true;
                    self.end(changes);
                }
                _ => {}
            }
        }
        // Some streams leave out the end of display set segment.
        if !self.marked {
            self.end(changes);
        }
        Ok(())
    }

    fn page(&mut self, body: &[u8], start: f64) -> Result<()> {
        ensure!(body.len() >= 2, "Short DVB page composition");
        let state = (body[1] >> 2) & 3;
        if state != 0 {
            // An acquisition point or mode change starts a new epoch.
            self.regions.clear();
            self.cluts.clear();
        }
        let regions = body[2..]
            .as_chunks::<6>()
            .0
            .iter()
            .map(|entry| {
                (
                    entry[0],
                    u32::from(u16::from_be_bytes([entry[2], entry[3]])),
                    u32::from(u16::from_be_bytes([entry[4], entry[5]])),
                )
            })
            .collect();
        self.page = Some(Page {
            timeout: body[0],
            regions,
        });
        self.pending = Some(start);
        Ok(())
    }

    fn region(&mut self, body: &[u8]) -> Result<()> {
        ensure!(body.len() >= 10, "Short DVB region composition");
        let id = body[0];
        let fill = body[1] & 0x08 != 0;
        let width = usize::from(u16::from_be_bytes([body[2], body[3]]));
        let height = usize::from(u16::from_be_bytes([body[4], body[5]]));
        let depth = match (body[6] >> 2) & 7 {
            1 => 2,
            2 => 4,
            3 => 8,
            _ => anyhow::bail!("Invalid DVB region depth"),
        };
        ensure!(
            width > 0 && height > 0 && width * height <= MAX_REGION_PIXELS,
            "Invalid DVB region size"
        );
        let clut = body[7];
        let background = match depth {
            8 => body[8],
            4 => body[9] >> 4,
            _ => (body[9] >> 2) & 3,
        };
        let region = self.regions.entry(id).or_insert_with(|| Region {
            width: 0,
            height: 0,
            depth,
            clut,
            pixels: Vec::new(),
            objects: Vec::new(),
        });
        let fresh = region.width != width || region.height != height || region.depth != depth;
        if fresh {
            region.width = width;
            region.height = height;
            region.depth = depth;
            region.pixels = vec![0; width * height];
        }
        region.clut = clut;
        if fill || fresh {
            region.pixels.fill(background);
        }
        region.objects.clear();
        let mut list = &body[10..];
        while list.len() >= 6 {
            let id = u16::from_be_bytes([list[0], list[1]]);
            let kind = list[2] >> 6;
            let x = usize::from(u16::from_be_bytes([list[2], list[3]]) & 0x0fff);
            let y = usize::from(u16::from_be_bytes([list[4], list[5]]) & 0x0fff);
            region.objects.push(ObjectPlace { id, x, y });
            list = &list[if matches!(kind, 1 | 2) { 8 } else { 6 }.min(list.len())..];
        }
        Ok(())
    }

    fn clut(&mut self, body: &[u8]) -> Result<()> {
        ensure!(!body.is_empty(), "Short DVB CLUT");
        let clut = self.cluts.entry(body[0]).or_default();
        let mut entries = body.get(2..).unwrap_or_default();
        while entries.len() >= 2 {
            let index = usize::from(entries[0]);
            let flags = entries[1];
            let (y, cr, cb, t, used) = if flags & 1 != 0 {
                ensure!(entries.len() >= 6, "Truncated DVB CLUT entry");
                (entries[2], entries[3], entries[4], entries[5], 6)
            } else {
                ensure!(entries.len() >= 4, "Truncated DVB CLUT entry");
                let (a, b) = (entries[2], entries[3]);
                // Y' 6 bits, Cr and Cb 4, transparency 2, scaled to 8.
                (
                    a & 0xfc,
                    (((a & 3) << 2) | (b >> 6)) << 4,
                    (b << 2) & 0xf0,
                    (b << 6) & 0xc0,
                    4,
                )
            };
            entries = &entries[used..];
            let value = color(y, cr, cb, t);
            for (table, (flag, size)) in
                [(0x80, 4), (0x40, 16), (0x20, 256)].into_iter().enumerate()
            {
                if flags & flag != 0 && index < size {
                    Arc::make_mut(&mut clut.tables[table])[index] = value;
                }
            }
        }
        Ok(())
    }

    fn display(&mut self, body: &[u8]) -> Result<()> {
        ensure!(body.len() >= 5, "Short DVB display definition");
        let width = u32::from(u16::from_be_bytes([body[1], body[2]])) + 1;
        let height = u32::from(u16::from_be_bytes([body[3], body[4]])) + 1;
        self.plane = (width, height);
        self.window = if body[0] & 0x08 != 0 && body.len() >= 13 {
            (
                u32::from(u16::from_be_bytes([body[5], body[6]])),
                u32::from(u16::from_be_bytes([body[9], body[10]])),
            )
        } else {
            (0, 0)
        };
        Ok(())
    }

    fn object(&mut self, body: &[u8]) -> Result<()> {
        ensure!(body.len() >= 3, "Short DVB object");
        let id = u16::from_be_bytes([body[0], body[1]]);
        let coding = (body[2] >> 2) & 3;
        if coding != 0 {
            // Character-coded objects are not used for subtitles.
            return Ok(());
        }
        ensure!(body.len() >= 7, "Short DVB object");
        let top_len = usize::from(u16::from_be_bytes([body[3], body[4]]));
        let bottom_len = usize::from(u16::from_be_bytes([body[5], body[6]]));
        let top = body.get(7..7 + top_len).context("Truncated DVB object")?;
        let bottom = if bottom_len == 0 {
            top
        } else {
            body.get(7 + top_len..7 + top_len + bottom_len)
                .context("Truncated DVB object")?
        };
        for region in self.regions.values_mut() {
            let places: Vec<ObjectPlace> = region
                .objects
                .iter()
                .filter(|place| place.id == id)
                .cloned()
                .collect();
            for place in places {
                draw(region, top, place.x, place.y)?;
                draw(region, bottom, place.x, place.y + 1)?;
            }
        }
        Ok(())
    }

    fn end(&mut self, changes: &mut Vec<Change>) {
        let Some(start) = self.pending.take() else {
            return;
        };
        let Some(page) = &self.page else {
            return;
        };
        let images: Vec<Image> = page
            .regions
            .iter()
            .filter_map(|&(id, x, y)| {
                let region = self.regions.get(&id)?;
                let clut = self.cluts.get(&region.clut).cloned().unwrap_or_default();
                let palette = clut.tables[match region.depth {
                    2 => 0,
                    4 => 1,
                    _ => 2,
                }]
                .clone();
                // Leave out regions with nothing visible.
                region
                    .pixels
                    .iter()
                    .any(|&index| palette[usize::from(index)][3] != 0)
                    .then(|| Image {
                        x: x + self.window.0,
                        y: y + self.window.1,
                        width: region.width as u32,
                        height: region.height as u32,
                        runs: Runs::encode(&region.pixels),
                        palette,
                    })
            })
            .collect();
        changes.push(Change {
            start,
            end: (page.timeout > 0).then(|| start + f64::from(page.timeout)),
            picture: (!images.is_empty()).then_some(bitmap::Picture::Dvb(Picture {
                plane: self.plane,
                images,
            })),
        });
    }
}

/// Reads bits MSB first from a pixel data sub-block.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn get(&mut self, count: usize) -> Result<u8> {
        let mut value = 0u8;
        for _ in 0..count {
            let byte = *self
                .data
                .get(self.at / 8)
                .context("Truncated DVB pixel data")?;
            value = (value << 1) | ((byte >> (7 - self.at % 8)) & 1);
            self.at += 1;
        }
        Ok(value)
    }

    fn align(&mut self) {
        self.at = self.at.div_ceil(8) * 8;
    }
}

/// Decodes one field's pixel-data sub-blocks into a region, every other
/// line from `y`.
fn draw(region: &mut Region, data: &[u8], x0: usize, mut y: usize) -> Result<()> {
    let mut map2to4 = [0x0, 0x7, 0x8, 0xf];
    let mut map2to8 = [0x00, 0x77, 0x88, 0xff];
    let mut map4to8: [u8; 16] = std::array::from_fn(|i| (i as u8) * 0x11);
    let mut x = x0;
    let mut bits = Bits { data, at: 0 };
    while bits.at / 8 < data.len() {
        let kind = bits.get(8)?;
        let mut put = |region: &mut Region, run: usize, code: u8, from: u8| {
            let value = match (from, region.depth) {
                (2, 4) => map2to4[usize::from(code & 3)],
                (2, 8) => map2to8[usize::from(code & 3)],
                (4, 8) => map4to8[usize::from(code & 15)],
                (from, to) if from > to => code >> (from - to),
                _ => code,
            };
            if y < region.height {
                let row = y * region.width;
                for column in x..(x + run).min(region.width) {
                    region.pixels[row + column] = value;
                }
            }
            x += run;
        };
        match kind {
            0x10 => {
                loop {
                    let code = bits.get(2)?;
                    if code != 0 {
                        put(region, 1, code, 2);
                    } else if bits.get(1)? == 1 {
                        let run = 3 + usize::from(bits.get(3)?);
                        let code = bits.get(2)?;
                        put(region, run, code, 2);
                    } else if bits.get(1)? == 1 {
                        put(region, 1, 0, 2);
                    } else {
                        match bits.get(2)? {
                            0 => break,
                            1 => put(region, 2, 0, 2),
                            2 => {
                                let run = 12 + usize::from(bits.get(4)?);
                                let code = bits.get(2)?;
                                put(region, run, code, 2);
                            }
                            _ => {
                                let run = 29 + usize::from(bits.get(8)?);
                                let code = bits.get(2)?;
                                put(region, run, code, 2);
                            }
                        }
                    }
                }
                bits.align();
            }
            0x11 => {
                loop {
                    let code = bits.get(4)?;
                    if code != 0 {
                        put(region, 1, code, 4);
                    } else if bits.get(1)? == 0 {
                        let run = bits.get(3)?;
                        if run == 0 {
                            break;
                        }
                        put(region, usize::from(run) + 2, 0, 4);
                    } else if bits.get(1)? == 0 {
                        let run = 4 + usize::from(bits.get(2)?);
                        let code = bits.get(4)?;
                        put(region, run, code, 4);
                    } else {
                        match bits.get(2)? {
                            0 => put(region, 1, 0, 4),
                            1 => put(region, 2, 0, 4),
                            2 => {
                                let run = 9 + usize::from(bits.get(4)?);
                                let code = bits.get(4)?;
                                put(region, run, code, 4);
                            }
                            _ => {
                                let run = 25 + usize::from(bits.get(8)?);
                                let code = bits.get(4)?;
                                put(region, run, code, 4);
                            }
                        }
                    }
                }
                bits.align();
            }
            0x12 => loop {
                let code = bits.get(8)?;
                if code != 0 {
                    put(region, 1, code, 8);
                } else if bits.get(1)? == 0 {
                    let run = bits.get(7)?;
                    if run == 0 {
                        break;
                    }
                    put(region, usize::from(run), 0, 8);
                } else {
                    let run = usize::from(bits.get(7)?);
                    let code = bits.get(8)?;
                    put(region, run, code, 8);
                }
            },
            0x20 => {
                for entry in &mut map2to4 {
                    *entry = bits.get(4)?;
                }
            }
            0x21 => {
                for entry in &mut map2to8 {
                    *entry = bits.get(8)?;
                }
            }
            0x22 => {
                for entry in &mut map4to8 {
                    *entry = bits.get(8)?;
                }
            }
            0xf0 => {
                x = x0;
                y += 2;
            }
            _ => break,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(kind: u8, page: u16, body: &[u8]) -> Vec<u8> {
        let mut out = vec![0x0f, kind];
        out.extend_from_slice(&page.to_be_bytes());
        out.extend_from_slice(&(body.len() as u16).to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    /// A display set: one 8×2 4-bit region at (100, 400) of a 1920×1080
    /// display, filled with an object of two colored runs per line.
    fn display_set(page: u16) -> Vec<u8> {
        let mut data = vec![0x20, 0x00];
        data.extend(segment(0x14, page, &[0x00, 0x07, 0x7f, 0x04, 0x37]));
        data.extend(segment(0x10, page, &[5, 0x04, 1, 0, 0, 100, 1, 0x90]));
        data.extend(segment(
            0x11,
            page,
            &[
                1, 0x08, 0, 8, 0, 2, 0x08, 2, 0, 0, 0, 7, 0x00, 0x00, 0x00, 0x00,
            ],
        ));
        // CLUT 2: entry 1 opaque white, entry 2 opaque blue-ish, full range.
        data.extend(segment(
            0x12,
            page,
            &[2, 0, 1, 0x41, 235, 128, 128, 0, 2, 0x41, 41, 110, 240, 0],
        ));
        // Object 7: a 4-bit string of three pixels of 1 and five of 2,
        // then the end code; the bottom field repeats the top.
        let line = [0x11, 0x11, 0x12, 0x22, 0x22, 0x00];
        let mut field = line.to_vec();
        field.push(0xf0);
        let mut object = vec![0, 7, 0x00];
        object.extend_from_slice(&(field.len() as u16).to_be_bytes());
        object.extend_from_slice(&0u16.to_be_bytes());
        object.extend_from_slice(&field);
        data.extend(segment(0x13, page, &object));
        data.extend(segment(0x80, page, &[]));
        data.push(0xff);
        data
    }

    #[test]
    fn decodes_a_display_set_into_a_placed_bitmap() {
        let mut decoder = Decoder::new(1, 1);
        let mut changes = Vec::new();
        decoder.packet(&display_set(1), 2.5, &mut changes).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!((changes[0].start, changes[0].end), (2.5, Some(7.5)));
        let Some(bitmap::Picture::Dvb(picture)) = &changes[0].picture else {
            panic!("Expected a DVB picture");
        };
        let images = picture.render();
        assert_eq!(images.len(), 1);
        let image = &images[0];
        assert_eq!(image.plane, (1920, 1080));
        assert_eq!(
            (image.x, image.y, image.width, image.height),
            (100, 400, 8, 2)
        );
        assert_eq!(image.fit, Fit::Stretch);
        let white = color(235, 128, 128, 0);
        let blue = color(41, 110, 240, 0);
        // Both lines (the bottom field repeats the top) are 3 white, 5 blue.
        for row in 0..2 {
            let pixel = |x: usize| &image.pixels[(row * 8 + x) * 4..(row * 8 + x) * 4 + 4];
            assert_eq!(pixel(0), white);
            assert_eq!(pixel(2), white);
            assert_eq!(pixel(3), blue);
            assert_eq!(pixel(7), blue);
        }
        assert_eq!(white, [255, 255, 255, 255]);
    }

    #[test]
    fn empty_pages_clear_and_other_pages_are_ignored() {
        let mut decoder = Decoder::new(1, 1);
        let mut changes = Vec::new();
        decoder.packet(&display_set(2), 1., &mut changes).unwrap();
        assert!(changes.is_empty(), "page 2 belongs to another service");
        decoder.packet(&display_set(1), 1., &mut changes).unwrap();
        let clear = [
            vec![0x20, 0x00],
            segment(0x10, 1, &[5, 0x00]),
            segment(0x80, 1, &[]),
        ]
        .concat();
        decoder.packet(&clear, 3., &mut changes).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[1].start, 3.);
        assert!(changes[1].picture.is_none());
    }

    #[test]
    fn two_and_eight_bit_strings_use_the_region_depth_maps() {
        let mut region = Region {
            width: 40,
            height: 1,
            depth: 8,
            clut: 0,
            pixels: vec![0; 40],
            objects: Vec::new(),
        };
        // 2-bit: code 3 once, run of 5 × code 1 (switch 1: run 3-10), end.
        // 11 | 00 1 010 01 | 00 0 0 00 → bytes.
        draw(&mut region, &[0x10, 0b1100_1010, 0b0100_0000, 0x00], 0, 0).unwrap();
        assert_eq!(
            &region.pixels[..7],
            &[0xff, 0x77, 0x77, 0x77, 0x77, 0x77, 0]
        );
        // 8-bit: a run of 30 × 0x42, then end.
        draw(
            &mut region,
            &[0x12, 0x00, 0x80 | 30, 0x42, 0x00, 0x00],
            6,
            0,
        )
        .unwrap();
        assert_eq!(region.pixels[6], 0x42);
        assert_eq!(region.pixels[35], 0x42);
        assert_eq!(region.pixels[36], 0);
    }

    #[test]
    fn default_cluts_follow_the_standard() {
        let clut = Clut::default();
        assert_eq!(clut.tables[0][1], [255, 255, 255, 255]);
        assert_eq!(clut.tables[1][9], rgba(127, 0, 0, 255));
        assert_eq!(clut.tables[2][0], [0; 4]);
        assert_eq!(clut.tables[2][1], rgba(255, 0, 0, 63));
        assert_eq!(color(0, 128, 128, 0)[3], 0, "Y' zero is transparent");
    }

    #[test]
    fn display_sets_split_across_packets_wait_for_their_end() {
        let set = display_set(1);
        // Split after the region composition: page, display and region in
        // the first packet; CLUT, object and end in the second.
        let split = set
            .windows(2)
            .position(|pair| pair == [0x0f, 0x12])
            .unwrap();
        let mut decoder = Decoder::new(1, 1);
        let mut changes = Vec::new();
        decoder.packet(&display_set(1), 0., &mut changes).unwrap();
        assert_eq!(changes.len(), 1);
        decoder.packet(&set[..split], 1., &mut changes).unwrap();
        assert_eq!(changes.len(), 1, "the display set has not ended");
        decoder.packet(&set[split..], 1.1, &mut changes).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[1].start, 1.);
        assert!(changes[1].picture.is_some());
    }

    #[test]
    fn runs_round_trip() {
        let pixels = [0, 0, 0, 5, 5, 1, 0];
        let runs = Runs::encode(&pixels);
        assert_eq!(runs.0.len(), 4);
        let mut out = Vec::new();
        runs.decode(&mut out);
        assert_eq!(out, pixels);
    }
}
