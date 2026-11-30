//! H.264 and HEVC NAL units for containers that carry Annex B byte streams
//! (MPEG-TS, AVI) or bare parameter sets: start codes to length prefixes,
//! `avcC` and `hvcC` from the parameter sets, the picture facts the MP4
//! sample entry needs, and the slice header fields that order pictures
//! when a container stores no presentation times (AVI).

use anyhow::{Context, Result, bail, ensure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
}

impl Codec {
    pub fn kind(self, nal: &[u8]) -> u8 {
        match (self, nal.first()) {
            (Self::H264, Some(byte)) => byte & 31,
            (Self::Hevc, Some(byte)) => (byte >> 1) & 63,
            (_, None) => 0,
        }
    }

    fn parameter_set(self, kind: u8) -> bool {
        match self {
            Self::H264 => matches!(kind, 7 | 8),
            Self::Hevc => matches!(kind, 32..=34),
        }
    }

    /// Access unit delimiters and filler data, which an MP4 sample omits.
    fn droppable(self, kind: u8) -> bool {
        match self {
            Self::H264 => matches!(kind, 9 | 12),
            Self::Hevc => matches!(kind, 35 | 38),
        }
    }

    pub fn is_slice(self, kind: u8) -> bool {
        match self {
            Self::H264 => matches!(kind, 1 | 5),
            Self::Hevc => kind < 32,
        }
    }

    /// A picture decoding can start from: an IDR in H.264, any IRAP
    /// (IDR, CRA, BLA) in HEVC.
    pub fn is_random_access(self, kind: u8) -> bool {
        match self {
            Self::H264 => kind == 5,
            Self::Hevc => (16..=23).contains(&kind),
        }
    }
}

/// NAL units of an Annex B byte stream, without their start codes or
/// trailing zero bytes.
pub fn units(data: &[u8]) -> Units<'_> {
    let start = next_start(data, 0).map_or(data.len(), |(_, end)| end);
    Units { data, at: start }
}

pub struct Units<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Iterator for Units<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        while self.at < self.data.len() {
            let start = self.at;
            let (mut end, following) =
                next_start(self.data, start).unwrap_or((self.data.len(), self.data.len()));
            self.at = following;
            while end > start && self.data[end - 1] == 0 {
                end -= 1;
            }
            if end > start {
                return Some(&self.data[start..end]);
            }
        }
        None
    }
}

/// The next `00 00 01` at or after `from`: where it starts and where the
/// unit after it starts.
fn next_start(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut at = from;
    while let Some(found) = memchr::memchr(1, data.get(at..)?) {
        let one = at + found;
        if one >= from + 2 && data[one - 1] == 0 && data[one - 2] == 0 {
            return Some((one - 2, one + 1));
        }
        at = one + 1;
    }
    None
}

/// The payload with emulation prevention bytes removed.
pub fn rbsp(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &byte in nal {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

pub struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub fn bit(&mut self) -> Result<bool> {
        let byte = *self.data.get(self.at / 8).context("Truncated bitstream")?;
        let bit = (byte >> (7 - self.at % 8)) & 1;
        self.at += 1;
        Ok(bit == 1)
    }

    pub fn u(&mut self, count: u32) -> Result<u32> {
        ensure!(count <= 32, "Bit field is too wide");
        let mut value = 0u64;
        for _ in 0..count {
            value = (value << 1) | u64::from(self.bit()?);
        }
        Ok(value as u32)
    }

    pub fn position(&self) -> usize {
        self.at
    }

    pub fn skip(&mut self, count: usize) -> Result<()> {
        ensure!(
            self.at + count <= self.data.len() * 8,
            "Truncated bitstream"
        );
        self.at += count;
        Ok(())
    }

    pub fn ue(&mut self) -> Result<u32> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            ensure!(zeros < 32, "Invalid Exp-Golomb code");
        }
        Ok(((1u64 << zeros) - 1 + u64::from(self.u(zeros)?)) as u32)
    }

    pub fn se(&mut self) -> Result<i32> {
        let code = i64::from(self.ue()?);
        Ok(if code & 1 == 1 {
            ((code + 1) / 2) as i32
        } else {
            (-(code / 2)) as i32
        })
    }
}

const SAR: [(u32, u32); 17] = [
    (0, 0),
    (1, 1),
    (12, 11),
    (10, 11),
    (16, 11),
    (40, 33),
    (24, 11),
    (20, 11),
    (32, 11),
    (80, 33),
    (18, 11),
    (15, 11),
    (64, 33),
    (160, 99),
    (4, 3),
    (3, 2),
    (2, 1),
];

fn sample_aspect(bits: &mut Bits<'_>) -> Result<Option<(u32, u32)>> {
    if !bits.bit()? {
        return Ok(None);
    }
    let idc = bits.u(8)?;
    Ok(match idc {
        255 => {
            let width = bits.u(16)?;
            let height = bits.u(16)?;
            (width > 0 && height > 0).then_some((width, height))
        }
        idc => SAR.get(idc as usize).copied().filter(|&(w, _)| w > 0),
    })
}

/// Picture facts from a sequence parameter set.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Pixel aspect, when not square.
    pub aspect: Option<(u32, u32)>,
    pub chroma_format: u32,
    pub luma_depth: u32,
    pub chroma_depth: u32,
    /// Frame duration from the VUI timing, in nanoseconds.
    pub frame_ns: Option<u64>,
    /// H.264 only: whether pictures can be fields (PAFF or MBAFF).
    pub interlaced: bool,
    pub order: Order,
}

