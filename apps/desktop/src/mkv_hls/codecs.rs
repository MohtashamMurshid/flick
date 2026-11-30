use super::mp4::Audio;
use anyhow::{Context, Result, bail, ensure};
use matroska_demuxer::{
    ChromaSitingHorz, ChromaSitingVert, MatrixCoefficients, Primaries, Range, TrackEntry,
    TransferCharacteristics,
};

pub fn audio(track: &TrackEntry, first: &[u8]) -> Result<Audio> {
    let info = track.audio().context("Missing audio settings")?;
    let channels = u16::try_from(info.channels().get())?;
    let input_rate = info.sampling_frequency() as u32;
    let output_rate = info
        .output_sampling_frequency()
        .unwrap_or(f64::from(input_rate)) as u32;
    let (codec, config, rate, samples) = match track.codec_id() {
        "A_AC3" => {
            let (config, rate) = ac3(first)?;
            (*b"ac-3", config, rate, 1536)
        }
        "A_EAC3" => {
            let header = eac3(first)?;
            (*b"ec-3", header.config, header.rate, header.samples)
        }
        "A_OPUS" => {
            let config = opus_config(track.codec_private().context("Missing OpusHead")?)?;
            ensure!(
                u16::from(config[1]) == channels,
                "Opus channel count differs"
            );
            (*b"Opus", config, 48_000, opus_samples(first)?)
        }
        id if super::audio::copyable(id) => return super::audio::copy(track, first),
        _ => {
            let config = match track.codec_private().filter(|data| !data.is_empty()) {
                Some(config) => config.to_vec(),
                None => legacy_aac(track.codec_id(), input_rate, output_rate, channels)?,
            };
            let (rate, samples) = aac_timing(&config)?;
            (*b"mp4a", config, rate, samples)
        }
    };
    let seek_preroll = (codec == *b"Opus")
        .then(|| {
            let ns = i64::try_from(track.seek_pre_roll().unwrap_or(80_000_000))?;
            Ok::<_, anyhow::Error>(u32::try_from(super::mp4::ticks(ns, rate)?)?)
        })
        .transpose()?;
    Ok(Audio {
        codec,
        config,
        channels,
        rate,
        samples,
        seek_preroll,
        delay: i64::try_from(track.codec_delay().unwrap_or(0))?,
    })
}

pub fn supported_audio(id: &str) -> bool {
    matches!(id, "A_AC3" | "A_EAC3" | "A_AAC" | "A_OPUS")
        || id.starts_with("A_AAC/MPEG")
        || super::audio::copyable(id)
}

// OpusSpecificBox version 0. OpusHead stores pre-skip, input rate and
// signed output gain in little-endian order.
fn opus_config(head: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        head.len() >= 19 && head.starts_with(b"OpusHead") && head[8] == 1 && head[9] > 0,
        "Invalid OpusHead"
    );
    let channels = usize::from(head[9]);
    let len = if head[18] == 0 {
        ensure!(channels <= 2, "Invalid Opus mono/stereo channel count");
        19
    } else {
        21 + channels
    };
    let head = head.get(..len).context("Truncated Opus channel mapping")?;
    let mut config = head[8..].to_vec();
    config[0] = 0;
    config[2..4].reverse();
    config[4..8].reverse();
    config[8..10].reverse();
    Ok(config)
}

pub fn opus_samples(packet: &[u8]) -> Result<u32> {
    let (&toc, rest) = packet.split_first().context("Empty Opus packet")?;
    let config = toc >> 3;
    let frame = match config {
        0..=11 => [480, 960, 1920, 2880][usize::from(config & 3)],
        12..=15 => [480, 960][usize::from(config & 1)],
        _ => 120 << (config & 3),
    };
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => u32::from(rest.first().context("Missing Opus frame count")? & 63),
    };
    let samples = count * frame;
    ensure!(
        (120..=5760).contains(&samples),
        "Invalid Opus packet duration"
    );
    Ok(samples)
}

