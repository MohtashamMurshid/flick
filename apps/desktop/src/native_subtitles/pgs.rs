//! Blu-ray presentation graphics carried in Matroska or a SUP file.

use super::bitmap::{self, Bitmap, Change, Fit, premultiply};
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;
use std::io::BufRead;
use std::sync::Arc;

const MAX_PIXELS: usize = 4096 * 2160;
const MAX_CACHED_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl Rect {
    fn clip(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = (self.x + self.w).min(other.x + other.w);
        let bottom = (self.y + self.h).min(other.y + other.h);
        (right > x && bottom > y).then(|| Self {
            x,
            y,
            w: right - x,
            h: bottom - y,
        })
    }
}

struct Placement {
    id: u16,
    window: u8,
    x: usize,
    y: usize,
    crop: Option<Rect>,
}

struct Composition {
    plane: Rect,
    palette: u8,
    objects: Vec<Placement>,
    start: f64,
    end: Option<f64>,
}

struct Object {
    w: usize,
    h: usize,
    size: usize,
    data: Vec<u8>,
    encoded: Option<Arc<[u8]>>,
}

#[derive(Default)]
pub struct Decoder {
    palettes: HashMap<u8, Arc<[[u8; 4]; 256]>>,
    windows: HashMap<u8, Rect>,
    objects: HashMap<u16, Object>,
    composition: Option<Composition>,
    retained_bytes: usize,
}

fn word(bytes: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_be_bytes(
        bytes
            .get(offset..offset + 2)
            .context("Short PGS segment")?
            .try_into()?,
    ))
}

fn rect(bytes: &[u8]) -> Result<Rect> {
    Ok(Rect {
        x: word(bytes, 0)?.into(),
        y: word(bytes, 2)?.into(),
        w: word(bytes, 4)?.into(),
        h: word(bytes, 6)?.into(),
    })
}

fn color(y: u8, cr: u8, cb: u8, alpha: u8, hd: bool) -> [u8; 4] {
    let y = (i32::from(y) - 16) * 298;
    let cr = i32::from(cr) - 128;
    let cb = i32::from(cb) - 128;
    let (blue, green_b, green_r, red) = if hd {
        (541, 55, 136, 459)
    } else {
        (516, 100, 208, 409)
    };
    let rgb = [y + blue * cb, y - green_b * cb - green_r * cr, y + red * cr];
    premultiply(rgb.map(|v| ((v + 128) >> 8).clamp(0, 255) as u8), alpha)
}

fn rle(
    mut data: &[u8],
    width: usize,
    height: usize,
    mut emit: impl FnMut(usize, u8),
) -> Result<()> {
    let mut take = || {
        let (&byte, rest) = data.split_first().context("Truncated PGS RLE")?;
        data = rest;
        Ok::<_, anyhow::Error>(byte)
    };
    let mut filled = 0;
    for row in 1..=height {
        let end = row * width;
        loop {
            let byte = take()?;
            let (index, run) = if byte != 0 {
                (byte, 1)
            } else {
                let flags = take()?;
                if flags == 0 {
                    ensure!(filled == end, "Short PGS RLE row");
                    break;
                }
                let mut run = usize::from(flags & 0x3f);
                if flags & 0x40 != 0 {
                    run = (run << 8) | usize::from(take()?);
                }
                let index = if flags & 0x80 != 0 { take()? } else { 0 };
                (index, run)
            };
            ensure!(run != 0 && filled + run <= end, "Invalid PGS RLE run");
            filled += run;
            emit(run, index);
        }
    }
    ensure!(data.is_empty(), "Extra PGS RLE data");
    Ok(())
}

impl Decoder {
    pub fn packet(
        &mut self,
        mut data: &[u8],
        start: f64,
        end: Option<f64>,
        changes: &mut Vec<Change>,
    ) -> Result<()> {
        while !data.is_empty() {
            let kind = data[0];
            let length = usize::from(word(data, 1)?);
            let bytes = data.get(3..3 + length).context("Truncated PGS segment")?;
            self.segment(kind, bytes, start, end, changes)?;
            data = &data[3 + length..];
        }
        Ok(())
    }

