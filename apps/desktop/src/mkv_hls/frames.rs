//! Audio frames in the byte streams MPEG-TS, AVI and FLV carry: AAC in
//! ADTS or in LATM (as DVB-T2 broadcasts send it), MPEG audio (MP3 and
//! MP2), AC-3 and E-AC-3. Each frame becomes one MP4 sample; the header
//! gives its size, duration and sample entry.

use super::mp4::Audio;
use super::nal::Bits;
use anyhow::{Context, Result, bail, ensure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// AAC in ADTS headers, stripped for MP4.
    Adts,
    /// One raw frame per container packet (AAC in FLV or AVI).
    Raw,
    /// MPEG-1/2 audio layers I–III.
    Mpeg,
    /// AC-3 and E-AC-3 sync frames.
    Dolby,
    /// AAC in LATM, in LOAS frames: the payload is copied out of a
    /// bitstream that can carry its configuration.
    Latm,
}

const AAC_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

/// A frame found in a byte stream: where it is and how long it plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Bytes of header to drop before the payload (ADTS).
    pub skip: usize,
    pub len: usize,
    pub samples: u32,
    pub rate: u32,
}

pub struct Adts {
    pub object: u8,
    pub rate_index: u8,
    pub channels: u8,
    pub frame: Frame,
}

pub fn adts(data: &[u8]) -> Result<Adts> {
    ensure!(data.len() >= 7, "Truncated ADTS header");
    ensure!(
        data[0] == 0xff && data[1] & 0xf6 == 0xf0,
        "Missing ADTS sync word"
    );
    let protection_absent = data[1] & 1 == 1;
    let object = (data[2] >> 6) + 1;
    let rate_index = (data[2] >> 2) & 15;
    let channels = ((data[2] & 1) << 2) | (data[3] >> 6);
    let len =
        (usize::from(data[3] & 3) << 11) | (usize::from(data[4]) << 3) | usize::from(data[5] >> 5);
    let blocks = (data[6] & 3) + 1;
    let header = if protection_absent { 7 } else { 9 };
    let rate = *AAC_RATES
        .get(usize::from(rate_index))
        .context("Invalid ADTS sample rate")?;
    ensure!(len > header, "Invalid ADTS frame length");
    ensure!(
        blocks == 1,
        "ADTS frames with several raw blocks are unsupported"
    );
    ensure!(
        channels != 0,
        "ADTS with an in-band channel layout is unsupported"
    );
    Ok(Adts {
        object,
        rate_index,
        channels,
        frame: Frame {
            skip: header,
            len,
            samples: 1024,
            rate,
        },
    })
}

impl Adts {
    /// The two-byte AudioSpecificConfig the header describes.
    pub fn config(&self) -> Vec<u8> {
        let config = (u16::from(self.object) << 11)
            | (u16::from(self.rate_index) << 7)
            | (u16::from(self.channels) << 3);
        config.to_be_bytes().to_vec()
    }
}

/// MPEG audio: layer, rate and frame size from the four-byte header.
pub struct Mpeg {
    pub layer: u8,
    pub channels: u16,
    pub frame: Frame,
}

