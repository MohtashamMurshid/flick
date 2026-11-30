//! A libdvdnav worker owns the disc and runs its virtual machine. libmpv
//! reads bounded, non-seekable MPEG-PS segments through a custom protocol.
//! Each VM hop or non-seamless timestamp change starts a new demuxer, so
//! packets and delayed frames from a previous title or menu cannot leak
//! across a jump. In the fixture, a continuous feed jumped from 8.508 to
//! 0.533 seconds and mpv reported an invalid timestamp and A/V desync.
//! A natural boundary drains first. At WAIT and STILL an EOF
//! drains even a one-frame VOB and mpv's keep-open holds the last picture.
//! A still's timer starts after that drain. The next segment starts only
//! when the VM produces more video, so the menu remains visible during WAIT.
//!
//! PCI and subpicture display updates are queued against the VOBU clock.
//! Button commands use the PCI associated with the displayed picture, even
//! if libmpv has read ahead. SPU packets are decoded alongside the byte feed.
//!
//! The disc's commands choose its audio and subpicture streams. libdvdnav
//! reports physical stream numbers: audio stream n is MPEG-PS substream
//! 0x80 + n (AC-3; 0x88 DTS, 0xa0 LPCM), which libmpv reports as the
//! track's `src-id`, and subpicture stream n is substream 0x20 + n, which
//! Flick decodes itself. A stream chosen in Flick's menu goes back to
//! libdvdnav, which maps it to the disc's logical stream number.

