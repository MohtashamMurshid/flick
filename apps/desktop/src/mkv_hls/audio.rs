//! Matroska audio beyond AAC, AC-3, E-AC-3, and Opus. AVPlayer plays
//! FLAC, ALAC, MP3 (as `.mp3`, not `mp4a`), and integer or float PCM from
//! fMP4 HLS, so those are copied bit for bit. Codecs it lacks (DTS,
//! TrueHD, Vorbis, MPEG Layer II, and copies that fail) are decoded to PCM
//! by [`crate::audio_transcode`].

use super::matroska::{Index, Reader};
use super::mp4::{Audio, Sample};
use crate::audio_transcode::{self, CHUNK_FRAMES, Packet, Packets, Pcm, Transcoder};
use crate::ffmpeg_rt::Parameters;
use anyhow::{Context, Result, bail, ensure};
use matroska_demuxer::TrackEntry;
use std::collections::VecDeque;

/// Codecs copied by [`copy`].
pub fn copyable(id: &str) -> bool {
    matches!(
        id,
        "A_FLAC" | "A_ALAC" | "A_MPEG/L3" | "A_PCM/INT/LIT" | "A_PCM/INT/BIG" | "A_PCM/FLOAT/IEEE"
    )
}

/// The sample entry for a codec [`copyable`] lists, from its track and
/// first frame.
pub fn copy(track: &TrackEntry, first: &[u8]) -> Result<Audio> {
    let private = track.codec_private().unwrap_or_default();
    let delay = i64::try_from(track.codec_delay().unwrap_or(0))?;
    let (codec, config, channels, rate, samples) = match track.codec_id() {
        "A_FLAC" => {
            let info = flac_streaminfo(private)?;
            (*b"fLaC", info.config, info.channels, info.rate, info.block)
        }
        "A_ALAC" => {
            let config = alac_config(private)?;
            let samples = u32::from_be_bytes(config[..4].try_into()?);
            let rate = u32::from_be_bytes(config[20..24].try_into()?);
            ensure!(samples > 0 && rate > 0, "Invalid ALAC configuration");
            let channels = u16::from(config[9]);
            (*b"alac", config, channels, rate, samples)
        }
        "A_MPEG/L3" => {
            // Apple's decoder drops its own 529-sample delay but plays the
            // encoder's priming, which Matroska's CodecDelay declares
            // (LAME's 576 samples, 12 ms late); decode those to drop it.
            ensure!(delay == 0, "MP3 declares encoder priming");
            let (rate, channels, samples) = mp3_header(first)?;
            (*b".mp3", Vec::new(), channels, rate, samples)
        }
        id => {
            let pcm = copied_pcm(track)?;
            let frame_bytes = pcm.frame_bytes();
            ensure!(
                !first.is_empty() && first.len().is_multiple_of(frame_bytes),
                "PCM block is not whole frames"
            );
            debug_assert!(id.starts_with("A_PCM/"));
            let samples = u32::try_from(first.len() / frame_bytes)?;
            return Ok(pcm_audio(&pcm, samples, delay));
        }
    };
    ensure!(channels > 0 && rate > 0, "Invalid audio configuration");
    Ok(Audio {
        codec,
        config,
        channels,
        rate,
        samples,
        seek_preroll: None,
        delay,
    })
}

/// The duration of one copied frame, for codecs whose frames vary: FLAC's
/// last frame and PCM blocks.
pub fn frame_samples(audio: &Audio, data: &[u8]) -> Result<Option<u32>> {
    Ok(match &audio.codec {
        b"fLaC" => Some(flac_block_size(data)?),
        b"ipcm" | b"fpcm" => {
            let frame_bytes = usize::from(audio.channels) * usize::from(audio.config[1] / 8);
            ensure!(
                data.len().is_multiple_of(frame_bytes),
                "PCM block is not whole frames"
            );
            Some(u32::try_from(data.len() / frame_bytes)?)
        }
        _ => None,
    })
}

/// The track's sample entry when it is copied, or `None` when it is to be
/// decoded, with the codec delay to take from its block times.
pub fn choose(
    track: &TrackEntry,
    first: &[u8],
    decodable: bool,
    scale: u64,
) -> Result<(Option<Audio>, i64)> {
    if super::codecs::supported_audio(track.codec_id()) {
        match super::codecs::audio(track, first) {
            Ok(audio) => {
                let delay = audio.delay;
                return Ok((Some(audio), delay));
            }
            Err(error) if !decodable => return Err(error),
            Err(error) => tracing::debug!(%error, "Decoding MKV audio it can't copy"),
        }
    }
    // As FFmpeg does, in the track's precision: muxers round the delay
    // into block times the same way.
    let delay = i64::try_from(track.codec_delay().unwrap_or(0))?;
    let scale = i64::try_from(scale)?;
    Ok((None, (delay + scale / 2) / scale * scale))
}