    fn segment(
        &mut self,
        kind: u8,
        bytes: &[u8],
        start: f64,
        end: Option<f64>,
        changes: &mut Vec<Change>,
    ) -> Result<()> {
        match kind {
            0x16 => self.presentation(bytes, start, end)?,
            0x17 => {
                let (&count, entries) = bytes.split_first().context("Missing PGS windows")?;
                ensure!(
                    entries.len() == usize::from(count) * 9,
                    "Invalid PGS windows"
                );
                for entry in entries.as_chunks::<9>().0 {
                    self.windows.insert(entry[0], rect(&entry[1..])?);
                }
            }
            0x14 => {
                ensure!(
                    bytes.len() >= 2 && (bytes.len() - 2).is_multiple_of(5),
                    "Invalid PGS palette"
                );
                let palette = self
                    .palettes
                    .entry(bytes[0])
                    .or_insert_with(|| Arc::new([[0; 4]; 256]));
                let palette = Arc::make_mut(palette);
                let hd = self
                    .composition
                    .as_ref()
                    .is_none_or(|pcs| pcs.plane.h > 576);
                for entry in bytes[2..].as_chunks::<5>().0 {
                    palette[usize::from(entry[0])] =
                        color(entry[1], entry[2], entry[3], entry[4], hd);
                }
            }
            0x15 => self.object(bytes)?,
            0x80 => {
                ensure!(bytes.is_empty(), "Invalid PGS end segment");
                if let Some(pcs) = self.composition.take() {
                    let picture = self.picture(&pcs)?.map(bitmap::Picture::Pgs);
                    changes.push(Change {
                        start: pcs.start,
                        end: pcs.end,
                        picture,
                    });
                }
            }
            _ => bail!("Unknown PGS segment {kind:#x}"),
        }
        Ok(())
    }

    fn presentation(&mut self, bytes: &[u8], start: f64, end: Option<f64>) -> Result<()> {
        ensure!(bytes.len() >= 11, "Short PGS presentation");
        if bytes[7] & 0x80 != 0 {
            self.palettes.clear();
            self.windows.clear();
            self.objects.clear();
        }
        let plane = Rect {
            x: 0,
            y: 0,
            w: word(bytes, 0)?.into(),
            h: word(bytes, 2)?.into(),
        };
        ensure!(
            plane.w > 0 && plane.h > 0 && plane.w * plane.h <= MAX_PIXELS,
            "Invalid PGS plane"
        );
        let mut objects = Vec::with_capacity(usize::from(bytes[10]));
        let mut entries = &bytes[11..];
        for _ in 0..bytes[10] {
            ensure!(entries.len() >= 8, "Short PGS placement");
            let crop = if entries[3] & 0x80 != 0 {
                Some(rect(&entries[8..])?)
            } else {
                None
            };
            objects.push(Placement {
                id: word(entries, 0)?,
                window: entries[2],
                x: word(entries, 4)?.into(),
                y: word(entries, 6)?.into(),
                crop,
            });
            entries = &entries[if crop.is_some() { 16 } else { 8 }..];
        }
        ensure!(entries.is_empty(), "Extra PGS placement data");
        self.composition = Some(Composition {
            plane,
            palette: bytes[9],
            objects,
            start,
            end,
        });
        Ok(())
    }