pub fn vp9_config(track: &TrackEntry, first: &[u8]) -> Result<Vec<u8>> {
    // VP9 uncompressed keyframe header, section 6.2 of the bitstream spec.
    let mut bits = Bits::new(first);
    ensure!(bits.get(2)? == 2, "Invalid VP9 frame marker");
    let mut profile = bits.get(1)? as u8 | (bits.get(1)? as u8) << 1;
    if profile == 3 {
        ensure!(bits.get(1)? == 0, "Reserved VP9 profile");
    }
    ensure!(bits.get(2)? == 0, "Expected a VP9 keyframe");
    bits.get(2)?; // show_frame, error_resilient_mode
    ensure!(bits.get(24)? == 0x49_83_42, "Invalid VP9 sync code");
    let mut depth = if profile < 2 {
        8
    } else {
        10 + 2 * bits.get(1)? as u8
    };
    let space = bits.get(3)? as usize;
    let mut full = space == 7 || bits.get(1)? == 1;
    let (mut x, mut y) = if space == 7 {
        ensure!(
            profile & 1 == 1 && bits.get(1)? == 0,
            "Invalid VP9 RGB frame"
        );
        (0, 0)
    } else if profile & 1 == 1 {
        let subsampling = (bits.get(1)?, bits.get(1)?);
        ensure!(bits.get(1)? == 0, "Invalid VP9 chroma header");
        subsampling
    } else {
        (1, 1)
    };

    let video = track.video().context("Missing VP9 video settings")?;
    let mut primaries = [2, 6, 1, 6, 7, 9, 2, 1][space];
    let mut transfer = [2, 6, 1, 6, 7, if depth == 12 { 15 } else { 14 }, 2, 13][space];
    let mut matrix = [2, 5, 1, 6, 7, 9, 2, 0][space];
    let mut left = false;
    if let Some(colour) = video.colour() {
        use MatrixCoefficients as M;
        use Primaries as P;
        use TransferCharacteristics as T;
        if let Some(value) = colour.matrix_coefficients() {
            matrix = match value {
                M::Unknown => 2,
                M::Identity => 0,
                M::Bt709 => 1,
                M::Fcc73682 => 4,
                M::Bt470bg => 5,
                M::Smpte170 => 6,
                M::Smpte240 => 7,
                M::YCoCg => 8,
                M::Bt2020Ncl => 9,
                M::Bt2020Cl => 10,
                M::SmpteSt2085 => 11,
                M::ChromaDerivedNcl => 12,
                M::ChromaDerivedCl => 13,
                M::Bt2100 => 14,
            };
        }
        if let Some(value) = colour.primaries() {
            primaries = match value {
                P::Unknown => 2,
                P::Bt709 => 1,
                P::Bt470m => 4,
                P::Bt601 => 5,
                P::Smpte170 => 6,
                P::Smpte240 => 7,
                P::Film => 8,
                P::Bt2020 => 9,
                P::SmpteSt428_1 => 10,
                P::SmpteRp432_2 => 11,
                P::SmpteEg432_2 => 12,
                P::JedecP22 => 22,
            };
        }
        if let Some(value) = colour.transfer_characteristics() {
            transfer = match value {
                T::Unknown => 2,
                T::Bt709 => 1,
                T::Bt407m => 4,
                T::Bt407bg => 5,
                T::Smpte170 => 6,
                T::Smpte240 => 7,
                T::Linear => 8,
                T::Log => 9,
                T::LogSqrt => 10,
                T::Iec61966_2_4 => 11,
                T::Bt1361 => 12,
                T::Iec61966_2_1 => 13,
                T::Bt220_10 => 14,
                T::Bt220_12 => 15,
                T::Bt2100 => 16,
                T::SmpteSt428_1 => 17,
                T::Hlg => 18,
            };
        }
        match colour.range() {
            Some(Range::Broadcast) => full = false,
            Some(Range::Full) => full = true,
            _ => {}
        }
        if let Some(value @ (8 | 10 | 12)) = colour.bits_per_channel() {
            depth = value as u8;
        }
        if let Some(value) = colour.chroma_subsampling_horz() {
            x = u32::try_from(value)?;
        }
        if let Some(value) = colour.chroma_subsampling_vert() {
            y = u32::try_from(value)?;
        }
        left = colour.chroma_sitting_horz() == Some(ChromaSitingHorz::LeftCollated)
            && colour.chroma_sitting_vert() == Some(ChromaSitingVert::Half);
    }
    let mut chroma = match (x, y) {
        (1, 1) => u8::from(!left),
        (1, 0) => 2,
        (0, 0) => 3,
        _ => bail!("Unsupported VP9 chroma sampling"),
    };
    // WebM VP9 CodecPrivate consists of (feature ID, length, value) records.
    let pixels = video
        .pixel_width()
        .get()
        .saturating_mul(video.pixel_height().get());
    // With no declared level, use a picture-size estimate, as FFmpeg's
    // MP4 muxer does. The configuration does not constrain the decoder.
    let mut level = [
        (36_864, 10),
        (73_728, 11),
        (122_880, 20),
        (245_760, 21),
        (552_960, 30),
        (983_040, 31),
        (2_228_224, 40),
        (8_912_896, 50),
        (35_651_584, 60),
    ]
    .into_iter()
    .find_map(|(limit, level)| (pixels <= limit).then_some(level))
    .unwrap_or(0);
    let mut private = track.codec_private().unwrap_or_default();
    while !private.is_empty() {
        let [id, len, rest @ ..] = private else {
            bail!("Truncated VP9 CodecPrivate")
        };
        let (value, tail) = rest
            .split_at_checked(usize::from(*len))
            .context("Truncated VP9 feature")?;
        match (*id, value) {
            (1, [p @ 0..=3]) => profile = *p,
            (2, [l]) => level = *l,
            (3, [d @ (8 | 10 | 12)]) => depth = *d,
            (4, [c @ 0..=3]) => chroma = *c,
            (1..=4, _) => bail!("Invalid VP9 feature"),
            _ => {}
        }
        private = tail;
    }
    Ok(vec![
        profile,
        level,
        depth << 4 | chroma << 1 | u8::from(full),
        primaries,
        transfer,
        matrix,
        0,
        0,
    ])
}