/// The names libmpv gives the codecs this module adds.
pub fn codec_name(track: &TrackEntry) -> Option<&'static str> {
    let bits = track
        .audio()
        .and_then(|audio| audio.bit_depth())
        .map_or(0, std::num::NonZeroU64::get);
    Some(match (track.codec_id(), bits) {
        ("A_TRUEHD", _) => "truehd",
        ("A_MLP", _) => "mlp",
        ("A_ALAC", _) => "alac",
        ("A_MPEG/L3", _) => "mp3",
        ("A_MPEG/L2", _) => "mp2",
        ("A_MPEG/L1", _) => "mp1",
        ("A_PCM/INT/LIT", 8) => "pcm_u8",
        ("A_PCM/INT/LIT", 16) => "pcm_s16le",
        ("A_PCM/INT/LIT", 24) => "pcm_s24le",
        ("A_PCM/INT/LIT", 32) => "pcm_s32le",
        ("A_PCM/INT/BIG", 16) => "pcm_s16be",
        ("A_PCM/INT/BIG", 24) => "pcm_s24be",
        ("A_PCM/INT/BIG", 32) => "pcm_s32be",
        ("A_PCM/FLOAT/IEEE", 64) => "pcm_f64le",
        ("A_PCM/FLOAT/IEEE", _) => "pcm_f32le",
        _ => return None,
    })
}

/// The libavcodec decoder for a track, when it can be decoded.
pub fn decoder(track: &TrackEntry) -> Option<Parameters> {
    let audio = track.audio()?;
    let bits = audio.bit_depth().map_or(0, |bits| bits.get() as u16);
    let private = track.codec_private().unwrap_or_default();
    let mut extradata = Vec::new();
    let decoder = match track.codec_id() {
        "A_DTS" | "A_DTS/EXPRESS" | "A_DTS/LOSSLESS" => "dca",
        "A_TRUEHD" => "truehd",
        "A_MLP" => "mlp",
        "A_VORBIS" => {
            extradata = private.to_vec();
            "vorbis"
        }
        "A_FLAC" => {
            extradata = private.to_vec();
            "flac"
        }
        "A_ALAC" => {
            // libavcodec wants the 36-byte form, with its atom header.
            let config = alac_config(private).ok()?;
            extradata = [&36u32.to_be_bytes()[..], b"alac", &[0; 4], &config].concat();
            "alac"
        }
        // Float decoders: FFmpeg's fixed-point ones dither, so a decoder
        // started at a seek would differ by a bit from one running on.
        "A_MPEG/L3" => "mp3float",
        "A_MPEG/L2" => "mp2float",
        "A_MPEG/L1" => "mp1float",
        "A_AC3" => "ac3",
        "A_EAC3" => "eac3",
        "A_PCM/INT/LIT" => match bits {
            8 => "pcm_u8",
            16 => "pcm_s16le",
            24 => "pcm_s24le",
            32 => "pcm_s32le",
            _ => return None,
        },
        "A_PCM/INT/BIG" => match bits {
            16 => "pcm_s16be",
            24 => "pcm_s24be",
            32 => "pcm_s32be",
            _ => return None,
        },
        "A_PCM/FLOAT/IEEE" => match bits {
            32 => "pcm_f32le",
            64 => "pcm_f64le",
            _ => return None,
        },
        _ => return None,
    };
    Some(Parameters {
        decoder,
        rate: audio.sampling_frequency() as u32,
        channels: u16::try_from(audio.channels().get()).ok()?,
        bits,
        block_align: 0,
        extradata,
    })
}

/// An entry for `pcm` with `samples` frames in each sample.
pub fn pcm_audio(pcm: &Pcm, samples: u32, delay: i64) -> Audio {
    Audio {
        codec: pcm.fourcc(),
        config: [&pcm.pcm_config()[..], &pcm.channel_layout()].concat(),
        channels: pcm.channels(),
        rate: pcm.rate,
        samples,
        seek_preroll: None,
        delay,
    }
}

