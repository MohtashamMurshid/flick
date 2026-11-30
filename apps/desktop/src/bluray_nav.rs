//! A libbluray worker owns a Blu-ray and runs its HDMV navigation, as
//! VLC's Blu-ray module does: First Play, the Top Menu, titles, pop-up
//! menus, and their buttons. BD-J (Java) menus are out of scope: libbluray
//! runs them only with its Java classes and a Java runtime, which VLC for
//! macOS uses when one is installed. libmpv reads the BDAV transport
//! stream libbluray produces through a custom protocol, in segments.
//!
//! Each new playlist, seek, and non-seamless clip connection starts a new
//! segment, and so a new libmpv demuxer. Fed as one continuous stream,
//! libmpv's transport stream demuxer sees the timestamps of the next clip
//! jump back to the start of the previous one; see `docs/VALIDATION.md`
//! for the run that compared the two. A natural boundary (the end of a
//! title, a still, or a non-seamless connection) first drains: libmpv plays
//! what it has to the end and keep-open holds the last picture. A jump the
//! viewer asked for (a button, a menu, a title, a chapter, or a seek)
//! discards what libmpv has not played yet.
//!
//! libbluray's graphics controller draws menus and their buttons through
//! the overlay callback, on this worker's thread, while it reads and
//! while it handles input. `bluray_overlay` keeps those planes.
//!
//! The disc chooses its audio and subtitle streams, by language or by its
//! menus' commands, as stream numbers in the playing clip's stream table.
//! The worker turns them into transport stream PIDs, which libmpv reports
//! as each track's `src-id`, and the player selects those tracks.

use crate::bluray_overlay::{self, Drawing, PaletteEntry, Picture, Planes, Run};
use crate::playback::{MediaStream, StreamOpener};
use anyhow::{Context, Result, anyhow, bail, ensure};
use libloading::Library;
use std::{
    collections::VecDeque,
    ffi::{CString, c_char, c_int, c_uint, c_void},
    io,
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub const PROTOCOL: &str = "flickbd";
const UNIT: usize = 6144; // An aligned unit: 32 source packets of 192 bytes.
const READ: usize = UNIT * 8;
// About 1 MiB ahead of libmpv. Tests read ahead less, so commands reach
// the fixture's short titles before libbluray has read them to the end.
const BUFFER: usize = if cfg!(test) { UNIT * 4 } else { UNIT * 170 };
const TICKS: f64 = 90_000.;

const EVENT_NONE: u32 = 0;
const EVENT_ERROR: u32 = 1;
const EVENT_READ_ERROR: u32 = 2;
const EVENT_ENCRYPTED: u32 = 3;
const EVENT_TITLE: u32 = 5;
const EVENT_PLAYLIST: u32 = 6;
const EVENT_PLAYITEM: u32 = 7;
const EVENT_END_OF_TITLE: u32 = 10;
const EVENT_AUDIO_STREAM: u32 = 11;
const EVENT_PG_TEXTST_STREAM: u32 = 13;
const EVENT_PG_TEXTST: u32 = 17;
const EVENT_PLAYLIST_STOP: u32 = 22;
const EVENT_DISCONTINUITY: u32 = 23;
const EVENT_SEEK: u32 = 24;
const EVENT_STILL_TIME: u32 = 26;
const EVENT_IDLE: u32 = 28;
const EVENT_POPUP: u32 = 29;
const EVENT_MENU: u32 = 30;

const SETTING_AUDIO_LANG: u32 = 16;
const SETTING_PG_LANG: u32 = 17;
const SETTING_MENU_LANG: u32 = 18;

/// `bd_select_stream` stream types.
const AUDIO_STREAM: u32 = 0;
const PG_TEXTST_STREAM: u32 = 1;
/// The events' "no stream" values.
const NO_AUDIO: u32 = 0xff;
const NO_PG: u32 = 0xfff;

pub const TITLE_FIRST_PLAY: u32 = 0xffff;

/// `bd_vk_key_e` from keys.h.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Key {
    Popup = 11,
    Up = 12,
    Down = 13,
    Left = 14,
    Right = 15,
    Enter = 16,
    MouseActivate = 17,
}

// ABI checked against libbluray 1.5.0's bluray.h and overlay.h; see the
// size and offset tests. Fields are read only through libbluray's pointers.
#[repr(C)]
struct DiscInfo {
    bluray_detected: u8,
    disc_name: *const c_char,
    udf_volume_id: *const c_char,
    disc_id: [u8; 20],
    no_menu_support: u8,
    first_play_supported: u8,
    top_menu_supported: u8,
    num_titles: u32,
    titles: *const *const TitleEntry,
    first_play: *const TitleEntry,
    top_menu: *const TitleEntry,
    num_hdmv_titles: u32,
    num_bdj_titles: u32,
    num_unsupported_titles: u32,
    bdj_detected: u8,
    bdj_supported: u8,
    libjvm_detected: u8,
    bdj_handled: u8,
    bdj_org_id: [c_char; 9],
    bdj_disc_id: [c_char; 33],
    video_format: u8,
    frame_rate: u8,
    content_exist_3d: u8,
    initial_output_mode_preference: u8,
    provider_data: [u8; 32],
    aacs_detected: u8,
    libaacs_detected: u8,
    aacs_handled: u8,
    aacs_error_code: c_int,
    aacs_mkbv: c_int,
    bdplus_detected: u8,
    libbdplus_detected: u8,
    bdplus_handled: u8,
    bdplus_gen: u8,
    bdplus_date: u32,
    initial_dynamic_range_type: u8,
}