pub fn mpeg(data: &[u8]) -> Result<Mpeg> {
    ensure!(data.len() >= 4, "Truncated MPEG audio header");
    ensure!(
        data[0] == 0xff && data[1] & 0xe0 == 0xe0,
        "Missing MPEG audio sync"
    );
    let version = (data[1] >> 3) & 3; // 0: 2.5, 2: 2, 3: 1
    let layer = 4 - ((data[1] >> 1) & 3);
    ensure!(version != 1 && layer != 4, "Reserved MPEG audio header");
    let bitrate_index = usize::from(data[2] >> 4);
    let rate_index = usize::from((data[2] >> 2) & 3);
    let padding = u32::from((data[2] >> 1) & 1);
    ensure!(
        bitrate_index != 0 && bitrate_index != 15 && rate_index != 3,
        "Unsupported MPEG audio header"
    );
    let rate = [44100, 48000, 32000][rate_index]
        >> match version {
            3 => 0,
            2 => 1,
            _ => 2,
        };
    let mpeg1 = version == 3;
    const BITRATES: [[u32; 15]; 5] = [
        [
            0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
        ],
        [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
        ],
        [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ],
        [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
        ],
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    ];
    let table = match (mpeg1, layer) {
        (true, l) => usize::from(l - 1),
        (false, 1) => 3,
        (false, _) => 4,
    };
    let bitrate = BITRATES[table][bitrate_index] * 1000;
    let (samples, len) = match layer {
        1 => (384, (12 * bitrate / rate + padding) * 4),
        2 => (1152, 144 * bitrate / rate + padding),
        _ if mpeg1 => (1152, 144 * bitrate / rate + padding),
        _ => (576, 72 * bitrate / rate + padding),
    };
    Ok(Mpeg {
        layer,
        channels: if data[3] >> 6 == 3 { 1 } else { 2 },
        frame: Frame {
            skip: 0,
            len: len as usize,
            samples,
            rate,
        },
    })
}

/// AC-3 or E-AC-3 sync frame size, duration and rate.
pub fn dolby(data: &[u8]) -> Result<Frame> {
    ensure!(data.len() >= 6, "Truncated AC-3 header");
    ensure!(data[0] == 0x0b && data[1] == 0x77, "Missing AC-3 sync word");
    let bsid = data[5] >> 3;
    if bsid <= 10 {
        let fscod = usize::from(data[4] >> 6);
        let code = usize::from(data[4] & 63);
        ensure!(fscod < 3 && code < 38, "Invalid AC-3 header");
        // Words per frame by frmsizecod pair, at 48, 44.1 and 32 kHz.
        const WORDS: [[u16; 3]; 19] = [
            [64, 69, 96],
            [80, 87, 120],
            [96, 104, 144],
            [112, 121, 168],
            [128, 139, 192],
            [160, 174, 240],
            [192, 208, 288],
            [224, 243, 336],
            [256, 278, 384],
            [320, 348, 480],
            [384, 417, 576],
            [448, 487, 672],
            [512, 557, 768],
            [640, 696, 960],
            [768, 835, 1152],
            [896, 975, 1344],
            [1024, 1114, 1536],
            [1152, 1253, 1728],
            [1280, 1393, 1920],
        ];
        let mut words = usize::from(WORDS[code / 2][fscod]);
        if fscod == 1 && code % 2 == 1 {
            words += 1;
        }
        Ok(Frame {
            skip: 0,
            len: words * 2,
            samples: 1536,
            rate: [48000, 44100, 32000][fscod] >> bsid.saturating_sub(8),
        })
    } else if bsid <= 16 {
        let len = ((usize::from(data[2] & 7) << 8) | usize::from(data[3])) * 2 + 2;
        let fscod = data[4] >> 6;
        let (rate, blocks) = if fscod == 3 {
            let fscod2 = usize::from((data[4] >> 4) & 3);
            ensure!(fscod2 < 3, "Invalid E-AC-3 rate");
            ([24000, 22050, 16000][fscod2], 6)
        } else {
            (
                [48000, 44100, 32000][usize::from(fscod)],
                [1, 2, 3, 6][usize::from((data[4] >> 4) & 3)],
            )
        };
        Ok(Frame {
            skip: 0,
            len,
            samples: blocks * 256,
            rate,
        })
    } else {
        bail!("Unsupported Dolby bitstream")
    }
}

/// The frame at the start of `data` in this framing, if it is complete.
pub fn frame(framing: Framing, data: &[u8]) -> Result<Frame> {
    match framing {
        Framing::Adts => Ok(adts(data)?.frame),
        Framing::Mpeg => Ok(mpeg(data)?.frame),
        Framing::Dolby => dolby(data),
        Framing::Latm => loas(data),
        Framing::Raw => bail!("Raw frames have no header"),
    }
}