fn copied_pcm(track: &TrackEntry) -> Result<Pcm> {
    let audio = track.audio().context("Missing audio settings")?;
    let bits = audio.bit_depth().map_or(0, |bits| bits.get());
    let (float, big_endian) = match track.codec_id() {
        "A_PCM/INT/LIT" => (false, false),
        "A_PCM/INT/BIG" => (false, true),
        "A_PCM/FLOAT/IEEE" => (true, false),
        _ => bail!("Not a PCM track"),
    };
    ensure!(
        if float {
            matches!(bits, 32 | 64)
        } else {
            matches!(bits, 16 | 24 | 32)
        },
        "PCM depth is decoded instead"
    );
    let channels = u16::try_from(audio.channels().get())?;
    let mask = audio_transcode::default_mask(channels).context("Too many PCM channels")?;
    Ok(Pcm {
        float,
        bits: bits as u8,
        big_endian,
        rate: audio.sampling_frequency() as u32,
        positions: audio_transcode::positions(mask)?,
    })
}

struct FlacInfo {
    config: Vec<u8>,
    channels: u16,
    rate: u32,
    block: u32,
}

/// dfLa's metadata (just STREAMINFO, marked last) from Matroska's
/// CodecPrivate, which starts with `fLaC`.
fn flac_streaminfo(private: &[u8]) -> Result<FlacInfo> {
    let blocks = private
        .strip_prefix(b"fLaC")
        .context("FLAC CodecPrivate lacks its marker")?;
    ensure!(
        blocks.len() >= 38 && blocks[0] & 0x7f == 0 && blocks[1..4] == [0, 0, 34],
        "FLAC CodecPrivate lacks STREAMINFO"
    );
    let info = &blocks[4..38];
    let min_block = u16::from_be_bytes([info[0], info[1]]);
    let max_block = u16::from_be_bytes([info[2], info[3]]);
    // Variable block sizes have no frame grid to place frames on; those
    // are decoded instead, which keeps them sample exact.
    ensure!(
        min_block == max_block && min_block >= 16,
        "FLAC uses variable block sizes"
    );
    let rate = u32::from(info[10]) << 12 | u32::from(info[11]) << 4 | u32::from(info[12]) >> 4;
    let channels = u16::from((info[12] >> 1) & 7) + 1;
    let mut config = vec![0x80, 0, 0, 34];
    config.extend_from_slice(info);
    Ok(FlacInfo {
        config,
        channels,
        rate,
        block: u32::from(max_block),
    })
}

/// The samples in a FLAC frame, from its header.
fn flac_block_size(frame: &[u8]) -> Result<u32> {
    ensure!(
        frame.len() >= 5 && frame[0] == 0xff && frame[1] & 0xfe == 0xf8,
        "Missing FLAC frame sync"
    );
    let code = frame[2] >> 4;
    // The coded frame or sample number: UTF-8 style, one to seven bytes.
    let number = match frame[4].leading_ones() {
        0 => 1,
        n @ 2..=7 => n as usize,
        _ => bail!("Invalid FLAC frame number"),
    };
    let tail = frame.get(4 + number..).context("Truncated FLAC header")?;
    Ok(match code {
        1 => 192,
        2..=5 => 576 << (code - 2),
        6 => u32::from(*tail.first().context("Truncated FLAC header")?) + 1,
        7 => {
            u32::from(u16::from_be_bytes(
                tail.get(..2).context("Truncated FLAC header")?.try_into()?,
            )) + 1
        }
        8..=15 => 256 << (code - 8),
        _ => bail!("Reserved FLAC block size"),
    })
}

/// ALACSpecificConfig, without the atom header some muxers keep.
fn alac_config(private: &[u8]) -> Result<Vec<u8>> {
    let config = match private {
        [_, _, _, _, b'a', b'l', b'a', b'c', _, _, _, _, rest @ ..] => rest,
        rest => rest,
    };
    ensure!(config.len() >= 24, "Invalid ALAC CodecPrivate");
    Ok(config[..24].to_vec())
}

/// Rate, channels, and samples per frame from an MPEG audio Layer III
/// frame header.
fn mp3_header(frame: &[u8]) -> Result<(u32, u16, u32)> {
    let header = u32::from_be_bytes(frame.get(..4).context("Short MP3 frame")?.try_into()?);
    ensure!(header >> 21 == 0x7ff, "Missing MP3 frame sync");
    let version = (header >> 19) & 3;
    ensure!((header >> 17) & 3 == 1, "Not MPEG audio Layer III");
    let rates = match version {
        3 => [44100, 48000, 32000],
        2 => [22050, 24000, 16000],
        0 => [11025, 12000, 8000],
        _ => bail!("Reserved MPEG audio version"),
    };
    let rate = *rates
        .get(((header >> 10) & 3) as usize)
        .context("Reserved MP3 sample rate")?;
    let channels = if (header >> 6) & 3 == 3 { 1 } else { 2 };
    Ok((rate, channels, if version == 3 { 1152 } else { 576 }))
}