/// What orders pictures for presentation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Order {
    pub separate_planes: bool,
    pub frame_num_bits: u32,
    /// H.264 picture order count type; 0 for HEVC.
    pub poc_type: u32,
    pub poc_lsb_bits: u32,
    pub frame_mbs_only: bool,
    /// H.264: frames can code macroblock pairs as fields (MBAFF).
    pub mbaff: bool,
}

pub fn h264_sps(nal: &[u8]) -> Result<Picture> {
    let rbsp = rbsp(nal);
    let mut b = Bits::new(rbsp.get(1..).context("Empty SPS")?);
    let profile = b.u(8)?;
    b.skip(16)?; // constraint flags, level
    ensure!(b.ue()? < 32, "Invalid SPS id");
    let (mut chroma_format, mut separate_planes, mut luma_depth, mut chroma_depth) =
        (1, false, 8, 8);
    if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format = b.ue()?;
        ensure!(chroma_format <= 3, "Invalid chroma format");
        if chroma_format == 3 {
            separate_planes = b.bit()?;
        }
        luma_depth = 8 + b.ue()?;
        chroma_depth = 8 + b.ue()?;
        ensure!(luma_depth <= 14 && chroma_depth <= 14, "Invalid bit depth");
        b.bit()?; // qpprime_y_zero_transform_bypass
        if b.bit()? {
            for list in 0..if chroma_format == 3 { 12 } else { 8 } {
                if b.bit()? {
                    let size = if list < 6 { 16 } else { 64 };
                    let (mut last, mut next) = (8i32, 8i32);
                    for _ in 0..size {
                        if next != 0 {
                            next = (last + b.se()? + 256) % 256;
                        }
                        if next != 0 {
                            last = next;
                        }
                    }
                }
            }
        }
    }
    let frame_num_bits = b.ue()? + 4;
    let poc_type = b.ue()?;
    let mut poc_lsb_bits = 0;
    match poc_type {
        0 => poc_lsb_bits = b.ue()? + 4,
        1 => {
            b.bit()?;
            b.se()?;
            b.se()?;
            let cycle = b.ue()?;
            ensure!(cycle < 256, "Invalid POC cycle");
            for _ in 0..cycle {
                b.se()?;
            }
        }
        2 => {}
        _ => bail!("Invalid POC type"),
    }
    ensure!(
        frame_num_bits <= 16 && poc_lsb_bits <= 16,
        "Invalid SPS field width"
    );
    b.ue()?; // max_num_ref_frames
    b.bit()?; // gaps_in_frame_num_value_allowed
    let width_mbs = b.ue()? + 1;
    let height_units = b.ue()? + 1;
    let frame_mbs_only = b.bit()?;
    let mbaff = !frame_mbs_only && b.bit()?;
    b.bit()?; // direct_8x8_inference
    let field_factor = if frame_mbs_only { 1 } else { 2 };
    let mut width = width_mbs * 16;
    let mut height = height_units * 16 * field_factor;
    if b.bit()? {
        let (left, right, top, bottom) = (b.ue()?, b.ue()?, b.ue()?, b.ue()?);
        let (unit_x, unit_y) = if chroma_format == 0 || separate_planes {
            (1, field_factor)
        } else {
            let (sub_w, sub_h) = match chroma_format {
                1 => (2, 2),
                2 => (2, 1),
                _ => (1, 1),
            };
            (sub_w, sub_h * field_factor)
        };
        let crop_x = unit_x * (left + right);
        let crop_y = unit_y * (top + bottom);
        ensure!(crop_x < width && crop_y < height, "Invalid SPS crop");
        width -= crop_x;
        height -= crop_y;
    }
    let mut aspect = None;
    let mut frame_ns = None;
    if b.bit()? {
        aspect = sample_aspect(&mut b)?;
        if b.bit()? {
            b.bit()?; // overscan_appropriate
        }
        if b.bit()? {
            b.skip(4)?;
            if b.bit()? {
                b.skip(24)?;
            }
        }
        if b.bit()? {
            b.ue()?;
            b.ue()?;
        }
        if b.bit()? {
            let units = u64::from(b.u(32)?);
            let scale = u64::from(b.u(32)?);
            // A frame is two ticks.
            if units > 0 && scale > 0 {
                frame_ns = Some(units * 2 * 1_000_000_000 / scale);
            }
        }
    }
    Ok(Picture {
        width,
        height,
        aspect: aspect.filter(|&(w, h)| w != h),
        chroma_format,
        luma_depth,
        chroma_depth,
        frame_ns,
        interlaced: !frame_mbs_only,
        order: Order {
            separate_planes,
            frame_num_bits,
            poc_type,
            poc_lsb_bits,
            frame_mbs_only,
            mbaff,
        },
    })
}

/// An `AVCDecoderConfigurationRecord` with 4-byte NAL lengths.
pub fn avcc(sps: &[&[u8]], pps: &[&[u8]]) -> Result<Vec<u8>> {
    let first = *sps.first().context("Missing SPS")?;
    ensure!(first.len() >= 4 && !pps.is_empty(), "Missing PPS");
    ensure!(sps.len() < 32 && pps.len() < 256, "Too many parameter sets");
    let picture = h264_sps(first)?;
    let mut out = vec![
        1,
        first[1],
        first[2],
        first[3],
        0xff,
        0xe0 | sps.len() as u8,
    ];
    for set in sps {
        out.extend_from_slice(&u16::try_from(set.len())?.to_be_bytes());
        out.extend_from_slice(set);
    }
    out.push(pps.len() as u8);
    for set in pps {
        out.extend_from_slice(&u16::try_from(set.len())?.to_be_bytes());
        out.extend_from_slice(set);
    }
    if matches!(first[1], 100 | 110 | 122 | 144) {
        out.extend_from_slice(&[
            0xfc | picture.chroma_format as u8,
            0xf8 | (picture.luma_depth - 8) as u8,
            0xf8 | (picture.chroma_depth - 8) as u8,
            0,
        ]);
    }
    Ok(out)
}

