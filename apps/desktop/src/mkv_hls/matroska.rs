//! The byte-level parts of Matroska needed for random access. Track and
//! chapter metadata come from matroska-demuxer; its frame seek is based on
//! presentation time, which can skip blocks needed in decode order.

use anyhow::{Context, Result, bail, ensure};
use std::fs::File;
use std::io::{BufReader, Read, Seek};

pub struct Reader {
    file: BufReader<File>,
    position: u64,
}

impl Reader {
    pub fn new(mut file: File) -> Result<Self> {
        file.rewind()?;
        Ok(Self {
            file: BufReader::with_capacity(128 * 1024, file),
            position: 0,
        })
    }
}

impl Read for Reader {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(bytes)?;
        self.position += n as u64;
        Ok(n)
    }
}
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114d_9b74;
const CLUSTER: u32 = 0x1f43_b675;
const CUES: u32 = 0x1c53_bb6b;
const ATTACHMENTS: u32 = 0x1941_a469;
const MAX_BLOCK: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Element {
    id: u32,
    start: u64,
    data: u64,
    end: u64,
    unknown_size: bool,
}

fn vint(reader: &mut impl Read, keep_marker: bool) -> Result<(u64, u32)> {
    let mut byte = [0];
    reader.read_exact(&mut byte)?;
    let extra = byte[0].leading_zeros();
    ensure!(
        extra < 8 && (!keep_marker || extra < 4),
        "Invalid EBML VINT"
    );
    let first = if keep_marker {
        byte[0]
    } else {
        byte[0] & (0x7f >> extra)
    };
    let mut value = u64::from(first);
    for _ in 0..extra {
        reader.read_exact(&mut byte)?;
        value = (value << 8) | u64::from(byte[0]);
    }
    Ok((value, (extra + 1) * 7))
}

fn element(reader: &mut Reader, limit: u64) -> Result<Option<Element>> {
    let start = reader.position;
    if start >= limit {
        return Ok(None);
    }
    let (id, _) = vint(reader, true)?;
    let (size, bits) = vint(reader, false)?;
    let data = reader.position;
    let unknown_size = size == (1 << bits) - 1;
    let end = if unknown_size {
        ensure!(
            matches!(id as u32, CLUSTER | SEGMENT),
            "Unknown EBML element size"
        );
        limit
    } else {
        data.checked_add(size).context("EBML size overflow")?
    };
    ensure!(data <= end && end <= limit, "Truncated EBML element");
    Ok(Some(Element {
        id: id as u32,
        start,
        data,
        end,
        unknown_size,
    }))
}

fn go(reader: &mut Reader, offset: u64) -> Result<()> {
    // Preserve the buffer when skipping short blocks and element headers.
    let relative = i64::try_from(i128::from(offset) - i128::from(reader.position))?;
    reader.file.seek_relative(relative)?;
    reader.position = offset;
    Ok(())
}

fn children(
    reader: &mut Reader,
    parent: Element,
    mut visit: impl FnMut(&mut Reader, Element) -> Result<()>,
) -> Result<()> {
    go(reader, parent.data)?;
    while let Some(child) = element(reader, parent.end)? {
        visit(reader, child)?;
        go(reader, child.end)?;
    }
    Ok(())
}

fn uint(reader: &mut Reader, field: Element) -> Result<u64> {
    let width = usize::try_from(field.end - field.data)?;
    ensure!(width <= 8, "Invalid EBML integer");
    let mut bytes = [0; 8];
    reader.read_exact(&mut bytes[8 - width..])?;
    Ok(u64::from_be_bytes(bytes))
}

#[derive(Clone, Copy)]
struct Cue {
    time: u64,
    cluster: u64,
    relative: Option<u64>,
}

#[derive(Clone, Copy)]
pub struct Boundary {
    pub time: i64,
    cluster: u64,
    relative: Option<u64>,
}

pub struct Index {
    scale: u64,
    video: u64,
    first_cluster: u64,
    segment_data: u64,
    end: u64,
    pub boundaries: Vec<Boundary>,
}