/// A LOAS frame's size. Its duration and rate are in the stream's mux
/// configuration, so the rate here is zero.
pub fn loas(data: &[u8]) -> Result<Frame> {
    ensure!(
        data.len() >= 3 && data[0] == 0x56 && data[1] & 0xe0 == 0xe0,
        "Missing LOAS sync word"
    );
    Ok(Frame {
        skip: 0,
        len: ((usize::from(data[1] & 0x1f) << 8) | usize::from(data[2])) + 3,
        samples: 1024,
        rate: 0,
    })
}

/// What a LATM StreamMuxConfig says: the AudioSpecificConfig, and how
/// frames that reuse it are laid out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Latm {
    pub config: Vec<u8>,
    pub rate: u32,
    pub samples: u32,
    pub channels: u16,
}

fn latm_value(bits: &mut Bits<'_>) -> Result<u32> {
    let bytes = bits.u(2)?;
    let mut value = 0u32;
    for _ in 0..=bytes {
        value = (value << 8) | bits.u(8)?;
    }
    Ok(value)
}

/// An AudioSpecificConfig read in place: rate, samples per frame and
/// channels, for AAC objects 1 to 4 with or without explicit SBR and PS.
fn specific_config(bits: &mut Bits<'_>) -> Result<(u32, u32, u16)> {
    fn object(bits: &mut Bits<'_>) -> Result<u32> {
        let object = bits.u(5)?;
        Ok(if object == 31 {
            32 + bits.u(6)?
        } else {
            object
        })
    }
    fn rate(bits: &mut Bits<'_>) -> Result<u32> {
        let index = bits.u(4)?;
        if index == 15 {
            bits.u(24)
        } else {
            AAC_RATES
                .get(index as usize)
                .copied()
                .context("Invalid AAC rate")
        }
    }
    let mut kind = object(bits)?;
    let core = rate(bits)?;
    let channels = bits.u(4)?;
    if matches!(kind, 5 | 29) {
        rate(bits)?;
        kind = object(bits)?;
    }
    ensure!(matches!(kind, 1..=4), "Unsupported AAC object type");
    ensure!(
        channels != 0,
        "AAC with an in-band channel layout is unsupported"
    );
    let short = bits.bit()?;
    if bits.bit()? {
        bits.u(14)?; // coreCoderDelay
    }
    if bits.bit()? {
        bits.bit()?; // extensionFlag3
    }
    Ok((core, if short { 960 } else { 1024 }, channels as u16))
}

fn stream_mux_config(bits: &mut Bits<'_>, data: &[u8]) -> Result<Latm> {
    let version = bits.bit()?;
    ensure!(
        !(version && bits.bit()?),
        "LATM audioMuxVersionA 1 is unsupported"
    );
    if version {
        latm_value(bits)?; // taraBufferFullness
    }
    ensure!(
        bits.bit()?,
        "LATM streams framed separately are unsupported"
    );
    ensure!(
        bits.u(6)? == 0,
        "LATM frames with several subframes are unsupported"
    );
    ensure!(
        bits.u(4)? == 0 && bits.u(3)? == 0,
        "LATM with several programs or layers is unsupported"
    );
    let declared = if version {
        Some(latm_value(bits)? as usize)
    } else {
        None
    };
    let start = bits.position();
    let (rate, samples, channels) = specific_config(bits)?;
    let end = bits.position();
    if let Some(len) = declared {
        ensure!(
            len >= end - start,
            "Invalid LATM AudioSpecificConfig length"
        );
        bits.skip(start + len - end)?;
    }
    let mut copy = Bits::new(data);
    copy.skip(start)?;
    let mut config = Vec::new();
    let mut left = end - start;
    while left > 0 {
        let take = left.min(8);
        config.push((copy.u(take as u32)? << (8 - take)) as u8);
        left -= take;
    }
    ensure!(bits.u(3)? == 0, "LATM frame length type is unsupported");
    bits.u(8)?; // latmBufferFullness
    if bits.bit()? {
        // Other data is only skipped over by its length, which follows
        // each frame's payload; the payload position does not depend on it.
        if version {
            latm_value(bits)?;
        } else {
            loop {
                let escape = bits.bit()?;
                bits.u(8)?;
                if !escape {
                    break;
                }
            }
        }
    }
    if bits.bit()? {
        bits.u(8)?; // CRC
    }
    Ok(Latm {
        config,
        rate,
        samples,
        channels,
    })
}

