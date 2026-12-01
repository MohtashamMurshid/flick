//! A minimal runtime binding to FFmpeg's decoders. Flick ships libavcodec
//! and libavutil beside libmpv, which links them, and loads them the way it
//! loads libmpv: at runtime, from the same places, so a missing library
//! only turns the feature off. Only the API the audio transcoder and the
//! software video decoder use is bound, against FFmpeg 9 (libavcodec 63,
//! libavutil 61); other major versions change the structures and are
//! refused.

// Only macOS plays through it; elsewhere it is built for its tests.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use anyhow::{Context, Result, anyhow, bail, ensure};
use libloading::Library;
use std::ffi::{CString, OsString, c_char, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;

pub const AVCODEC_MAJOR: u32 = 63;
pub const AVUTIL_MAJOR: u32 = 61;

/// Field offsets in FFmpeg 9's public structures, which change only with a
/// major version. `real_offsets_match_the_headers` checks them.
mod offset {
    pub const CODEC_ID: usize = 20;
    pub const PAR_CODEC_TYPE: usize = 0;
    pub const PAR_CODEC_ID: usize = 4;
    pub const PAR_EXTRADATA: usize = 16;
    pub const PAR_EXTRADATA_SIZE: usize = 24;
    pub const PAR_BITS_PER_CODED_SAMPLE: usize = 56;
    pub const PAR_CH_LAYOUT: usize = 128;
    pub const PAR_SAMPLE_RATE: usize = 152;
    pub const PAR_BLOCK_ALIGN: usize = 156;
    pub const FRAME_EXTENDED_DATA: usize = 96;
    pub const FRAME_NB_SAMPLES: usize = 112;
    pub const FRAME_FORMAT: usize = 116;
    pub const FRAME_PTS: usize = 136;
    pub const FRAME_SAMPLE_RATE: usize = 180;
    pub const FRAME_CH_LAYOUT: usize = 384;
    pub const PACKET_PTS: usize = 8;
    pub const PACKET_DATA: usize = 24;
    pub const PACKET_SIZE: usize = 32;
    pub const FRAME_DATA: usize = 0;
    pub const FRAME_LINESIZE: usize = 64;
    pub const FRAME_WIDTH: usize = 104;
    pub const FRAME_HEIGHT: usize = 108;
    pub const FRAME_FLAGS: usize = 276;
    pub const CONTEXT_THREAD_COUNT: usize = 656;
}

const AVMEDIA_TYPE_VIDEO: c_int = 0;
const AVMEDIA_TYPE_AUDIO: c_int = 1;
const AV_FRAME_FLAG_INTERLACED: c_int = 1 << 3;
const AV_CHANNEL_ORDER_NATIVE: c_int = 1;
const AV_NOPTS_VALUE: i64 = i64::MIN;
const AV_INPUT_BUFFER_PADDING_SIZE: usize = 64;
const AVERROR_EAGAIN: c_int = -libc::EAGAIN;
const AVERROR_EOF: c_int = -0x2046_4f45; // FFERRTAG('E', 'O', 'F', ' ')
const AVERROR_INVALIDDATA: c_int = -0x4144_4e49; // FFERRTAG('I', 'N', 'D', 'A')

/// `AVChannelLayout`.
#[repr(C)]
struct ChannelLayout {
    order: c_int,
    nb_channels: c_int,
    mask: u64,
    opaque: *mut c_void,
}

/// The major version of an FFmpeg library from its `*_version()` value.
pub fn major(version: u32) -> u32 {
    version >> 16
}

/// Refuses libraries built for another FFmpeg ABI.
pub fn check_versions(avcodec: u32, avutil: u32) -> Result<()> {
    ensure!(
        major(avcodec) == AVCODEC_MAJOR && major(avutil) == AVUTIL_MAJOR,
        "Needs libavcodec {AVCODEC_MAJOR} and libavutil {AVUTIL_MAJOR}, found {}.{}.{} and {}.{}.{}",
        major(avcodec),
        (avcodec >> 8) & 0xff,
        avcodec & 0xff,
        major(avutil),
        (avutil >> 8) & 0xff,
        avutil & 0xff,
    );
    Ok(())
}

type FindDecoder = unsafe extern "C" fn(*const c_char) -> *const c_void;
type AllocContext = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type FreePointer = unsafe extern "C" fn(*mut *mut c_void);
type Alloc = unsafe extern "C" fn() -> *mut c_void;
type ToContext = unsafe extern "C" fn(*mut c_void, *const c_void) -> c_int;
type Open = unsafe extern "C" fn(*mut c_void, *const c_void, *mut *mut c_void) -> c_int;
type Exchange = unsafe extern "C" fn(*mut c_void, *const c_void) -> c_int;
type Receive = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type Unref = unsafe extern "C" fn(*mut c_void);
type NewPacket = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type Mallocz = unsafe extern "C" fn(usize) -> *mut c_void;
type DefaultLayout = unsafe extern "C" fn(*mut ChannelLayout, c_int);
type Version = unsafe extern "C" fn() -> c_uint;

struct Api {
    find_decoder: FindDecoder,
    alloc_context: AllocContext,
    free_context: FreePointer,
    parameters_alloc: Alloc,
    parameters_free: FreePointer,
    parameters_to_context: ToContext,
    open: Open,
    send_packet: Exchange,
    receive_frame: Receive,
    packet_alloc: Alloc,
    packet_free: FreePointer,
    new_packet: NewPacket,
    packet_unref: Unref,
    frame_alloc: Alloc,
    frame_free: FreePointer,
    frame_unref: Unref,
    flush_buffers: Unref,
    mallocz: Mallocz,
    default_layout: DefaultLayout,
    // Keeps the functions above loaded for the life of the process.
    _library: Library,
}

// SAFETY: the API is a table of thread-safe C functions; each decoder
// context is used by one thread at a time.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

fn library_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "libavcodec.63.dylib"
    } else if cfg!(windows) {
        "avcodec-63.dll"
    } else {
        "libavcodec.so.63"
    }
}