/// The HEVC SPS fields an `hvcC` and the sample entry need.
pub struct HevcSps {
    pub picture: Picture,
    /// general_profile_space through general_level_idc, 12 bytes.
    pub profile_tier_level: [u8; 12],
    pub sub_layers: u32,
    pub temporal_id_nesting: bool,
}

fn skip_sub_layers(b: &mut Bits<'_>, max_sub_layers_minus1: u32) -> Result<()> {
    let mut present = Vec::new();
    for _ in 0..max_sub_layers_minus1 {
        present.push((b.bit()?, b.bit()?));
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            b.skip(2)?;
        }
    }
    for (profile, level) in present {
        if profile {
            b.skip(88)?;
        }
        if level {
            b.skip(8)?;
        }
    }
    Ok(())
}

pub fn hevc_sps(nal: &[u8]) -> Result<HevcSps> {
    let rbsp = rbsp(nal);
    ensure!(rbsp.len() >= 15, "Truncated HEVC SPS");
    let mut b = Bits::new(&rbsp[2..]);
    b.skip(4)?; // sps_video_parameter_set_id
    let max_sub_layers_minus1 = b.u(3)?;
    ensure!(max_sub_layers_minus1 < 7, "Invalid HEVC sub-layer count");
    let temporal_id_nesting = b.bit()?;
    let mut profile_tier_level = [0; 12];
    profile_tier_level.copy_from_slice(&rbsp[3..15]);
    b.skip(96)?;
    skip_sub_layers(&mut b, max_sub_layers_minus1)?;
    ensure!(b.ue()? < 16, "Invalid HEVC SPS id");
    let chroma_format = b.ue()?;
    ensure!(chroma_format <= 3, "Invalid chroma format");
    let separate_planes = chroma_format == 3 && b.bit()?;
    let mut width = b.ue()?;
    let mut height = b.ue()?;
    if b.bit()? {
        let (left, right, top, bottom) = (b.ue()?, b.ue()?, b.ue()?, b.ue()?);
        let (sub_w, sub_h) = match (chroma_format, separate_planes) {
            (1, false) => (2, 2),
            (2, false) => (2, 1),
            _ => (1, 1),
        };
        let crop_x = sub_w * (left + right);
        let crop_y = sub_h * (top + bottom);
        ensure!(crop_x < width && crop_y < height, "Invalid HEVC crop");
        width -= crop_x;
        height -= crop_y;
    }
    let luma_depth = 8 + b.ue()?;
    let chroma_depth = 8 + b.ue()?;
    let poc_lsb_bits = b.ue()? + 4;
    ensure!(
        luma_depth <= 16 && chroma_depth <= 16 && poc_lsb_bits <= 16,
        "Invalid HEVC SPS"
    );
    let ordering_all = b.bit()?;
    for _ in if ordering_all {
        0
    } else {
        max_sub_layers_minus1
    }..=max_sub_layers_minus1
    {
        b.ue()?;
        b.ue()?;
        b.ue()?;
    }
    for _ in 0..6 {
        b.ue()?; // block and transform sizes, hierarchy depths
    }
    if b.bit()? && b.bit()? {
        for size in 0..4 {
            let mut matrix = 0;
            while matrix < 6 {
                if b.bit()? {
                    let count = 64.min(1 << (4 + (size << 1)));
                    if size > 1 {
                        b.se()?;
                    }
                    for _ in 0..count {
                        b.se()?;
                    }
                } else {
                    b.ue()?;
                }
                matrix += if size == 3 { 3 } else { 1 };
            }
        }
    }
    b.bit()?; // amp
    b.bit()?; // sample_adaptive_offset
    if b.bit()? {
        b.skip(8)?;
        b.ue()?;
        b.ue()?;
        b.bit()?;
    }
    let sets = b.ue()?;
    ensure!(sets <= 64, "Invalid short-term RPS count");
    let mut deltas: Vec<u32> = Vec::new();
    for index in 0..sets {
        let predicted = index != 0 && b.bit()?;
        if predicted {
            b.bit()?; // delta_rps_sign
            b.ue()?; // abs_delta_rps_minus1
            let reference = *deltas.last().context("Invalid RPS prediction")?;
            let mut count = 0;
            for _ in 0..=reference {
                let used = b.bit()?;
                if used || b.bit()? {
                    count += 1;
                }
            }
            deltas.push(count);
        } else {
            let negative = b.ue()?;
            let positive = b.ue()?;
            ensure!(negative + positive <= 32, "Invalid RPS");
            for _ in 0..negative + positive {
                b.ue()?;
                b.bit()?;
            }
            deltas.push(negative + positive);
        }
    }
    if b.bit()? {
        let count = b.ue()?;
        ensure!(count <= 32, "Invalid long-term reference count");
        for _ in 0..count {
            b.skip(poc_lsb_bits as usize + 1)?;
        }
    }
    b.bit()?; // temporal_mvp
    b.bit()?; // strong_intra_smoothing
    let mut aspect = None;
    let mut frame_ns = None;
    if b.bit()? {
        aspect = sample_aspect(&mut b)?;
        if b.bit()? {
            b.bit()?;
        }
        if b.bit()? {
            b.skip(4)?;
            if b.bit()? {
                b.skip(24)?;
            }
        }
        if b.bit()? {
            b.ue()?;
            b.ue()?;
        }
        b.skip(3)?; // neutral chroma, field_seq, frame_field_info
        if b.bit()? {
            for _ in 0..4 {
                b.ue()?;
            }
        }
        if b.bit()? {
            let units = u64::from(b.u(32)?);
            let scale = u64::from(b.u(32)?);
            if units > 0 && scale > 0 {
                frame_ns = Some(units * 1_000_000_000 / scale);
            }
        }
    }
    Ok(HevcSps {
        picture: Picture {
            width,
            height,
            aspect: aspect.filter(|&(w, h)| w != h),
            chroma_format,
            luma_depth,
            chroma_depth,
            frame_ns,
            interlaced: false,
            order: Order {
                separate_planes,
                frame_num_bits: 0,
                poc_type: 0,
                poc_lsb_bits,
                frame_mbs_only: true,
                mbaff: false,
            },
        },
        profile_tier_level,
        sub_layers: max_sub_layers_minus1 + 1,
        temporal_id_nesting,
    })
}