#[repr(C)]
struct TitleEntry {
    name: *const c_char,
    interactive: u8,
    accessible: u8,
    hidden: u8,
    bdj: u8,
    id_ref: u32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Event {
    event: u32,
    param: u32,
}

#[repr(C)]
struct RawOverlay {
    pts: i64,
    plane: u8,
    cmd: u8,
    palette_update_flag: u8,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    palette: *const PaletteEntry,
    img: *const Run,
}

#[repr(C)]
struct TitleInfo {
    idx: u32,
    playlist: u32,
    duration: u64,
    clip_count: u32,
    angle_count: u8,
    chapter_count: u32,
    mark_count: u32,
    clips: *const u8,
    chapters: *const u8,
    marks: *const c_void,
    mvc_base_view_r_flag: u8,
    sdr_conversion_notification_flag: u8,
}

/// The fields of `BLURAY_TITLE_CHAPTER` that every libbluray since 1.0 has.
/// 1.5.0 appended `chapter_name`, so the array stride depends on the version.
#[repr(C)]
struct Chapter {
    idx: u32,
    start: u64,
    duration: u64,
    offset: u64,
    clip_ref: c_uint,
}

/// The fields of `BLURAY_CLIP_INFO` read here, which have the same offsets
/// in every libbluray since 1.0. 1.5.0 added Dolby Vision streams, so the
/// array stride depends on the version; see [`ClipInfo`].
#[derive(Clone, Copy)]
#[repr(C)]
struct ClipPrefix {
    pkt_count: u32,
    still_mode: u8,
    still_time: u16,
    video_stream_count: u8,
    audio_stream_count: u8,
    pg_stream_count: u8,
    ig_stream_count: u8,
    sec_audio_stream_count: u8,
    sec_video_stream_count: u8,
    video_streams: *const u8,
    audio_streams: *const u8,
    pg_streams: *const u8,
}

/// `BLURAY_CLIP_INFO` of libbluray 1.5.0, for its size.
#[allow(dead_code)] // Read through ClipPrefix; this gives the stride.
#[repr(C)]
struct ClipInfo {
    prefix: ClipPrefix,
    ig_streams: *const u8,
    sec_audio_streams: *const u8,
    sec_video_streams: *const u8,
    dv_streams: *const u8,
    start_time: u64,
    in_time: u64,
    out_time: u64,
    clip_id: [c_char; 6],
}

/// `BLURAY_CLIP_INFO` of libbluray 1.0 to 1.4, without `dv_streams`.
#[allow(dead_code)]
#[repr(C)]
struct ClipInfo10 {
    prefix: ClipPrefix,
    ig_streams: *const u8,
    sec_audio_streams: *const u8,
    sec_video_streams: *const u8,
    start_time: u64,
    in_time: u64,
    out_time: u64,
    clip_id: [c_char; 6],
}

/// The size of libbluray 1.0 to 1.4's `BLURAY_STREAM_INFO`, which ends
/// after `subpath_id`.
const STREAM_INFO_10: usize = 12;

/// `BLURAY_STREAM_INFO` of libbluray 1.5.0. The PID is at the same offset
/// in every version.
#[allow(dead_code)]
#[derive(Clone, Copy)]
#[repr(C)]
struct StreamInfo {
    coding_type: u8,
    format: u8,
    rate: u8,
    char_code: u8,
    lang: [u8; 4],
    pid: u16,
    aspect: u8,
    subpath_id: u8,
    dynamic_range_type: u8,
    color_space: u8,
    cr_flag: u8,
    hdr_plus_flag: u8,
}

type Handle = *mut c_void;
type OverlayProc = unsafe extern "C" fn(*mut c_void, *const RawOverlay);

macro_rules! api {
    ($($name:ident: $ty:ty),* $(,)?) => {
        struct Api {
            $($name: $ty,)*
            chapter_stride: usize,
            clip_stride: usize,
            stream_stride: usize,
            version: (c_int, c_int, c_int),
            path: PathBuf,
            _library: Library,
        }

        impl Api {
            fn bind(library: Library, path: &Path) -> Result<Self> {
                let mut api = Self {
                    $($name: {
                        // SAFETY: names and signatures are from bluray.h.
                        unsafe { *library.get(concat!("bd_", stringify!($name), "\0").as_bytes())? }
                    },)*
                    chapter_stride: 0,
                    clip_stride: 0,
                    stream_stride: 0,
                    version: (0, 0, 0),
                    path: path.to_owned(),
                    _library: library,
                };
                let (mut major, mut minor, mut micro) = (0, 0, 0);
                // SAFETY: bd_get_version only writes the three integers.
                unsafe { (api.get_version)(&mut major, &mut minor, &mut micro) };
                ensure!(major >= 1, "libbluray {major}.{minor}.{micro} is too old");
                api.version = (major, minor, micro);
                // 1.5.0 appended a chapter name, Dolby Vision clip streams,
                // and four bytes of HDR flags to each stream.
                let current = (major, minor) >= (1, 5);
                (api.chapter_stride, api.clip_stride, api.stream_stride) = if current {
                    (
                        size_of::<Chapter>() + size_of::<*const c_char>(),
                        size_of::<ClipInfo>(),
                        size_of::<StreamInfo>(),
                    )
                } else {
                    (size_of::<Chapter>(), size_of::<ClipInfo10>(), STREAM_INFO_10)
                };
                Ok(api)
            }
        }
    };
}

api! {
    get_version: unsafe extern "C" fn(*mut c_int, *mut c_int, *mut c_int),
    open: unsafe extern "C" fn(*const c_char, *const c_char) -> Handle,
    close: unsafe extern "C" fn(Handle),
    get_disc_info: unsafe extern "C" fn(Handle) -> *const DiscInfo,
    set_player_setting_str: unsafe extern "C" fn(Handle, u32, *const c_char) -> c_int,
    register_overlay_proc: unsafe extern "C" fn(Handle, *mut c_void, Option<OverlayProc>),
    play: unsafe extern "C" fn(Handle) -> c_int,
    read_ext: unsafe extern "C" fn(Handle, *mut u8, c_int, *mut Event) -> c_int,
    get_event: unsafe extern "C" fn(Handle, *mut Event) -> c_int,
    read_skip_still: unsafe extern "C" fn(Handle) -> c_int,
    user_input: unsafe extern "C" fn(Handle, i64, u32) -> c_int,
    mouse_select: unsafe extern "C" fn(Handle, i64, u16, u16) -> c_int,
    menu_call: unsafe extern "C" fn(Handle, i64) -> c_int,
    play_title: unsafe extern "C" fn(Handle, c_uint) -> c_int,
    seek_chapter: unsafe extern "C" fn(Handle, c_uint) -> i64,
    seek_time: unsafe extern "C" fn(Handle, u64) -> i64,
    tell_time: unsafe extern "C" fn(Handle) -> u64,
    get_playlist_info: unsafe extern "C" fn(Handle, u32, c_uint) -> *mut TitleInfo,
    free_title_info: unsafe extern "C" fn(*mut TitleInfo),
    select_stream: unsafe extern "C" fn(Handle, u32, u32, u32) -> c_int,
}

impl Api {
    fn load() -> Option<&'static Self> {
        static API: OnceLock<Api> = OnceLock::new();
        if let Some(api) = API.get() {
            return Some(api);
        }
        #[cfg(target_os = "macos")]
        let names: &[&str] = &["libbluray.4.dylib"];
        // MSYS2's libbluray 1.5.0, which the Windows package carries, and
        // the name earlier builds used.
        #[cfg(target_os = "windows")]
        let names: &[&str] = &["libbluray-4.dll", "libbluray-2.dll"];
        // Newer libbluray releases have a newer soname; try each.
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let names: &[&str] = &["libbluray.so.3", "libbluray.so.2", "libbluray.so"];

        let mut candidates = Vec::new();
        for name in names {
            if let Ok(exe) = std::env::current_exe()
                && let Some(directory) = exe.parent()
            {
                #[cfg(target_os = "macos")]
                candidates.push(directory.join("../Frameworks").join(name));
                candidates.push(directory.join(name));
            }
            candidates.push(PathBuf::from(name));
            #[cfg(target_os = "macos")]
            for directory in ["/opt/homebrew/lib", "/usr/local/lib"] {
                candidates.push(Path::new(directory).join(name));
            }
        }

        for path in candidates {
            // SAFETY: candidates are the platform library name and paths
            // relative to the installed binary or Homebrew prefix.
            match unsafe { Library::new(&path) }
                .map_err(anyhow::Error::from)
                .and_then(|library| Self::bind(library, &path))
            {
                Ok(api) => {
                    let _ = API.set(api);
                    return API.get();
                }
                Err(error) => tracing::debug!(?path, %error, "libbluray candidate unavailable"),
            }
        }
        None
    }
}

/// The libbluray Flick uses, if it loads: its version and where it is.
pub fn library() -> Option<(String, PathBuf)> {
    Api::load().map(|api| {
        let (major, minor, micro) = api.version;
        (format!("{major}.{minor}.{micro}"), api.path.clone())
    })
}

#[derive(Debug)]
pub enum OpenError {
    MissingLibrary,
    /// The disc has no HDMV menus Flick can run, such as a BD-J disc.
    NoMenus(String),
    /// AACS or BD+ that libbluray can't decrypt.
    Encrypted(String),
    Disc(anyhow::Error),
}

/// ISO 639-2/T, which Blu-ray menus, audio, and subtitles are chosen by,
/// for Flick's interface language.
pub fn disc_language(code: &str) -> &'static str {
    match code {
        "af" => "afr",
        "am" => "amh",
        "an" => "arg",
        "ar" => "ara",
        "as" => "asm",
        "az" => "aze",
        "be" => "bel",
        "bg" => "bul",
        "bn" => "ben",
        "bs" => "bos",
        "ca" => "cat",
        "co" => "cos",
        "cs" => "ces",
        "cy" => "cym",
        "da" => "dan",
        "de" => "deu",
        "el" => "ell",
        "es" => "spa",
        "et" => "est",
        "eu" => "eus",
        "fa" => "fas",
        "fi" => "fin",
        "fil" | "tl" => "fil",
        "fr" => "fra",
        "fy" => "fry",
        "ga" => "gle",
        "gl" => "glg",
        "gu" => "guj",
        "he" => "heb",
        "hi" => "hin",
        "hr" => "hrv",
        "hu" => "hun",
        "hy" => "hye",
        "id" => "ind",
        "is" => "isl",
        "it" => "ita",
        "ja" => "jpn",
        "ka" => "kat",
        "kk" => "kaz",
        "km" => "khm",
        "kn" => "kan",
        "ko" => "kor",
        "ks" => "kas",
        "lt" => "lit",
        "lv" => "lav",
        "mk" => "mkd",
        "ml" => "mal",
        "mr" => "mar",
        "ms" => "msa",
        "nb" => "nob",
        "ne" => "nep",
        "nl" => "nld",
        "nn" => "nno",
        "oc" => "oci",
        "pa" => "pan",
        "pl" => "pol",
        "pt" => "por",
        "ro" => "ron",
        "ru" => "rus",
        "si" => "sin",
        "sk" => "slk",
        "sl" => "slv",
        "sq" => "sqi",
        "sr" => "srp",
        "sv" => "swe",
        "sw" => "swa",
        "ta" => "tam",
        "te" => "tel",
        "th" => "tha",
        "tr" => "tur",
        "ug" => "uig",
        "uk" => "ukr",
        "ur" => "urd",
        "uz" => "uzb",
        "vi" => "vie",
        "wa" => "wln",
        "zh" => "zho",
        _ => "eng",
    }
}

struct Disc {
    api: &'static Api,
    handle: NonNull<c_void>,
}

// SAFETY: the handle is used only by the worker thread that owns the Disc;
// libbluray serializes its own calls with an internal mutex.
unsafe impl Send for Disc {}

