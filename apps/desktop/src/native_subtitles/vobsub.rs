//! VobSub's IDX palette and time index wrapped around DVD SPU packets.

use super::bitmap::{self, Bitmap, Change, Fit};
use crate::dvd_spu;
use anyhow::{Context, Result, bail, ensure};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub struct Palette {
    size: (u32, u32),
    rgb: [u32; 16],
}

impl Palette {
    pub fn parse(text: &str) -> Result<Self> {
        let mut size = None;
        let mut rgb = None;
        for line in text.lines() {
            if let Some(value) = line.trim().strip_prefix("size:") {
                let (w, h) = value
                    .trim()
                    .split_once('x')
                    .context("Invalid VobSub size")?;
                let w: u32 = w.trim().parse()?;
                let h: u32 = h.trim().parse()?;
                ensure!(
                    (1..=720).contains(&w) && (1..=576).contains(&h),
                    "Invalid VobSub plane"
                );
                size = Some((w, h));
            } else if let Some(value) = line.trim().strip_prefix("palette:") {
                let colors = value
                    .split(',')
                    .map(|s| u32::from_str_radix(s.trim(), 16))
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                rgb = Some(
                    colors
                        .try_into()
                        .map_err(|_| anyhow::anyhow!("Invalid VobSub palette"))?,
                );
            } else if line.trim_start().starts_with("custom colors: ON") {
                bail!("VobSub uses custom colors");
            }
        }
        Ok(Self {
            size: size.context("Missing VobSub size")?,
            rgb: rgb.context("Missing VobSub palette")?,
        })
    }
}

pub struct Picture {
    palette: Palette,
    spu: dvd_spu::Picture,
}

impl Picture {
    pub fn render(&self) -> Option<Bitmap> {
        let image = self.spu.subtitle(&self.palette.rgb, self.palette.size)?;
        Bitmap::new(
            self.palette.size,
            (
                image.x as u32,
                image.y as u32,
                image.width as u32,
                image.height as u32,
            ),
            Fit::Stretch,
            image.bytes,
        )
    }
}

pub fn packet(
    palette: &Palette,
    data: &[u8],
    start: f64,
    end: Option<f64>,
    changes: &mut Vec<Change>,
    retained_bytes: &mut usize,
) -> Result<()> {
    let pictures = dvd_spu::decode(data).context("Invalid DVD subpicture")?;
    for change in pictures {
        let at = start + f64::from(change.ticks) / 90_000.;
        if end.is_some_and(|end| at >= end) {
            break;
        }
        let picture = if let Some(spu) = change.picture {
            *retained_bytes += spu.indexed_size();
            ensure!(
                *retained_bytes <= 256 * 1024 * 1024,
                "VobSub timeline exceeds size limit"
            );
            Some(bitmap::Picture::VobSub(Picture {
                palette: *palette,
                spu,
            }))
        } else {
            None
        };
        changes.push(Change {
            start: at,
            end,
            picture,
        });
    }
    Ok(())
}

/// Find the paired file even on a case-sensitive volume with an uppercase extension.
pub fn pair(path: &Path, extension: &str) -> Option<PathBuf> {
    let paired = path.with_extension(extension);
    if paired.is_file() {
        return Some(paired);
    }
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    folder
        .read_dir()
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|entry| {
            entry.file_stem() == path.file_stem()
                && entry
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(extension))
                && entry.is_file()
        })
}

fn timestamp(time: &str) -> Result<f64> {
    let fields: Vec<_> = time
        .trim()
        .split(':')
        .map(str::parse::<u32>)
        .collect::<std::result::Result<_, _>>()?;
    let [h, m, s, ms] = fields.as_slice() else {
        bail!("Invalid VobSub timestamp")
    };
    ensure!(*m < 60 && *s < 60 && *ms < 1000, "Invalid VobSub timestamp");
    Ok(f64::from(*h) * 3600. + f64::from(*m * 60 + *s) + f64::from(*ms) / 1_000.)
}