/// The raw AAC frame in a LOAS frame. A frame can carry the mux
/// configuration or reuse the last one, kept in `mux`.
pub fn latm_payload(frame: &[u8], mux: &mut Option<Latm>) -> Result<Vec<u8>> {
    let data = frame.get(3..).context("Short LOAS frame")?;
    let mut bits = Bits::new(data);
    if !bits.bit()? {
        *mux = Some(stream_mux_config(&mut bits, data)?);
    }
    ensure!(mux.is_some(), "LATM frame before its configuration");
    let mut len = 0usize;
    loop {
        let part = bits.u(8)?;
        len += part as usize;
        if part != 255 {
            break;
        }
    }
    let mut payload = Vec::with_capacity(len);
    for _ in 0..len {
        payload.push(bits.u(8)? as u8);
    }
    ensure!(!payload.is_empty(), "Empty LATM payload");
    Ok(payload)
}

/// The first mux configuration in a run of LOAS frames.
pub fn latm_config(data: &[u8]) -> Result<Latm> {
    let mut at = resync(Framing::Latm, data).context("No LOAS frame")?;
    let mut mux = None;
    while at < data.len() {
        let frame = loas(&data[at..])?;
        let bytes = data
            .get(at..at + frame.len)
            .context("Truncated LOAS frame")?;
        if latm_payload(bytes, &mut mux).is_ok()
            && let Some(mux) = mux
        {
            return Ok(mux);
        }
        at += frame.len;
    }
    bail!("No LATM configuration")
}

/// Finds the next frame start, checking that another follows it (or that
/// the data ends with it) to avoid false sync words.
pub fn resync(framing: Framing, data: &[u8]) -> Option<usize> {
    (0..data.len()).find(|&at| {
        frame(framing, &data[at..]).is_ok_and(|first| {
            let next = at + first.len;
            next >= data.len()
                || frame(framing, &data[next..]).is_ok_and(|second| second.rate == first.rate)
                || data.len() - next < 7
        })
    })
}

/// The MP4 sample entry for a stream from its first frame. `config` is
/// the AudioSpecificConfig of raw AAC.
pub fn sample_entry(framing: Framing, first: &[u8], config: Option<&[u8]>) -> Result<Audio> {
    let (codec, config, channels, rate, samples) = match framing {
        Framing::Adts => {
            let header = adts(first)?;
            (
                *b"mp4a",
                header.config(),
                u16::from(header.channels).max(1),
                header.frame.rate,
                1024,
            )
        }
        Framing::Raw => {
            let config = config.context("Missing AudioSpecificConfig")?.to_vec();
            let (rate, samples, channels) = aac_config(&config)?;
            (*b"mp4a", config, channels, rate, samples)
        }
        Framing::Mpeg => {
            let header = mpeg(first)?;
            let codec = if header.layer == 3 {
                *b".mp3"
            } else {
                *b".mp2"
            };
            ensure!(header.layer != 1, "MPEG audio layer I is unsupported");
            (
                codec,
                Vec::new(),
                header.channels,
                header.frame.rate,
                header.frame.samples,
            )
        }
        Framing::Latm => {
            let mux = latm_config(first)?;
            (*b"mp4a", mux.config, mux.channels, mux.rate, mux.samples)
        }
        Framing::Dolby => {
            let bsid = first.get(5).context("Truncated AC-3 header")? >> 3;
            if bsid <= 10 {
                let (config, rate) = super::codecs::ac3(first)?;
                (*b"ac-3", config, 2, rate, 1536)
            } else {
                let len = dolby(first)?.len;
                let header =
                    super::codecs::eac3(first.get(..len).context("Truncated E-AC-3 frame")?)?;
                (*b"ec-3", header.config, 2, header.rate, header.samples)
            }
        }
    };
    Ok(Audio {
        codec,
        config,
        channels,
        rate,
        samples,
        seek_preroll: None,
        delay: 0,
    })
}