/// A decoded track and where its reading stopped.
pub struct Decoded {
    transcoder: Transcoder,
    cursor: Cursor,
    track: u64,
    delay: i64,
    shift: i64,
}

#[derive(Default)]
struct Cursor {
    segment: usize,
    buffered: VecDeque<Packet>,
}

impl Decoded {
    /// Opens the track's decoder. `start` is where its sound starts on the
    /// shifted timeline: the first block's time, after the codec delay
    /// (encoder priming) that precedes it.
    pub fn open(
        parameters: Parameters,
        reader: &mut Reader,
        index: &Index,
        track: u64,
        delay: i64,
        shift: i64,
        start: i64,
    ) -> Result<Self> {
        let mut cursor = Cursor::default();
        let transcoder = Transcoder::open(
            parameters,
            index.nanos(1)?,
            start,
            &mut MkvPackets {
                reader,
                index,
                track,
                delay,
                shift,
                cursor: &mut cursor,
            },
        )?;
        Ok(Self {
            transcoder,
            cursor,
            track,
            delay,
            shift,
        })
    }

    pub fn audio(&self) -> Audio {
        pcm_audio(self.transcoder.pcm(), CHUNK_FRAMES as u32, self.delay)
    }

    /// The decoded audio from `start` to `end` on the shifted timeline in
    /// nanoseconds (to the end of the track when `None`), with the last
    /// sample's duration.
    pub fn segment(
        &mut self,
        reader: &mut Reader,
        index: &Index,
        start: i64,
        end: Option<i64>,
    ) -> Result<(Vec<Sample>, u32)> {
        let rate = self.transcoder.pcm().rate;
        let chunks = self.transcoder.range(
            audio_transcode::ticks(start, rate),
            end.map(|end| audio_transcode::ticks(end, rate)),
            &mut MkvPackets {
                reader,
                index,
                track: self.track,
                delay: self.delay,
                shift: self.shift,
                cursor: &mut self.cursor,
            },
        )?;
        let last = chunks.last().map_or(CHUNK_FRAMES, |chunk| chunk.frames);
        Ok((
            chunks
                .into_iter()
                .map(|chunk| Sample {
                    data: chunk.data,
                    pts: chunk.pts,
                    key: true,
                })
                .collect(),
            u32::try_from(last)?,
        ))
    }
}

/// One Matroska track's packets, read a segment at a time.
struct MkvPackets<'a> {
    reader: &'a mut Reader,
    index: &'a Index,
    track: u64,
    delay: i64,
    shift: i64,
    cursor: &'a mut Cursor,
}