/// Where to look for libavcodec: beside the libmpv Flick uses first, so
/// both share one copy, then where Flick looks for libmpv.
fn candidates() -> Vec<OsString> {
    let name = library_name();
    let mut directories = Vec::new();
    if let Some(path) = std::env::var_os("FLICK_MPV_LIBRARY").map(PathBuf::from)
        && let Some(directory) = path.parent()
    {
        directories.push(directory.to_owned());
    }
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        if cfg!(target_os = "macos") {
            directories.push(directory.join("../Frameworks"));
        }
        directories.push(directory.to_owned());
    }
    let mut candidates: Vec<OsString> = directories
        .into_iter()
        .map(|directory| directory.join(name).into_os_string())
        .collect();
    candidates.push(name.into());
    if cfg!(target_os = "macos") {
        for directory in ["/opt/homebrew/lib", "/usr/local/lib"] {
            candidates.push(PathBuf::from(directory).join(name).into_os_string());
        }
    }
    candidates
}

fn load() -> Result<Api> {
    let mut errors = Vec::new();
    for candidate in candidates() {
        // SAFETY: loading libavcodec runs only its initializers.
        match unsafe { Library::new(&candidate) } {
            Ok(library) => return bind(library),
            Err(error) => errors.push(format!("{}: {error}", candidate.to_string_lossy())),
        }
    }
    Err(anyhow!("Could not load libavcodec: {}", errors.join("; ")))
}