/// An `HEVCDecoderConfigurationRecord` for `hvc1`, with every parameter
/// set in complete arrays and 4-byte NAL lengths.
pub fn hvcc(vps: &[&[u8]], sps: &[&[u8]], pps: &[&[u8]]) -> Result<Vec<u8>> {
    ensure!(
        !vps.is_empty() && !pps.is_empty(),
        "Missing HEVC parameter sets"
    );
    let info = hevc_sps(sps.first().context("Missing HEVC SPS")?)?;
    let mut out = vec![1];
    out.extend_from_slice(&info.profile_tier_level[..11]);
    out.push(info.profile_tier_level[11]);
    out.extend_from_slice(&[
        0xf0,
        0x00, // min_spatial_segmentation_idc
        0xfc, // parallelismType unknown
        0xfc | info.picture.chroma_format as u8,
        0xf8 | (info.picture.luma_depth - 8) as u8,
        0xf8 | (info.picture.chroma_depth - 8) as u8,
        0,
        0, // avgFrameRate
        ((info.sub_layers as u8 & 7) << 3) | (u8::from(info.temporal_id_nesting) << 2) | 3,
        3,
    ]);
    for (kind, sets) in [(32u8, vps), (33, sps), (34, pps)] {
        out.push(0x80 | kind);
        out.extend_from_slice(&u16::try_from(sets.len())?.to_be_bytes());
        for set in sets {
            out.extend_from_slice(&u16::try_from(set.len())?.to_be_bytes());
            out.extend_from_slice(set);
        }
    }
    Ok(out)
}

/// The parameter sets of one access unit or a configuration, by kind, in
/// order of first appearance and without duplicates.
#[derive(Clone, Default, Debug)]
pub struct ParameterSets {
    pub vps: Vec<Vec<u8>>,
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
}

impl ParameterSets {
    pub fn add(&mut self, codec: Codec, nal: &[u8]) {
        let list = match (codec, codec.kind(nal)) {
            (Codec::Hevc, 32) => &mut self.vps,
            (Codec::H264, 7) | (Codec::Hevc, 33) => &mut self.sps,
            (Codec::H264, 8) | (Codec::Hevc, 34) => &mut self.pps,
            _ => return,
        };
        if !list.iter().any(|set| set == nal) {
            list.push(nal.to_vec());
        }
    }

    pub fn config(&self, codec: Codec) -> Result<Vec<u8>> {
        fn refs(sets: &[Vec<u8>]) -> Vec<&[u8]> {
            sets.iter().map(Vec::as_slice).collect()
        }
        match codec {
            Codec::H264 => avcc(&refs(&self.sps), &refs(&self.pps)),
            Codec::Hevc => hvcc(&refs(&self.vps), &refs(&self.sps), &refs(&self.pps)),
        }
    }

    pub fn picture(&self, codec: Codec) -> Result<Picture> {
        let sps = self.sps.first().context("Missing SPS")?;
        match codec {
            Codec::H264 => h264_sps(sps),
            Codec::Hevc => Ok(hevc_sps(sps)?.picture),
        }
    }

    /// Every parameter set in a configuration record (`avcC` or `hvcC`).
    pub fn from_config(codec: Codec, config: &[u8]) -> Result<Self> {
        let mut sets = Self::default();
        let mut push = |nal: &[u8]| sets.add(codec, nal);
        let take = |at: &mut usize| -> Result<usize> {
            let bytes = config
                .get(*at..*at + 2)
                .context("Truncated configuration")?;
            *at += 2;
            Ok(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
        };
        let mut at;
        match codec {
            Codec::H264 => {
                ensure!(config.len() >= 7 && config[0] == 1, "Invalid avcC");
                at = 6;
                for count in [usize::from(config[5] & 31), usize::MAX] {
                    let count = if count == usize::MAX {
                        let count = usize::from(*config.get(at).context("Truncated avcC")?);
                        at += 1;
                        count
                    } else {
                        count
                    };
                    for _ in 0..count {
                        let len = take(&mut at)?;
                        push(config.get(at..at + len).context("Truncated avcC")?);
                        at += len;
                    }
                }
            }
            Codec::Hevc => {
                ensure!(config.len() >= 23 && config[0] == 1, "Invalid hvcC");
                at = 23;
                for _ in 0..config[22] {
                    at += 1;
                    let count = take(&mut at)?;
                    for _ in 0..count {
                        let len = take(&mut at)?;
                        push(config.get(at..at + len).context("Truncated hvcC")?);
                        at += len;
                    }
                }
            }
        }
        Ok(sets)
    }

    pub fn contains(&self, nal: &[u8]) -> bool {
        [&self.vps, &self.sps, &self.pps]
            .into_iter()
            .flatten()
            .any(|set| set == nal)
    }
}

/// Rewrites one access unit for an MP4 sample: 4-byte lengths instead of
/// start codes, without delimiters and filler, and without parameter sets
/// that repeat the sample entry's. A parameter set that differs from the
/// sample entry's is an error: AVPlayer decodes with the sample entry's.
pub fn sample(codec: Codec, sets: &ParameterSets, data: &[u8], annexb: bool) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() + 16);
    let mut push = |nal: &[u8]| -> Result<()> {
        let kind = codec.kind(nal);
        if codec.droppable(kind) {
            return Ok(());
        }
        if codec.parameter_set(kind) {
            ensure!(sets.contains(nal), "Parameter set changed in band");
            return Ok(());
        }
        out.extend_from_slice(&u32::try_from(nal.len())?.to_be_bytes());
        out.extend_from_slice(nal);
        Ok(())
    };
    if annexb {
        for nal in units(data) {
            push(nal)?;
        }
    } else {
        let mut at = 0;
        while at < data.len() {
            let len = data.get(at..at + 4).context("Truncated NAL length")?;
            let len = u32::from_be_bytes(len.try_into()?) as usize;
            at += 4;
            let nal = data.get(at..at + len).context("Truncated NAL unit")?;
            at += len;
            if !nal.is_empty() {
                push(nal)?;
            }
        }
    }
    ensure!(!out.is_empty(), "Empty video sample");
    Ok(out)
}