impl Index {
    pub fn open(reader: &mut Reader, video: u64, scale: u64, duration: i64) -> Result<Self> {
        go(reader, 0)?;
        let len = reader.file.get_ref().metadata()?.len();
        let mut segment = None;
        while let Some(item) = element(reader, len)? {
            if item.id == SEGMENT {
                segment = Some(item);
                break;
            }
            go(reader, item.end)?;
        }
        let segment = segment.context("MKV segment is missing")?;
        let mut first_cluster = None;
        let mut cue_offset = None;
        let mut visited = Vec::new();
        while let Some(item) = element(reader, segment.end)? {
            match item.id {
                SEEK_HEAD if cue_offset.is_none() => {
                    cue_offset = find_seek_entry(reader, item, segment, CUES, &mut visited)?;
                }
                CLUSTER => {
                    first_cluster.get_or_insert(item.start);
                }
                CUES => cue_offset = Some(item.start),
                _ => {}
            }
            if first_cluster.is_some() && cue_offset.is_some() || item.unknown_size {
                break;
            }
            go(reader, item.end)?;
        }
        go(reader, cue_offset.context("MKV has no Cues")?)?;
        let cues = element(reader, segment.end)?
            .filter(|item| item.id == CUES)
            .context("Invalid MKV Cues position")?;
        let mut points = Vec::new();
        children(reader, cues, |reader, point| {
            if point.id == 0xbb {
                read_cue(reader, point, video, &mut points)?;
            }
            Ok(())
        })?;
        points.sort_unstable_by_key(|cue| cue.time);
        points.dedup_by_key(|cue| cue.time);
        ensure!(!points.is_empty(), "No video Cues");
        let mut index = Self {
            scale,
            video,
            first_cluster: first_cluster.context("MKV contains no Clusters")?,
            segment_data: segment.data,
            end: segment.end,
            boundaries: Vec::new(),
        };

        // Cues describe random access points; take one every ~5 seconds.
        // Skip a short tail by folding it into the preceding segment.
        let mut cut = 0;
        for (number, cue) in points.into_iter().enumerate() {
            let time = index.nanos(i64::try_from(cue.time)?)?;
            if number == 0 || time >= cut && duration - time >= 1_000_000_000 {
                let cluster = segment
                    .data
                    .checked_add(cue.cluster)
                    .context("Invalid Cue Cluster")?;
                ensure!(
                    (index.first_cluster..index.end).contains(&cluster),
                    "Cue is outside the media"
                );
                index.boundaries.push(Boundary {
                    time,
                    cluster,
                    relative: cue.relative,
                });
                cut = time.saturating_add(4_000_000_000);
            }
        }
        ensure!(
            index.boundaries[0].time < duration,
            "Video starts after the MKV duration"
        );
        Ok(index)
    }

    pub fn subtitle_scan(&self) -> super::subtitles::SubtitleScan {
        super::subtitles::SubtitleScan {
            scale: self.scale,
            first_cluster: self.first_cluster,
            segment_data: self.segment_data,
            end: self.end,
        }
    }

    pub fn nanos(&self, timestamp: i64) -> Result<i64> {
        Ok(i64::try_from(
            i128::from(timestamp) * i128::from(self.scale),
        )?)
    }

    fn resolve(&self, reader: &mut Reader, cue: Boundary) -> Result<u64> {
        let mut blocks = Blocks::new(reader, cue.cluster, self.end)?;
        if let Some(relative) = cue.relative {
            let absolute = blocks
                .data
                .checked_add(relative)
                .context("Invalid relative Cue")?;
            blocks.seek_to(absolute)?;
        }
        while let Some(block) = blocks.next()? {
            if blocks.cluster != cue.cluster {
                break;
            }
            if block.track == self.video && self.nanos(block.timestamp)? == cue.time && block.key {
                return Ok(block.start);
            }
            if cue.relative.is_some() {
                break;
            }
        }
        bail!("Cue does not point to a video keyframe")
    }

    pub fn blocks<'a>(&self, reader: &'a mut Reader, number: usize) -> Result<(Blocks<'a>, u64)> {
        let cue = self.boundaries[number];
        let start = self.resolve(reader, cue)?;
        let limit = self
            .boundaries
            .get(number + 1)
            .map(|&following| self.resolve(reader, following))
            .transpose()?
            .unwrap_or(self.end);
        ensure!(start < limit, "Video Cues are out of decode order");
        let mut blocks = if number == 0 {
            Blocks::new(reader, self.first_cluster, self.end)?
        } else {
            let mut blocks = Blocks::new(reader, cue.cluster, self.end)?;
            blocks.seek_to(start)?;
            blocks
        };
        blocks.limit = limit;
        Ok((blocks, start))
    }
}