/// Rate, samples per frame and channel count from an AudioSpecificConfig.
pub fn aac_config(config: &[u8]) -> Result<(u32, u32, u16)> {
    let mut bits = super::nal::Bits::new(config);
    let mut object = bits.u(5)?;
    if object == 31 {
        object = 32 + bits.u(6)?;
    }
    let rate_index = bits.u(4)?;
    let rate = if rate_index == 15 {
        bits.u(24)?
    } else {
        *AAC_RATES
            .get(rate_index as usize)
            .context("Invalid AAC rate")?
    };
    let channels = bits.u(4)?;
    if matches!(object, 5 | 29) {
        let extension = bits.u(4)?;
        if extension == 15 {
            bits.u(24)?;
        }
        object = bits.u(5)?;
    }
    ensure!(matches!(object, 1..=4), "Unsupported AAC object type");
    let short = bits.bit()?;
    ensure!(rate > 0 && channels > 0, "Unsupported AAC configuration");
    Ok((rate, if short { 960 } else { 1024 }, channels as u16))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adts_frame(payload: usize, crc: bool) -> Vec<u8> {
        let header = if crc { 9 } else { 7 };
        let len = header + payload;
        let mut frame = vec![
            0xff,
            if crc { 0xf0 } else { 0xf1 },
            (1 << 6) | (3 << 2), // LC, 48 kHz
            (2 << 6) | ((len >> 11) as u8 & 3),
            (len >> 3) as u8,
            ((len as u8 & 7) << 5) | 0x1f,
            0xfc,
        ];
        frame.resize(len, 0x5a);
        frame
    }

    #[test]
    fn adts_headers_give_frame_sizes_and_the_specific_config() {
        let frame = adts_frame(100, false);
        let header = adts(&frame).unwrap();
        assert_eq!(
            header.frame,
            Frame {
                skip: 7,
                len: 107,
                samples: 1024,
                rate: 48000
            }
        );
        assert_eq!(header.config(), [0x11, 0x90]);
        assert_eq!(adts(&adts_frame(10, true)).unwrap().frame.skip, 9);
        let entry = sample_entry(Framing::Adts, &frame, None).unwrap();
        assert_eq!(
            (entry.codec, entry.channels, entry.rate),
            (*b"mp4a", 2, 48000)
        );
        assert_eq!(aac_config(&entry.config).unwrap(), (48000, 1024, 2));
        let mut several = frame.clone();
        several[6] |= 1;
        assert!(adts(&several).is_err());
    }

    #[test]
    fn mpeg_audio_headers_size_mp3_and_mp2_frames() {
        // MPEG-1 layer III, 128 kb/s, 44.1 kHz, padded.
        let mp3 = mpeg(&[0xff, 0xfb, 0x92, 0x64]).unwrap();
        assert_eq!((mp3.layer, mp3.channels), (3, 2));
        assert_eq!(
            mp3.frame,
            Frame {
                skip: 0,
                len: 418,
                samples: 1152,
                rate: 44100
            }
        );
        // MPEG-1 layer II, 192 kb/s, 48 kHz, mono.
        let mp2 = mpeg(&[0xff, 0xfd, 0xa4, 0xc0]).unwrap();
        assert_eq!((mp2.layer, mp2.channels), (2, 1));
        assert_eq!(
            mp2.frame,
            Frame {
                skip: 0,
                len: 576,
                samples: 1152,
                rate: 48000
            }
        );
        // MPEG-2 layer III, 64 kb/s, 24 kHz.
        let low = mpeg(&[0xff, 0xf3, 0x84, 0x00]).unwrap();
        assert_eq!(
            low.frame,
            Frame {
                skip: 0,
                len: 192,
                samples: 576,
                rate: 24000
            }
        );
        assert!(mpeg(&[0xff, 0xfb, 0x02, 0]).is_err(), "free format");
        let entry = sample_entry(Framing::Mpeg, &[0xff, 0xfd, 0xa4, 0xc0], None).unwrap();
        assert_eq!(entry.codec, *b".mp2");
    }

    #[test]
    fn dolby_sync_frames_size_ac3_and_eac3() {
        // AC-3, 48 kHz, 448 kb/s (frmsizecod 30), bsid 8.
        let ac3 = dolby(&[0x0b, 0x77, 0, 0, 30, 8 << 3]).unwrap();
        assert_eq!(
            ac3,
            Frame {
                skip: 0,
                len: 1792,
                samples: 1536,
                rate: 48000
            }
        );
        // 44.1 kHz odd codes carry one extra word.
        assert_eq!(
            dolby(&[0x0b, 0x77, 0, 0, 0x40 | 29, 8 << 3]).unwrap().len,
            1672
        );
        // E-AC-3, 48 kHz, six blocks, 768 bytes.
        let eac3 = dolby(&[0x0b, 0x77, 0x01, 0x7f, 0x30, 16 << 3]).unwrap();
        assert_eq!(
            eac3,
            Frame {
                skip: 0,
                len: 768,
                samples: 1536,
                rate: 48000
            }
        );
    }

    #[test]
    fn resync_skips_false_sync_words() {
        let mut data = vec![0xff, 0xf1, 0, 0];
        let frame = adts_frame(20, false);
        data.extend_from_slice(&frame);
        data.extend_from_slice(&frame);
        assert_eq!(resync(Framing::Adts, &data), Some(4));
    }

    /// A LOAS frame with a version 0 StreamMuxConfig for HE-AAC (SBR
    /// signaled explicitly, a 24 kHz LC core, stereo) and a 3-byte payload
    /// that starts off the byte grid.
    fn loas_frame(config: bool, payload: [u8; 3]) -> Vec<u8> {
        let mut bits = super::super::nal::tests::Writer::default();
        bits.u(1, u32::from(!config));
        if config {
            bits.u(1, 0).u(1, 1).u(6, 0).u(4, 0).u(3, 0);
            // AudioSpecificConfig: SBR (5), 24 kHz, stereo, 48 kHz, LC (2).
            bits.u(5, 5)
                .u(4, 6)
                .u(4, 2)
                .u(4, 3)
                .u(5, 2)
                .u(1, 0)
                .u(1, 0)
                .u(1, 0);
            bits.u(3, 0).u(8, 0xff).u(1, 0).u(1, 0);
        }
        bits.u(8, 3);
        for byte in payload {
            bits.u(8, u32::from(byte));
        }
        let mut body = bits.bytes();
        let len = body.len();
        let mut frame = vec![0x56, 0xe0 | (len >> 8) as u8, len as u8];
        frame.append(&mut body);
        frame
    }

    #[test]
    fn latm_frames_give_their_config_and_bit_aligned_payloads() {
        let first = loas_frame(true, [0xaa, 0xbb, 0xcc]);
        let second = loas_frame(false, [1, 2, 3]);
        assert_eq!(loas(&first).unwrap().len, first.len());
        let mux = latm_config(&[first.clone(), second.clone()].concat()).unwrap();
        assert_eq!((mux.rate, mux.samples, mux.channels), (24000, 1024, 2));
        assert_eq!(aac_config(&mux.config).unwrap(), (24000, 1024, 2));
        let mut state = None;
        assert_eq!(
            latm_payload(&first, &mut state).unwrap(),
            [0xaa, 0xbb, 0xcc]
        );
        assert_eq!(latm_payload(&second, &mut state).unwrap(), [1, 2, 3]);
        assert!(
            latm_payload(&second, &mut None).is_err(),
            "no configuration yet"
        );
        let entry = sample_entry(Framing::Latm, &first, None).unwrap();
        assert_eq!((entry.codec, entry.rate), (*b"mp4a", 24000));
    }

    #[test]
    fn raw_aac_configs_give_core_timing() {
        assert_eq!(aac_config(&[0x12, 0x10]).unwrap(), (44100, 1024, 2));
        // HE-AAC: SBR over a 24 kHz LC core.
        assert_eq!(
            aac_config(&[0x2b, 0x09, 0x88, 0x00]).unwrap(),
            (24000, 1024, 1)
        );
        assert!(
            aac_config(&[0x29, 0x90]).is_err(),
            "object type 5 without a core"
        );
    }
}