use crate::dvd_spu::{self, Highlight, Picture, Rect};
use crate::playback::{MediaStream, StreamOpener};
use anyhow::{Context, Result, anyhow, ensure};
use libloading::Library;
use std::{
    collections::VecDeque,
    ffi::{CStr, CString, c_char, c_void},
    io,
    path::{Path, PathBuf},
    ptr::{self, NonNull},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub const PROTOCOL: &str = "flickdvd";
const SECTOR: usize = 2048;
const BUFFER_SECTORS: usize = 128;
const TICKS: f64 = 90_000.;
const DVDNAV_BLOCK_OK: i32 = 0;
const DVDNAV_STILL_FRAME: i32 = 2;
const DVDNAV_SPU_STREAM_CHANGE: i32 = 3;
const DVDNAV_AUDIO_STREAM_CHANGE: i32 = 4;
const DVDNAV_VTS_CHANGE: i32 = 5;
const DVDNAV_NAV_PACKET: i32 = 7;
const DVDNAV_STOP: i32 = 8;
const DVDNAV_SPU_CLUT_CHANGE: i32 = 10;
const DVDNAV_HOP_CHANNEL: i32 = 12;
const DVDNAV_WAIT: i32 = 13;
/// `dvdnav_stream_type_t`.
const DVD_SUBTITLE_STREAM: i32 = 0;
const DVD_AUDIO_STREAM: i32 = 1;

// ABI checked against libdvdnav 7.0.0 and libdvdread 7.1.1 headers. Their
// PCI structures are packed. Pass button bitfields back to C unchanged.
#[derive(Clone, Copy)]
#[repr(C, packed)]
struct PciGeneral {
    prefix: [u8; 12],
    start: u32,
    end: u32,
    rest: [u8; 40],
}

#[derive(Clone, Copy)]
#[repr(C, packed)]
struct Button {
    bitfields: [u8; 10],
    command: [u8; 8],
}

#[derive(Clone, Copy)]
#[repr(C, packed)]
struct Pci {
    general: PciGeneral,
    angles: [u32; 9],
    highlight_status: u16,
    highlight_timing_and_groups: [u8; 15],
    button_count: u8,
    highlight_rest: [u8; 4],
    button_colors: [[u32; 2]; 3],
    buttons: [Button; 36],
    reserved: [u8; 189],
}

impl Pci {
    fn buttons(self) -> u8 {
        if self.highlight_status & 3 == 0 {
            return 0;
        }
        (self.button_count & 63).min(36)
    }
}

#[derive(Default)]
#[repr(C)]
struct HighlightArea {
    palette: u32,
    sx: u16,
    sy: u16,
    ex: u16,
    ey: u16,
    pts: u32,
    number: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct StillEvent {
    seconds: i32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct SpuStreamEvent {
    wide: i32,
    letterbox: i32,
    pan_scan: i32,
    logical: i32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct AudioStreamEvent {
    physical: i32,
    logical: i32,
}

#[repr(C, align(8))]
struct Block([u8; SECTOR]);

impl Block {
    fn event<T: Copy>(&self, len: i32) -> Result<T> {
        ensure!(
            usize::try_from(len).ok() == Some(size_of::<T>()),
            "Unexpected libdvdnav event size {len}"
        );
        // SAFETY: all payload types are integers or arrays of integers. The
        // length above is checked against the ABI size before reading.
        Ok(unsafe { self.0.as_ptr().cast::<T>().read_unaligned() })
    }
}

type Handle = *mut c_void;
type Status = i32;
type Simple = unsafe extern "C" fn(Handle) -> Status;
type IntArg = unsafe extern "C" fn(Handle, i32) -> Status;
type IntOut = unsafe extern "C" fn(Handle, *mut i32) -> Status;
type Language = unsafe extern "C" fn(Handle, *mut c_char) -> Status;
type WithPci = unsafe extern "C" fn(Handle, *mut Pci) -> Status;
type WithPoint = unsafe extern "C" fn(Handle, *mut Pci, i32, i32) -> Status;

macro_rules! api {
    (
        $($(#[$attr:meta])* $name:ident: $ty:ty),* $(,)?;
        optional { $($optional:ident: $optional_ty:ty),* $(,)? }
    ) => {
        #[allow(non_snake_case)] // Preserve libdvdnav's exported symbol spelling.
        struct Api {
            $($(#[$attr])* $name: $ty,)*
            $($optional: Option<$optional_ty>,)*
            path: PathBuf,
            _library: Library,
        }

        impl Api {
            fn bind(library: Library, path: &Path) -> Result<Self> {
                Ok(Self {
                    $($(#[$attr])* $name: {
                        // SAFETY: names and signatures are from dvdnav.h.
                        unsafe { *library.get(concat!("dvdnav_", stringify!($name), "\0").as_bytes())? }
                    },)*
                    $($optional: {
                        // SAFETY: as above; older libdvdnav lacks these.
                        unsafe {
                            library
                                .get::<$optional_ty>(concat!("dvdnav_", stringify!($optional), "\0").as_bytes())
                                .ok()
                                .map(|symbol| *symbol)
                        }
                    },)*
                    path: path.to_owned(),
                    _library: library,
                })
            }
        }
    };
}

api! {
    open: unsafe extern "C" fn(*mut Handle, *const c_char) -> Status,
    close: Simple,
    set_readahead_flag: IntArg,
    set_PGC_positioning_flag: IntArg,
    menu_language_select: Language,
    audio_language_select: Language,
    spu_language_select: Language,
    get_next_block: unsafe extern "C" fn(Handle, *mut u8, *mut i32, *mut i32) -> Status,
    still_skip: Simple,
    wait_skip: Simple,
    get_current_nav_pci: unsafe extern "C" fn(Handle) -> *mut Pci,
    get_current_highlight: IntOut,
    get_highlight_area: unsafe extern "C" fn(*mut Pci, i32, i32, *mut HighlightArea) -> Status,
    upper_button_select: WithPci,
    lower_button_select: WithPci,
    left_button_select: WithPci,
    right_button_select: WithPci,
    button_select: unsafe extern "C" fn(Handle, *mut Pci, i32) -> Status,
    button_activate: WithPci,
    mouse_select: WithPoint,
    mouse_activate: WithPoint,
    menu_call: unsafe extern "C" fn(Handle, std::ffi::c_uint) -> Status,
    get_number_of_titles: IntOut,
    get_number_of_parts: unsafe extern "C" fn(Handle, i32, *mut i32) -> Status,
    // The allocated chapter table must be freed with the DLL's CRT on
    // Windows. Keep its chapter choices by number without the table.
    #[cfg(not(target_os = "windows"))]
    describe_title_chapters: unsafe extern "C" fn(Handle, i32, *mut *mut u64, *mut u64) -> u32,
    title_play: IntArg,
    part_play: unsafe extern "C" fn(Handle, i32, i32) -> Status,
    current_title_info: unsafe extern "C" fn(Handle, *mut i32, *mut i32) -> Status,
    get_current_time: unsafe extern "C" fn(Handle) -> i64,
    time_search: unsafe extern "C" fn(Handle, u64) -> Status,
    is_domain_vts: unsafe extern "C" fn(Handle) -> i8,
    get_video_resolution: unsafe extern "C" fn(Handle, *mut u32, *mut u32) -> Status,
    err_to_string: unsafe extern "C" fn(Handle) -> *const c_char;
    optional {
        version: unsafe extern "C" fn() -> *const c_char,
        // Despite their names, these two map a logical stream number to
        // its physical stream in the current program chain.
        get_audio_logical_stream: unsafe extern "C" fn(Handle, u8) -> i8,
        get_spu_logical_stream: unsafe extern "C" fn(Handle, u8) -> i8,
        audio_stream_to_lang: unsafe extern "C" fn(Handle, u8) -> u16,
        spu_stream_to_lang: unsafe extern "C" fn(Handle, u8) -> u16,
        // libdvdnav 7.0 and later: take a logical stream number.
        set_active_stream: unsafe extern "C" fn(Handle, u8, i32) -> Status,
        toggle_spu_stream: unsafe extern "C" fn(Handle, u8) -> Status,
    }
}

impl Api {
    fn load() -> Option<&'static Self> {
        static API: OnceLock<Api> = OnceLock::new();
        if let Some(api) = API.get() {
            return Some(api);
        }
        #[cfg(target_os = "macos")]
        let name = "libdvdnav.4.dylib";
        #[cfg(target_os = "windows")]
        let name = "libdvdnav-4.dll";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let name = "libdvdnav.so.4";

        let mut candidates = Vec::new();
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
                Err(error) => tracing::debug!(?path, %error, "libdvdnav candidate unavailable"),
            }
        }
        None
    }
}

/// The libdvdnav Flick uses, if it loads: its version, when it reports
/// one, and where it is.
pub fn library() -> Option<(Option<String>, PathBuf)> {
    let api = Api::load()?;
    // SAFETY: dvdnav_version returns a static string.
    let version = api
        .version
        .map(|version| unsafe { version() })
        .filter(|version| !version.is_null())
        .map(|version| {
            unsafe { CStr::from_ptr(version) }
                .to_string_lossy()
                .into_owned()
        });
    Some((version, api.path.clone()))
}

/// One of the disc's audio or subpicture streams in the playing title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscStream {
    pub physical: u8,
    /// ISO 639-1, from the disc; empty when it names none.
    pub language: String,
}

/// The playing title's streams, and the subpicture stream shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Streams {
    pub audio: Arc<[DiscStream]>,
    pub subpictures: Arc<[DiscStream]>,
    /// The physical subpicture stream shown, if any. A hidden stream still
    /// shows its forced subpictures, as on a DVD player.
    pub subpicture: Option<u8>,
}

fn language(code: u16) -> String {
    let [first, second] = code.to_be_bytes();
    if code == 0xffff || !first.is_ascii_alphabetic() || !second.is_ascii_alphabetic() {
        return String::new();
    }
    [first, second]
        .iter()
        .map(|&byte| char::from(byte).to_ascii_lowercase())
        .collect()
}

#[derive(Debug)]
pub enum OpenError {
    MissingLibrary,
    Disc(anyhow::Error),
}

struct Vm {
    api: &'static Api,
    handle: NonNull<c_void>,
}

impl Vm {
    fn open(path: &Path, language: &str) -> std::result::Result<Self, OpenError> {
        // libdvdread accepts the parent of VIDEO_TS as its DVD device.
        let path = if path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("VIDEO_TS"))
        {
            path.parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(path)
        } else {
            path
        };
        let api = Api::load().ok_or(OpenError::MissingLibrary)?;
        let path = CString::new(path.as_os_str().as_encoded_bytes())
            .context("Invalid DVD path")
            .map_err(OpenError::Disc)?;
        let mut handle = ptr::null_mut();
        // SAFETY: dvdnav_open initializes the out pointer on success.
        let status = unsafe { (api.open)(&mut handle, path.as_ptr()) };
        let vm = NonNull::new(handle)
            .filter(|_| status == 1)
            .map(|handle| Self { api, handle })
            .ok_or_else(|| {
                OpenError::Disc(anyhow!("libdvdnav could not read the DVD structure"))
            })?;
        let handle = vm.handle.as_ptr();
        let language = language
            .as_bytes()
            .first_chunk::<2>()
            .copied()
            .unwrap_or(*b"en");
        let mut code = [language[0] as c_char, language[1] as c_char, 0];
        // SAFETY: the handle is live on its owner thread; DVD language
        // selectors copy the two bytes into the VM.
        unsafe {
            (api.set_readahead_flag)(handle, 1);
            (api.set_PGC_positioning_flag)(handle, 1);
            (api.menu_language_select)(handle, code.as_mut_ptr());
            (api.audio_language_select)(handle, code.as_mut_ptr());
            (api.spu_language_select)(handle, code.as_mut_ptr());
        }
        Ok(vm)
    }

    fn check(&self, status: Status) -> Result<()> {
        if status == 1 {
            return Ok(());
        }
        // SAFETY: the VM is live and the error belongs to it.
        let error = unsafe { (self.api.err_to_string)(self.handle.as_ptr()) };
        let detail = if error.is_null() {
            "libdvdnav operation failed".into()
        } else {
            unsafe { CStr::from_ptr(error) }.to_string_lossy()
        };
        Err(anyhow!("{detail}"))
    }

    fn titles(&self) -> Result<Arc<[Title]>> {
        let mut count = 0;
        let handle = self.handle.as_ptr();
        // SAFETY: all calls operate on the owned VM and initialize out values.
        self.check(unsafe { (self.api.get_number_of_titles)(handle, &mut count) })?;
        ensure!((1..=99).contains(&count), "Invalid DVD title count {count}");
        Ok((1..=count)
            .map(|number| {
                let mut parts = 0;
                unsafe { (self.api.get_number_of_parts)(handle, number, &mut parts) };
                let title = Title {
                    parts: parts.clamp(0, 999),
                    ..Title::default()
                };
                #[cfg(not(target_os = "windows"))]
                let title = {
                    let mut title = title;
                    let mut times = ptr::null_mut();
                    let mut duration = 0;
                    let count = unsafe {
                        (self.api.describe_title_chapters)(
                            handle,
                            number,
                            &mut times,
                            &mut duration,
                        )
                    };
                    if !times.is_null() {
                        if count > 0 && count <= 999 {
                            let ends = unsafe { std::slice::from_raw_parts(times, count as usize) };
                            title.starts = std::iter::once(0.)
                                .chain(
                                    ends.iter()
                                        .take(ends.len() - 1)
                                        .map(|&time| time as f64 / TICKS),
                                )
                                .collect();
                            title.duration = duration as f64 / TICKS;
                        }
                        // libdvdnav uses the process libc allocator on Unix.
                        unsafe { libc::free(times.cast()) };
                    }
                    title
                };
                title
            })
            .collect())
    }

    fn mark(&self) -> Option<Mark> {
        let handle = self.handle.as_ptr();
        // SAFETY: copy the packed PCI before any further VM operations.
        let pci = unsafe { (self.api.get_current_nav_pci)(handle).as_ref().copied()? };
        let mut title = 0;
        let mut chapter = 0;
        let mut size = (720, 480);
        let mut time = 0.;
        // SAFETY: out values live through each call. Query time only in a
        // video title, where the VM has a current program chain.
        unsafe {
            if (self.api.is_domain_vts)(handle) == 1 {
                (self.api.current_title_info)(handle, &mut title, &mut chapter);
                time = (self.api.get_current_time)(handle) as f64 / TICKS;
            }
            (self.api.get_video_resolution)(handle, &mut size.0, &mut size.1);
        }
        Some(Mark {
            pci,
            title,
            chapter,
            size,
            time,
            clut: [0; 16],
            audio: None,
        })
    }

    fn selected(&self) -> i32 {
        let mut button = 0;
        // SAFETY: handle and out integer are live.
        unsafe { (self.api.get_current_highlight)(self.handle.as_ptr(), &mut button) };
        button
    }

    fn menu_input(&self, input: ButtonInput, mut pci: Pci) -> Result<bool> {
        let handle = self.handle.as_ptr();
        // SAFETY: the copied PCI has the exact native packed layout and
        // remains alive through the call. libdvdnav validates coordinates.
        let status = unsafe {
            match input {
                ButtonInput::Up => (self.api.upper_button_select)(handle, &mut pci),
                ButtonInput::Down => (self.api.lower_button_select)(handle, &mut pci),
                ButtonInput::Left => (self.api.left_button_select)(handle, &mut pci),
                ButtonInput::Right => (self.api.right_button_select)(handle, &mut pci),
                ButtonInput::Hover(x, y) => (self.api.mouse_select)(handle, &mut pci, x, y),
                ButtonInput::Click(x, y) => (self.api.mouse_activate)(handle, &mut pci, x, y),
                ButtonInput::Activate => (self.api.button_activate)(handle, &mut pci),
            }
        };
        if matches!(input, ButtonInput::Hover(..) | ButtonInput::Click(..)) && status != 1 {
            return Ok(false); // Pointer is in the video but outside a button.
        }
        self.check(status)?;
        Ok(matches!(
            input,
            ButtonInput::Click(..) | ButtonInput::Activate
        ))
    }

    /// The playing title's audio and subpicture streams, by physical
    /// number, from its program chain and its title set's attributes.
    /// Menus have none to choose from.
    fn streams(&self) -> (Vec<DiscStream>, Vec<DiscStream>) {
        let api = self.api;
        let handle = self.handle.as_ptr();
        // SAFETY: the VM is live on its owner thread.
        let (true, Some(audio), Some(subpicture)) = (
            unsafe { (api.is_domain_vts)(handle) } == 1,
            api.get_audio_logical_stream,
            api.get_spu_logical_stream,
        ) else {
            return Default::default();
        };
        type Physical = unsafe extern "C" fn(Handle, u8) -> i8;
        type Language = Option<unsafe extern "C" fn(Handle, u8) -> u16>;
        let list = |count: u8, physical: Physical, code: Language| {
            let mut streams = Vec::<DiscStream>::new();
            for logical in 0..count {
                // SAFETY: logical numbers past the PGC's streams return -1.
                let Ok(physical) = u8::try_from(unsafe { physical(handle, logical) }) else {
                    continue;
                };
                if streams.iter().all(|stream| stream.physical != physical) {
                    let language = code.map_or_else(String::new, |code| {
                        // SAFETY: as above; 0xffff when it names none.
                        language(unsafe { code(handle, logical) })
                    });
                    streams.push(DiscStream { physical, language });
                }
            }
            streams
        };
        (
            list(8, audio, api.audio_stream_to_lang),
            list(32, subpicture, api.spu_stream_to_lang),
        )
    }

    /// The logical stream whose physical stream is `physical`.
    fn logical(
        &self,
        count: u8,
        find: Option<unsafe extern "C" fn(Handle, u8) -> i8>,
        physical: u8,
    ) -> Result<u8> {
        let find = find.context("This libdvdnav can't choose streams")?;
        (0..count)
            // SAFETY: the VM is live on its owner thread.
            .find(|&logical| unsafe { find(self.handle.as_ptr(), logical) } == physical as i8)
            .with_context(|| format!("The title has no stream {physical}"))
    }

    /// Makes physical audio stream `physical` the disc's choice, so its
    /// commands see the stream the viewer chose.
    fn select_audio(&self, physical: u8) -> Result<()> {
        let logical = self.logical(8, self.api.get_audio_logical_stream, physical)?;
        let set = self
            .api
            .set_active_stream
            .context("This libdvdnav can't choose streams")?;
        // SAFETY: as above; libdvdnav checks the number against the PGC.
        self.check(unsafe { set(self.handle.as_ptr(), logical, DVD_AUDIO_STREAM) })
    }

    /// Shows physical subpicture stream `physical`, or hides subpictures
    /// but forced ones.
    fn select_subpicture(&self, physical: Option<u8>) -> Result<()> {
        let handle = self.handle.as_ptr();
        if let Some(physical) = physical {
            let logical = self.logical(32, self.api.get_spu_logical_stream, physical)?;
            let set = self
                .api
                .set_active_stream
                .context("This libdvdnav can't choose streams")?;
            // SAFETY: as above.
            self.check(unsafe { set(handle, logical, DVD_SUBTITLE_STREAM) })?;
        }
        let toggle = self
            .api
            .toggle_spu_stream
            .context("This libdvdnav can't choose streams")?;
        // SAFETY: as above.
        self.check(unsafe { toggle(handle, u8::from(physical.is_some())) })
    }

    fn default_button(&self, mut pci: Pci) {
        if pci.buttons() > 0 && !(1..=i32::from(pci.buttons())).contains(&self.selected()) {
            // SAFETY: use button 1 only when the packet advertises buttons.
            unsafe { (self.api.button_select)(self.handle.as_ptr(), &mut pci, 1) };
        }
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        // SAFETY: this is the sole owner and no work outlives the handle.
        unsafe { (self.api.close)(self.handle.as_ptr()) };
    }
}

fn highlight(mut pci: Pci, selected: i32, activated: bool) -> Option<Highlight> {
    let mut area = HighlightArea::default();
    let api = Api::load()?;
    // SAFETY: the native function reads the copied PCI, fills area and
    // expects a zero-based table column: 0 = selected, 1 = pressed.
    if unsafe { (api.get_highlight_area)(&mut pci, selected, i32::from(activated), &mut area) } != 1
    {
        return None;
    }
    Some(Highlight {
        rect: Rect {
            x: area.sx,
            y: area.sy,
            right: area.ex,
            bottom: area.ey,
        },
        colors: area.palette,
    })
}

#[derive(Debug, Default)]
pub struct Title {
    pub parts: i32,
    pub starts: Vec<f64>,
    pub duration: f64,
}

#[derive(Clone, Debug)]
pub struct Info {
    pub titles: Arc<[Title]>,
    pub title: i32,
    pub chapter: i32,
    pub buttons: u8,
    pub size: (u32, u32),
}

impl Info {
    pub fn title_info(&self) -> Option<&Title> {
        self.titles.get(usize::try_from(self.title - 1).ok()?)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Command {
    TitleMenu,
    RootMenu,
    Title(i32),
    Chapter(i32),
    Seek(f64),
    SkipStill,
    /// The viewer chose this physical audio stream in Flick's menu.
    Audio(u8),
    /// The viewer chose this physical subpicture stream, or none.
    Subpicture(Option<u8>),
}

#[derive(Clone, Copy)]
pub enum ButtonInput {
    Up,
    Down,
    Left,
    Right,
    Activate,
    Hover(i32, i32),
    Click(i32, i32),
}

#[derive(Clone, Copy)]
struct Mark {
    pci: Pci,
    title: i32,
    chapter: i32,
    size: (u32, u32),
    time: f64,
    clut: [u32; 16],
    audio: Option<i32>,
}

enum Input {
    Command(Command, i32),
    Button {
        input: ButtonInput,
        segment: u64,
        pci: Box<Pci>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Boundary {
    Reading,
    Wait,
    Still,
    Split,
    End,
}

struct Segment {
    id: u64,
    blocks: VecDeque<Box<[u8; SECTOR]>>,
    read_offset: usize,
    cancelled: bool,
    opened: bool,
    boundary: Boundary,
    drained: bool,
    discarded: bool,
    start_pts: u32,
    start_time: f64,
    marks: VecDeque<(u32, Mark)>,
    spus: VecDeque<(u32, Option<Queued>)>,
    current: Mark,
    picture: Option<Queued>,
    selection: i32,
    pressed: bool,
}

/// A decoded subpicture, and whether its stream was turned on when it was
/// read. Forced subpictures, and menus', show either way.
#[derive(Clone)]
struct Queued {
    picture: Picture,
    on: bool,
}

impl Segment {
    fn new(id: u64, mark: Mark, selection: i32) -> Self {
        Self {
            id,
            blocks: VecDeque::new(),
            read_offset: 0,
            cancelled: false,
            opened: false,
            boundary: Boundary::Reading,
            drained: false,
            discarded: false,
            start_pts: mark.pci.general.start,
            start_time: mark.time,
            marks: VecDeque::new(),
            spus: VecDeque::new(),
            current: mark,
            picture: None,
            selection,
            pressed: false,
        }
    }
}

#[derive(Default)]
struct State {
    segment: Option<Segment>,
    inputs: VecDeque<Input>,
    closed: bool,
    errors: VecDeque<String>,
    first_error: Option<String>,
    streams: Streams,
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

pub struct Navigator {
    shared: Arc<Shared>,
    titles: Arc<[Title]>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Subpicture {
    pub picture: Picture,
    pub clut: [u32; 16],
    pub highlight: Option<Highlight>,
}

pub struct Presentation {
    pub info: Info,
    pub picture: Option<Subpicture>,
    pub position: f64,
    pub holding: bool,
    pub terminal: bool,
    pub audio: Option<i32>,
    pub streams: Streams,
}

impl Navigator {
    /// Run on a background executor. Both opening and reading a disc can block.
    pub fn open(path: PathBuf, language: String) -> std::result::Result<Self, OpenError> {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        let (ready, result) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("flick-dvd".into())
            .spawn(move || {
                let vm = Vm::open(&path, &language).and_then(|vm| {
                    let titles = vm.titles().map_err(OpenError::Disc)?;
                    Ok((vm, titles))
                });
                match vm {
                    Ok((vm, titles)) => {
                        if ready.send(Ok(titles)).is_ok() {
                            Worker::new(vm, worker).run();
                        }
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                }
            })
            .context("Start DVD navigator")
            .map_err(OpenError::Disc)?;
        let titles = result
            .recv()
            .context("DVD navigator stopped during startup")
            .map_err(OpenError::Disc)??;
        Ok(Self { shared, titles })
    }

    pub fn opener(&self) -> Arc<StreamOpener> {
        let shared = self.shared.clone();
        Arc::new(move |url| {
            let id = url
                .strip_prefix("flickdvd://")
                .and_then(|id| id.parse::<u64>().ok());
            let mut state = shared.lock();
            let segment = state
                .segment
                .as_mut()
                .filter(|s| Some(s.id) == id && !s.opened)
                .ok_or_else(|| io::Error::other("DVD segment is no longer available"))?;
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

    pub fn present(&self, id: u64, elapsed: f64, drained: bool) -> Option<Presentation> {
        let mut state = self.shared.lock();
        let streams = state.streams.clone();
        let segment = state.segment.as_mut().filter(|s| s.id == id)?;
        let offset = ((elapsed.max(0.) + 0.035) * TICKS) as u32;
        while segment
            .marks
            .front()
            .is_some_and(|(time, _)| *time <= offset || drained)
        {
            segment.current = segment.marks.pop_front()?.1;
        }
        while segment
            .spus
            .front()
            .is_some_and(|(time, _)| *time <= offset)
        {
            segment.picture = segment.spus.pop_front()?.1;
        }
        if drained && !segment.drained {
            segment.drained = true;
            self.shared.wake.notify_all();
        }
        let mark = segment.current;
        let buttons = mark.pci.buttons();
        let picture = segment
            .picture
            .as_ref()
            .filter(|queued| queued.on || queued.picture.forced || buttons > 0)
            .map(|queued| Subpicture {
                picture: queued.picture.clone(),
                clut: mark.clut,
                highlight: (buttons > 0)
                    .then(|| highlight(mark.pci, segment.selection, segment.pressed))
                    .flatten(),
            });
        Some(Presentation {
            info: Info {
                titles: self.titles.clone(),
                title: mark.title,
                chapter: mark.chapter,
                buttons,
                size: mark.size,
            },
            picture,
            position: segment.start_time + elapsed,
            holding: segment.boundary == Boundary::Still,
            terminal: segment.boundary == Boundary::End,
            audio: mark.audio,
            streams,
        })
    }

    pub fn command(&self, command: Command, title: i32) {
        self.push(Input::Command(command, title));
    }

    pub fn button(&self, input: ButtonInput, segment: u64) {
        let pci = self
            .shared
            .lock()
            .segment
            .as_ref()
            .filter(|s| s.id == segment && !s.discarded && s.current.pci.buttons() > 0)
            .map(|s| s.current.pci);
        if let Some(pci) = pci {
            self.push(Input::Button {
                input,
                segment,
                pci: Box::new(pci),
            });
        }
    }

    fn push(&self, input: Input) {
        let mut state = self.shared.lock();
        if matches!(
            input,
            Input::Button {
                input: ButtonInput::Hover(..),
                ..
            }
        ) && matches!(
            state.inputs.back(),
            Some(Input::Button {
                input: ButtonInput::Hover(..),
                ..
            })
        ) {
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
                    "DVD stream cancelled",
                ));
            }
            let mut read = 0;
            while read < output.len() {
                let Some(block) = segment.blocks.front() else {
                    break;
                };
                let n = (SECTOR - segment.read_offset).min(output.len() - read);
                output[read..read + n]
                    .copy_from_slice(&block[segment.read_offset..segment.read_offset + n]);
                read += n;
                segment.read_offset += n;
                if segment.read_offset == SECTOR {
                    segment.blocks.pop_front();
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
    vm: Vm,
    shared: Arc<Shared>,
    clut: [u32; 16],
    audio: Option<i32>,
    spu: SpuAssembler,
    last_end: Option<u32>,
    discontinuity: bool,
}

impl Worker {
    fn new(vm: Vm, shared: Arc<Shared>) -> Self {
        Self {
            vm,
            shared,
            clut: [0; 16],
            audio: None,
            spu: SpuAssembler::default(),
            last_end: None,
            discontinuity: true,
        }
    }

    fn run(mut self) {
        if let Err(error) = self.read_disc() {
            let mut state = self.shared.lock();
            if let Some(segment) = &mut state.segment {
                segment.boundary = Boundary::End;
                state.errors.push_back(format!("{error:#}"));
            } else {
                state.first_error = Some(format!("{error:#}"));
            }
            self.shared.wake.notify_all();
        }
    }

    fn read_disc(&mut self) -> Result<()> {
        let mut block = Block([0; SECTOR]);
        let handle = self.vm.handle.as_ptr();
        while self.await_space() {
            let mut event = 0;
            let mut len = 0;
            // SAFETY: the VM is exclusively on this thread and the aligned
            // block has space for a sector or any dvdnav event payload.
            self.vm.check(unsafe {
                (self.vm.api.get_next_block)(handle, block.0.as_mut_ptr(), &mut event, &mut len)
            })?;
            match event {
                DVDNAV_NAV_PACKET => {
                    if let Some(mut mark) = self.vm.mark() {
                        mark.clut = self.clut;
                        mark.audio = self.audio;
                        if self.nav(mark) {
                            self.write(&block);
                        }
                    }
                }
                DVDNAV_BLOCK_OK => self.write(&block),
                DVDNAV_SPU_STREAM_CHANGE => {
                    let event: SpuStreamEvent = block.event(len)?;
                    // Bit 7 hides the stream but its forced subpictures.
                    let stream = (event.wide >= 0).then_some((event.wide & 31) as u8);
                    tracing::debug!(wide = event.wide, "DVD subpicture stream");
                    self.show_subpicture(stream, event.wide & 0x80 == 0);
                }
                DVDNAV_AUDIO_STREAM_CHANGE => {
                    let event: AudioStreamEvent = block.event(len)?;
                    tracing::debug!(physical = event.physical, "DVD audio stream");
                    self.audio = (0..8).contains(&event.physical).then_some(event.physical);
                    self.publish_streams();
                }
                DVDNAV_SPU_CLUT_CHANGE => self.clut = block.event(len)?,
                DVDNAV_STILL_FRAME => {
                    let event: StillEvent = block.event(len)?;
                    if self.drain(Boundary::Still, Some(event.seconds)) {
                        self.vm.check(unsafe { (self.vm.api.still_skip)(handle) })?;
                    }
                    self.discontinuity = true;
                }
                DVDNAV_WAIT => {
                    if self.drain(Boundary::Wait, None) {
                        self.vm.check(unsafe { (self.vm.api.wait_skip)(handle) })?;
                    }
                    self.discontinuity = true;
                }
                DVDNAV_HOP_CHANNEL | DVDNAV_VTS_CHANGE => self.discontinuity = true,
                DVDNAV_STOP if self.drain(Boundary::End, None) => return Ok(()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Decodes subpicture stream `stream` from what is read next, showing
    /// all of it when `enabled` and otherwise only its forced subpictures.
    fn show_subpicture(&mut self, stream: Option<u8>, enabled: bool) {
        let switched = stream != self.spu.stream;
        let hidden = self.spu.enabled && !enabled;
        if switched {
            self.spu = SpuAssembler {
                stream,
                enabled,
                ..SpuAssembler::default()
            };
        } else {
            self.spu.enabled = enabled;
        }
        if (switched || hidden)
            && let Some(s) = &mut self.shared.lock().segment
            && let Some(pts) = self.last_end
        {
            put_spu(s, pts, None);
        }
        self.publish_streams();
    }

    /// The viewer's choice of subpicture stream, or none, which shows at
    /// once: libmpv has buffered what was read, and its subpictures are
    /// queued here already.
    fn choose_subpicture(&mut self, physical: Option<u8>) {
        let stream = physical.or(self.spu.stream);
        let on = physical.is_some();
        if stream != self.spu.stream {
            self.show_subpicture(stream, on);
            // The other stream's: the chosen one shows from what is read next.
            if let Some(s) = &mut self.shared.lock().segment {
                s.spus.clear();
                s.picture = None;
            }
            return;
        }
        self.spu.enabled = on;
        if let Some(s) = &mut self.shared.lock().segment {
            for queued in s.spus.iter_mut().filter_map(|(_, queued)| queued.as_mut()) {
                queued.on = on;
            }
            if let Some(queued) = &mut s.picture {
                queued.on = on;
            }
        }
        self.publish_streams();
    }

    fn publish_streams(&self) {
        let (audio, subpictures) = self.vm.streams();
        let streams = Streams {
            audio: audio.into(),
            subpictures: subpictures.into(),
            subpicture: self.spu.stream.filter(|_| self.spu.enabled),
        };
        let mut state = self.shared.lock();
        if state.streams != streams {
            tracing::debug!(?streams, "DVD streams");
            state.streams = streams;
        }
    }

    fn nav(&mut self, mark: Mark) -> bool {
        let start = mark.pci.general.start;
        let end = mark.pci.general.end;
        if self.last_end.is_some_and(|last| start.abs_diff(last) > 90) && (start != 0 || end != 0) {
            self.discontinuity = true;
        }
        if self.discontinuity {
            let must_drain = self
                .shared
                .lock()
                .segment
                .as_ref()
                .is_some_and(|s| !s.drained && !s.discarded && !s.pressed);
            if must_drain && !self.drain(Boundary::Split, None) {
                return false;
            }
        }
        self.last_end = (start != 0 || end != 0).then_some(end);
        self.vm.default_button(mark.pci);
        let selection = self.vm.selected();
        let new_segment = self.discontinuity || self.shared.lock().segment.is_none();
        if new_segment {
            // A new program chain can have other streams.
            self.publish_streams();
        }
        let mut state = self.shared.lock();
        if new_segment {
            static NEXT_SEGMENT: AtomicU64 = AtomicU64::new(1);
            let id = NEXT_SEGMENT.fetch_add(1, Ordering::Relaxed);
            state.segment = Some(Segment::new(id, mark, selection));
            self.discontinuity = false;
            self.spu.reset();
        } else if let Some(s) = &mut state.segment {
            s.marks.push_back((start.wrapping_sub(s.start_pts), mark));
            s.selection = selection;
            s.pressed = false;
        }
        self.shared.wake.notify_all();
        true
    }

    fn write(&mut self, block: &Block) {
        let mut state = self.shared.lock();
        let Some(segment) = &mut state.segment else {
            return;
        };
        if segment.boundary != Boundary::Reading {
            return;
        }
        self.spu.sector(&block.0, segment);
        segment.blocks.push_back(Box::new(block.0));
        self.shared.wake.notify_all();
    }

    fn await_space(&mut self) -> bool {
        let shared = self.shared.clone();
        let mut state = shared.lock();
        while !state.closed {
            if let Some(input) = state.inputs.pop_front() {
                drop(state);
                self.input(input);
                state = shared.lock();
                if state
                    .segment
                    .as_ref()
                    .is_some_and(|s| s.discarded || s.pressed)
                {
                    return !state.closed;
                }
            } else if state.segment.as_ref().is_none_or(|s| {
                s.blocks.len() < BUFFER_SECTORS || s.boundary != Boundary::Reading || s.cancelled
            }) {
                return !state.segment.as_ref().is_some_and(|s| s.cancelled);
            } else {
                state = shared.wait(state);
            }
        }
        false
    }

    /// EOF lets lavf drain already decoded data. Neither waiting for a still
    /// nor waiting for the player to drain blocks DVD input.
    fn drain(&mut self, boundary: Boundary, still: Option<i32>) -> bool {
        let shared = self.shared.clone();
        let mut state = shared.lock();
        let Some(segment) = &mut state.segment else {
            if boundary == Boundary::End {
                state.first_error = Some("DVD stopped before delivering a picture".into());
            }
            return true;
        };
        // A direct title/part jump can leave libdvdnav's old still or
        // WAIT flag set. The player has deliberately thrown its data away.
        if segment.discarded && boundary != Boundary::End {
            return true;
        }
        segment.boundary = boundary;
        shared.wake.notify_all();
        let mut deadline = None;
        loop {
            if state.closed || state.segment.as_ref().is_some_and(|s| s.cancelled) {
                return false;
            }
            if let Some(input) = state.inputs.pop_front() {
                drop(state);
                self.input(input);
                state = shared.lock();
                // A button command can jump. Poll libdvdnav again after
                // activation. If it returns the same still it blocks again.
                if state
                    .segment
                    .as_ref()
                    .is_some_and(|s| s.discarded || s.pressed)
                {
                    return false;
                }
            } else if state.segment.as_ref().is_some_and(|s| s.drained) {
                if boundary == Boundary::End {
                    state = shared.wait(state);
                    continue;
                }
                match still {
                    None => return true,
                    Some(255) => state = shared.wait(state),
                    Some(seconds) => {
                        let at = *deadline.get_or_insert_with(|| {
                            Instant::now() + Duration::from_secs(seconds.max(0) as u64)
                        });
                        if Instant::now() >= at {
                            return true;
                        }
                        state = shared.wait_until(state, at);
                    }
                }
            } else {
                state = shared.wait(state);
            }
        }
    }

    fn input(&mut self, input: Input) {
        let handle = self.vm.handle.as_ptr();
        let result = match input {
            Input::Button {
                input,
                segment,
                pci,
            } => {
                if self
                    .shared
                    .lock()
                    .segment
                    .as_ref()
                    .is_none_or(|s| s.id != segment || s.discarded)
                {
                    return;
                }
                self.vm.menu_input(input, *pci).map(|pressed| {
                    let selected = self.vm.selected();
                    if let Some(s) = &mut self.shared.lock().segment {
                        s.selection = selected;
                        s.pressed = pressed;
                    }
                    if pressed {
                        // Give the renderer time to show the VM's activated
                        // colors before the next program replaces them.
                        thread::sleep(Duration::from_millis(100));
                    }
                })
            }
            // The viewer's choice plays either way: libmpv decodes the audio
            // and Flick the subpictures. Telling libdvdnav keeps the disc's
            // commands in step; an older libdvdnav can't be told.
            Input::Command(Command::Audio(physical), _) => {
                if let Err(error) = self.vm.select_audio(physical) {
                    tracing::info!(%error, physical, "libdvdnav kept its audio stream");
                }
                // Marks carry it from now on.
                self.audio = Some(i32::from(physical));
                self.publish_streams();
                Ok(())
            }
            Input::Command(Command::Subpicture(physical), _) => {
                if let Err(error) = self.vm.select_subpicture(physical) {
                    tracing::info!(%error, ?physical, "libdvdnav kept its subpictures");
                }
                self.choose_subpicture(physical);
                Ok(())
            }
            Input::Command(command, title) => {
                // SAFETY: the VM is live and only used by this worker.
                let status = unsafe {
                    match command {
                        Command::TitleMenu => (self.vm.api.menu_call)(handle, 2),
                        Command::RootMenu => (self.vm.api.menu_call)(handle, 3),
                        Command::Title(number) => (self.vm.api.title_play)(handle, number),
                        Command::Chapter(number) => (self.vm.api.part_play)(handle, title, number),
                        Command::Seek(time) => {
                            (self.vm.api.time_search)(handle, (time * TICKS) as u64)
                        }
                        Command::SkipStill => (self.vm.api.still_skip)(handle),
                        Command::Audio(_) | Command::Subpicture(_) => unreachable!(),
                    }
                };
                self.vm.check(status).map(|()| {
                    let mut state = self.shared.lock();
                    if let Some(s) = &mut state.segment {
                        s.discarded = true;
                        s.boundary = Boundary::Split;
                        s.blocks.clear();
                        s.read_offset = 0;
                    }
                    self.discontinuity = true;
                    self.shared.wake.notify_all();
                })
            }
        };
        if let Err(error) = result {
            let mut state = self.shared.lock();
            if state.errors.len() < 8 {
                state.errors.push_back(format!("{error:#}"));
            }
        }
    }
}

// DVD VOBs are sector-aligned program-stream packs. Walk their PES lengths
// instead of searching the payload, where an MPEG start code can be data.
#[derive(Default)]
struct SpuAssembler {
    stream: Option<u8>,
    enabled: bool,
    bytes: Vec<u8>,
    pts: Option<u32>,
}

impl SpuAssembler {
    fn reset(&mut self) {
        self.bytes.clear();
        self.pts = None;
    }

    fn sector(&mut self, block: &[u8; SECTOR], segment: &mut Segment) {
        if self.stream.is_none() || block[..4] != [0, 0, 1, 0xba] {
            return;
        }
        let mut at = 14 + (block[13] & 7) as usize;
        while let Some(header) = block.get(at..at + 6) {
            if header[..3] != [0, 0, 1] {
                break;
            }
            let end = at + 6 + usize::from(u16::from_be_bytes([header[4], header[5]]));
            let Some(pes) = block.get(at + 6..end) else {
                break;
            };
            if header[3] == 0xbd && pes.len() >= 4 {
                let data = 3 + pes[2] as usize;
                if let Some(payload) = pes.get(data..)
                    && let Some((&id, bytes)) = payload.split_first()
                    && id.checked_sub(0x20) == self.stream
                {
                    let pts = (pes[1] & 0x80 != 0)
                        .then(|| pes.get(3..8))
                        .flatten()
                        .map(mpeg_pts);
                    self.packet(bytes, pts, segment);
                }
            }
            at = end;
        }
    }

    fn packet(&mut self, bytes: &[u8], pts: Option<u32>, segment: &mut Segment) {
        if let Some(pts) = pts {
            self.reset();
            self.pts = Some(pts);
        }
        let Some(pts) = self.pts else { return };
        self.bytes.extend_from_slice(bytes);
        let Some(size) = self
            .bytes
            .first_chunk::<2>()
            .copied()
            .map(u16::from_be_bytes)
            .map(usize::from)
        else {
            return;
        };
        if self.bytes.len() < size {
            return;
        }
        if let Some(changes) = dvd_spu::decode(&self.bytes) {
            for change in changes {
                let picture = change.picture.map(|picture| Queued {
                    picture,
                    on: self.enabled,
                });
                put_spu(segment, pts.wrapping_add(change.ticks), picture);
            }
        }
        self.reset();
    }
}

fn put_spu(segment: &mut Segment, pts: u32, picture: Option<Queued>) {
    // A menu SPU can be authored a few ticks ahead of the first video, or
    // begin just before it. Signed wrapping preserves either near a PTS wrap.
    let at = (pts.wrapping_sub(segment.start_pts) as i32).max(0) as u32;
    segment.spus.retain(|(time, _)| *time < at);
    segment.spus.push_back((at, picture));
}

fn mpeg_pts(pts: &[u8]) -> u32 {
    ((u32::from(pts[0]) & 0x0e) << 29)
        | (u32::from(pts[1]) << 22)
        | ((u32::from(pts[2]) & 0xfe) << 14)
        | (u32::from(pts[3]) << 7)
        | (u32::from(pts[4]) >> 1)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn fixture() -> Result<Navigator> {
        let path = PathBuf::from(
            std::env::var_os("FLICK_TEST_DVD")
                .context("Set FLICK_TEST_DVD to the generated VIDEO_TS directory or ISO")?,
        );
        Navigator::open(path, "en".into()).map_err(|error| anyhow!("{error:?}"))
    }

    fn read_menu_segment(disc: &Navigator, previous: Option<u64>) -> Result<u64> {
        let segment = wait_segment(disc, previous)?;
        let mut stream = disc.opener()(&format!("{PROTOCOL}://{segment}"))?;
        let mut block = [0; SECTOR];
        while stream.read(&mut block)? != 0 {}
        let menu = disc.present(segment, 1., true).context("No presentation")?;
        ensure!(
            menu.info.title == 0 && menu.info.buttons == 4,
            "Expected fixture menu, got {:?}",
            menu.info
        );
        assert!(menu.picture.is_some_and(|spu| spu.highlight.is_some()));
        Ok(segment)
    }

    fn wait_segment(disc: &Navigator, previous: Option<u64>) -> Result<u64> {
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
                "Timed out waiting for a DVD segment"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[ignore = "requires libdvdnav and FLICK_TEST_DVD"]
    fn real_dvd_navigator_plays_menu_buttons_titles_and_chapters() -> Result<()> {
        let disc = fixture()?;
        let menu = read_menu_segment(&disc, None).context("First-play menu")?;
        // Move left from Play to Extras, then activate the selection.
        disc.button(ButtonInput::Left, menu);
        disc.button(ButtonInput::Activate, menu);
        let extras = wait_segment(&disc, Some(menu)).context("Activate Extras")?;
        assert_eq!(
            disc.present(extras, 0., false)
                .context("Missing Extras")?
                .info
                .title,
            2
        );

        disc.command(Command::RootMenu, 2);
        let menu = read_menu_segment(&disc, Some(extras)).context("Root Menu call")?;
        disc.button(ButtonInput::Click(380, 270), menu);
        let chapter = wait_segment(&disc, Some(menu)).context("Click Chapter 2")?;
        let info = disc
            .present(chapter, 0., false)
            .context("Missing Chapter 2")?
            .info;
        assert_eq!((info.title, info.chapter), (1, 2));
        assert_eq!(info.title_info().unwrap().parts, 2);

        disc.command(Command::TitleMenu, 1);
        let menu = read_menu_segment(&disc, Some(chapter)).context("Title Menu call")?;
        disc.command(Command::Title(1), 0);
        let title = wait_segment(&disc, Some(menu)).context("Select Title 1")?;
        let info = disc
            .present(title, 0., false)
            .context("Missing Title 1")?
            .info;
        assert_eq!((info.title, info.chapter), (1, 1));
        disc.command(Command::Chapter(2), 1);
        let chapter = wait_segment(&disc, Some(title)).context("Select Chapter 2")?;
        let info = disc
            .present(chapter, 0., false)
            .context("Missing selected chapter")?
            .info;
        assert_eq!((info.title, info.chapter), (1, 2));
        println!(
            "DVD backend: four buttons; Extras → title 2; mouse → chapter 2; Root/Title menu and explicit title/chapter choices"
        );
        Ok(())
    }

    /// Reads `segment` as libmpv would until `wants` holds for what it
    /// presents after everything read so far.
    fn read_until(
        disc: &Navigator,
        stream: &mut dyn crate::playback::MediaStream,
        segment: u64,
        wants: impl Fn(&Presentation) -> bool,
    ) -> Result<Presentation> {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut block = [0; SECTOR];
        loop {
            let presentation = disc
                .present(segment, 1000., false)
                .context("Segment ended")?;
            if wants(&presentation) {
                return Ok(presentation);
            }
            ensure!(Instant::now() < deadline, "Timed out reading the title");
            if stream.read(&mut block)? == 0 {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    #[ignore = "requires libdvdnav and FLICK_TEST_DVD"]
    fn real_dvd_navigator_follows_the_menus_stream_commands() -> Result<()> {
        let disc = fixture()?;
        let menu = read_menu_segment(&disc, None).context("First-play menu")?;
        // Down from Play to Audio 2: audio=1; subtitle=64; jump title 1.
        disc.button(ButtonInput::Down, menu);
        disc.button(ButtonInput::Activate, menu);
        let title = wait_segment(&disc, Some(menu)).context("Activate Audio 2")?;
        let mut stream = disc.opener()(&format!("{PROTOCOL}://{title}"))?;
        let shown = read_until(&disc, stream.as_mut(), title, |presentation| {
            presentation.audio == Some(1) && presentation.streams.subpicture == Some(0)
        })
        .context("Audio 2 and subtitles")?;
        assert_eq!(shown.info.title, 1);
        let language = |streams: &[DiscStream]| {
            streams
                .iter()
                .map(|stream| (stream.physical, stream.language.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            language(&shown.streams.audio),
            [(0, "en".into()), (1, "ja".into())]
        );
        assert_eq!(language(&shown.streams.subpictures), [(0, "en".into())]);

        // Choices in Flick's menu go to libdvdnav: subtitles off, then
        // English, and libdvdnav's own events agree.
        disc.command(Command::Subpicture(None), 1);
        read_until(&disc, stream.as_mut(), title, |presentation| {
            presentation.streams.subpicture.is_none()
        })
        .context("Subtitles off")?;
        disc.command(Command::Audio(0), 1);
        read_until(&disc, stream.as_mut(), title, |presentation| {
            presentation.audio == Some(0)
        })
        .context("English")?;
        disc.command(Command::Subpicture(Some(0)), 1);
        let back = read_until(&disc, stream.as_mut(), title, |presentation| {
            presentation.streams.subpicture == Some(0)
        })
        .context("Subtitles on")?;
        assert_eq!(back.audio, Some(0), "English stays");
        println!(
            "DVD streams: Audio 2 chose physical audio 1 and showed subpicture 0 in title 1; \
             Flick's subtitles-off, English, and subtitles-on choices went to libdvdnav"
        );
        Ok(())
    }

    #[test]
    fn reads_the_discs_language_codes() {
        assert_eq!(language(u16::from_be_bytes(*b"en")), "en");
        assert_eq!(language(u16::from_be_bytes(*b"JA")), "ja");
        assert_eq!(language(0xffff), "");
        assert_eq!(language(0), "");
    }

    #[test]
    fn libdvdnav_abi_matches_homebrew_headers() {
        assert_eq!(size_of::<Pci>(), 979);
        assert_eq!(size_of::<PciGeneral>(), 60);
        assert_eq!(size_of::<Button>(), 18);
        assert_eq!(std::mem::offset_of!(Pci, highlight_status), 96);
        assert_eq!(std::mem::offset_of!(Pci, button_count), 113);
        assert_eq!(std::mem::offset_of!(PciGeneral, start), 12);
        assert_eq!(std::mem::offset_of!(PciGeneral, end), 16);
        assert_eq!(size_of::<HighlightArea>(), 20);
        assert_eq!(size_of::<StillEvent>(), 4);
        assert_eq!(size_of::<SpuStreamEvent>(), 16);
        assert_eq!(size_of::<AudioStreamEvent>(), 8);
        assert_eq!(size_of::<[u32; 16]>(), 64);
    }
}