impl Disc {
    fn open(path: &Path, language: &str) -> std::result::Result<(Self, Titles), OpenError> {
        let api = Api::load().ok_or(OpenError::MissingLibrary)?;
        let device = CString::new(path.as_os_str().as_encoded_bytes())
            .context("Invalid Blu-ray path")
            .map_err(OpenError::Disc)?;
        // SAFETY: bd_open copies the path and returns null on failure.
        let handle = unsafe { (api.open)(device.as_ptr(), std::ptr::null()) };
        let disc = NonNull::new(handle)
            .map(|handle| Self { api, handle })
            .ok_or_else(|| OpenError::Disc(anyhow!("libbluray could not open the disc")))?;
        // SAFETY: the info belongs to the open disc and lives until bd_close.
        let info = unsafe { (api.get_disc_info)(disc.handle()).as_ref() }
            .ok_or_else(|| OpenError::Disc(anyhow!("libbluray has no disc information")))?;
        if info.bluray_detected == 0 {
            return Err(OpenError::Disc(anyhow!("This is not a Blu-ray")));
        }
        if info.aacs_detected != 0 && info.aacs_handled == 0 {
            let reason = if info.libaacs_detected == 0 {
                "libaacs is not installed".into()
            } else {
                format!("libaacs error {}", info.aacs_error_code)
            };
            return Err(OpenError::Encrypted(format!("AACS: {reason}")));
        }
        if info.bdplus_detected != 0 && info.bdplus_handled == 0 {
            return Err(OpenError::Encrypted("BD+".into()));
        }
        if info.no_menu_support != 0 {
            return Err(OpenError::NoMenus("the disc has no menus".into()));
        }
        if info.bdj_detected != 0 && info.bdj_handled == 0 {
            return Err(OpenError::NoMenus("the disc's menus need BD-J".into()));
        }
        if info.first_play_supported == 0 && info.top_menu_supported == 0 {
            return Err(OpenError::NoMenus(
                "the disc has no First Play or Top Menu".into(),
            ));
        }
        if info.titles.is_null() {
            return Err(OpenError::NoMenus("the disc has no title table".into()));
        }
        // SAFETY: titles holds num_titles + 2 entries: Top Menu, 1…N, First Play.
        let titles = (0..=info.num_titles.min(999) + 1)
            .map(|index| unsafe {
                info.titles
                    .add(index as usize)
                    .read()
                    .as_ref()
                    .map(|title| Title {
                        interactive: title.interactive != 0,
                    })
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>();
        let code = CString::new(disc_language(language)).unwrap_or_default();
        for setting in [SETTING_MENU_LANG, SETTING_AUDIO_LANG, SETTING_PG_LANG] {
            // SAFETY: libbluray copies the language code.
            unsafe { (api.set_player_setting_str)(disc.handle(), setting, code.as_ptr()) };
        }
        Ok((disc, titles.into()))
    }

    fn handle(&self) -> Handle {
        self.handle.as_ptr()
    }

    fn playlist(&self, playlist: u32) -> Playlist {
        // SAFETY: the info is freed below with the library's own function.
        let info = unsafe { (self.api.get_playlist_info)(self.handle(), playlist, 0) };
        let Some(title) = (unsafe { info.as_ref() }) else {
            return Playlist::default();
        };
        let chapters = (0..title.chapter_count.min(999) as usize)
            .map(|index| {
                // SAFETY: chapter_count entries of the version's stride.
                let chapter = unsafe {
                    title
                        .chapters
                        .add(index * self.api.chapter_stride)
                        .cast::<Chapter>()
                        .read_unaligned()
                };
                chapter.start as f64 / TICKS
            })
            .collect();
        let clips = (0..title.clip_count.min(999) as usize)
            .map(|index| {
                // SAFETY: clip_count entries of the version's stride, each
                // starting with the prefix's fields.
                let clip = unsafe {
                    title
                        .clips
                        .add(index * self.api.clip_stride)
                        .cast::<ClipPrefix>()
                        .read_unaligned()
                };
                let stride = self.api.stream_stride;
                // SAFETY: each array holds its count of entries.
                unsafe {
                    ClipStreams {
                        audio: clip_streams(clip.audio_streams, clip.audio_stream_count, stride),
                        pg: clip_streams(clip.pg_streams, clip.pg_stream_count, stride),
                    }
                }
            })
            .collect();
        let playlist = Playlist {
            duration: title.duration as f64 / TICKS,
            chapters,
            clips,
        };
        unsafe { (self.api.free_title_info)(info) };
        playlist
    }

    fn time(&self) -> f64 {
        // SAFETY: the handle is live.
        unsafe { (self.api.tell_time)(self.handle()) as f64 / TICKS }
    }
}

/// The PIDs and languages of `count` `BLURAY_STREAM_INFO` entries `stride`
/// bytes apart.
///
/// # Safety
/// `streams` is null or points to `count` entries of that stride.
unsafe fn clip_streams(streams: *const u8, count: u8, stride: usize) -> Box<[ClipStream]> {
    if streams.is_null() {
        return Box::default();
    }
    (0..usize::from(count))
        .map(|index| {
            // SAFETY: within the entries; the PID and language are at the
            // same offsets in every version.
            let (pid, code) = unsafe {
                let entry = streams.add(index * stride);
                (
                    entry
                        .add(std::mem::offset_of!(StreamInfo, pid))
                        .cast::<u16>()
                        .read_unaligned(),
                    entry
                        .add(std::mem::offset_of!(StreamInfo, lang))
                        .cast::<[u8; 3]>()
                        .read_unaligned(),
                )
            };
            // ISO 639-2, as libmpv reports other files' languages.
            let language = if code.iter().all(u8::is_ascii_alphabetic) {
                code.iter()
                    .map(|&byte| char::from(byte.to_ascii_lowercase()))
                    .collect()
            } else {
                String::new()
            };
            ClipStream { pid, language }
        })
        .collect()
}

impl Drop for Disc {
    fn drop(&mut self) {
        // SAFETY: the worker is the sole owner. bd_close calls the overlay
        // procedure once more, while the shared state is still alive.
        unsafe { (self.api.close)(self.handle()) };
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Title {
    pub interactive: bool,
}

/// Index 0 is the Top Menu, 1…N the titles, and N + 1 First Play.
pub type Titles = Arc<[Title]>;

#[derive(Clone, Debug, Default)]
struct Playlist {
    duration: f64,
    chapters: Arc<[f64]>,
    /// One per play item.
    clips: Arc<[ClipStreams]>,
}

/// A clip's primary audio and PG subtitle streams, in the order of its play
/// item's stream table, which libbluray's stream numbers count from 1.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ClipStreams {
    audio: Box<[ClipStream]>,
    pg: Box<[ClipStream]>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ClipStream {
    pid: u16,
    /// ISO 639-2, or empty when the disc names none.
    language: String,
}

/// The transport stream PIDs of the playing clip's audio and subtitle
/// streams, with their languages. A transport stream names no languages;
/// the disc's playlist does.
pub type Languages = Arc<[(u16, String)]>;

/// The audio and subtitle streams the disc has chosen, by its menus'
/// commands or by language, for the clip playing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Streams {
    /// Counts changes, so the player applies each once.
    pub generation: u64,
    /// libbluray's stream numbers, from 1; 0 when there is none.
    pub audio_number: u32,
    pub subtitle_number: u32,
    pub subtitles_on: bool,
    /// The transport stream PID of the chosen audio stream, if the playing
    /// clip has it.
    pub audio: Option<u16>,
    /// The PID of the subtitle stream to show, or `None` for none.
    pub subtitle: Option<u16>,
}

#[derive(Clone, Debug)]
pub struct Info {
    pub titles: Titles,
    /// 0 is the Top Menu and [`TITLE_FIRST_PLAY`] First Play.
    pub title: u32,
    /// Chapter starts of the playing playlist, in seconds.
    pub chapters: Arc<[f64]>,
    pub duration: f64,
    /// An interactive menu is showing (always-on or pop-up).
    pub menu: bool,
    /// The playing title has a pop-up menu.
    pub popup: bool,
    /// The graphics plane, in disc pixels.
    pub size: (u16, u16),
}

impl Info {
    /// The number of titles a viewer can choose, without the Top Menu and
    /// First Play.
    pub fn title_count(&self) -> u32 {
        self.titles.len().saturating_sub(2) as u32
    }

    /// Whether the title is a menu, whose time isn't shown, as libbluray
    /// asks of interactive titles.
    pub fn interactive(&self) -> bool {
        let index = if self.title == TITLE_FIRST_PLAY {
            self.titles.len().saturating_sub(1)
        } else {
            self.title as usize
        };
        self.title == 0
            || self.title == TITLE_FIRST_PLAY
            || self.titles.get(index).is_none_or(|title| title.interactive)
    }

    /// The chapter at `position`, from 1. A chapter's playback starts at
    /// its entry point, which the clip's EP map stores to 512/90000 s.
    pub fn chapter(&self, position: f64) -> u32 {
        self.chapters
            .iter()
            .take_while(|&&start| start <= position + 0.02)
            .count()
            .max(1) as u32
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Command {
    TopMenu,
    Popup,
    Title(u32),
    /// From 1.
    Chapter(u32),
    Seek(f64),
    SkipStill,
    /// The viewer chose the audio stream with this PID in Flick's menu.
    Audio(u16),
    /// The viewer chose this subtitle stream, by PID, or none.
    Subtitle(Option<u16>),
}

#[derive(Clone, Copy, Debug)]
pub enum ButtonInput {
    Up,
    Down,
    Left,
    Right,
    Activate,
    /// Graphics plane coordinates.
    Hover(u16, u16),
    Click(u16, u16),
}

enum Input {
    Command(Command),
    Button(ButtonInput),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Boundary {
    Reading,
    Still,
    Split,
    End,
}

struct Segment {
    id: u64,
    chunks: VecDeque<Vec<u8>>,
    read_offset: usize,
    buffered: usize,
    cancelled: bool,
    opened: bool,
    boundary: Boundary,
    drained: bool,
    discarded: bool,
    /// A button or key was pressed that may jump.
    pressed: bool,
    /// libbluray has nothing more to play after the end of a title.
    finished: bool,
    still_until: Option<Instant>,
    start_time: f64,
    title: u32,
    playlist: Playlist,
}

#[derive(Default)]
struct State {
    segment: Option<Segment>,
    inputs: VecDeque<Input>,
    closed: bool,
    errors: VecDeque<String>,
    first_error: Option<String>,
    planes: Planes,
    menu: bool,
    popup: bool,
    streams: Streams,
    languages: Languages,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.wake
            .wait(state)
            .unwrap_or_else(|error| error.into_inner())
    }

    fn wait_until<'a>(&self, state: MutexGuard<'a, State>, at: Instant) -> MutexGuard<'a, State> {
        self.wake
            .wait_timeout(state, at.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|error| error.into_inner())
            .0
    }
}

/// Draws libbluray's graphics into the shared planes. It runs inside
/// libbluray calls on the worker thread, which never holds the state lock
/// across them.
unsafe extern "C" fn overlay_proc(handle: *mut c_void, overlay: *const RawOverlay) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the handle is the worker's Shared, alive until after bd_close.
        let shared = unsafe { &*handle.cast::<Shared>() };
        let mut state = shared.lock();
        // SAFETY: libbluray passes a valid overlay, or null when closing.
        let Some(overlay) = (unsafe { overlay.as_ref() }) else {
            state.planes = Planes::default();
            shared.wake.notify_all();
            return;
        };
        let Some(command) = bluray_overlay::Command::from_raw(overlay.cmd) else {
            return;
        };
        // SAFETY: a palette has 256 entries. A drawing's runs fill its
        // width × height; run_count reads no further than that.
        let palette = unsafe { overlay.palette.cast::<[PaletteEntry; 256]>().as_ref() };
        let runs = (command == bluray_overlay::Command::Draw && !overlay.img.is_null())
            .then(|| {
                let count = bluray_overlay::run_count(overlay.w, overlay.h, |index| unsafe {
                    overlay.img.add(index).read()
                })?;
                Some(unsafe { std::slice::from_raw_parts(overlay.img, count) })
            })
            .flatten();
        if state.planes.apply(&Drawing {
            plane: overlay.plane,
            command,
            x: overlay.x,
            y: overlay.y,
            width: overlay.w,
            height: overlay.h,
            palette,
            runs,
        }) {
            shared.wake.notify_all();
        }
    }));
}