const AAC_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

struct Bits<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    fn get(&mut self, count: usize) -> Result<u32> {
        let mut n = 0;
        for bit in self.offset..self.offset + count {
            let byte = *self.data.get(bit / 8).context("Truncated codec header")?;
            n = (n << 1) | u32::from((byte >> (7 - bit % 8)) & 1);
        }
        self.offset += count;
        Ok(n)
    }
}

fn aac_rate(bits: &mut Bits<'_>) -> Result<u32> {
    let index = bits.get(4)?;
    if index == 15 {
        let rate = bits.get(24)?;
        ensure!(rate > 0, "Invalid AAC rate");
        Ok(rate)
    } else {
        AAC_RATES
            .get(index as usize)
            .copied()
            .context("Invalid AAC rate index")
    }
}

fn aac_timing(config: &[u8]) -> Result<(u32, u32)> {
    let mut bits = Bits::new(config);
    let mut profile = bits.get(5)?;
    let rate = aac_rate(&mut bits)?;
    bits.get(4)?; // channelConfiguration
    if matches!(profile, 5 | 29) {
        aac_rate(&mut bits)?; // SBR output rate; timing is in core AAC samples.
        profile = bits.get(5)?;
    }
    ensure!(matches!(profile, 1..=4), "Unsupported AAC object type");
    let short_frame = bits.get(1)? != 0;
    Ok((rate, if short_frame { 960 } else { 1024 }))
}

fn legacy_aac(id: &str, rate: u32, output: u32, channels: u16) -> Result<Vec<u8>> {
    let profile = match id {
        "A_AAC/MPEG2/MAIN" | "A_AAC/MPEG4/MAIN" => 1,
        "A_AAC/MPEG2/LC" | "A_AAC/MPEG4/LC" | "A_AAC/MPEG2/LC/SBR" | "A_AAC/MPEG4/LC/SBR" => 2,
        "A_AAC/MPEG2/SSR" | "A_AAC/MPEG4/SSR" => 3,
        "A_AAC/MPEG4/LTP" => 4,
        _ => bail!("Missing AAC AudioSpecificConfig"),
    };
    let index = |rate| {
        AAC_RATES
            .iter()
            .position(|&n| n == rate)
            .map(|n| n as u32)
            .context("Unsupported legacy AAC rate")
    };
    let rate_index = index(rate)?;
    let channels = match channels {
        1..=6 => u32::from(channels),
        8 => 7,
        _ => bail!("Unsupported legacy AAC channel configuration"),
    };
    if id.ends_with("/SBR") {
        let output_index = index(if rate == output { rate * 2 } else { output })?;
        let config = (5 << 27)
            | (rate_index << 23)
            | (channels << 19)
            | (output_index << 15)
            | (profile << 10);
        return Ok(config.to_be_bytes().to_vec());
    }
    let config = (profile << 11) | (rate_index << 7) | (channels << 3);
    Ok((config as u16).to_be_bytes().to_vec())
}