/// Whether an H.264 slice codes one field rather than a frame, under an
/// SPS with these picture order fields. MP4 keeps a frame's two fields in
/// one sample, where transport streams can carry each in its own packet.
#[cfg(test)]
pub fn h264_field(order: &Order, slice: &[u8]) -> Result<bool> {
    Ok(h264_slice_field(order, slice)?.is_some())
}

/// For an H.264 slice that codes one field: whether it is the bottom field,
/// and its `frame_num`, which both fields of a frame share.
pub fn h264_slice_field(order: &Order, slice: &[u8]) -> Result<Option<(bool, u32)>> {
    if order.frame_mbs_only {
        return Ok(None);
    }
    let rbsp = rbsp(&slice[..slice.len().min(32)]);
    let mut b = Bits::new(rbsp.get(1..).context("Empty slice")?);
    b.ue()?; // first_mb_in_slice
    b.ue()?; // slice_type
    b.ue()?; // pic_parameter_set_id
    if order.separate_planes {
        b.skip(2)?;
    }
    let frame_num = b.u(order.frame_num_bits)?;
    Ok(if b.bit()? {
        Some((b.bit()?, frame_num))
    } else {
        None
    })
}

/// Picture parameter set fields slice headers depend on.
#[derive(Clone, Debug, Default)]
struct Pps {
    sps: u32,
    /// HEVC: output_flag_present_flag.
    output_flag: bool,
    /// HEVC: num_extra_slice_header_bits.
    extra_bits: u32,
}

/// Picture order counts in decode order, for containers that store no
/// presentation times. Picture order counts restart at each IDR (and IRAP
/// with no leading pictures to output); within such a period, they order
/// the pictures for presentation.
pub struct PocCounter {
    codec: Codec,
    sps: std::collections::HashMap<u32, Order>,
    pps: std::collections::HashMap<u32, Pps>,
    previous_msb: i64,
    previous_lsb: i64,
    first: bool,
}

/// One picture's place in presentation order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Poc {
    /// A new picture order count period starts at this picture.
    pub reset: bool,
    pub value: i64,
}

impl PocCounter {
    pub fn new(codec: Codec, sets: &ParameterSets) -> Result<Self> {
        let mut counter = Self {
            codec,
            sps: Default::default(),
            pps: Default::default(),
            previous_msb: 0,
            previous_lsb: 0,
            first: true,
        };
        for nal in sets.sps.iter().chain(&sets.pps) {
            counter.parameter_set(nal)?;
        }
        Ok(counter)
    }

    fn parameter_set(&mut self, nal: &[u8]) -> Result<()> {
        let kind = self.codec.kind(nal);
        match (self.codec, kind) {
            (Codec::H264, 7) => {
                let rbsp = rbsp(nal);
                let mut b = Bits::new(rbsp.get(4..).context("Short SPS")?);
                let id = b.ue()?;
                self.sps.insert(id, h264_sps(nal)?.order);
            }
            (Codec::Hevc, 33) => {
                let info = hevc_sps(nal)?;
                let rbsp = rbsp(nal);
                let mut b = Bits::new(&rbsp[2..]);
                b.skip(8 + 96)?;
                skip_sub_layers(&mut b, info.sub_layers - 1)?;
                self.sps.insert(b.ue()?, info.picture.order);
            }
            (Codec::H264, 8) => {
                let rbsp = rbsp(nal);
                let mut b = Bits::new(rbsp.get(1..).context("Short PPS")?);
                let id = b.ue()?;
                let sps = b.ue()?;
                self.pps.insert(
                    id,
                    Pps {
                        sps,
                        ..Default::default()
                    },
                );
            }
            (Codec::Hevc, 34) => {
                let rbsp = rbsp(nal);
                let mut b = Bits::new(rbsp.get(2..).context("Short PPS")?);
                let id = b.ue()?;
                let sps = b.ue()?;
                b.bit()?; // dependent_slice_segments_enabled
                let output_flag = b.bit()?;
                let extra_bits = b.u(3)?;
                self.pps.insert(
                    id,
                    Pps {
                        sps,
                        output_flag,
                        extra_bits,
                    },
                );
            }
            _ => {}
        }
        Ok(())
    }