pub struct Navigator {
    shared: Arc<Shared>,
    titles: Titles,
}

pub struct Presentation {
    pub info: Info,
    pub picture: Option<Arc<Picture>>,
    pub position: f64,
    pub holding: bool,
    pub terminal: bool,
    pub streams: Streams,
    pub languages: Languages,
}

impl Navigator {
    /// Run on a background executor. Both opening and reading a disc can block.
    pub fn open(path: PathBuf, language: String) -> std::result::Result<Self, OpenError> {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        let (ready, result) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("flick-bluray".into())
            .spawn(move || match Disc::open(&path, &language) {
                Ok((disc, titles)) => {
                    if ready.send(Ok(titles)).is_ok() {
                        Worker::new(disc, worker).run();
                    }
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            })
            .context("Start Blu-ray navigator")
            .map_err(OpenError::Disc)?;
        let titles = result
            .recv()
            .context("Blu-ray navigator stopped during startup")
            .map_err(OpenError::Disc)??;
        Ok(Self { shared, titles })
    }

    pub fn opener(&self) -> Arc<StreamOpener> {
        let shared = self.shared.clone();
        Arc::new(move |url| {
            let id = url
                .strip_prefix("flickbd://")
                .and_then(|id| id.parse::<u64>().ok());
            let mut state = shared.lock();
            let segment = state
                .segment
                .as_mut()
                .filter(|s| Some(s.id) == id && !s.opened)
                .ok_or_else(|| io::Error::other("Blu-ray segment is no longer available"))?;
            segment.opened = true;
            Ok(Box::new(Stream {
                shared: shared.clone(),
                id: segment.id,
            }))
        })
    }

    pub fn segment(&self) -> Option<u64> {
        self.shared
            .lock()
            .segment
            .as_ref()
            .map(|segment| segment.id)
    }

    pub fn initial_error(&self) -> Option<String> {
        self.shared.lock().first_error.take()
    }

    pub fn error(&self) -> Option<String> {
        self.shared.lock().errors.pop_front()
    }

    #[cfg(test)]
    pub fn titles(&self) -> Titles {
        self.titles.clone()
    }

    #[cfg(test)]
    pub fn streams(&self) -> Streams {
        self.shared.lock().streams
    }

    /// What to show for `segment` after libmpv has played `elapsed`
    /// seconds of it. `drained` is true once libmpv reached its end.
    pub fn present(&self, id: u64, elapsed: f64, drained: bool) -> Option<Presentation> {
        let mut state = self.shared.lock();
        let picture = state.planes.picture();
        let (menu, popup, streams) = (state.menu, state.popup, state.streams);
        let languages = state.languages.clone();
        let segment = state.segment.as_mut().filter(|s| s.id == id)?;
        if drained && !segment.drained {
            segment.drained = true;
            self.shared.wake.notify_all();
        }
        let info = Info {
            titles: self.titles.clone(),
            title: segment.title,
            chapters: segment.playlist.chapters.clone(),
            duration: segment.playlist.duration,
            menu,
            popup,
            size: picture
                .as_ref()
                .map_or((1920, 1080), |picture| picture.size),
        };
        Some(Presentation {
            info,
            picture,
            position: segment.start_time + elapsed.max(0.),
            holding: segment.boundary == Boundary::Still,
            terminal: segment.boundary == Boundary::End && segment.finished,
            streams,
            languages,
        })
    }

    pub fn command(&self, command: Command) {
        self.push(Input::Command(command));
    }

    pub fn button(&self, input: ButtonInput) {
        self.push(Input::Button(input));
    }

    fn push(&self, input: Input) {
        let mut state = self.shared.lock();
        // Pointer motion coalesces: only the latest position matters.
        if matches!(input, Input::Button(ButtonInput::Hover(..)))
            && matches!(
                state.inputs.back(),
                Some(Input::Button(ButtonInput::Hover(..)))
            )
        {
            state.inputs.pop_back();
        }
        if state.inputs.len() < 64 {
            state.inputs.push_back(input);
            self.shared.wake.notify_all();
        }
    }
}

impl Drop for Navigator {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.wake.notify_all();
    }
}

struct Stream {
    shared: Arc<Shared>,
    id: u64,
}