fn find_seek_entry(
    reader: &mut Reader,
    head: Element,
    segment: Element,
    wanted: u32,
    visited: &mut Vec<u64>,
) -> Result<Option<u64>> {
    if visited.contains(&head.start) {
        return Ok(None);
    }
    ensure!(visited.len() < 16, "Too many chained SeekHeads");
    visited.push(head.start);
    let mut chained = Vec::new();
    let mut result = None;
    children(reader, head, |reader, seek| {
        if seek.id != 0x4dbb {
            return Ok(());
        }
        let (mut id, mut position) = (None, None);
        children(reader, seek, |reader, field| {
            match field.id {
                0x53ab => id = Some(uint(reader, field)?),
                0x53ac => position = Some(uint(reader, field)?),
                _ => {}
            }
            Ok(())
        })?;
        if let Some(position) = position {
            let offset = segment
                .data
                .checked_add(position)
                .context("Invalid SeekPosition")?;
            match id {
                Some(id) if id == u64::from(wanted) => result = Some(offset),
                Some(id) if id == u64::from(SEEK_HEAD) => chained.push(offset),
                _ => {}
            }
        }
        Ok(())
    })?;
    for offset in chained {
        if result.is_some() {
            break;
        }
        go(reader, offset)?;
        if let Some(next) = element(reader, segment.end)?.filter(|item| item.id == SEEK_HEAD) {
            result = find_seek_entry(reader, next, segment, wanted, visited)?;
        }
    }
    Ok(result)
}