impl Packets for MkvPackets<'_> {
    fn seek(&mut self, ns: i64) -> Result<()> {
        // Muxers interleave audio a little ahead of or behind video, so
        // start a second before the segment holding `ns`.
        let target = ns.saturating_sub(audio_transcode::NS_PER_SECOND);
        let after = self
            .index
            .boundaries
            .partition_point(|cue| cue.time.saturating_add(self.shift) <= target);
        self.cursor.segment = after.saturating_sub(1);
        self.cursor.buffered.clear();
        Ok(())
    }

    fn next(&mut self) -> Result<Option<Packet>> {
        loop {
            if let Some(packet) = self.cursor.buffered.pop_front() {
                return Ok(Some(packet));
            }
            if self.cursor.segment >= self.index.boundaries.len() {
                return Ok(None);
            }
            let (mut blocks, _) = self.index.blocks(self.reader, self.cursor.segment)?;
            self.cursor.segment += 1;
            while let Some(block) = blocks.next()? {
                if block.track != self.track {
                    continue;
                }
                let pts = self
                    .index
                    .nanos(block.timestamp)?
                    .checked_sub(self.delay)
                    .and_then(|time| time.checked_add(self.shift))
                    .context("Audio time overflow")?;
                let discard = blocks.discard_padding(&block)?;
                let frames = blocks.frames(&block)?;
                let last = frames.len() - 1;
                for (number, data) in frames.into_iter().enumerate() {
                    self.cursor.buffered.push_back(Packet {
                        pts: (number == 0).then_some(pts),
                        data,
                        discard: if number == last { discard } else { 0 },
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flac_streaminfo_becomes_dfla_metadata() {
        // FFmpeg 9.1's STREAMINFO for 48 kHz stereo 24-bit, 4608 samples.
        let mut private = b"fLaC\x80\x00\x00\x22".to_vec();
        let info = [
            0x12, 0x00, 0x12, 0x00, 0x00, 0x00, 0x0e, 0x00, 0x2c, 0x1f, 0x0b, 0xb8, 0x03, 0x70,
            0x00, 0x2b, 0xf2, 0x00,
        ];
        private.extend_from_slice(&info);
        private.extend_from_slice(&[0xaa; 16]);
        let flac = flac_streaminfo(&private).unwrap();
        assert_eq!((flac.rate, flac.channels, flac.block), (48000, 2, 4608));
        assert_eq!(&flac.config[..4], [0x80, 0, 0, 34]);
        assert_eq!(&flac.config[4..], &private[8..]);
        // A later PADDING block is left out; a variable block size is refused.
        let mut more = private.clone();
        more[4] = 0;
        more.extend_from_slice(&[0x81, 0, 0, 4, 0, 0, 0, 0]);
        assert_eq!(flac_streaminfo(&more).unwrap().config, flac.config);
        let mut variable = private.clone();
        variable[9] = 0x10;
        assert!(flac_streaminfo(&variable).is_err());
        assert!(flac_streaminfo(&private[4..]).is_err());
    }

    #[test]
    fn flac_frame_headers_give_their_block_size() {
        // Fixed block size 4608 (code 5), frame number 0.
        assert_eq!(
            flac_block_size(&[0xff, 0xf8, 0x59, 0x08, 0x00, 0x00]).unwrap(),
            4608
        );
        // 16-bit explicit size 1000 after a two-byte frame number.
        assert_eq!(
            flac_block_size(&[0xff, 0xf8, 0x79, 0x08, 0xc2, 0x80, 0x03, 0xe7, 0]).unwrap(),
            1000
        );
        // 8-bit explicit size, and the 256 << n codes.
        assert_eq!(
            flac_block_size(&[0xff, 0xf8, 0x69, 0x08, 0x01, 0x0f, 0]).unwrap(),
            16
        );
        assert_eq!(
            flac_block_size(&[0xff, 0xf8, 0xc9, 0x08, 0x01]).unwrap(),
            4096
        );
        assert!(flac_block_size(&[0xff, 0xf8, 0x09, 0x08, 0x01]).is_err());
        assert!(flac_block_size(&[0xff, 0x00, 0xc9, 0x08, 0x01]).is_err());
    }

    #[test]
    fn mp3_headers_set_the_mp3_sample_entry() {
        // MPEG-1 Layer III, 256 kbps, 48 kHz, joint stereo.
        assert_eq!(
            mp3_header(&[0xff, 0xfb, 0xe4, 0x44]).unwrap(),
            (48000, 2, 1152)
        );
        // MPEG-2 Layer III, 24 kHz, mono.
        assert_eq!(
            mp3_header(&[0xff, 0xf3, 0x84, 0xc4]).unwrap(),
            (24000, 1, 576)
        );
        // Layer II goes to the decoder.
        assert!(mp3_header(&[0xff, 0xfd, 0xe4, 0x44]).is_err());
    }

    #[test]
    fn alac_config_drops_the_atom_header() {
        let config: Vec<u8> = (0..24).collect();
        assert_eq!(alac_config(&config).unwrap(), config);
        let atom = [&36u32.to_be_bytes()[..], b"alac", &[0; 4], &config].concat();
        assert_eq!(alac_config(&atom).unwrap(), config);
        assert!(alac_config(&config[..20]).is_err());
    }

    #[test]
    fn copied_frames_report_their_samples() {
        let pcm = Pcm {
            float: false,
            bits: 24,
            big_endian: false,
            rate: 48000,
            positions: vec![0, 1, 2, 3, 8, 9],
        };
        let audio = pcm_audio(&pcm, 1024, 0);
        assert_eq!(audio.codec, *b"ipcm");
        assert_eq!(audio.config, [1, 24, 1, 0, 0, 1, 2, 3, 8, 9]);
        assert_eq!(frame_samples(&audio, &[0; 18 * 100]).unwrap(), Some(100));
        assert!(frame_samples(&audio, &[0; 17]).is_err());
        let flac = Audio {
            codec: *b"fLaC",
            config: Vec::new(),
            channels: 2,
            rate: 48000,
            samples: 4608,
            seek_preroll: None,
            delay: 0,
        };
        assert_eq!(
            frame_samples(&flac, &[0xff, 0xf8, 0x69, 0x08, 0x01, 0x63]).unwrap(),
            Some(100)
        );
    }
}