    /// The picture order count of an access unit (Annex B or 4-byte
    /// lengths). Updates parameter sets the unit carries.
    pub fn picture(&mut self, data: &[u8], annexb: bool) -> Result<Poc> {
        let nals: Vec<&[u8]> = if annexb {
            units(data).collect()
        } else {
            let mut list = Vec::new();
            let mut at = 0;
            while at + 4 <= data.len() {
                let len = u32::from_be_bytes(data[at..at + 4].try_into()?) as usize;
                at += 4;
                list.push(data.get(at..at + len).context("Truncated NAL unit")?);
                at += len;
            }
            list
        };
        let mut slice = None;
        for nal in nals {
            let kind = self.codec.kind(nal);
            if self.codec.parameter_set(kind) {
                self.parameter_set(nal)?;
            } else if self.codec.is_slice(kind) && slice.is_none() {
                slice = Some(nal);
            }
        }
        let slice = slice.context("Access unit has no slice")?;
        match self.codec {
            Codec::H264 => self.h264(slice),
            Codec::Hevc => self.hevc(slice),
        }
    }

    fn h264(&mut self, nal: &[u8]) -> Result<Poc> {
        let idr = nal[0] & 31 == 5;
        let reference = nal[0] & 0x60 != 0;
        let rbsp = rbsp(&nal[..nal.len().min(64)]);
        let mut b = Bits::new(&rbsp[1..]);
        b.ue()?; // first_mb_in_slice
        b.ue()?; // slice_type
        let pps = self
            .pps
            .get(&b.ue()?)
            .context("Slice names an unknown PPS")?;
        let sps = self.sps.get(&pps.sps).context("PPS names an unknown SPS")?;
        if sps.separate_planes {
            b.skip(2)?;
        }
        b.skip(sps.frame_num_bits as usize)?;
        let mut field = false;
        if !sps.frame_mbs_only {
            field = b.bit()?;
            if field {
                b.bit()?;
            }
        }
        ensure!(!field, "Field pictures are stored as one sample per field");
        if idr {
            b.ue()?;
        }
        let reset = idr || self.first;
        self.first = false;
        match sps.poc_type {
            0 => {
                let lsb = i64::from(b.u(sps.poc_lsb_bits)?);
                let max = 1i64 << sps.poc_lsb_bits;
                if idr {
                    self.previous_msb = 0;
                    self.previous_lsb = 0;
                }
                let msb = if lsb < self.previous_lsb && self.previous_lsb - lsb >= max / 2 {
                    self.previous_msb + max
                } else if lsb > self.previous_lsb && lsb - self.previous_lsb > max / 2 {
                    self.previous_msb - max
                } else {
                    self.previous_msb
                };
                if reference {
                    self.previous_msb = msb;
                    self.previous_lsb = lsb;
                }
                Ok(Poc {
                    reset,
                    value: msb + lsb,
                })
            }
            // Output order is decode order.
            2 => Ok(Poc {
                reset: true,
                value: 0,
            }),
            _ => bail!("Picture order count type 1 is unsupported"),
        }
    }