    fn object(&mut self, bytes: &[u8]) -> Result<()> {
        let id = word(bytes, 0)?;
        let flags = *bytes.get(3).context("Short PGS object")?;
        let mut payload = &bytes[4..];
        if flags & 0x80 != 0 {
            ensure!(payload.len() >= 7, "Short PGS object header");
            let size = (usize::from(payload[0]) << 16)
                | (usize::from(payload[1]) << 8)
                | usize::from(payload[2]);
            let w = usize::from(word(payload, 3)?);
            let h = usize::from(word(payload, 5)?);
            ensure!(
                w > 0 && h > 0 && w * h <= MAX_PIXELS && size >= 4,
                "Invalid PGS object size"
            );
            self.objects.insert(
                id,
                Object {
                    w,
                    h,
                    size: size - 4,
                    data: Vec::new(),
                    encoded: None,
                },
            );
            // Blu-ray has room for at most 64 simultaneous objects.
            ensure!(self.objects.len() <= 64, "Too many PGS objects");
            payload = &payload[7..];
        }
        let cached: usize = self
            .objects
            .values()
            .map(|object| object.data.len() + object.encoded.as_ref().map_or(0, |data| data.len()))
            .sum();
        let object = self
            .objects
            .get_mut(&id)
            .context("Missing first PGS object segment")?;
        ensure!(
            object.encoded.is_none() && object.data.len() + payload.len() <= object.size,
            "Invalid PGS object fragment"
        );
        ensure!(
            cached + payload.len() <= 64 * 1024 * 1024,
            "PGS object cache exceeds size limit"
        );
        object.data.extend_from_slice(payload);
        if flags & 0x40 != 0 {
            ensure!(object.data.len() == object.size, "Incomplete PGS object");
            rle(&object.data, object.w, object.h, |_, _| {})?;
            self.retained_bytes += object.data.len();
            ensure!(
                self.retained_bytes <= MAX_CACHED_BYTES,
                "PGS subtitle timeline exceeds size limit"
            );
            object.encoded = Some(std::mem::take(&mut object.data).into());
        }
        Ok(())
    }

    fn picture(&self, pcs: &Composition) -> Result<Option<Picture>> {
        if pcs.objects.is_empty() {
            return Ok(None);
        }
        let palette = self
            .palettes
            .get(&pcs.palette)
            .context("Missing PGS palette")?;
        let mut placements = Vec::new();
        for place in &pcs.objects {
            let object = self.objects.get(&place.id).context("Missing PGS object")?;
            let encoded = object.encoded.as_ref().context("Incomplete PGS object")?;
            let source = Rect {
                x: 0,
                y: 0,
                w: object.w,
                h: object.h,
            };
            let crop = place.crop.unwrap_or(source);
            ensure!(
                crop.x + crop.w <= source.w && crop.y + crop.h <= source.h,
                "Invalid PGS crop"
            );
            let dest = Rect {
                x: place.x,
                y: place.y,
                w: crop.w,
                h: crop.h,
            };
            let window = self
                .windows
                .get(&place.window)
                .copied()
                .unwrap_or(pcs.plane);
            if let Some(clipped) = dest.clip(window).and_then(|r| r.clip(pcs.plane)) {
                placements.push(PlacedImage {
                    source,
                    encoded: encoded.clone(),
                    target: clipped,
                    left: crop.x + clipped.x - dest.x,
                    top: crop.y + clipped.y - dest.y,
                });
            }
        }
        if placements.is_empty() {
            return Ok(None);
        }
        Ok(Some(Picture {
            plane: (pcs.plane.w as u32, pcs.plane.h as u32),
            palette: palette.clone(),
            placements,
        }))
    }
}

/// A display set retains its encoded objects. Only an active cue needs
/// a decoded RGBA image, even if an MKV carries many PGS tracks.
pub struct Picture {
    plane: (u32, u32),
    palette: Arc<[[u8; 4]; 256]>,
    placements: Vec<PlacedImage>,
}

struct PlacedImage {
    source: Rect,
    encoded: Arc<[u8]>,
    target: Rect,
    left: usize,
    top: usize,
}