fn bind(library: Library) -> Result<Api> {
    // libavutil comes through libavcodec's handle, which searches its
    // dependencies too, so both are the copies libavcodec was built with.
    macro_rules! symbol {
        ($type:ty, $name:literal) => {{
            // SAFETY: the type matches FFmpeg 9's prototype for the symbol.
            let symbol = unsafe { library.get::<$type>(concat!($name, "\0").as_bytes()) }
                .with_context(|| concat!("libavcodec lacks ", $name))?;
            *symbol
        }};
    }
    let avcodec_version = symbol!(Version, "avcodec_version");
    let avutil_version = symbol!(Version, "avutil_version");
    // SAFETY: both return a constant.
    check_versions(unsafe { avcodec_version() }, unsafe { avutil_version() })?;
    Ok(Api {
        find_decoder: symbol!(FindDecoder, "avcodec_find_decoder_by_name"),
        alloc_context: symbol!(AllocContext, "avcodec_alloc_context3"),
        free_context: symbol!(FreePointer, "avcodec_free_context"),
        parameters_alloc: symbol!(Alloc, "avcodec_parameters_alloc"),
        parameters_free: symbol!(FreePointer, "avcodec_parameters_free"),
        parameters_to_context: symbol!(ToContext, "avcodec_parameters_to_context"),
        open: symbol!(Open, "avcodec_open2"),
        send_packet: symbol!(Exchange, "avcodec_send_packet"),
        receive_frame: symbol!(Receive, "avcodec_receive_frame"),
        packet_alloc: symbol!(Alloc, "av_packet_alloc"),
        packet_free: symbol!(FreePointer, "av_packet_free"),
        new_packet: symbol!(NewPacket, "av_new_packet"),
        packet_unref: symbol!(Unref, "av_packet_unref"),
        frame_alloc: symbol!(Alloc, "av_frame_alloc"),
        frame_free: symbol!(FreePointer, "av_frame_free"),
        frame_unref: symbol!(Unref, "av_frame_unref"),
        flush_buffers: symbol!(Unref, "avcodec_flush_buffers"),
        mallocz: symbol!(Mallocz, "av_mallocz"),
        default_layout: symbol!(DefaultLayout, "av_channel_layout_default"),
        _library: library,
    })
}

fn api() -> Result<&'static Api> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| {
        load().map_err(|error| {
            tracing::info!(%error, "FFmpeg audio decoding is unavailable");
            format!("{error:#}")
        })
    })
    .as_ref()
    .map_err(|error| anyhow!("{error}"))
}

/// What a decoder needs to start: the container's codec parameters.
#[derive(Clone, Debug, Default)]
pub struct Parameters {
    /// libavcodec's decoder name, such as `dca` or `truehd`.
    pub decoder: &'static str,
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
    pub block_align: u32,
    pub extradata: Vec<u8>,
}

/// `AVSampleFormat`, for the formats decoders output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleFormat {
    U8,
    S16,
    S32,
    F32,
    F64,
    S64,
}

impl SampleFormat {
    /// The format and whether it is planar.
    fn from_raw(raw: c_int) -> Option<(Self, bool)> {
        let format = match raw % 5 {
            0 => Self::U8,
            1 => Self::S16,
            2 => Self::S32,
            3 => Self::F32,
            _ => Self::F64,
        };
        match raw {
            0..=4 => Some((format, false)),
            5..=9 => Some((format, true)),
            10 => Some((Self::S64, false)),
            11 => Some((Self::S64, true)),
            _ => None,
        }
    }

    pub fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::S16 => 2,
            Self::S32 | Self::F32 => 4,
            Self::F64 | Self::S64 => 8,
        }
    }
}

/// A decoded frame, borrowed from the decoder until the next call.
pub struct Frame<'a> {
    pub samples: usize,
    pub format: SampleFormat,
    pub planar: bool,
    pub channels: usize,
    /// The channel mask, when the decoder reports channels by position.
    pub mask: Option<u64>,
    pub rate: u32,
    pub pts: Option<i64>,
    /// One plane per channel when planar, else one interleaved plane.
    pub planes: Vec<&'a [u8]>,
}

/// 8-bit planar YUV, the layouts FFmpeg's MPEG-2 and H.264 decoders give
/// for broadcast and DVD video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// Chroma at half the width and half the height.
    Yuv420,
    /// Chroma at half the width and the full height (MPEG-2 4:2:2).
    Yuv422,
}