    fn hevc(&mut self, nal: &[u8]) -> Result<Poc> {
        ensure!(nal.len() >= 3, "Short HEVC slice");
        let kind = (nal[0] >> 1) & 63;
        let temporal_id = (nal[1] & 7).saturating_sub(1);
        let rbsp = rbsp(&nal[..nal.len().min(64)]);
        let mut b = Bits::new(&rbsp[2..]);
        ensure!(b.bit()?, "Access unit starts with a dependent slice");
        if (16..=23).contains(&kind) {
            b.bit()?;
        }
        let pps = self
            .pps
            .get(&b.ue()?)
            .context("Slice names an unknown PPS")?;
        let sps = self.sps.get(&pps.sps).context("PPS names an unknown SPS")?;
        b.skip(pps.extra_bits as usize)?;
        b.ue()?; // slice_type
        if pps.output_flag {
            b.bit()?;
        }
        if sps.separate_planes {
            b.skip(2)?;
        }
        let idr = matches!(kind, 19 | 20);
        // IDR and BLA pictures, and a CRA that starts decoding, restart the count.
        let reset = idr || (16..=18).contains(&kind) || (self.first && kind == 21);
        self.first = false;
        let lsb = if idr {
            0
        } else {
            i64::from(b.u(sps.poc_lsb_bits)?)
        };
        let max = 1i64 << sps.poc_lsb_bits;
        let msb = if reset {
            0
        } else if lsb < self.previous_lsb && self.previous_lsb - lsb >= max / 2 {
            self.previous_msb + max
        } else if lsb > self.previous_lsb && lsb - self.previous_lsb > max / 2 {
            self.previous_msb - max
        } else {
            self.previous_msb
        };
        // prevTid0Pic: temporal layer 0, not RASL, RADL or a sub-layer
        // non-reference picture.
        let sub_layer_non_reference = kind <= 14 && kind.is_multiple_of(2);
        if temporal_id == 0 && !(6..=9).contains(&kind) && !sub_layer_non_reference {
            self.previous_msb = msb;
            self.previous_lsb = lsb;
        }
        Ok(Poc {
            reset,
            value: msb + lsb,
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Writes bits MSB first, for building parameter sets in tests.
    #[derive(Default)]
    pub struct Writer {
        bytes: Vec<u8>,
        bits: usize,
    }

    impl Writer {
        pub fn u(&mut self, count: u32, value: u32) -> &mut Self {
            for bit in (0..count).rev() {
                if self.bits.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                if (value >> bit) & 1 == 1 {
                    *self.bytes.last_mut().unwrap() |= 0x80 >> (self.bits % 8);
                }
                self.bits += 1;
            }
            self
        }

        pub fn ue(&mut self, value: u32) -> &mut Self {
            let code = value + 1;
            let width = 32 - code.leading_zeros();
            self.u(width - 1, 0).u(width, code)
        }

        pub fn se(&mut self, value: i32) -> &mut Self {
            let code = if value > 0 {
                value as u32 * 2 - 1
            } else {
                (-value) as u32 * 2
            };
            self.ue(code)
        }

        /// The bits so far, padded with zeros to a byte.
        pub fn bytes(&mut self) -> Vec<u8> {
            self.bytes.clone()
        }

        pub fn finish(&mut self) -> Vec<u8> {
            self.u(1, 1);
            while !self.bits.is_multiple_of(8) {
                self.u(1, 0);
            }
            // Emulation prevention, as an encoder writes it.
            let mut out = Vec::new();
            let mut zeros = 0;
            for &byte in &self.bytes {
                if zeros >= 2 && byte <= 3 {
                    out.push(3);
                    zeros = 0;
                }
                zeros = if byte == 0 { zeros + 1 } else { 0 };
                out.push(byte);
            }
            out
        }
    }

    /// A 1920×1080 High profile SPS with 4:3 pixels, cropped from 1088.
    pub fn h264_sps_1080() -> Vec<u8> {
        let mut w = Writer::default();
        w.u(8, 100).u(8, 0).u(8, 40).ue(0);
        w.ue(1).ue(0).ue(0).u(1, 0).u(1, 0); // 4:2:0, 8-bit, no scaling
        w.ue(0).ue(0).ue(4); // frame_num bits 4, POC type 0, lsb bits 8
        w.ue(4).u(1, 0).ue(119).ue(67).u(1, 1).u(1, 1);
        w.u(1, 1).ue(0).ue(0).ue(0).ue(4); // crop 8 rows
        w.u(1, 1).u(1, 1).u(8, 14); // VUI with SAR 4:3
        w.u(1, 0).u(1, 0).u(1, 0);
        w.u(1, 1).u(32, 1001).u(32, 60000).u(1, 1);
        w.u(1, 0).u(1, 0).u(1, 0).u(1, 0);
        [&[0x67][..], &w.finish()].concat()
    }

    pub fn h264_pps() -> Vec<u8> {
        let mut w = Writer::default();
        w.ue(0)
            .ue(0)
            .u(1, 1)
            .u(1, 0)
            .ue(0)
            .ue(0)
            .ue(0)
            .u(1, 0)
            .u(2, 0);
        w.se(0).se(0).se(0).u(1, 1).u(1, 0).u(1, 0);
        [&[0x68][..], &w.finish()].concat()
    }

    #[test]
    fn units_split_three_and_four_byte_start_codes_and_trim_zeros() {
        let stream = [
            0, 0, 0, 1, 9, 0xf0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 0, 1, 0x65, 0, 0, 3, 1,
        ];
        let found: Vec<_> = units(&stream).collect();
        assert_eq!(found, [&[9, 0xf0][..], &[0x67, 1, 2], &[0x65, 0, 0, 3, 1]]);
        assert_eq!(rbsp(found[2]), [0x65, 0, 0, 1]);
        assert!(units(&[1, 2, 3]).next().is_none());
    }

    #[test]
    fn exp_golomb_codes_round_trip() {
        let mut w = Writer::default();
        w.ue(0).ue(1).ue(254).se(-3).se(4).u(5, 21);
        let bytes = w.finish();
        let mut b = Bits::new(&bytes);
        assert_eq!(
            (b.ue().unwrap(), b.ue().unwrap(), b.ue().unwrap()),
            (0, 1, 254)
        );
        assert_eq!((b.se().unwrap(), b.se().unwrap()), (-3, 4));
        assert_eq!(b.u(5).unwrap(), 21);
    }

    #[test]
    fn h264_sps_gives_cropped_size_aspect_rate_and_avcc() {
        let sps = h264_sps_1080();
        let picture = h264_sps(&sps).unwrap();
        assert_eq!((picture.width, picture.height), (1920, 1080));
        assert_eq!(picture.aspect, Some((4, 3)));
        assert_eq!(picture.frame_ns, Some(33_366_666));
        assert!(!picture.interlaced);
        assert_eq!(picture.order.poc_lsb_bits, 8);
        let pps = h264_pps();
        let avcc = avcc(&[&sps], &[&pps]).unwrap();
        assert_eq!(&avcc[..6], &[1, 100, 0, 40, 0xff, 0xe1]);
        assert_eq!(
            usize::from(u16::from_be_bytes([avcc[6], avcc[7]])),
            sps.len()
        );
        // High profile appends chroma format and bit depths.
        assert_eq!(&avcc[avcc.len() - 4..], &[0xfd, 0xf8, 0xf8, 0]);
        let sets = ParameterSets::from_config(Codec::H264, &avcc).unwrap();
        assert_eq!((sets.sps, sets.pps), (vec![sps], vec![pps]));
    }

    #[test]
    fn samples_drop_delimiters_and_repeated_sets_and_refuse_new_ones() {
        let sps = h264_sps_1080();
        let pps = h264_pps();
        let mut sets = ParameterSets::default();
        sets.add(Codec::H264, &sps);
        sets.add(Codec::H264, &pps);
        let unit = [
            &[0, 0, 0, 1, 9, 0xf0, 0, 0, 1][..],
            &sps,
            &[0, 0, 1],
            &pps,
            &[0, 0, 1, 0x65, 0x88, 0x84],
        ]
        .concat();
        assert_eq!(
            sample(Codec::H264, &sets, &unit, true).unwrap(),
            [0, 0, 0, 3, 0x65, 0x88, 0x84]
        );
        let mut changed = sps.clone();
        changed[3] ^= 1;
        let unit = [&[0, 0, 1][..], &changed, &[0, 0, 1, 0x65, 0x88]].concat();
        assert!(sample(Codec::H264, &sets, &unit, true).is_err());
    }

    /// A 3840×2160 Main 10 HEVC SPS with one short-term RPS predicted from
    /// another, and VUI with square pixels.
    pub fn hevc_sps_2160() -> Vec<u8> {
        let mut w = Writer::default();
        w.u(4, 0).u(3, 0).u(1, 1);
        w.u(2, 0).u(1, 0).u(5, 2).u(32, 0x2000_0000);
        w.u(4, 0b1001).u(32, 0).u(12, 0).u(8, 153);
        w.ue(0).ue(1).ue(3840).ue(2160).u(1, 0);
        w.ue(2).ue(2).ue(4); // 10-bit, POC lsb 8 bits
        w.u(1, 1).ue(4).ue(2).ue(0);
        w.ue(0).ue(3).ue(0).ue(3).ue(0).ue(0);
        w.u(1, 0).u(1, 1).u(1, 1).u(1, 0);
        w.ue(2);
        w.ue(1).ue(0).ue(0).u(1, 1); // set 0: one negative picture
        w.u(1, 1).u(1, 0).ue(0).u(1, 1).u(1, 0).u(1, 1); // set 1, predicted
        w.u(1, 0).u(1, 1).u(1, 1);
        w.u(1, 1).u(1, 1).u(8, 1).u(1, 0).u(1, 0).u(1, 0);
        w.u(3, 0).u(1, 0).u(1, 1).u(32, 1).u(32, 60).u(1, 0).u(1, 0);
        w.u(1, 0);
        [&[0x42, 0x01][..], &w.finish()].concat()
    }

    #[test]
    fn hevc_sps_reads_through_rps_to_the_vui_and_builds_hvcc() {
        let sps = hevc_sps_2160();
        let info = hevc_sps(&sps).unwrap();
        assert_eq!((info.picture.width, info.picture.height), (3840, 2160));
        assert_eq!(
            (info.picture.luma_depth, info.picture.chroma_depth),
            (10, 10)
        );
        assert_eq!(info.picture.aspect, None);
        assert_eq!(info.picture.frame_ns, Some(16_666_666));
        assert_eq!(info.profile_tier_level[0], 2);
        assert_eq!(info.profile_tier_level[11], 153);
        let vps = [0x40, 0x01, 0x0c, 0x01];
        let pps = [0x44, 0x01, 0xc1, 0x72];
        let hvcc = hvcc(&[&vps], &[&sps], &[&pps]).unwrap();
        assert_eq!(&hvcc[..2], &[1, 2]);
        assert_eq!(hvcc[12], 153);
        assert_eq!(&hvcc[16..19], &[0xfd, 0xfa, 0xfa]);
        assert_eq!(hvcc[21], 0x0f, "one temporal layer, nested, 4-byte lengths");
        assert_eq!(hvcc[22], 3);
        assert_eq!(hvcc[23], 0x80 | 32, "complete VPS array");
        let sets = ParameterSets::from_config(Codec::Hevc, &hvcc).unwrap();
        assert_eq!((sets.vps.len(), sets.sps.len(), sets.pps.len()), (1, 1, 1));
        assert_eq!(sets.sps[0], sps);
    }

    pub fn h264_slice(idr: bool, reference: bool, lsb: u32) -> Vec<u8> {
        let mut w = Writer::default();
        w.ue(0).ue(if idr { 7 } else { 5 }).ue(0).u(4, 0);
        if idr {
            w.ue(0);
        }
        w.u(8, lsb).u(8, 0xaa);
        let header = (if reference { 0x60 } else { 0 }) | if idr { 5 } else { 1 };
        [&[header][..], &w.finish()].concat()
    }

    #[test]
    fn field_slices_are_told_from_frames() {
        let mut order = h264_sps(&h264_sps_1080()).unwrap().order;
        let slice = |field: u32| {
            let mut w = Writer::default();
            w.ue(0).ue(5).ue(0).u(4, 3).u(1, field).u(8, 0xaa);
            [&[0x41][..], &w.finish()].concat()
        };
        assert!(!h264_field(&order, &slice(1)).unwrap(), "progressive SPS");
        order.frame_mbs_only = false;
        assert!(h264_field(&order, &slice(1)).unwrap());
        assert!(!h264_field(&order, &slice(0)).unwrap());
    }

    #[test]
    fn h264_picture_order_counts_reorder_b_frames_and_wrap() {
        let mut sets = ParameterSets::default();
        sets.add(Codec::H264, &h264_sps_1080());
        sets.add(Codec::H264, &h264_pps());
        let mut counter = PocCounter::new(Codec::H264, &sets).unwrap();
        let mut order = Vec::new();
        for (idr, reference, lsb) in [
            (true, true, 0),
            (false, true, 6),
            (false, false, 2),
            (false, false, 4),
            (false, true, 100),
            (false, true, 200),
            (false, true, 44), // wraps past 256
            (true, true, 0),
        ] {
            let unit = [&[0, 0, 1][..], &h264_slice(idr, reference, lsb)].concat();
            order.push(counter.picture(&unit, true).unwrap());
        }
        let values: Vec<_> = order.iter().map(|poc| poc.value).collect();
        assert_eq!(values, [0, 6, 2, 4, 100, 200, 300, 0]);
        let resets: Vec<_> = order.iter().map(|poc| poc.reset).collect();
        assert_eq!(
            resets,
            [true, false, false, false, false, false, false, true]
        );
    }
}