impl MediaStream for Stream {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let mut state = self.shared.lock();
        loop {
            if state.closed {
                return Ok(0);
            }
            let Some(segment) = state.segment.as_mut().filter(|s| s.id == self.id) else {
                return Ok(0);
            };
            if segment.cancelled {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Blu-ray stream cancelled",
                ));
            }
            let mut read = 0;
            while read < output.len() {
                let Some(chunk) = segment.chunks.front() else {
                    break;
                };
                let n = (chunk.len() - segment.read_offset).min(output.len() - read);
                output[read..read + n]
                    .copy_from_slice(&chunk[segment.read_offset..segment.read_offset + n]);
                read += n;
                segment.read_offset += n;
                segment.buffered -= n;
                if segment.read_offset == chunk.len() {
                    segment.chunks.pop_front();
                    segment.read_offset = 0;
                }
            }
            if read > 0 || segment.boundary != Boundary::Reading || output.is_empty() {
                self.shared.wake.notify_all();
                return Ok(read);
            }
            state = self.shared.wait(state);
        }
    }

    fn seek(&mut self, _: u64) -> io::Result<u64> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    fn size(&self) -> Option<u64> {
        None
    }

    fn canceller(&self) -> Arc<dyn Fn() + Send + Sync> {
        let shared = self.shared.clone();
        let id = self.id;
        Arc::new(move || {
            if let Some(segment) = shared
                .lock()
                .segment
                .as_mut()
                .filter(|segment| segment.id == id)
            {
                segment.cancelled = true;
            }
            shared.wake.notify_all();
        })
    }
}

struct Worker {
    // Dropped first: bd_close calls the overlay procedure with `shared`.
    disc: Disc,
    shared: Arc<Shared>,
    title: u32,
    playlist: Playlist,
    /// The play item reading, from 0, which indexes `playlist.clips`.
    playitem: usize,
    /// libbluray's primary audio and PG stream numbers, from 1.
    audio: u32,
    subtitle: u32,
    subtitles_on: bool,
    discontinuity: bool,
    /// Events that input raised while reading was paused.
    pending: VecDeque<Event>,
}

impl Worker {
    fn new(disc: Disc, shared: Arc<Shared>) -> Self {
        // SAFETY: the Shared outlives the disc; see the field order.
        unsafe {
            (disc.api.register_overlay_proc)(
                disc.handle(),
                Arc::as_ptr(&shared).cast_mut().cast(),
                Some(overlay_proc),
            );
        }
        Self {
            disc,
            shared,
            title: TITLE_FIRST_PLAY,
            playlist: Playlist::default(),
            playitem: 0,
            audio: NO_AUDIO,
            subtitle: NO_PG,
            subtitles_on: false,
            discontinuity: true,
            pending: VecDeque::new(),
        }
    }

    /// Applies a stream selection event. Returns false for other events.
    fn stream_event(&mut self, event: Event) -> bool {
        match event.event {
            EVENT_AUDIO_STREAM => self.audio = event.param,
            EVENT_PG_TEXTST_STREAM => self.subtitle = event.param,
            EVENT_PG_TEXTST => self.subtitles_on = event.param != 0,
            _ => return false,
        }
        self.publish_streams();
        true
    }

    /// Publishes the chosen streams as PIDs of the playing clip.
    fn publish_streams(&self) {
        let clip = self.playlist.clips.get(self.playitem);
        let pid = |streams: Option<&[ClipStream]>, number: u32| {
            let index = usize::try_from(number).ok()?.checked_sub(1)?;
            streams?.get(index).map(|stream| stream.pid)
        };
        let languages: Languages = clip
            .iter()
            .flat_map(|clip| clip.audio.iter().chain(&clip.pg))
            .filter(|stream| !stream.language.is_empty())
            .map(|stream| (stream.pid, stream.language.clone()))
            .collect();
        let audio = pid(clip.map(|clip| &*clip.audio), self.audio);
        let subtitle = self
            .subtitles_on
            .then(|| pid(clip.map(|clip| &*clip.pg), self.subtitle))
            .flatten();
        let mut state = self.shared.lock();
        if state.languages != languages {
            state.languages = languages;
        }
        let streams = Streams {
            generation: state.streams.generation,
            audio_number: if self.audio == NO_AUDIO {
                0
            } else {
                self.audio
            },
            subtitle_number: if self.subtitle == NO_PG {
                0
            } else {
                self.subtitle
            },
            subtitles_on: self.subtitles_on,
            audio,
            subtitle,
        };
        if streams != state.streams {
            tracing::debug!(?streams, "Blu-ray streams");
            state.streams = Streams {
                generation: streams.generation + 1,
                ..streams
            };
            self.shared.wake.notify_all();
        }
    }

    /// Tells libbluray the stream the viewer chose in Flick's menu, so the
    /// disc's commands see it. A disc can forbid the change.
    fn select_stream(&mut self, command: Command) {
        let clip = self.playlist.clips.get(self.playitem);
        let number = |streams: Option<&[ClipStream]>, pid: u16| {
            streams?
                .iter()
                .position(|stream| stream.pid == pid)
                .and_then(|index| u32::try_from(index + 1).ok())
        };
        let (kind, number, enable) = match command {
            Command::Audio(pid) => {
                let Some(number) = number(clip.map(|clip| &*clip.audio), pid) else {
                    return;
                };
                (AUDIO_STREAM, number, 1)
            }
            Command::Subtitle(Some(pid)) => {
                let Some(number) = number(clip.map(|clip| &*clip.pg), pid) else {
                    return;
                };
                (PG_TEXTST_STREAM, number, 1)
            }
            // Off, keeping the stream number.
            Command::Subtitle(None) => (PG_TEXTST_STREAM, self.subtitle & NO_PG, 0),
            _ => return,
        };
        // SAFETY: the disc is live and used only on this thread. Older
        // releases declare it void, so the status is only logged.
        let status =
            unsafe { (self.disc.api.select_stream)(self.disc.handle(), kind, number, enable) };
        tracing::debug!(kind, number, enable, status, "Blu-ray stream chosen");
    }

    fn run(mut self) {
        if let Err(error) = self.read_disc() {
            let mut state = self.shared.lock();
            if let Some(segment) = &mut state.segment {
                segment.boundary = Boundary::End;
                segment.finished = true;
                state.errors.push_back(format!("{error:#}"));
            } else {
                state.first_error = Some(format!("{error:#}"));
            }
            self.shared.wake.notify_all();
        }
    }

    fn read_disc(&mut self) -> Result<()> {
        let api = self.disc.api;
        let handle = self.disc.handle();
        // SAFETY: the disc is live and used only on this thread.
        ensure!(
            unsafe { (api.play)(handle) } == 1,
            "libbluray could not start the disc's First Play title"
        );
        let mut buffer = vec![0u8; READ];
        let mut idle = 0u32;
        while self.await_space() {
            while let Some(event) = self.pending.pop_front() {
                self.event(event)?;
            }
            let start = self.disc.time();
            let mut event = Event::default();
            // SAFETY: the buffer has READ bytes; libbluray fills the event.
            let read =
                unsafe { (api.read_ext)(handle, buffer.as_mut_ptr(), READ as c_int, &mut event) };
            let mut events = 0;
            while event.event != EVENT_NONE {
                events += 1;
                if !self.event(event)? {
                    break;
                }
                // SAFETY: as above.
                if unsafe { (api.get_event)(handle, &mut event) } == 0 {
                    break;
                }
            }
            ensure!(read >= 0, "libbluray could not read the disc");
            if read > 0 {
                idle = 0;
                self.write(&buffer[..read as usize], start);
            } else if events == 0 {
                idle += 1;
                self.idle(idle);
            }
        }
        Ok(())
    }

    /// Handles one event. Returns false to stop reading further events,
    /// because input changed what libbluray is doing.
    fn event(&mut self, event: Event) -> Result<bool> {
        tracing::debug!(event = event.event, param = event.param, "libbluray event");
        match event.event {
            EVENT_ERROR => bail!("libbluray could not run the disc's menus"),
            EVENT_ENCRYPTED => {
                bail!(crate::i18n::tr(
                    "This Blu-ray is encrypted. Flick plays encrypted discs only when libaacs and a key for the disc are installed."
                ))
            }
            EVENT_READ_ERROR => tracing::warn!("libbluray could not read part of the disc"),
            EVENT_TITLE => self.title = event.param,
            EVENT_PLAYLIST => {
                self.playlist = self.disc.playlist(event.param);
                self.playitem = 0;
                self.publish_streams();
                self.discontinuity = true;
            }
            EVENT_PLAYITEM => {
                self.playitem = event.param as usize;
                self.publish_streams();
            }
            EVENT_AUDIO_STREAM | EVENT_PG_TEXTST_STREAM | EVENT_PG_TEXTST => {
                self.stream_event(event);
            }
            EVENT_SEEK | EVENT_DISCONTINUITY | EVENT_PLAYLIST_STOP => self.discontinuity = true,
            EVENT_END_OF_TITLE => {
                self.drain(Boundary::End, None);
                self.discontinuity = true;
            }
            EVENT_STILL_TIME => {
                let seconds = event.param;
                if self.drain(Boundary::Still, Some(seconds)) {
                    // SAFETY: the disc is live and used only on this thread.
                    unsafe { (self.disc.api.read_skip_still)(self.disc.handle()) };
                    self.discontinuity = true;
                }
                return Ok(false);
            }
            EVENT_MENU => self.shared.lock().menu = event.param != 0,
            EVENT_POPUP => self.shared.lock().popup = event.param != 0,
            EVENT_IDLE => thread::sleep(Duration::from_millis(40)),
            _ => {}
        }
        Ok(true)
    }