impl PixelFormat {
    /// The format and whether it is full range (FFmpeg's `yuvj` formats).
    fn from_raw(raw: c_int) -> Option<(Self, bool)> {
        match raw {
            0 => Some((Self::Yuv420, false)),
            4 => Some((Self::Yuv422, false)),
            12 => Some((Self::Yuv420, true)),
            13 => Some((Self::Yuv422, true)),
            _ => None,
        }
    }

    /// Rows of chroma for `height` rows of luma.
    pub fn chroma_rows(self, height: usize) -> usize {
        match self {
            Self::Yuv420 => height.div_ceil(2),
            Self::Yuv422 => height,
        }
    }
}

/// A decoded picture, borrowed from the decoder until the next call.
pub struct Picture<'a> {
    pub width: usize,
    pub height: usize,
    pub format: PixelFormat,
    pub pts: Option<i64>,
    /// The frame holds two fields.
    pub interlaced: bool,
    /// Y, Cb, and Cr, each with its stride in bytes.
    pub planes: [(&'a [u8], usize); 3],
}

pub struct Decoder {
    api: &'static Api,
    context: *mut c_void,
    packet: *mut c_void,
    frame: *mut c_void,
}

// SAFETY: a decoder's FFmpeg objects are only touched through `&mut self`.
unsafe impl Send for Decoder {}

/// Reads a field at `offset` in an FFmpeg structure.
///
/// # Safety
/// `base` must point to a live structure with a `T` at `offset`.
unsafe fn field<T>(base: *mut c_void, offset: usize) -> *mut T {
    // SAFETY: guaranteed by the caller.
    unsafe { base.cast::<u8>().add(offset).cast() }
}

impl Decoder {
    pub fn new(parameters: &Parameters) -> Result<Self> {
        let rate = c_int::try_from(parameters.rate)?;
        let block_align = c_int::try_from(parameters.block_align)?;
        Self::open(
            parameters.decoder,
            AVMEDIA_TYPE_AUDIO,
            &parameters.extradata,
            1,
            |api, codec_parameters| {
                // SAFETY: `open` passes live codec parameters, whose fields
                // are at these offsets in FFmpeg 9.
                unsafe {
                    *field::<c_int>(codec_parameters, offset::PAR_SAMPLE_RATE) = rate;
                    *field::<c_int>(codec_parameters, offset::PAR_BITS_PER_CODED_SAMPLE) =
                        c_int::from(parameters.bits);
                    *field::<c_int>(codec_parameters, offset::PAR_BLOCK_ALIGN) = block_align;
                    (api.default_layout)(
                        field(codec_parameters, offset::PAR_CH_LAYOUT),
                        c_int::from(parameters.channels),
                    );
                }
            },
        )
    }

    /// A video decoder, `mpeg2video` or `h264`, with the sample entry's
    /// configuration (`avcC`, or MPEG-2's sequence header) as extradata.
    /// It decodes on the caller's thread: 1080i H.264 took 2.5 ms a
    /// picture there, and libavcodec's frame threads cost more CPU in all
    /// for a player decoding a few pictures at a time (23% of a core with
    /// two threads and 32% with its own choice, against 19% with one).
    pub fn video(name: &'static str, extradata: &[u8]) -> Result<Self> {
        Self::open(name, AVMEDIA_TYPE_VIDEO, extradata, 1, |_, _| {})
    }

    /// Opens libavcodec's `name` decoder for `media`, with `extradata`,
    /// after `fill` sets the codec parameters' other fields. A thread count
    /// of 0 lets libavcodec choose.
    fn open(
        name: &'static str,
        media: c_int,
        extradata: &[u8],
        threads: c_int,
        fill: impl FnOnce(&Api, *mut c_void),
    ) -> Result<Self> {
        let api = api()?;
        let decoder_name = CString::new(name)?;
        // SAFETY: FFmpeg calls with live objects; each allocation is checked
        // and owned by the decoder (or freed here on failure).
        unsafe {
            let codec = (api.find_decoder)(decoder_name.as_ptr());
            ensure!(!codec.is_null(), "libavcodec has no {name} decoder");
            let decoder = Self {
                api,
                context: (api.alloc_context)(codec),
                packet: (api.packet_alloc)(),
                frame: (api.frame_alloc)(),
            };
            ensure!(
                !decoder.context.is_null() && !decoder.packet.is_null() && !decoder.frame.is_null(),
                "Out of memory for an FFmpeg decoder"
            );
            let mut codec_parameters = (api.parameters_alloc)();
            ensure!(!codec_parameters.is_null(), "Out of memory for FFmpeg");
            let filled = (|| {
                *field::<c_int>(codec_parameters, offset::PAR_CODEC_TYPE) = media;
                *field::<c_int>(codec_parameters, offset::PAR_CODEC_ID) =
                    *field::<c_int>(codec.cast_mut(), offset::CODEC_ID);
                fill(api, codec_parameters);
                if !extradata.is_empty() {
                    let size = extradata.len();
                    let data = (api.mallocz)(size + AV_INPUT_BUFFER_PADDING_SIZE).cast::<u8>();
                    ensure!(!data.is_null(), "Out of memory for FFmpeg extradata");
                    std::ptr::copy_nonoverlapping(extradata.as_ptr(), data, size);
                    *field::<*mut u8>(codec_parameters, offset::PAR_EXTRADATA) = data;
                    *field::<c_int>(codec_parameters, offset::PAR_EXTRADATA_SIZE) =
                        c_int::try_from(size)?;
                }
                check(
                    (api.parameters_to_context)(decoder.context, codec_parameters),
                    "set up",
                )?;
                Ok::<_, anyhow::Error>(())
            })();
            (api.parameters_free)(&mut codec_parameters);
            filled?;
            *field::<c_int>(decoder.context, offset::CONTEXT_THREAD_COUNT) = threads;
            check(
                (api.open)(decoder.context, codec, std::ptr::null_mut()),
                "open",
            )
            .with_context(|| format!("Could not open the {name} decoder"))?;
            Ok(decoder)
        }
    }

    /// Drops what the decoder holds, for a seek.
    pub fn flush(&mut self) {
        // SAFETY: the context is open and owned by this decoder.
        unsafe { (self.api.flush_buffers)(self.context) }
    }

    /// The next decoded picture from a video decoder, or `None` when it
    /// needs more input (or has drained).
    pub fn receive_picture(&mut self) -> Result<Option<Picture<'_>>> {
        // SAFETY: the frame is the decoder's own; the planes borrow it until
        // the next call through `&mut self`, and FFmpeg's buffers hold
        // `stride × rows` bytes for each plane.
        unsafe {
            (self.api.frame_unref)(self.frame);
            loop {
                match (self.api.receive_frame)(self.context, self.frame) {
                    AVERROR_EAGAIN | AVERROR_EOF => return Ok(None),
                    AVERROR_INVALIDDATA => continue,
                    status => check(status, "decode")?,
                }
                break;
            }
            let frame = self.frame;
            let width = usize::try_from(*field::<c_int>(frame, offset::FRAME_WIDTH))?;
            let height = usize::try_from(*field::<c_int>(frame, offset::FRAME_HEIGHT))?;
            let raw = *field::<c_int>(frame, offset::FRAME_FORMAT);
            // Full-range (`yuvj`) pictures are shown as video range: rare
            // in broadcasts, and only their contrast differs.
            let (format, _full_range) = PixelFormat::from_raw(raw)
                .with_context(|| format!("Unsupported decoded pixel format {raw}"))?;
            ensure!(width > 0 && height > 0, "Decoded an empty picture");
            let flags = *field::<c_int>(frame, offset::FRAME_FLAGS);
            let pts = *field::<i64>(frame, offset::FRAME_PTS);
            let data = &*field::<[*const u8; 8]>(frame, offset::FRAME_DATA);
            let strides = &*field::<[c_int; 8]>(frame, offset::FRAME_LINESIZE);
            let chroma = format.chroma_rows(height);
            let plane = |index: usize, rows: usize| {
                let stride = usize::try_from(strides[index]).context("Negative stride")?;
                ensure!(
                    !data[index].is_null() && stride > 0,
                    "Decoded picture lacks a plane"
                );
                Ok((
                    std::slice::from_raw_parts(data[index], stride * rows),
                    stride,
                ))
            };
            Ok(Some(Picture {
                width,
                height,
                format,
                pts: (pts != AV_NOPTS_VALUE).then_some(pts),
                interlaced: flags & AV_FRAME_FLAG_INTERLACED != 0,
                planes: [plane(0, height)?, plane(1, chroma)?, plane(2, chroma)?],
            }))
        }
    }

    /// Sends one packet; `None` drains the decoder at the end. Damaged
    /// packets are skipped, as players do, and reported as false.
    pub fn send(&mut self, data: Option<&[u8]>, pts: Option<i64>) -> Result<bool> {
        // SAFETY: the packet is the decoder's own, refilled for each call.
        unsafe {
            let packet = match data {
                Some(data) => {
                    check(
                        (self.api.new_packet)(self.packet, c_int::try_from(data.len())?),
                        "allocate a packet",
                    )?;
                    std::ptr::copy_nonoverlapping(
                        data.as_ptr(),
                        *field::<*mut u8>(self.packet, offset::PACKET_DATA),
                        data.len(),
                    );
                    *field::<i64>(self.packet, offset::PACKET_PTS) = pts.unwrap_or(AV_NOPTS_VALUE);
                    debug_assert_eq!(
                        *field::<c_int>(self.packet, offset::PACKET_SIZE) as usize,
                        data.len()
                    );
                    self.packet.cast_const()
                }
                None => std::ptr::null(),
            };
            let status = (self.api.send_packet)(self.context, packet);
            if !packet.is_null() {
                (self.api.packet_unref)(self.packet);
            }
            match status {
                AVERROR_INVALIDDATA => Ok(false),
                // Drained already, or a frame waits: neither loses data
                // because the caller receives every frame after each send.
                AVERROR_EOF | AVERROR_EAGAIN => Ok(true),
                status => check(status, "decode").map(|()| true),
            }
        }
    }

    /// The next decoded frame, or `None` when the decoder needs more input
    /// (or has drained).
    pub fn receive(&mut self) -> Result<Option<Frame<'_>>> {
        // SAFETY: the frame is the decoder's own; the returned planes
        // borrow it until the next call through `&mut self`.
        unsafe {
            (self.api.frame_unref)(self.frame);
            loop {
                match (self.api.receive_frame)(self.context, self.frame) {
                    AVERROR_EAGAIN | AVERROR_EOF => return Ok(None),
                    // A damaged frame: skip it, as with damaged packets.
                    AVERROR_INVALIDDATA => continue,
                    status => check(status, "decode")?,
                }
                break;
            }
            let frame = self.frame;
            let samples = usize::try_from(*field::<c_int>(frame, offset::FRAME_NB_SAMPLES))?;
            let (format, planar) =
                SampleFormat::from_raw(*field::<c_int>(frame, offset::FRAME_FORMAT))
                    .context("Unknown decoded sample format")?;
            let layout = &*field::<ChannelLayout>(frame, offset::FRAME_CH_LAYOUT);
            let channels = usize::try_from(layout.nb_channels)?;
            ensure!(
                (1..=64).contains(&channels),
                "Invalid decoded channel count"
            );
            let rate = u32::try_from(*field::<c_int>(frame, offset::FRAME_SAMPLE_RATE))?;
            let pts = *field::<i64>(frame, offset::FRAME_PTS);
            let data = *field::<*const *const u8>(frame, offset::FRAME_EXTENDED_DATA);
            ensure!(!data.is_null(), "Decoded frame has no data");
            let (count, len) = if planar {
                (channels, samples * format.bytes())
            } else {
                (1, samples * channels * format.bytes())
            };
            let planes = (0..count)
                .map(|plane| {
                    let pointer = *data.add(plane);
                    ensure!(!pointer.is_null(), "Decoded frame lacks a plane");
                    Ok(std::slice::from_raw_parts(pointer, len))
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(Some(Frame {
                samples,
                format,
                planar,
                channels,
                mask: (layout.order == AV_CHANNEL_ORDER_NATIVE).then_some(layout.mask),
                rate,
                pts: (pts != AV_NOPTS_VALUE).then_some(pts),
                planes,
            }))
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: each pointer is owned by this decoder; FFmpeg's free
        // functions accept null and reset the pointer.
        unsafe {
            (self.api.frame_free)(&mut self.frame);
            (self.api.packet_free)(&mut self.packet);
            (self.api.free_context)(&mut self.context);
        }
    }
}

fn check(status: c_int, action: &str) -> Result<()> {
    if status >= 0 {
        return Ok(());
    }
    if status == AVERROR_INVALIDDATA {
        bail!("FFmpeg could not {action}: invalid data");
    }
    bail!("FFmpeg could not {action}: error {status}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_must_match_the_bound_abi() {
        let version = |major: u32, minor: u32, micro: u32| major << 16 | minor << 8 | micro;
        assert!(check_versions(version(63, 1, 102), version(61, 1, 102)).is_ok());
        assert!(check_versions(version(63, 24, 100), version(61, 19, 100)).is_ok());
        let error = check_versions(version(62, 11, 100), version(60, 8, 100)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Needs libavcodec 63 and libavutil 61, found 62.11.100 and 60.8.100"
        );
        assert!(check_versions(version(63, 0, 0), version(62, 0, 0)).is_err());
        assert!(check_versions(version(64, 0, 0), version(61, 0, 0)).is_err());
    }

    #[test]
    fn sample_formats_follow_ffmpeg_numbering() {
        use SampleFormat::*;
        let formats: Vec<_> = (0..12).map(SampleFormat::from_raw).collect();
        assert_eq!(
            formats,
            [
                Some((U8, false)),
                Some((S16, false)),
                Some((S32, false)),
                Some((F32, false)),
                Some((F64, false)),
                Some((U8, true)),
                Some((S16, true)),
                Some((S32, true)),
                Some((F32, true)),
                Some((F64, true)),
                Some((S64, false)),
                Some((S64, true)),
            ]
        );
        assert_eq!(SampleFormat::from_raw(12), None);
        assert_eq!(SampleFormat::from_raw(-1), None);
    }

    #[test]
    fn libavcodec_is_looked_for_beside_libmpv_first() {
        let candidates = candidates();
        assert!(
            candidates
                .iter()
                .all(|candidate| candidate.to_string_lossy().ends_with(library_name()))
        );
        assert!(candidates.contains(&OsString::from(library_name())));
    }

    /// Compiles a C program against FFmpeg's headers and compares each
    /// offset the binding uses, then loads the real libraries.
    #[test]
    #[ignore = "needs FFmpeg 9 headers (FFMPEG_INCLUDE or /opt/homebrew/include), a C compiler, and libavcodec"]
    fn real_offsets_match_the_headers() {
        let include = std::env::var("FFMPEG_INCLUDE").unwrap_or("/opt/homebrew/include".into());
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("offsets.c");
        std::fs::write(
            &source,
            r#"#include <stddef.h>
#include <stdio.h>
#include <libavcodec/avcodec.h>
#define P(s, f) printf("%zu\n", offsetof(s, f))
int main(void) {
    P(AVCodec, id);
    P(AVCodecParameters, codec_type); P(AVCodecParameters, codec_id);
    P(AVCodecParameters, extradata); P(AVCodecParameters, extradata_size);
    P(AVCodecParameters, bits_per_coded_sample); P(AVCodecParameters, ch_layout);
    P(AVCodecParameters, sample_rate); P(AVCodecParameters, block_align);
    P(AVFrame, extended_data); P(AVFrame, nb_samples); P(AVFrame, format);
    P(AVFrame, pts); P(AVFrame, sample_rate); P(AVFrame, ch_layout);
    P(AVPacket, pts); P(AVPacket, data); P(AVPacket, size);
    P(AVChannelLayout, order); P(AVChannelLayout, nb_channels); P(AVChannelLayout, u);
    printf("%zu\n", sizeof(AVChannelLayout));
    printf("%d\n%d\n%d\n%d\n", AVERROR(EAGAIN), AVERROR_EOF, AVERROR_INVALIDDATA, AV_INPUT_BUFFER_PADDING_SIZE);
    printf("%d\n%d\n", LIBAVCODEC_VERSION_MAJOR, LIBAVUTIL_VERSION_MAJOR);
    P(AVFrame, data); P(AVFrame, linesize); P(AVFrame, width); P(AVFrame, height);
    P(AVFrame, flags); P(AVCodecContext, thread_count);
    printf("%d\n%d\n", AVMEDIA_TYPE_VIDEO, AV_FRAME_FLAG_INTERLACED);
    printf("%d\n%d\n%d\n%d\n", AV_PIX_FMT_YUV420P, AV_PIX_FMT_YUV422P, AV_PIX_FMT_YUVJ420P, AV_PIX_FMT_YUVJ422P);
    return 0;
}
"#,
        )
        .unwrap();
        let binary = folder.path().join("offsets");
        let built = std::process::Command::new("cc")
            .arg(format!("-I{include}"))
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let output = std::process::Command::new(&binary).output().unwrap();
        let values: Vec<i64> = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|line| line.parse().unwrap())
            .collect();
        let expected = [
            offset::CODEC_ID,
            offset::PAR_CODEC_TYPE,
            offset::PAR_CODEC_ID,
            offset::PAR_EXTRADATA,
            offset::PAR_EXTRADATA_SIZE,
            offset::PAR_BITS_PER_CODED_SAMPLE,
            offset::PAR_CH_LAYOUT,
            offset::PAR_SAMPLE_RATE,
            offset::PAR_BLOCK_ALIGN,
            offset::FRAME_EXTENDED_DATA,
            offset::FRAME_NB_SAMPLES,
            offset::FRAME_FORMAT,
            offset::FRAME_PTS,
            offset::FRAME_SAMPLE_RATE,
            offset::FRAME_CH_LAYOUT,
            offset::PACKET_PTS,
            offset::PACKET_DATA,
            offset::PACKET_SIZE,
            std::mem::offset_of!(ChannelLayout, order),
            std::mem::offset_of!(ChannelLayout, nb_channels),
            std::mem::offset_of!(ChannelLayout, mask),
            std::mem::size_of::<ChannelLayout>(),
        ]
        .map(|value| value as i64)
        .into_iter()
        .chain([
            i64::from(AVERROR_EAGAIN),
            i64::from(AVERROR_EOF),
            i64::from(AVERROR_INVALIDDATA),
            AV_INPUT_BUFFER_PADDING_SIZE as i64,
            i64::from(AVCODEC_MAJOR),
            i64::from(AVUTIL_MAJOR),
        ])
        .chain(
            [
                offset::FRAME_DATA,
                offset::FRAME_LINESIZE,
                offset::FRAME_WIDTH,
                offset::FRAME_HEIGHT,
                offset::FRAME_FLAGS,
                offset::CONTEXT_THREAD_COUNT,
            ]
            .map(|value| value as i64),
        )
        .chain([
            i64::from(AVMEDIA_TYPE_VIDEO),
            i64::from(AV_FRAME_FLAG_INTERLACED),
        ])
        .chain([0, 4, 12, 13])
        .collect::<Vec<_>>();
        assert_eq!(values, expected);
        for raw in [0, 4, 12, 13] {
            assert!(PixelFormat::from_raw(raw).is_some(), "{raw}");
        }
        api().unwrap();
    }
}