impl Picture {
    /// One image per object, as libavcodec gives libmpv, since libmpv
    /// moves lower and upper objects separately.
    pub fn render(&self) -> Vec<Bitmap> {
        let mut pixels = Vec::new();
        self.placements
            .iter()
            .filter_map(|placement| {
                let PlacedImage {
                    source,
                    encoded,
                    target,
                    left,
                    top,
                } = placement;
                pixels.clear();
                pixels.reserve(source.w * source.h);
                // The reader validated these runs when it finished the object.
                rle(encoded, source.w, source.h, |run, index| {
                    pixels.resize(pixels.len() + run, index);
                })
                .ok()?;
                let mut bgra = vec![0; target.w * target.h * 4];
                for (row, line) in bgra.chunks_exact_mut(target.w * 4).enumerate() {
                    let src = (top + row) * source.w + left;
                    for (dst, &index) in line
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(&pixels[src..src + target.w])
                    {
                        *dst = self.palette[usize::from(index)];
                    }
                }
                Bitmap::new(
                    self.plane,
                    (
                        target.x as u32,
                        target.y as u32,
                        target.w as u32,
                        target.h as u32,
                    ),
                    Fit::Height,
                    bgra,
                )
            })
            .collect()
    }
}

pub fn read(mut reader: impl BufRead) -> Result<Vec<Change>> {
    let mut decoder = Decoder::default();
    let mut changes = Vec::new();
    let mut header = [0; 13];
    let mut bytes = Vec::new();
    let mut last = None;
    let mut wraps = 0;
    while !reader.fill_buf()?.is_empty() {
        reader.read_exact(&mut header)?;
        ensure!(&header[..2] == b"PG", "Invalid SUP signature");
        let pts = u32::from_be_bytes(header[2..6].try_into()?);
        if header[10] == 0x16 {
            if last.is_some_and(|previous: u32| previous.saturating_sub(pts) > (1 << 31)) {
                wraps += 1;
            }
            last = Some(pts);
        }
        let time = ((wraps << 32) | u64::from(pts)) as f64 / 90_000.;
        bytes.resize(usize::from(word(&header, 11)?), 0);
        reader.read_exact(&mut bytes)?;
        decoder.segment(header[10], &bytes, time, None, &mut changes)?;
    }
    ensure!(!changes.is_empty(), "No complete SUP display");

    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_subtitles::bitmap::Timeline;

    fn segment(out: &mut Vec<u8>, kind: u8, bytes: &[u8]) {
        out.push(kind);
        out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        out.extend_from_slice(bytes);
    }

    #[test]
    fn decodes_all_run_forms_and_requires_complete_rows() {
        let data = [3, 0, 0x83, 2, 0, 0x40, 66, 0, 0xc0, 65, 4, 0, 0];
        let expected = [vec![3], vec![2; 3], vec![0; 66], vec![4; 65]].concat();
        let mut decoded = Vec::new();
        rle(&data, 135, 1, |run, index| {
            decoded.resize(decoded.len() + run, index)
        })
        .unwrap();
        assert_eq!(decoded, expected);
        assert!(rle(&data, 134, 1, |_, _| {}).is_err());
        assert!(rle(&data[..data.len() - 1], 135, 1, |_, _| {}).is_err());
        assert_eq!(color(235, 128, 128, 128, true), [128; 4]);
        assert_eq!(color(81, 240, 90, 255, false), [0, 0, 255, 255]);
    }

    #[test]
    fn composes_fragments_at_presentation_time_and_clears_on_epoch() {
        let mut packet = Vec::new();
        let header = [0, 32, 0, 24, 0, 0, 1, 0x80, 0, 0, 1];
        segment(
            &mut packet,
            0x16,
            &[&header[..], &[0, 8, 2, 0, 0, 7, 0, 5]].concat(),
        );
        // Clip away the first column of the object at the window's left.
        segment(&mut packet, 0x17, &[1, 2, 0, 8, 0, 5, 0, 1, 0, 1]);
        segment(&mut packet, 0x14, &[0, 0, 1, 235, 128, 128, 255]);
        segment(
            &mut packet,
            0x15,
            &[0, 8, 0, 0x80, 0, 0, 8, 0, 2, 0, 1, 1, 1],
        );

        let mut decoder = Decoder::default();
        let mut changes = Vec::new();
        decoder.packet(&packet, 2., Some(9.), &mut changes).unwrap();
        assert!(changes.is_empty());
        packet.clear();
        segment(&mut packet, 0x15, &[0, 8, 0, 0x40, 0, 0]);
        segment(&mut packet, 0x80, &[]);
        decoder.packet(&packet, 1., None, &mut changes).unwrap();

        packet.clear();
        segment(&mut packet, 0x16, &[&header[..10], &[0]].concat());
        segment(&mut packet, 0x80, &[]);
        decoder.packet(&packet, 4., None, &mut changes).unwrap();
        assert!(decoder.objects.is_empty());
        let mut timeline = Timeline::default();
        timeline.extend(changes);
        assert_eq!(timeline.at(1.9), (Vec::new(), Some(2.)));
        assert_eq!(timeline.at(2.).1, Some(4.));
        let images = timeline.at(3.).0;
        let [image] = images.as_slice() else {
            panic!("expected one object")
        };
        assert_eq!((image.plane, image.x, image.y), ((32, 24), 8, 5));
        assert_eq!(image.fit, Fit::Height);
        assert_eq!(*image.pixels, [255; 4]);
        assert_eq!(timeline.at(3.1).0, images);
        assert_eq!(timeline.at(4.), (Vec::new(), None));
    }

    #[test]
    fn renders_each_object_of_a_display_set_separately() {
        let mut packet = Vec::new();
        // Two objects: a sign near the top and dialogue near the bottom.
        let header = [0, 64, 0, 48, 0, 0, 1, 0x80, 0, 0, 2];
        let placements = [[0, 1, 0, 0, 0, 4, 0, 2], [0, 2, 0, 0, 0, 8, 0, 40]].concat();
        segment(&mut packet, 0x16, &[&header[..], &placements].concat());
        segment(&mut packet, 0x17, &[1, 0, 0, 0, 0, 0, 0, 64, 0, 48]);
        segment(
            &mut packet,
            0x14,
            &[0, 0, 1, 235, 128, 128, 255, 2, 16, 128, 128, 255],
        );
        // Each object is one 2×1 row: palette entries 1 and 2.
        for id in [1, 2] {
            segment(
                &mut packet,
                0x15,
                &[0, id, 0, 0xc0, 0, 0, 8, 0, 2, 0, 1, 1, 2, 0, 0],
            );
        }
        segment(&mut packet, 0x80, &[]);
        let mut changes = Vec::new();
        Decoder::default()
            .packet(&packet, 1., None, &mut changes)
            .unwrap();
        let mut timeline = Timeline::default();
        timeline.extend(changes);
        let images = timeline.at(1.5).0;
        assert_eq!(
            images
                .iter()
                .map(|image| (image.x, image.y, image.width))
                .collect::<Vec<_>>(),
            [(4, 2, 2), (8, 40, 2)]
        );
        assert_eq!(*images[1].pixels, [255, 255, 255, 255, 0, 0, 0, 255]);
    }

    #[test]
    #[ignore = "requires a local copy of the FFmpeg FATE PGS sample"]
    fn reads_fate_sup() -> Result<()> {
        let path = std::env::var_os("FLICK_TEST_PGS").context("FLICK_TEST_PGS is unset")?;
        let changes = read(std::io::BufReader::new(std::fs::File::open(path)?))?;
        assert!(changes.iter().any(|change| {
            matches!(&change.picture, Some(bitmap::Picture::Pgs(picture)) if picture.plane == (1920, 1080) && !picture.render().is_empty())
        }));
        Ok(())
    }
}