    /// Nothing to read: libbluray waits for input, or the disc has ended.
    fn idle(&mut self, count: u32) {
        let shared = self.shared.clone();
        let mut state = shared.lock();
        if count >= 10
            && let Some(segment) = state
                .segment
                .as_mut()
                .filter(|s| s.boundary == Boundary::End && s.drained && !s.finished)
        {
            segment.finished = true;
            shared.wake.notify_all();
        }
        if state.inputs.is_empty() && !state.closed {
            drop(shared.wait_until(state, Instant::now() + Duration::from_millis(40)));
        }
    }

    fn write(&mut self, data: &[u8], start: f64) {
        if self.discontinuity {
            let must_drain = self
                .shared
                .lock()
                .segment
                .as_ref()
                .is_some_and(|s| s.boundary == Boundary::Reading && !s.discarded && !s.pressed);
            if must_drain {
                self.drain(Boundary::Split, None);
            }
        }
        let mut state = self.shared.lock();
        if state.closed {
            return;
        }
        if self.discontinuity || state.segment.is_none() {
            tracing::debug!(title = self.title, start, "Blu-ray segment");
            static NEXT_SEGMENT: AtomicU64 = AtomicU64::new(1);
            state.segment = Some(Segment {
                id: NEXT_SEGMENT.fetch_add(1, Ordering::Relaxed),
                chunks: VecDeque::new(),
                read_offset: 0,
                buffered: 0,
                cancelled: false,
                opened: false,
                boundary: Boundary::Reading,
                drained: false,
                discarded: false,
                pressed: false,
                finished: false,
                still_until: None,
                start_time: start,
                title: self.title,
                playlist: self.playlist.clone(),
            });
            self.discontinuity = false;
        }
        let segment = state.segment.as_mut().expect("segment");
        segment.pressed = false;
        segment.buffered += data.len();
        segment.chunks.push_back(data.to_vec());
        self.shared.wake.notify_all();
    }

    /// Handles input, and waits while libmpv has a buffer's worth to read.
    fn await_space(&mut self) -> bool {
        let shared = self.shared.clone();
        let mut state = shared.lock();
        while !state.closed {
            if let Some(input) = state.inputs.pop_front() {
                drop(state);
                self.input(input);
                state = shared.lock();
            } else if self.discontinuity
                || state.segment.as_ref().is_none_or(|s| {
                    s.buffered < BUFFER
                        || s.boundary != Boundary::Reading
                        || s.cancelled
                        || s.pressed
                })
            {
                // After a discontinuity, data goes to a new segment, or
                // waits in `write` for this one to drain. A pressed
                // button's commands run as libbluray reads.
                return !state.segment.as_ref().is_some_and(|s| s.cancelled);
            } else {
                state = shared.wait(state);
            }
        }
        false
    }

    /// Ends the segment and waits until libmpv has played it out. Input
    /// keeps working meanwhile. Returns whether to go on to what follows
    /// the boundary; false if input interrupted it, so libbluray is asked
    /// what to do next.
    fn drain(&mut self, boundary: Boundary, still: Option<u32>) -> bool {
        let shared = self.shared.clone();
        let mut state = shared.lock();
        let Some(segment) = &mut state.segment else {
            return true;
        };
        if segment.discarded {
            return true;
        }
        if segment.boundary != boundary {
            segment.boundary = boundary;
            segment.still_until = None;
        }
        shared.wake.notify_all();
        loop {
            if state.closed || state.segment.as_ref().is_some_and(|s| s.cancelled) {
                return false;
            }
            if let Some(input) = state.inputs.pop_front() {
                drop(state);
                self.input(input);
                state = shared.lock();
                // A press, jump, or skipped still: libbluray decides what
                // happens next. Moving between buttons keeps holding.
                if state
                    .segment
                    .as_ref()
                    .is_none_or(|s| s.discarded || s.pressed || s.boundary != boundary)
                {
                    return false;
                }
                continue;
            }
            let segment = state.segment.as_mut().expect("segment");
            if !segment.drained {
                state = shared.wait(state);
                continue;
            }
            match still {
                None => return true,
                // An infinite still holds until the viewer acts.
                Some(0) => state = shared.wait(state),
                Some(seconds) => {
                    let at = *segment.still_until.get_or_insert_with(|| {
                        Instant::now() + Duration::from_secs(u64::from(seconds.min(300)))
                    });
                    if Instant::now() >= at {
                        return true;
                    }
                    state = shared.wait_until(state, at);
                }
            }
        }
    }

    fn input(&mut self, input: Input) {
        let api = self.disc.api;
        let handle = self.disc.handle();
        let result = match input {
            Input::Button(input) => {
                // SAFETY: the disc is live and used only on this thread.
                let (status, activates) = unsafe {
                    match input {
                        ButtonInput::Up => ((api.user_input)(handle, -1, Key::Up as u32), false),
                        ButtonInput::Down => {
                            ((api.user_input)(handle, -1, Key::Down as u32), false)
                        }
                        ButtonInput::Left => {
                            ((api.user_input)(handle, -1, Key::Left as u32), false)
                        }
                        ButtonInput::Right => {
                            ((api.user_input)(handle, -1, Key::Right as u32), false)
                        }
                        ButtonInput::Activate => {
                            ((api.user_input)(handle, -1, Key::Enter as u32), true)
                        }
                        ButtonInput::Hover(x, y) => ((api.mouse_select)(handle, -1, x, y), false),
                        ButtonInput::Click(x, y) => {
                            // As VLC: select the button under the pointer,
                            // then activate it.
                            (api.mouse_select)(handle, -1, x, y);
                            (
                                (api.user_input)(handle, -1, Key::MouseActivate as u32),
                                true,
                            )
                        }
                    }
                };
                if activates && status >= 0 {
                    if let Some(segment) = &mut self.shared.lock().segment {
                        segment.pressed = true;
                    }
                    // Give the renderer time to show the activated button
                    // before the button's commands replace the menu.
                    thread::sleep(Duration::from_millis(100));
                }
                Ok(())
            }
            Input::Command(command) => {
                // SAFETY: as above.
                let (ok, jumps) = unsafe {
                    match command {
                        // Already there: libbluray refuses the call.
                        Command::TopMenu if self.title == 0 => (true, false),
                        Command::TopMenu => ((api.menu_call)(handle, -1) == 1, true),
                        Command::Popup => {
                            ((api.user_input)(handle, -1, Key::Popup as u32) >= 0, false)
                        }
                        Command::Title(number) => ((api.play_title)(handle, number) == 1, true),
                        Command::Chapter(number) => (
                            (api.seek_chapter)(handle, number.saturating_sub(1)) >= 0,
                            true,
                        ),
                        Command::Seek(time) => (
                            (api.seek_time)(handle, (time.max(0.) * TICKS) as u64) >= 0,
                            true,
                        ),
                        Command::SkipStill => ((api.read_skip_still)(handle) == 1, false),
                        Command::Audio(_) | Command::Subtitle(_) => {
                            self.select_stream(command);
                            (true, false)
                        }
                    }
                };
                if !ok {
                    Err(anyhow!(crate::i18n::tr("The disc doesn't allow this now.")))
                } else {
                    let skips = matches!(command, Command::SkipStill);
                    let mut state = self.shared.lock();
                    if let Some(s) = &mut state.segment {
                        if jumps {
                            s.discarded = true;
                            s.boundary = Boundary::Split;
                            s.chunks.clear();
                            s.buffered = 0;
                            s.read_offset = 0;
                        } else if skips {
                            s.boundary = Boundary::Split;
                        }
                    }
                    self.discontinuity |= jumps || skips;
                    self.shared.wake.notify_all();
                    Ok(())
                }
            }
        };
        self.collect_events();
        if let Err(error) = result {
            let mut state = self.shared.lock();
            if state.errors.len() < 8 {
                state.errors.push_back(format!("{error:#}"));
            }
        }
    }