pub fn read(path: &Path, index: &str) -> Result<Vec<Change>> {
    let palette = Palette::parse(index)?;
    let sub = pair(path, "sub").context("Missing VobSub .sub file")?;
    let mut file = BufReader::new(File::open(sub)?);
    let mut stream = None;
    let mut delay = 0.;
    let mut changes = Vec::new();
    let mut retained_bytes = 0;
    let preferred = index.lines().find_map(|line| {
        line.trim()
            .strip_prefix("langidx:")?
            .trim()
            .parse::<u8>()
            .ok()
    });
    for line in index.lines().map(str::trim) {
        if let Some(id) = line.strip_prefix("id:") {
            let (_, value) = id
                .split_once("index:")
                .context("Invalid VobSub language index")?;
            if preferred.is_none() && stream.is_some() {
                break;
            }
            let index: u8 = value.trim().parse()?;
            ensure!(index < 32, "VobSub index is out of range");
            stream = Some(index);
            delay = 0.;
        } else if let Some(value) = line.strip_prefix("delay:") {
            let value = value.trim();
            delay = if let Some(time) = value.strip_prefix('-') {
                -timestamp(time)?
            } else {
                timestamp(value.trim_start_matches('+'))?
            };
        } else if let Some(value) = line.strip_prefix("timestamp:")
            && let Some(stream) =
                stream.filter(|id| preferred.is_none_or(|preferred| *id == preferred))
        {
            let (time, position) = value
                .split_once(", filepos:")
                .context("Missing VobSub file position")?;
            let at = timestamp(time)? + delay;
            file.seek(SeekFrom::Start(u64::from_str_radix(position.trim(), 16)?))?;
            let bytes = subpicture(&mut file, stream)?;
            packet(
                &palette,
                &bytes,
                at,
                None,
                &mut changes,
                &mut retained_bytes,
            )?;
        }
    }
    ensure!(!changes.is_empty(), "VobSub has no selected pictures");
    Ok(changes)
}

fn subpicture(file: &mut impl Read, stream: u8) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut length = None;
    // A single SPU is at most 65535 bytes and spread across MPEG-PS packs.
    for _ in 0..2048 {
        let mut code = [0; 4];
        file.read_exact(&mut code)?;
        ensure!(code[..3] == [0, 0, 1], "Invalid VobSub pack");
        if code[3] == 0xba {
            let mut pack = [0; 10];
            file.read_exact(&mut pack[..1])?;
            if pack[0] & 0xc0 == 0x40 {
                file.read_exact(&mut pack[1..])?;
                file.read_exact(&mut [0; 7][..usize::from(pack[9] & 7)])?;
            } else if pack[0] & 0xf0 == 0x20 {
                file.read_exact(&mut pack[1..8])?;
            } else {
                bail!("Invalid VobSub pack header");
            }
            continue;
        }
        let mut size = [0; 2];
        file.read_exact(&mut size)?;
        let mut payload = vec![0; usize::from(u16::from_be_bytes(size))];
        file.read_exact(&mut payload)?;
        if code[3] != 0xbd {
            continue;
        }
        let body = if payload.first().is_some_and(|byte| byte & 0xc0 == 0x80) {
            let offset = 3 + usize::from(*payload.get(2).context("Truncated VobSub PES header")?);
            payload
                .get(offset..)
                .context("Truncated VobSub PES payload")?
        } else {
            // MPEG-1 PES stuffing, optional STD buffer, then PTS/DTS.
            let header = payload
                .iter()
                .position(|&b| b != 0xff)
                .context("Missing VobSub PES header")?;
            let data = &payload[header..];
            let offset = if data[0] & 0xc0 == 0x40 { 2 } else { 0 };
            let data = data.get(offset..).context("Truncated VobSub PES buffer")?;
            let skip = match data.first().context("Missing VobSub PES flags")? {
                0x0f => 1,
                byte if byte & 0xf0 == 0x20 => 5,
                byte if byte & 0xf0 == 0x30 => 10,
                _ => bail!("Invalid VobSub PES flags"),
            };
            data.get(skip..)
                .context("Truncated VobSub PES timestamps")?
        };
        if let Some((&id, bytes)) = body.split_first()
            && id == 0x20 + stream
        {
            output.extend_from_slice(bytes);
            if length.is_none() && output.len() >= 2 {
                length = Some(usize::from(u16::from_be_bytes(output[..2].try_into()?)));
            }
            if let Some(length) = length.filter(|&length| output.len() >= length) {
                output.truncate(length);
                return Ok(output);
            }
        }
    }
    bail!("Incomplete VobSub subpicture")
}