const AC3_RATES: [u32; 3] = [48000, 44100, 32000];

pub(super) fn ac3(frame: &[u8]) -> Result<(Vec<u8>, u32)> {
    let mut b = Bits::new(frame);
    ensure!(b.get(16)? == 0x0b77, "Missing AC-3 sync word");
    b.get(16)?; // crc1
    let fscod = b.get(2)?;
    let rate = *AC3_RATES.get(fscod as usize).context("Invalid AC-3 rate")?;
    let frame_size_code = b.get(6)?;
    let bitrate = frame_size_code / 2;
    let bsid = b.get(5)?;
    let bsmod = b.get(3)?;
    let acmod = b.get(3)?;
    if acmod & 1 != 0 && acmod != 1 {
        b.get(2)?;
    } // cmixlev
    if acmod & 4 != 0 {
        b.get(2)?;
    } // surmixlev
    if acmod == 2 {
        b.get(2)?;
    } // dsurmod
    let lfe = b.get(1)?;
    ensure!(bitrate < 19 && bsid <= 10, "Invalid AC-3 header");
    let dac3 = fscod << 22 | bsid << 17 | bsmod << 14 | acmod << 11 | lfe << 10 | bitrate << 5;
    Ok((
        dac3.to_be_bytes()[1..].to_vec(),
        rate >> bsid.saturating_sub(8),
    ))
}

pub struct Eac3 {
    pub config: Vec<u8>,
    pub rate: u32,
    pub samples: u32,
}

pub fn eac3(frame: &[u8]) -> Result<Eac3> {
    let mut b = Bits::new(frame);
    ensure!(b.get(16)? == 0x0b77, "Missing E-AC-3 sync word");
    let stream_type = b.get(2)?;
    let stream_id = b.get(3)?;
    let size = (b.get(11)? + 1) * 2;
    ensure!(
        matches!(stream_type, 0 | 2) && stream_id == 0,
        "Unsupported E-AC-3 substream"
    );
    ensure!(
        size as usize == frame.len(),
        "Unsupported E-AC-3 frame with multiple substreams"
    );
    let fscod = b.get(2)?;
    let (rate, blocks) = if fscod == 3 {
        let fscod2 = b.get(2)? as usize;
        (AC3_RATES.get(fscod2).context("Invalid E-AC-3 rate")? / 2, 6)
    } else {
        (AC3_RATES[fscod as usize], [1, 2, 3, 6][b.get(2)? as usize])
    };
    let acmod = b.get(3)?;
    let lfe = b.get(1)?;
    let bsid = b.get(5)?;
    ensure!((11..=16).contains(&bsid), "Invalid E-AC-3 bitstream ID");
    let samples = blocks * 256;
    let data_rate = (size * 8 * rate).div_ceil(samples * 1000);
    ensure!(data_rate < 8192, "Invalid E-AC-3 data rate");
    // One independent substream. bsmod is unknown here; zero is complete main.
    let config = (u64::from(data_rate) << 27)
        | (u64::from(fscod) << 22)
        | (u64::from(bsid) << 17)
        | (u64::from(acmod) << 9)
        | (u64::from(lfe) << 8);
    Ok(Eac3 {
        config: config.to_be_bytes()[3..].to_vec(),
        rate,
        samples,
    })
}

/// hvc1 requires the parameter sets in hvcC. Some MKV muxers also put
/// copies in samples. Omit those copies, and leave actual changes to mpv.
pub struct HevcHeaders {
    nal_length: usize,
    parameter_sets: Vec<std::ops::Range<usize>>,
}