    /// Input can show or hide a menu, or choose streams, while reading
    /// waits at a boundary. Apply those at once; the rest waits for the
    /// read loop.
    fn collect_events(&mut self) {
        let mut event = Event::default();
        // SAFETY: the disc is live and used only on this thread.
        while unsafe { (self.disc.api.get_event)(self.disc.handle(), &mut event) } != 0 {
            match event.event {
                EVENT_MENU => self.shared.lock().menu = event.param != 0,
                EVENT_POPUP => self.shared.lock().popup = event.param != 0,
                // A playlist or play item still pending changes the table
                // the numbers index; its event publishes them again.
                _ if self.pending.is_empty() && self.stream_event(event) => {}
                _ => self.pending.push_back(event),
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn fixture() -> Result<Navigator> {
        let path = PathBuf::from(
            std::env::var_os("FLICK_TEST_BLURAY")
                .context("Set FLICK_TEST_BLURAY to the generated disc folder or ISO")?,
        );
        Navigator::open(path, "en".into()).map_err(|error| anyhow!("{error:?}"))
    }

    pub(crate) fn wait_segment(disc: &Navigator, previous: Option<u64>) -> Result<u64> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(error) = disc.initial_error().or_else(|| disc.error()) {
                return Err(anyhow!(error));
            }
            if let Some(segment) = disc.segment().filter(|&segment| Some(segment) != previous) {
                return Ok(segment);
            }
            ensure!(
                Instant::now() < deadline,
                "Timed out waiting for a Blu-ray segment"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Reads a segment to its end, as libmpv would, and reports it drained.
    fn play_out(disc: &Navigator, segment: u64) -> Result<Presentation> {
        let mut stream = disc.opener()(&format!("{PROTOCOL}://{segment}"))?;
        let mut bytes = 0;
        let mut block = [0; UNIT];
        loop {
            let read = stream.read(&mut block)?;
            if read == 0 {
                break;
            }
            bytes += read;
        }
        ensure!(bytes % 192 == 0, "{bytes} bytes are not whole BDAV packets");
        disc.present(segment, 1., true)
            .context("The segment was replaced")
    }

    /// Polls until the shown picture satisfies `wants`.
    fn wait_picture(
        disc: &Navigator,
        segment: u64,
        wants: impl Fn(&Presentation, Option<&Picture>) -> bool,
    ) -> Result<Presentation> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(error) = disc.error() {
                return Err(anyhow!(error));
            }
            let presentation = disc
                .present(segment, 1., false)
                .context("The segment was replaced")?;
            if wants(&presentation, presentation.picture.as_deref()) {
                return Ok(presentation);
            }
            ensure!(
                Instant::now() < deadline,
                "Timed out waiting for the menu picture"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The fixture's button outlines: grey when normal, yellow when
    /// selected, green when activated.
    fn outline(picture: Option<&Picture>, x: u16, y: u16) -> &'static str {
        let Some([b, g, r, a]) = picture.map(|picture| picture.pixel(x + 3, y + 3)) else {
            return "none";
        };
        match (r, g, b, a) {
            (_, _, _, 0) => "none",
            (240.., 185..=220, ..=60, 255) => "yellow",
            (..=90, 220.., 130..=180, 255) => "green",
            (130..=170, 145..=175, 160..=190, 255) => "grey",
            _ => "other",
        }
    }

    fn menu(picture: Option<&Picture>) -> [&'static str; 3] {
        [200, 740, 1280].map(|x| outline(picture, x, 620))
    }

    #[test]
    #[ignore = "requires libbluray and FLICK_TEST_BLURAY"]
    fn real_bluray_navigator_runs_hdmv_menus_titles_and_chapters() -> Result<()> {
        let disc = fixture()?;
        assert_eq!(disc.titles().len(), 4, "Top Menu, two titles, First Play");

        // First Play jumps to the Top Menu: three buttons, Play selected.
        let menu_segment = wait_segment(&disc, None).context("segment 1")?;
        let held = play_out(&disc, menu_segment)?;
        assert_eq!(held.info.title, 0);
        let shown = wait_picture(&disc, menu_segment, |p, picture| {
            p.info.menu && menu(picture) == ["yellow", "grey", "grey"]
        })
        .context("first menu")?;
        assert!(shown.holding, "the menu holds as an infinite still");
        assert_eq!(shown.picture.as_ref().unwrap().size, (1920, 1080));

        // Right selects Chapter 2. Return activates it: title 1, chapter 2.
        disc.button(ButtonInput::Right);
        wait_picture(&disc, menu_segment, |_, picture| {
            menu(picture) == ["grey", "yellow", "grey"]
        })
        .context("right to chapter 2")?;
        disc.button(ButtonInput::Activate);
        let chapter = wait_segment(&disc, Some(menu_segment)).context("segment 2")?;
        let title = disc.present(chapter, 0., false).context("title 1")?;
        assert_eq!(title.info.title, 1);
        assert_eq!(&*title.info.chapters, &[0., 2.]);
        assert!((title.info.duration - 4.).abs() < 0.01);
        assert!(
            (title.position - 2.).abs() < 0.05,
            "chapter 2 starts at 2 s, not {}",
            title.position
        );
        assert_eq!(title.info.chapter(title.position), 2);
        assert!(!title.info.interactive());

        // At the end of the title the disc returns to its Top Menu.
        play_out(&disc, chapter)?;
        let menu_segment = wait_segment(&disc, Some(chapter)).context("segment 3")?;
        play_out(&disc, menu_segment)?;
        wait_picture(&disc, menu_segment, |p, picture| {
            p.info.title == 0 && menu(picture) == ["yellow", "grey", "grey"]
        })
        .context("menu after title")?;

        // Play: title 1 from its start, with a pop-up menu.
        disc.button(ButtonInput::Activate);
        let play = wait_segment(&disc, Some(menu_segment)).context("segment 4")?;
        wait_picture(&disc, play, |p, picture| p.info.popup && picture.is_none())
            .context("title 1 pop-up available")?;
        let started = disc.present(play, 0., false).context("title 1")?;
        assert_eq!((started.info.title, started.position), (1, 0.));
        disc.command(Command::Popup);
        wait_picture(&disc, play, |p, picture| {
            p.info.menu
                && outline(picture, 120, 860) == "yellow"
                && outline(picture, 520, 860) == "grey"
        })
        .context("pop-up shown")?;
        disc.button(ButtonInput::Right);
        wait_picture(&disc, play, |_, picture| {
            outline(picture, 120, 860) == "grey" && outline(picture, 520, 860) == "yellow"
        })
        .context("pop-up right")?;
        disc.button(ButtonInput::Activate);
        let extras = wait_segment(&disc, Some(play)).context("segment 5")?;
        assert_eq!(disc.present(extras, 0., false).unwrap().info.title, 2);

        // Commands: Top Menu, a title, and a chapter.
        disc.command(Command::TopMenu);
        let menu_segment = wait_segment(&disc, Some(extras)).context("segment 6")?;
        assert_eq!(disc.present(menu_segment, 0., false).unwrap().info.title, 0);
        disc.command(Command::Title(1));
        let title = wait_segment(&disc, Some(menu_segment)).context("segment 7")?;
        assert_eq!(disc.present(title, 0., false).unwrap().info.title, 1);
        disc.command(Command::Chapter(2));
        let chapter = wait_segment(&disc, Some(title)).context("segment 8")?;
        let at = disc.present(chapter, 0., false).unwrap();
        assert_eq!((at.info.title, at.info.chapter(at.position)), (1, 2));

        // The mouse: hover over Extras on the menu, then click it.
        disc.command(Command::TopMenu);
        let menu_segment = wait_segment(&disc, Some(chapter)).context("segment 9")?;
        play_out(&disc, menu_segment)?;
        wait_picture(&disc, menu_segment, |_, picture| {
            menu(picture) == ["yellow", "grey", "grey"]
        })
        .context("mouse menu")?;
        disc.button(ButtonInput::Hover(1500, 700));
        wait_picture(&disc, menu_segment, |_, picture| {
            menu(picture) == ["grey", "grey", "yellow"]
        })
        .context("mouse hover")?;
        disc.button(ButtonInput::Click(1500, 700));
        let extras = wait_segment(&disc, Some(menu_segment)).context("segment 10")?;
        assert_eq!(disc.present(extras, 0., false).unwrap().info.title, 2);
        println!(
            "Blu-ray backend: Top Menu with three buttons; Right and Return play title 1 from chapter 2; \
             the pop-up menu's Extras; Top Menu, title, and chapter commands; the mouse"
        );
        Ok(())
    }

    fn wait_streams(disc: &Navigator, wants: impl Fn(&Streams) -> bool) -> Result<Streams> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(error) = disc.error() {
                return Err(anyhow!(error));
            }
            let streams = disc.streams();
            if wants(&streams) {
                return Ok(streams);
            }
            ensure!(
                Instant::now() < deadline,
                "Timed out waiting for the disc's streams: {streams:?}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[ignore = "requires libbluray and FLICK_TEST_BLURAY"]
    fn real_bluray_navigator_follows_the_menus_stream_commands() -> Result<()> {
        let disc = fixture()?;
        let menu_segment = wait_segment(&disc, None).context("menu")?;
        play_out(&disc, menu_segment)?;
        wait_picture(&disc, menu_segment, |_, picture| {
            menu(picture) == ["yellow", "grey", "grey"]
        })
        .context("menu shown")?;
        // English audio; the English subtitles stay off, since libbluray
        // doesn't show subtitles in the audio's language.
        let streams = wait_streams(&disc, |streams| streams.audio_number == 1)?;
        assert_eq!(streams.audio, Some(0x1100));
        assert!(!streams.subtitles_on && streams.subtitle.is_none());

        // Down to Audio 2: its SetStream chooses audio stream 2 and the
        // menu stays.
        disc.button(ButtonInput::Down);
        wait_picture(&disc, menu_segment, |_, picture| {
            outline(picture, 200, 830) == "yellow"
        })
        .context("Audio 2 selected")?;
        disc.button(ButtonInput::Activate);
        let streams = wait_streams(&disc, |streams| streams.audio_number == 2)?;
        assert_eq!(streams.audio, Some(0x1101), "the menu clip's second PID");
        assert_eq!(
            disc.segment(),
            Some(menu_segment),
            "Audio 2 stays on the menu"
        );

        // Right to Subtitles: they turn on, and title 1 plays with audio 2.
        disc.button(ButtonInput::Right);
        wait_picture(&disc, menu_segment, |_, picture| {
            outline(picture, 740, 830) == "yellow"
        })
        .context("Subtitles selected")?;
        disc.button(ButtonInput::Activate);
        let title = wait_segment(&disc, Some(menu_segment)).context("title 1")?;
        assert_eq!(disc.present(title, 0., false).unwrap().info.title, 1);
        let streams = wait_streams(&disc, |streams| streams.subtitle.is_some())?;
        assert_eq!(
            (streams.subtitle_number, streams.subtitle, streams.audio),
            (1, Some(0x1200), Some(0x1101))
        );

        // Choices in Flick's menu reach libbluray, which reports them back.
        disc.command(Command::Audio(0x1100));
        let streams = wait_streams(&disc, |streams| streams.audio_number == 1)?;
        assert_eq!(streams.audio, Some(0x1100));
        disc.command(Command::Subtitle(None));
        let streams = wait_streams(&disc, |streams| !streams.subtitles_on)?;
        assert_eq!((streams.subtitle_number, streams.subtitle), (1, None));
        disc.command(Command::Subtitle(Some(0x1200)));
        wait_streams(&disc, |streams| streams.subtitle == Some(0x1200))?;
        println!(
            "Blu-ray streams: English by default; Audio 2 chose PID 0x1101 on the menu; \
             Subtitles turned on PID 0x1200 for title 1; Flick's choices went back to libbluray"
        );
        Ok(())
    }

    #[test]
    fn libbluray_abi_matches_its_1_5_headers() {
        use std::mem::offset_of;
        assert_eq!(size_of::<DiscInfo>(), 200);
        assert_eq!(offset_of!(DiscInfo, num_titles), 48);
        assert_eq!(offset_of!(DiscInfo, titles), 56);
        assert_eq!(offset_of!(DiscInfo, bdj_detected), 92);
        assert_eq!(offset_of!(DiscInfo, bdj_handled), 95);
        assert_eq!(offset_of!(DiscInfo, video_format), 138);
        assert_eq!(offset_of!(DiscInfo, aacs_detected), 174);
        assert_eq!(offset_of!(DiscInfo, aacs_error_code), 180);
        assert_eq!(offset_of!(DiscInfo, bdplus_detected), 188);
        assert_eq!(offset_of!(DiscInfo, bdplus_date), 192);
        assert_eq!(offset_of!(DiscInfo, initial_dynamic_range_type), 196);
        assert_eq!(size_of::<TitleEntry>(), 16);
        assert_eq!(offset_of!(TitleEntry, interactive), 8);
        assert_eq!(offset_of!(TitleEntry, id_ref), 12);
        assert_eq!(size_of::<Event>(), 8);
        assert_eq!(size_of::<RawOverlay>(), 40);
        assert_eq!(offset_of!(RawOverlay, x), 12);
        assert_eq!(offset_of!(RawOverlay, h), 18);
        assert_eq!(offset_of!(RawOverlay, palette), 24);
        assert_eq!(offset_of!(RawOverlay, img), 32);
        assert_eq!(size_of::<PaletteEntry>(), 4);
        assert_eq!(size_of::<Run>(), 4);
        assert_eq!(size_of::<TitleInfo>(), 64);
        assert_eq!(offset_of!(TitleInfo, chapter_count), 24);
        assert_eq!(offset_of!(TitleInfo, chapters), 40);
        assert_eq!(offset_of!(Chapter, start), 8);
        assert_eq!(offset_of!(Chapter, clip_ref), 32);
        // 1.5.0 appends an 8-byte chapter name pointer: 48-byte entries.
        assert_eq!(size_of::<Chapter>() + size_of::<*const c_char>(), 48);
        // Clips and streams, as a C probe printed them from the 1.5.0 and
        // 1.4.1 headers.
        assert_eq!(offset_of!(TitleInfo, clips), 32);
        assert_eq!(offset_of!(ClipPrefix, audio_stream_count), 9);
        assert_eq!(offset_of!(ClipPrefix, pg_stream_count), 10);
        assert_eq!(offset_of!(ClipPrefix, video_streams), 16);
        assert_eq!(offset_of!(ClipPrefix, audio_streams), 24);
        assert_eq!(offset_of!(ClipPrefix, pg_streams), 32);
        assert_eq!(size_of::<ClipInfo>(), 104);
        assert_eq!(size_of::<ClipInfo10>(), 96);
        assert_eq!(size_of::<StreamInfo>(), 16);
        assert_eq!(STREAM_INFO_10, 12);
        assert_eq!(offset_of!(StreamInfo, pid), 8);
    }

    #[test]
    fn reads_streams_at_each_versions_stride() {
        use std::mem::offset_of;
        // Two streams of each layout: English on 0x1100, and 0x1101 with
        // an unset language.
        for stride in [size_of::<StreamInfo>(), STREAM_INFO_10] {
            let mut bytes = vec![0u8; stride * 2];
            for (index, (pid, language)) in [(0x1100u16, *b"ENG\0"), (0x1101, [0xff; 4])]
                .into_iter()
                .enumerate()
            {
                let at = index * stride + offset_of!(StreamInfo, pid);
                bytes[at..at + 2].copy_from_slice(&pid.to_ne_bytes());
                let at = index * stride + offset_of!(StreamInfo, lang);
                bytes[at..at + 4].copy_from_slice(&language);
            }
            // SAFETY: two entries of the stride.
            let streams = unsafe { clip_streams(bytes.as_ptr(), 2, stride) };
            let streams = streams
                .iter()
                .map(|stream| (stream.pid, stream.language.as_str()))
                .collect::<Vec<_>>();
            assert_eq!(streams, [(0x1100, "eng"), (0x1101, "")]);
        }
        assert!(unsafe { clip_streams(std::ptr::null(), 2, 16) }.is_empty());
        assert_eq!(offset_of!(StreamInfo, lang), 4);
    }

    #[test]
    fn maps_interface_languages_to_disc_languages() {
        assert_eq!(disc_language("en"), "eng");
        assert_eq!(disc_language("de"), "deu");
        assert_eq!(disc_language("fil"), "fil");
        assert_eq!(disc_language("tl"), "fil");
        assert_eq!(disc_language("zh"), "zho");
        assert_eq!(disc_language("an"), "arg");
        assert_eq!(disc_language("co"), "cos");
        assert_eq!(disc_language("ks"), "kas");
        assert_eq!(disc_language("wa"), "wln");
        assert_eq!(disc_language("xx"), "eng");
    }

    #[test]
    fn titles_menus_and_chapters_by_position() {
        let titles: Titles = vec![
            Title { interactive: true },
            Title::default(),
            Title { interactive: true },
            Title::default(),
        ]
        .into();
        let mut info = Info {
            titles,
            title: 1,
            chapters: vec![0., 2.].into(),
            duration: 4.,
            menu: false,
            popup: false,
            size: (1920, 1080),
        };
        assert_eq!(info.title_count(), 2);
        assert!(!info.interactive());
        assert_eq!(info.chapter(0.), 1);
        assert_eq!(info.chapter(1.9), 1);
        assert_eq!(info.chapter(2.), 2);
        info.title = 2;
        assert!(info.interactive(), "an interactive title is a menu");
        info.title = 0;
        assert!(info.interactive(), "the Top Menu");
        info.title = TITLE_FIRST_PLAY;
        assert!(info.interactive());
    }
}