fn read_cue(reader: &mut Reader, point: Element, video: u64, cues: &mut Vec<Cue>) -> Result<()> {
    let mut timestamp = None;
    let mut position = None;
    children(reader, point, |reader, child| {
        match child.id {
            0xb3 => timestamp = Some(uint(reader, child)?),
            0xb7 => {
                let (mut track, mut cluster, mut relative) = (None, None, None);
                children(reader, child, |reader, field| {
                    match field.id {
                        0xf7 => track = Some(uint(reader, field)?),
                        0xf1 => cluster = Some(uint(reader, field)?),
                        0xf0 => relative = Some(uint(reader, field)?),
                        _ => {}
                    }
                    Ok(())
                })?;
                if track == Some(video) {
                    position = Some((cluster.context("Missing Cue Cluster")?, relative));
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    if let Some((cluster, relative)) = position {
        cues.push(Cue {
            time: timestamp.context("Missing Cue time")?,
            cluster,
            relative,
        });
    }
    Ok(())
}

pub struct Blocks<'a> {
    reader: &'a mut Reader,
    cluster: u64,
    data: u64,
    end: u64,
    segment_end: u64,
    unbounded_cluster: bool,
    time: i64,
    next: u64,
    limit: u64,
}

impl<'a> Blocks<'a> {
    pub(super) fn new(reader: &'a mut Reader, offset: u64, segment_end: u64) -> Result<Self> {
        let mut blocks = Self {
            reader,
            cluster: 0,
            data: 0,
            end: 0,
            segment_end,
            unbounded_cluster: false,
            time: 0,
            next: 0,
            limit: segment_end,
        };
        go(blocks.reader, offset)?;
        let cluster = element(blocks.reader, segment_end)?
            .filter(|child| child.id == CLUSTER)
            .context("Expected a video Cluster")?;
        blocks.enter(cluster)?;
        Ok(blocks)
    }

    fn enter(&mut self, cluster: Element) -> Result<()> {
        self.cluster = cluster.start;
        self.data = cluster.data;
        self.end = cluster.end;
        self.unbounded_cluster = cluster.unknown_size;
        while let Some(field) = element(self.reader, self.end)? {
            if field.id == 0xe7 {
                self.time = i64::try_from(uint(self.reader, field)?)?;
                self.next = field.end;
                return Ok(());
            }
            ensure!(
                !is_segment_child(field.id),
                "Cluster is missing its timestamp"
            );
            go(self.reader, field.end)?;
        }
        bail!("Cluster is missing its timestamp")
    }

    fn seek_to(&mut self, offset: u64) -> Result<()> {
        ensure!(
            (self.next..self.end).contains(&offset),
            "Block is outside its Cluster"
        );
        self.next = offset;
        Ok(())
    }

    pub fn next(&mut self) -> Result<Option<Block>> {
        while self.next < self.limit {
            go(self.reader, self.next)?;
            let level_end = if self.next < self.end {
                self.end
            } else {
                self.segment_end
            };
            let Some(field) = element(self.reader, level_end)? else {
                return Ok(None);
            };
            self.next = field.end;
            if field.id == CLUSTER {
                self.enter(field)?;
            } else if field.start >= self.end
                || self.unbounded_cluster && is_segment_child(field.id)
            {
                self.end = field.start;
                self.unbounded_cluster = false;
            } else if matches!(field.id, 0xa3 | 0xa0) {
                return self.block(field).map(Some);
            }
        }
        Ok(None)
    }

    fn block(&mut self, outer: Element) -> Result<Block> {
        let mut inner = None;
        let mut key = true;
        let mut duration = None;
        let mut additions = None;
        let mut discard = None;
        if outer.id == 0xa0 {
            children(self.reader, outer, |_, field| {
                match field.id {
                    0xa1 => inner = Some(field),
                    0x9b => duration = Some(field), // BlockDuration
                    0x75a1 => additions = Some(field), // BlockAdditions
                    0x75a2 => discard = Some(field), // DiscardPadding
                    0xfb => key = false,            // ReferenceBlock
                    _ => {}
                }
                Ok(())
            })?;
        } else {
            inner = Some(outer);
        }
        let inner = inner.context("BlockGroup has no Block")?;
        go(self.reader, inner.data)?;
        let (track, _) = vint(self.reader, false)?;
        let mut header = [0; 3];
        self.reader.read_exact(&mut header)?;
        let timestamp = self
            .time
            .checked_add(i64::from(i16::from_be_bytes([header[0], header[1]])))
            .context("Block timestamp overflow")?;
        let start = outer.start;
        let data = self.reader.position;
        ensure!(data < inner.end, "Empty or truncated Block");
        Ok(Block {
            start,
            data,
            end: inner.end,
            timestamp,
            duration,
            additions,
            discard,
            track,
            key: key && (outer.id == 0xa0 || header[2] & 0x80 != 0),
            lace: (header[2] >> 1) & 3,
        })
    }

    pub(super) fn subtitle(
        &mut self,
        block: &Block,
        webvtt: bool,
    ) -> Result<(Option<u64>, Vec<u8>)> {
        if webvtt && let Some(additions) = block.additions {
            children(self.reader, additions, |reader, more| {
                if more.id == 0xa6 {
                    children(reader, more, |reader, field| {
                        if field.id == 0xa5 {
                            ensure!(
                                field.end - field.data <= 1024 * 1024,
                                "Invalid WebVTT cue metadata"
                            );
                            let mut data = vec![0; (field.end - field.data) as usize];
                            reader.read_exact(&mut data)?;
                            // The first line is placement settings. Subsequent
                            // lines are the identifier and any comments.
                            let settings = std::str::from_utf8(&data)?
                                .split('\n')
                                .next()
                                .unwrap_or_default();
                            ensure!(
                                settings.trim().is_empty(),
                                "WebVTT cue uses custom placement"
                            );
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
        }
        ensure!(
            block.lace == 0 && block.end - block.data <= 1024 * 1024,
            "Invalid subtitle block"
        );
        let duration = block
            .duration
            .map(|field| {
                go(self.reader, field.data)?;
                uint(self.reader, field)
            })
            .transpose()?;
        go(self.reader, block.data)?;
        let mut data = vec![0; (block.end - block.data) as usize];
        self.reader.read_exact(&mut data)?;
        Ok((duration, data))
    }

    /// Nanoseconds of padding to drop from the end of the block's sound.
    pub fn discard_padding(&mut self, block: &Block) -> Result<i64> {
        let Some(field) = block.discard else {
            return Ok(0);
        };
        go(self.reader, field.data)?;
        let width = u32::try_from(field.end - field.data)?;
        // A signed integer: sign-extend from its width.
        let value = uint(self.reader, field)?;
        Ok(if width == 0 || width >= 8 {
            value as i64
        } else {
            ((value << (64 - 8 * width)) as i64) >> (64 - 8 * width)
        })
    }

    pub fn frames(&mut self, block: &Block) -> Result<Vec<Vec<u8>>> {
        ensure!(
            block.end - block.data <= MAX_BLOCK,
            "MKV block is too large"
        );
        go(self.reader, block.data)?;
        let sizes = frame_sizes(self.reader, block.end, block.lace)?;
        sizes
            .into_iter()
            .map(|size| {
                let mut data = vec![0; usize::try_from(size)?];
                self.reader.read_exact(&mut data)?;
                Ok(data)
            })
            .collect()
    }
}

pub(super) fn subtitle_fonts(
    reader: &mut Reader,
    start: u64,
    end: u64,
) -> Result<Vec<crate::native_subtitles::ass::Font>> {
    use crate::native_subtitles::ass::Font;
    go(reader, start)?;
    let mut heads = Vec::new();
    let mut fonts = Vec::new();
    let mut budget = 64 * 1024 * 1024;
    while let Some(item) = element(reader, end)? {
        match item.id {
            ATTACHMENTS => {
                children(reader, item, |reader, file| {
                    if file.id != 0x61a7 {
                        return Ok(());
                    }
                    let (mut name, mut mime, mut data) = (None, None, None);
                    children(reader, file, |reader, field| {
                        let len = field.end - field.data;
                        match field.id {
                            0x466e | 0x4660 if len <= 4096 => {
                                let mut bytes = vec![0; len as usize];
                                reader.read_exact(&mut bytes)?;
                                let value = String::from_utf8(bytes).ok();
                                if field.id == 0x466e {
                                    name = value;
                                } else {
                                    mime = value;
                                }
                            }
                            0x465c => data = Some(field),
                            _ => {}
                        }
                        Ok(())
                    })?;
                    if let (Some(name), Some(mime), Some(data)) = (name, mime, data)
                        && (mime.starts_with("font/")
                            || matches!(
                                mime.as_str(),
                                "application/x-truetype-font"
                                    | "application/x-font-ttf"
                                    | "application/x-font-otf"
                                    | "application/x-font-woff"
                                    | "application/x-font-opentype"
                                    | "application/vnd.ms-opentype"
                                    | "application/font-sfnt"
                                    | "application/font-woff"
                            ))
                    {
                        let len = data.end - data.data;
                        ensure!(len <= budget, "Matroska font attachments exceed size limit");
                        budget -= len;
                        go(reader, data.data)?;
                        let mut bytes = vec![0; len as usize];
                        reader.read_exact(&mut bytes)?;
                        fonts.push(Font { name, data: bytes });
                    }
                    Ok(())
                })?;
                break;
            }
            SEEK_HEAD if !heads.contains(&item.start) && heads.len() < 16 => {
                let segment = Element {
                    id: SEGMENT,
                    start,
                    data: start,
                    end,
                    unknown_size: false,
                };
                if let Some(offset) =
                    find_seek_entry(reader, item, segment, ATTACHMENTS, &mut heads)?
                {
                    go(reader, offset)?;
                    if element(reader, end)?.is_some_and(|element| element.id == ATTACHMENTS) {
                        go(reader, offset)?;
                        continue;
                    }
                }
            }
            _ => {}
        }
        if item.unknown_size {
            break;
        }
        go(reader, item.end)?;
    }
    Ok(fonts)
}

fn is_segment_child(id: u32) -> bool {
    matches!(
        id,
        SEEK_HEAD
            | CLUSTER
            | CUES
            | 0x1549_a966
            | 0x1654_ae6b
            | 0x1941_a469
            | 0x1043_a770
            | 0x1254_c367
    )
}

pub struct Block {
    pub start: u64,
    data: u64,
    end: u64,
    pub timestamp: i64,
    duration: Option<Element>,
    additions: Option<Element>,
    discard: Option<Element>,
    pub track: u64,
    pub key: bool,
    lace: u8,
}

fn frame_sizes(reader: &mut Reader, end: u64, lace: u8) -> Result<Vec<u64>> {
    let mut sizes = Vec::new();
    let mut byte = [0];
    if lace != 0 {
        reader.read_exact(&mut byte)?;
        let count = usize::from(byte[0]) + 1;
        if count > 1 {
            match lace {
                1 => {
                    for _ in 1..count {
                        let mut size = 0;
                        loop {
                            ensure!(reader.position < end, "Truncated Xiph lace");
                            reader.read_exact(&mut byte)?;
                            size += u64::from(byte[0]);
                            if byte[0] != 255 {
                                break;
                            }
                        }
                        sizes.push(size);
                    }
                }
                2 => {
                    let remaining = end - reader.position;
                    let count = u64::try_from(count)?;
                    ensure!(
                        remaining > 0 && remaining.is_multiple_of(count),
                        "Invalid fixed lace"
                    );
                    return Ok(vec![remaining / count; count as usize]);
                }
                3 => {
                    let mut size = i64::try_from(vint(reader, false)?.0)?;
                    sizes.push(size as u64);
                    for _ in 2..count {
                        let (delta, bits) = vint(reader, false)?;
                        size += i64::try_from(delta)? - ((1_i64 << (bits - 1)) - 1);
                        ensure!(size > 0, "Invalid EBML lace size");
                        sizes.push(size as u64);
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    let used = sizes
        .iter()
        .try_fold(reader.position, |used, size| used.checked_add(*size))
        .context("Lace size overflow")?;
    ensure!(
        used < end && sizes.iter().all(|size| *size > 0),
        "Invalid lace sizes"
    );
    sizes.push(end - used);
    Ok(sizes)
}