impl HevcHeaders {
    pub fn new(config: &mut [u8]) -> Result<Self> {
        let nal_length = usize::from(config[21] & 3) + 1;
        let mut parameter_sets = Vec::new();
        let mut cursor = 23;
        let mut found = 0u8;
        for _ in 0..config[22] {
            let kind = config.get(cursor).context("Truncated hvcC array")? & 63;
            let parameter = (32..=34).contains(&kind);
            if parameter {
                // Mark these arrays complete for hvc1.
                config[cursor] |= 0x80;
            }
            cursor += 1;
            let count = read_length(config, &mut cursor, 2)?;
            if parameter && count > 0 {
                found |= 1 << (kind - 32);
            }
            for _ in 0..count {
                let len = read_length(config, &mut cursor, 2)?;
                let end = cursor + len;
                ensure!(len >= 2 && end <= config.len(), "Truncated hvcC NAL unit");
                if parameter {
                    parameter_sets.push(cursor..end);
                }
                cursor = end;
            }
        }
        ensure!(found == 7, "hvcC lacks VPS, SPS or PPS");
        Ok(Self {
            nal_length,
            parameter_sets,
        })
    }

    pub fn strip_repeated(&self, config: &[u8], frame: &mut Vec<u8>) -> Result<()> {
        let (mut read, mut write) = (0, 0);
        while read < frame.len() {
            let start = read;
            let size = read_length(frame, &mut read, self.nal_length)?;
            let end = read.checked_add(size).context("HEVC NAL length overflow")?;
            ensure!(size >= 2 && end <= frame.len(), "Truncated HEVC NAL unit");
            let kind = (frame[read] >> 1) & 63;
            if (32..=34).contains(&kind) {
                ensure!(
                    self.parameter_sets
                        .iter()
                        .any(|range| config[range.clone()] == frame[read..end]),
                    "HEVC parameter set changed in band"
                );
            } else {
                if start != write {
                    frame.copy_within(start..end, write);
                }
                write += end - start;
            }
            read = end;
        }
        frame.truncate(write);
        ensure!(write > 0, "Empty HEVC sample");
        Ok(())
    }
}

fn read_length(data: &[u8], cursor: &mut usize, width: usize) -> Result<usize> {
    let end = *cursor + width;
    let bytes = data.get(*cursor..end).context("Truncated NAL length")?;
    *cursor = end;
    Ok(bytes
        .iter()
        .fold(0, |len, &byte| len << 8 | usize::from(byte)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opus_config_converts_gain_and_keeps_the_channel_mapping() {
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 6, 0x38, 1, 0x80, 0xbb, 0, 0, 0, 0xfe, 1]);
        head.extend_from_slice(&[4, 2, 0, 4, 1, 2, 3, 5]);
        assert_eq!(
            opus_config(&head).unwrap(),
            [
                0, 6, 1, 0x38, 0, 0, 0xbb, 0x80, 0xfe, 0, 1, 4, 2, 0, 4, 1, 2, 3, 5
            ]
        );
        assert!(opus_config(&head[..head.len() - 1]).is_err());
    }

    #[test]
    fn opus_packet_durations_include_all_frames_at_48_khz() {
        assert_eq!(opus_samples(&[0]).unwrap(), 480);
        assert_eq!(opus_samples(&[3 << 3]).unwrap(), 2880);
        assert_eq!(opus_samples(&[(12 << 3) | 1]).unwrap(), 960);
        assert_eq!(opus_samples(&[(16 << 3) | 3, 48]).unwrap(), 5760);
        assert!(opus_samples(&[(19 << 3) | 3, 7]).is_err());
        assert!(opus_samples(&[(19 << 3) | 3]).is_err());
    }

    #[test]
    fn legacy_aac_config_has_the_expected_profile_and_clock() {
        let lc = legacy_aac("A_AAC/MPEG4/LC", 48000, 48000, 2).unwrap();
        assert_eq!(lc, [0x11, 0x90]);
        assert_eq!(aac_timing(&lc).unwrap(), (48000, 1024));
        let sbr = legacy_aac("A_AAC/MPEG4/LC/SBR", 24000, 48000, 2).unwrap();
        assert_eq!(aac_timing(&sbr).unwrap(), (24000, 1024));
    }
}
