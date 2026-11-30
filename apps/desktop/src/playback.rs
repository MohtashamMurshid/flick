//! The libmpv boundary, with GPU presentation on macOS, Wayland, and Windows and a
//! portable software baseline.
//!
//! libmpv is loaded at runtime, so building Flick does not need native mpv
//! development headers or a link-time library. On macOS the player's render
//! thread draws with libmpv's OpenGL renderer into IOSurfaces shown on a
//! Core Animation layer (`gpu_present`), and VideoToolbox frames are never
//! copied back to memory. On Wayland it draws through EGL into a sub-surface
//! beneath GPUI's window (`wayland_video`), and VAAPI frames stay on the GPU
//! the same way. On X11 it draws through EGL into textures shared with GPUI,
//! which paints them (`x11_video`). On Windows libmpv draws into a child
//! window with its own Direct3D 11 output (`windows_video`). Elsewhere, and
//! for posters and previews, decoding copies frames back, libmpv scales them
//! on the CPU, and GPUI uploads the final BGRA image.
//!
//! Keep this object on its creating thread (the desktop uses a control worker).
//! Advanced render control is deliberately disabled: synchronous client calls
//! and rendering on one thread can otherwise
//! deadlock. As upstream recommends, the desktop moves rendering to its own
//! thread with [`Player::render_in_background`], so scaling a large frame never
//! blocks the interface. Tests and diagnostics can still render synchronously.

use anyhow::{Context, Result, bail, ensure};
use libloading::Library;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{CStr, CString, OsString, c_char, c_int, c_ulong, c_void};
use std::marker::PhantomData;
#[cfg(any(test, target_os = "macos"))]
use std::path::PathBuf;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// The layer GPU frames are shown on; see [`Player::render_in_background`].
#[cfg(target_os = "macos")]
pub use crate::gpu_present::SharedLayer as VideoLayer;
/// What GPU frames are drawn for on Linux.
#[cfg(target_os = "linux")]
pub enum VideoLayer {
    /// A sub-surface beneath the window, on Wayland; see `wayland_video`.
    Wayland(Arc<crate::wayland_video::SharedSurface>),
    /// Textures GPUI paints, on X11; see `x11_video`.
    X11(crate::x11_video::TextureLayer),
}
/// The window libmpv draws into; see [`Player::render_in_background`].
#[cfg(target_os = "windows")]
pub use crate::windows_video::VideoHost as VideoLayer;
/// No GPU presentation layer exists on this platform yet.
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub struct VideoLayer;
/// What the render thread draws GPU frames into.
#[cfg(target_os = "macos")]
type GpuPresenter = crate::gpu_present::Presenter;
/// A frame on the GPU that the player paints itself: on X11, a texture
/// shared with GPUI (see `x11_video`).
#[cfg(target_os = "linux")]
pub type VideoTexture = crate::x11_video::Frame;
/// Only X11 has frames the player paints from the GPU.
#[cfg(not(target_os = "linux"))]
#[derive(Clone, Debug)]
pub enum VideoTexture {}

#[derive(Clone, Debug)]
pub struct PlaybackSnapshot {
    pub paused: bool,
    pub position: f64,
    pub duration: f64,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub tracks: Vec<Track>,
    pub eof: bool,
    pub chapters: Vec<Chapter>,
    /// A–B loop points in seconds, when set.
    pub loop_start: Option<f64>,
    pub loop_end: Option<f64>,
    /// Seconds; positive delays audio relative to video.
    pub audio_delay: f64,
    /// Seconds; positive shows subtitles later.
    pub sub_delay: f64,
    /// The video repeats from the start when it ends.
    pub loop_file: bool,
    /// The second subtitle track shown with the first, by track id.
    pub secondary_sid: Option<i64>,
    /// Waiting for stream data, such as torrent pieces.
    pub buffering: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub time: f64,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            paused: false,
            position: 0.0,
            duration: 0.0,
            volume: 100.0,
            muted: false,
            speed: 1.0,
            tracks: Vec::new(),
            eof: false,
            chapters: Vec::new(),
            loop_start: None,
            loop_end: None,
            audio_delay: 0.0,
            sub_delay: 0.0,
            loop_file: false,
            secondary_sid: None,
            buffering: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub id: i64,
    /// libmpv track types are `video`, `audio`, and `sub`.
    pub kind: String,
    pub title: String,
    pub language: String,
    pub selected: bool,
    /// The short codec name, such as `h264` or `aac`.
    pub codec: Option<String>,
    /// The filename reported by libmpv for an external track.
    pub external_path: Option<std::path::PathBuf>,
    /// Clockwise rotation in a video track's metadata, which Flick applies
    /// itself; see `video_adjust`.
    pub rotation: u16,
    /// A video track's stored size, before rotation; 0 when unknown.
    pub width: u32,
    pub height: u32,
    /// A still picture attached to an audio file: cover art, not video.
    pub albumart: bool,
    /// The demuxer's own ID (`src-id`): a transport stream PID, or an
    /// MPEG program stream ID, which discs choose streams by.
    pub source: Option<i64>,
}

#[derive(Clone, Debug)]
pub enum PlayerEvent {
    FileLoaded,
    /// libmpv went on from the loaded file to the next one queued with
    /// [`Player::set_next`], without stopping the sound. Loading this
    /// source next takes it over instead of opening it again.
    Advanced(String),
    /// libmpv ended the loaded file, for this reason.
    EndFile(EndReason),
    /// Something went wrong that playback survives, such as a command
    /// libmpv refused.
    Error(String),
    /// The loaded file will never play: libmpv ended it with an error,
    /// refused to load it, or playback stopped altogether.
    Failed(String),
    OperationCompleted {
        id: OperationId,
        result: OperationResult,
    },
}

/// Why libmpv ended a file (`mpv_end_file_reason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// It reached its end.
    Eof,
    /// Playback stopped, or another file replaced it.
    Stop,
    /// The player is shutting down.
    Quit,
    /// It failed; a [`PlayerEvent::Failed`] before this says why.
    Error,
    /// It was a playlist, or a link to other media, which took its place.
    Redirect,
}

impl EndReason {
    fn from_native(reason: c_int) -> Self {
        match reason {
            0 => Self::Eof,
            3 => Self::Quit,
            4 => Self::Error,
            5 => Self::Redirect,
            _ => Self::Stop,
        }
    }
}

pub type OperationId = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OperationResult {
    Completed,
    Superseded,
    Failed(String),
}

const MAX_PENDING_OPERATIONS: usize = 64;

/// Reply IDs of the observations that watch a file for its first picture;
/// every other observation uses 0.
const PICTURE_WATCH: u64 = 1 << 63;

/// Twice libmpv's flip timeout (200 ms in its libmpv video output), and a
/// margin. A decoded frame waits that long for a render before libmpv makes
/// it the current frame anyway, and the next file's first frame can wait
/// behind a redraw of the last file's, so once a file's first picture has
/// been decoded this long, libmpv holds it as its current frame.
const PICTURE_SETTLE: Duration = Duration::from_millis(500);

/// How libmpv draws into a window itself: the graphics API, its video
/// outputs best first, and the hardware decoding that hands them frames
/// without copying them back.
#[cfg(any(target_os = "windows", test))]
#[derive(Clone, Copy, Debug)]
struct WindowOutput {
    name: &'static str,
    api: &'static str,
    outputs: &'static str,
    hwdec: &'static str,
}

/// libmpv's Direct3D 11 output on Windows, as VLC's: Direct3D 11 textures
/// from the decoder go straight to the output.
#[cfg(any(target_os = "windows", test))]
const DIRECT3D11: WindowOutput = WindowOutput {
    name: "Direct3D 11",
    api: "d3d11",
    outputs: "gpu-next,gpu",
    hwdec: "d3d11va",
};

/// What libmpv leaves to Flick when it draws into Flick's window: the
/// pointer, keys, cursor, dragging, media keys, and taskbar. Its window
/// takes no input anyway (see `windows_video`); these keep it from trying.
/// Each is optional, for older libmpv builds.
#[cfg(any(target_os = "windows", test))]
const WINDOW_OPTIONS: [(&str, &str); 6] = [
    ("input-cursor", "no"),
    ("input-vo-keyboard", "no"),
    ("cursor-autohide", "no"),
    ("window-dragging", "no"),
    ("input-media-keys", "no"),
    ("taskbar-progress", "no"),
];

/// How long libmpv may take to open its Direct3D 11 output at startup.
#[cfg(any(target_os = "windows", test))]
const WINDOW_OUTPUT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long after a load's first picture is decoded the player shows the
/// window libmpv draws it in: about the few display refreshes libmpv's own
/// output takes to put it on screen, so the window never shows before it.
#[cfg(any(target_os = "windows", test))]
const WINDOW_PICTURE_SETTLE: Duration = Duration::from_millis(100);

/// What libmpv had waiting when a frame was rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    /// Nothing new: the render drew libmpv's current frame, if it has one.
    Nothing,
    /// A redraw of the frame libmpv already holds, such as the last file's
    /// frame while the next file starts.
    Redraw,
    /// A newly decoded frame.
    Frame,
}

/// Whether a render of the requested file drew its picture, given how long
/// ago the file's first picture was decoded (`None`: not yet), what libmpv
/// had waiting, and whether libmpv has handed this load a newly decoded
/// frame (`handed`). libmpv's update flag alone can't say: a frame left
/// waiting past the flip timeout (while nothing is drawn, as before the
/// player sizes the video) becomes the current frame without it, and a
/// paused file sends no other.
///
/// Before the file's decoder produced a picture, nothing drawn is the
/// file's. After it, a decoded frame is, and once one has been handed,
/// libmpv's current frame and its redraws are the file's too. Until then a
/// redraw may still be the last file's frame, which the new one waits
/// behind, so without a decoded frame seen the picture counts only once
/// [`PICTURE_SETTLE`] has passed.
fn shows_picture(decoded: Option<Duration>, pending: Pending, handed: bool) -> bool {
    match decoded {
        None => false,
        Some(since) => pending == Pending::Frame || handed || since >= PICTURE_SETTLE,
    }
}

#[derive(Debug)]
enum Operation {
    Command(Vec<CString>),
    Property(CString, CString),
    Seek { seconds: f64, exact: bool },
}

#[derive(Default)]
struct Operations {
    next: OperationId,
    active: Option<OperationId>,
    pending: VecDeque<(OperationId, Operation)>,
    completed: VecDeque<PlayerEvent>,
    poisoned: bool,
}

impl Operations {
    fn enqueue(&mut self, operation: Operation) -> Result<OperationId> {
        ensure!(
            !self.poisoned,
            "Playback event ordering was lost; recreate the player before submitting operations"
        );
        // Only adjacent scrub requests coalesce: a pause/load/track command is
        // an ordering barrier. The active seek always receives its native reply.
        let replace = matches!(operation, Operation::Seek { .. })
            && matches!(self.pending.back(), Some((_, Operation::Seek { .. })));
        ensure!(
            replace || self.pending.len() < MAX_PENDING_OPERATIONS,
            "Playback operation queue is full"
        );
        // Bound undrained superseded-completion notifications as well. The UI
        // must poll before submitting an unlimited number of requests.
        ensure!(
            self.completed.len() < MAX_PENDING_OPERATIONS,
            "Playback completions must be polled before queuing more operations"
        );
        self.next = self
            .next
            .checked_add(1)
            .context("Playback operation ID overflow")?;
        let id = self.next;
        if replace && let Some((id, _)) = self.pending.pop_back() {
            self.completed.push_back(PlayerEvent::OperationCompleted {
                id,
                result: OperationResult::Superseded,
            });
        }
        self.pending.push_back((id, operation));
        Ok(id)
    }
}

/// A top-to-bottom image with tightly packed B, G, R, A bytes in that order.
/// Alpha is always 255. There is no row padding: stride is `width * 4` bytes.
/// This is GPUI RenderImage's BGRA8 format, not the image crate's usual RGBA8.
#[derive(Clone, Debug)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    /// A picture libmpv decoded for this load. A render forced before the
    /// first one, by a resize for example, succeeds with only a black fill.
    pub picture: bool,
    /// Shown on the GPU presentation layer, not in `pixels`, which is
    /// empty. Such frames are reported only when what is shown changes:
    /// a load's first picture, a new size, or a picture again after none.
    pub native: bool,
    /// In a texture on the GPU for the player to paint, not in `pixels`,
    /// which is empty. Every such frame is reported.
    pub texture: Option<VideoTexture>,
}

// These C declarations follow libmpv/client.h and libmpv/render.h. Function
// pointers are copied from symbols, but Api retains the library until every
// native handle has been destroyed. The only native callback sets an atomic
// redraw flag; it never calls libmpv or accesses UI state.
type Create = unsafe extern "C" fn() -> *mut c_void;
type ApiVersion = unsafe extern "C" fn() -> c_ulong;
type Initialize = unsafe extern "C" fn(*mut c_void) -> c_int;
type SetString = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type Command = unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int;
type CommandAsync = unsafe extern "C" fn(*mut c_void, u64, *const *const c_char) -> c_int;
type SetAsync = unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int, *mut c_void) -> c_int;
type Observe = unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int) -> c_int;
type Unobserve = unsafe extern "C" fn(*mut c_void, u64) -> c_int;
type GetString = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char;
type Free = unsafe extern "C" fn(*mut c_void);
type WaitEvent = unsafe extern "C" fn(*mut c_void, f64) -> *const MpvEvent;
type ErrorString = unsafe extern "C" fn(c_int) -> *const c_char;
type RenderCreate = unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut RenderParam) -> c_int;
type Render = unsafe extern "C" fn(*mut c_void, *mut RenderParam) -> c_int;
type RenderUpdate = unsafe extern "C" fn(*mut c_void) -> u64;
type RenderGetInfo = unsafe extern "C" fn(*mut c_void, RenderParam) -> c_int;
type RenderCallback = unsafe extern "C" fn(*mut c_void);
type SetRenderCallback = unsafe extern "C" fn(*mut c_void, Option<RenderCallback>, *mut c_void);
type StreamOpen = unsafe extern "C" fn(*mut c_void, *mut c_char, *mut StreamCallbacks) -> c_int;
type StreamAdd = unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void, StreamOpen) -> c_int;

/// `mpv_stream_cb_info` from libmpv/stream_cb.h.
#[repr(C)]
struct StreamCallbacks {
    cookie: *mut c_void,
    read: Option<unsafe extern "C" fn(*mut c_void, *mut c_char, u64) -> i64>,
    seek: Option<unsafe extern "C" fn(*mut c_void, i64) -> i64>,
    size: Option<unsafe extern "C" fn(*mut c_void) -> i64>,
    close: Option<unsafe extern "C" fn(*mut c_void)>,
    cancel: Option<unsafe extern "C" fn(*mut c_void)>,
}

/// libmpv's MPV_ERROR_LOADING_FAILED and MPV_ERROR_UNSUPPORTED.
const MPV_ERROR_LOADING_FAILED: c_int = -13;
const MPV_ERROR_UNSUPPORTED: i64 = -18;

/// A readable, seekable source behind a custom URL scheme, such as a
/// torrent file that is still downloading. Reads may block until verified
/// data is available; libmpv calls them on its demuxer thread.
pub trait MediaStream: Send {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize>;
    fn seek(&mut self, offset: u64) -> std::io::Result<u64>;
    fn size(&self) -> Option<u64>;
    /// Makes a blocked read fail promptly; called from another thread.
    fn canceller(&self) -> Arc<dyn Fn() + Send + Sync>;
}

/// Opens a stream for a URI of a registered protocol.
pub type StreamOpener = dyn Fn(&str) -> std::io::Result<Box<dyn MediaStream>> + Send + Sync;

struct StreamCookie {
    stream: Mutex<Box<dyn MediaStream>>,
    cancel: Arc<dyn Fn() + Send + Sync>,
}

/// Runs a callback body without letting a panic cross into C.
fn guarded<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).unwrap_or(fallback)
}

unsafe extern "C" fn stream_open(
    opener: *mut c_void,
    uri: *mut c_char,
    info: *mut StreamCallbacks,
) -> c_int {
    guarded(MPV_ERROR_LOADING_FAILED, || {
        // SAFETY: the opener is the Arc boxed by register_protocol, alive
        // until the core is destroyed; uri and info are valid for this call.
        let opener = unsafe { &*opener.cast::<Arc<StreamOpener>>() };
        let Ok(uri) = unsafe { CStr::from_ptr(uri) }.to_str() else {
            return MPV_ERROR_LOADING_FAILED;
        };
        let stream = match opener(uri) {
            Ok(stream) => stream,
            Err(error) => {
                tracing::warn!(%error, uri, "Could not open stream");
                return MPV_ERROR_LOADING_FAILED;
            }
        };
        let cookie = Box::new(StreamCookie {
            cancel: stream.canceller(),
            stream: Mutex::new(stream),
        });
        // SAFETY: libmpv passes a writable info struct.
        let info = unsafe { &mut *info };
        info.cookie = Box::into_raw(cookie).cast();
        info.read = Some(stream_read);
        info.seek = Some(stream_seek);
        info.size = Some(stream_size);
        info.close = Some(stream_close);
        info.cancel = Some(stream_cancel);
        0
    })
}

/// # Safety
///
/// `cookie` must come from `stream_open` and not yet be closed.
unsafe fn cookie<'a>(cookie: *mut c_void) -> &'a StreamCookie {
    // SAFETY: guaranteed by the caller.
    unsafe { &*cookie.cast::<StreamCookie>() }
}

unsafe extern "C" fn stream_read(cookie_ptr: *mut c_void, buffer: *mut c_char, bytes: u64) -> i64 {
    guarded(-1, || {
        // SAFETY: libmpv passes its cookie and a buffer of `bytes` bytes.
        let cookie = unsafe { cookie(cookie_ptr) };
        let len = usize::try_from(bytes).unwrap_or(usize::MAX).min(1 << 20);
        let buffer = unsafe { std::slice::from_raw_parts_mut(buffer.cast::<u8>(), len) };
        let mut stream = cookie.stream.lock().unwrap_or_else(|e| e.into_inner());
        match stream.read(buffer) {
            Ok(read) => read as i64,
            Err(error) => {
                tracing::debug!(%error, "Stream read failed");
                -1
            }
        }
    })
}

unsafe extern "C" fn stream_seek(cookie_ptr: *mut c_void, offset: i64) -> i64 {
    guarded(MPV_ERROR_UNSUPPORTED, || {
        // SAFETY: libmpv passes its cookie.
        let cookie = unsafe { cookie(cookie_ptr) };
        let Ok(offset) = u64::try_from(offset) else {
            return MPV_ERROR_UNSUPPORTED;
        };
        let mut stream = cookie.stream.lock().unwrap_or_else(|e| e.into_inner());
        stream
            .seek(offset)
            .ok()
            .and_then(|at| i64::try_from(at).ok())
            .unwrap_or(-1)
    })
}

unsafe extern "C" fn stream_size(cookie_ptr: *mut c_void) -> i64 {
    guarded(MPV_ERROR_UNSUPPORTED, || {
        // SAFETY: libmpv passes its cookie.
        let cookie = unsafe { cookie(cookie_ptr) };
        let stream = cookie.stream.lock().unwrap_or_else(|e| e.into_inner());
        stream
            .size()
            .and_then(|size| i64::try_from(size).ok())
            .unwrap_or(MPV_ERROR_UNSUPPORTED)
    })
}

unsafe extern "C" fn stream_cancel(cookie_ptr: *mut c_void) {
    guarded((), || {
        // SAFETY: libmpv passes its cookie; cancel never takes the stream
        // lock, which a blocked read holds.
        (unsafe { cookie(cookie_ptr) }.cancel)()
    })
}

unsafe extern "C" fn stream_close(cookie_ptr: *mut c_void) {
    guarded((), || {
        // SAFETY: close is libmpv's last call for this cookie.
        drop(unsafe { Box::from_raw(cookie_ptr.cast::<StreamCookie>()) })
    })
}

unsafe extern "C" fn request_redraw(context: *mut c_void) {
    // SAFETY: callback storage is boxed before registration, stays at a stable
    // address, and is retained until the callback is unregistered and the
    // renderer is destroyed. Only atomic operations run on native threads.
    let requested = unsafe { &*context.cast::<AtomicBool>() };
    requested.store(true, Ordering::Release);
}

#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct EventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}

// API >= 1.108 guarantees the playlist entry IDs in start/end events.
#[repr(C)]
struct EndFilePrefix {
    reason: c_int,
    error: c_int,
    playlist_entry_id: i64,
}

#[repr(C)]
struct StartFile {
    playlist_entry_id: i64,
}

#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

impl RenderParam {
    fn end() -> Self {
        Self {
            kind: 0,
            data: ptr::null_mut(),
        }
    }
}

struct Api {
    create: Create,
    initialize: Initialize,
    set_option: SetString,
    command: Command,
    command_async: CommandAsync,
    set_async: SetAsync,
    observe: Observe,
    unobserve: Unobserve,
    set_property: SetString,
    get_property: GetString,
    free: Free,
    wait_event: WaitEvent,
    terminate_destroy: Free,
    error_string: ErrorString,
    render_create: RenderCreate,
    render: Render,
    render_update: RenderUpdate,
    /// Tells a decoded frame from a redraw; see [`Pending`].
    render_get_info: Option<RenderGetInfo>,
    set_render_callback: SetRenderCallback,
    render_free: Free,
    /// Absent from libmpv builds without the stream callback API.
    stream_add: Option<StreamAdd>,
    _library: Library,
}

impl Api {
    fn load() -> Result<&'static Self> {
        // Native media libraries and their transitive dependencies can retain
        // process-wide registrations or TLS destructors after a player shuts
        // down. Keep one library mapping for the process lifetime rather than
        // dlclosing code that a native shutdown callback could still reference.
        // Player cores, render contexts, and frame buffers remain per-instance
        // resources and are fully released by Player::drop.
        static API: OnceLock<Api> = OnceLock::new();
        if let Some(api) = API.get() {
            return Ok(api);
        }
        let candidate = Self::open()?;
        // A concurrent initializer may win; its mapping then keeps libmpv
        // resident while the losing candidate releases its extra reference.
        let _ = API.set(candidate);
        API.get().context("Could not retain the libmpv library")
    }

    fn open() -> Result<Self> {
        let candidates = library_candidates();
        let mut failures = Vec::new();
        for candidate in candidates {
            // SAFETY: loading a native library executes trusted native code.
            // The override is explicitly user-controlled; automatic candidates
            // name the platform's mpv library. Symbols are checked below.
            let library = match unsafe { Library::new(&candidate) } {
                Ok(library) => library,
                Err(error) => {
                    failures.push(format!("{}: {error}", candidate.to_string_lossy()));
                    continue;
                }
            };
            return Self::from_library(library).context(
                "The loaded libmpv is missing required client/render APIs; install a current libmpv build",
            );
        }
        bail!(
            "Could not load libmpv. Install libmpv (Linux: libmpv2; macOS: brew install mpv; Windows: an mpv shared-library build), or set FLICK_MPV_LIBRARY to its full path.\n{}",
            failures.join("\n")
        )
    }

    fn from_library(library: Library) -> Result<Self> {
        // SAFETY: each symbol name is part of the public libmpv C ABI and its
        // signature above matches that ABI. The returned Api owns the library.
        unsafe {
            let version = library.get::<ApiVersion>(b"mpv_client_api_version\0")?();
            let major = version >> 16;
            let minor = version & 0xffff;
            ensure!(
                major == 2 || (major == 1 && minor >= 108),
                "Unsupported libmpv client API {major}.{minor}; Flick requires API 1.108 or 2.x"
            );
            Ok(Self {
                create: *library.get(b"mpv_create\0")?,
                initialize: *library.get(b"mpv_initialize\0")?,
                set_option: *library.get(b"mpv_set_option_string\0")?,
                command: *library.get(b"mpv_command\0")?,
                command_async: *library.get(b"mpv_command_async\0")?,
                set_async: *library.get(b"mpv_set_property_async\0")?,
                observe: *library.get(b"mpv_observe_property\0")?,
                unobserve: *library.get(b"mpv_unobserve_property\0")?,
                set_property: *library.get(b"mpv_set_property_string\0")?,
                get_property: *library.get(b"mpv_get_property_string\0")?,
                free: *library.get(b"mpv_free\0")?,
                wait_event: *library.get(b"mpv_wait_event\0")?,
                terminate_destroy: *library.get(b"mpv_terminate_destroy\0")?,
                error_string: *library.get(b"mpv_error_string\0")?,
                render_create: *library.get(b"mpv_render_context_create\0")?,
                render: *library.get(b"mpv_render_context_render\0")?,
                render_update: *library.get(b"mpv_render_context_update\0")?,
                render_get_info: library
                    .get(b"mpv_render_context_get_info\0")
                    .ok()
                    .map(|f| *f),
                set_render_callback: *library.get(b"mpv_render_context_set_update_callback\0")?,
                render_free: *library.get(b"mpv_render_context_free\0")?,
                stream_add: library.get(b"mpv_stream_cb_add_ro\0").ok().map(|f| *f),
                _library: library,
            })
        }
    }

    fn check(&self, code: c_int, action: &str) -> Result<()> {
        if code < 0 {
            bail!("{action}: {} (libmpv {code})", self.error(code));
        }
        Ok(())
    }

    fn error(&self, code: c_int) -> String {
        // SAFETY: mpv_error_string returns a static NUL-terminated string.
        let message = unsafe { (self.error_string)(code) };
        if message.is_null() {
            return format!("Unknown libmpv error {code}");
        }
        unsafe { CStr::from_ptr(message) }
            .to_string_lossy()
            .into_owned()
    }
}

fn register_stream(
    api: &Api,
    handle: NonNull<c_void>,
    protocol: &str,
    opener: &Arc<StreamOpener>,
) -> Result<()> {
    let add = api
        .stream_add
        .context("This libmpv build cannot play from Flick streams")?;
    let name = CString::new(protocol).context("Protocol name contains a NUL byte")?;
    let user_data = std::ptr::from_ref(opener).cast_mut().cast();
    // SAFETY: the handle is live; the caller keeps the opener at a stable
    // address until after the core is destroyed.
    api.check(
        unsafe { add(handle.as_ptr(), name.as_ptr(), user_data, stream_open) },
        &format!("Register {protocol} streams"),
    )
}

/// Converts `input`, a path or a stream address, into `output` with
/// libmpv's encoder, as VLC's Convert/Save does. `options` choose the
/// encoders (`ovc`, `oac`, their `ovcopts` and `oacopts`, `vid=no` for
/// sound alone). libmpv decodes and encodes as fast as it can, with
/// hardware encoders where they are named. `progress` hears the percent
/// done; setting `cancel` stops conversion. A stopped live capture is saved.
pub fn encode(
    input: &str,
    output: &std::path::Path,
    options: &[(&str, &str)],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f64),
) -> Result<()> {
    let api = Api::load()?;
    #[cfg(target_os = "macos")]
    let capture_opener =
        crate::capture_mac::is_capture(input).then(|| Box::new(crate::capture_mac::opener()));
    #[cfg(target_os = "macos")]
    let live_capture = capture_opener.is_some();
    #[cfg(not(target_os = "macos"))]
    let live_capture = false;
    // SAFETY: the checked function pointer belongs to the loaded library.
    let handle =
        NonNull::new(unsafe { (api.create)() }).context("libmpv could not create an encoder")?;
    struct Handle(&'static Api, NonNull<c_void>);
    impl Drop for Handle {
        fn drop(&mut self) {
            // Destroying the core finishes the file: the muxer writes its
            // index, such as MP4's moov, as libmpv shuts down.
            // SAFETY: the handle is live and used by nothing else.
            unsafe { (self.0.terminate_destroy)(self.1.as_ptr()) };
        }
    }
    let handle = Handle(api, handle);
    let set = |name: &str, value: &str| -> Result<()> {
        let name = CString::new(name)?;
        let value = CString::new(value)?;
        // SAFETY: both C strings outlive the call; the handle is live.
        api.check(
            unsafe { (api.set_option)(handle.1.as_ptr(), name.as_ptr(), value.as_ptr()) },
            &format!("Configure {}", name.to_string_lossy()),
        )
    };
    let target = output
        .to_str()
        .context("The output path is not valid text")?;
    for (name, value) in [
        ("config", "no"),
        ("terminal", "no"),
        ("input-default-bindings", "no"),
        ("sub-auto", "no"),
        ("o", target),
    ] {
        set(name, value)?;
    }
    #[cfg(target_os = "macos")]
    if live_capture {
        for (name, value) in crate::capture_mac::MPV_OPTIONS {
            set(name, value)?;
        }
    }
    for (name, value) in options {
        set(name, value)?;
    }
    // SAFETY: the handle is live and configured.
    api.check(
        unsafe { (api.initialize)(handle.1.as_ptr()) },
        "Start the encoder",
    )?;
    #[cfg(target_os = "macos")]
    if let Some(opener) = &capture_opener {
        register_stream(api, handle.1, crate::capture_mac::PROTOCOL, opener)?;
    }
    let load = |args: &[&str]| -> Result<()> {
        let strings: Vec<CString> = args
            .iter()
            .map(|arg| CString::new(*arg).context("Argument contains a NUL byte"))
            .collect::<Result<_>>()?;
        let mut pointers: Vec<*const c_char> = strings.iter().map(|s| s.as_ptr()).collect();
        pointers.push(ptr::null());
        // SAFETY: the strings and pointer array outlive the call.
        api.check(
            unsafe { (api.command)(handle.1.as_ptr(), pointers.as_ptr()) },
            args[0],
        )
    };
    load(&["loadfile", input, "replace"])?;
    let mut stopped = false;
    let outcome = loop {
        // SAFETY: the handle is live; the event stays valid until the next
        // wait on this handle.
        let event = unsafe { &*(api.wait_event)(handle.1.as_ptr(), 0.25) };
        match event.event_id {
            // MPV_EVENT_SHUTDOWN.
            1 => break Ok(()),
            // MPV_EVENT_END_FILE: the reason says whether it finished.
            7 if !event.data.is_null() => {
                // SAFETY: END_FILE data starts with the reason and error.
                let end = unsafe { &*event.data.cast::<EndFilePrefix>() };
                break match EndReason::from_native(end.reason) {
                    EndReason::Error => Err(anyhow::anyhow!(
                        "Could not convert this video: {}",
                        api.error(end.error)
                    )),
                    _ if stopped && !live_capture => Err(anyhow::anyhow!("Conversion cancelled")),
                    _ => Ok(()),
                };
            }
            _ => {}
        }
        if cancel.load(Ordering::Relaxed) && !stopped {
            stopped = true;
            let _ = load(&["stop"]);
        }
        let name = c"percent-pos";
        // SAFETY: the handle is live; the result is freed with mpv_free.
        let value = unsafe { (api.get_property)(handle.1.as_ptr(), name.as_ptr()) };
        if !value.is_null() {
            if let Ok(percent) = unsafe { CStr::from_ptr(value) }
                .to_str()
                .map(str::parse::<f64>)
                && let Ok(percent) = percent
            {
                progress(percent.clamp(0., 100.));
            }
            // SAFETY: allocated by libmpv above.
            unsafe { (api.free)(value.cast()) };
        }
    };
    drop(handle);
    if outcome.is_err() {
        let _ = std::fs::remove_file(output);
    } else {
        progress(100.);
    }
    outcome
}

/// Chapters from mpv's `chapter-list` JSON, sorted by start time.
fn parse_chapters(json: &str) -> Vec<Chapter> {
    let mut chapters = serde_json::from_str::<Vec<Value>>(json)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|chapter| {
            let time = chapter["time"]
                .as_f64()
                .filter(|t| t.is_finite() && *t >= 0.)?;
            Some(Chapter {
                title: chapter["title"].as_str().unwrap_or_default().to_owned(),
                time,
            })
        })
        .collect::<Vec<_>>();
    chapters.sort_by(|a, b| a.time.total_cmp(&b.time));
    chapters
}

/// An audio output mpv can play to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioDevice {
    /// mpv's `audio-device` value; `auto` follows the system's choice.
    pub name: String,
    pub description: String,
}

/// mpv's `audio-device-list` JSON.
pub fn parse_audio_devices(json: &str) -> Vec<AudioDevice> {
    serde_json::from_str::<Vec<Value>>(json)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|device| {
            let name = device["name"].as_str()?.to_owned();
            let description = device["description"]
                .as_str()
                .filter(|text| !text.is_empty())
                .unwrap_or(&name)
                .to_owned();
            Some(AudioDevice { name, description })
        })
        .collect()
}

/// Rows of the media information panel, such as ("Video", "h264 · 1920×1080
/// · 23.976 fps · 4.2 Mb/s"), from mpv property values. Missing values
/// leave out their part, and a row with nothing is left out.
pub fn media_rows(get: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    let get = |name: &str| get(name).filter(|value| !value.is_empty() && value != "no");
    let number = |name: &str| get(name).and_then(|value| value.parse::<f64>().ok());
    let bitrate = |name: &str| {
        number(name).filter(|bits| *bits > 0.).map(|bits| {
            if bits >= 1e6 {
                format!("{:.1} Mb/s", bits / 1e6)
            } else {
                format!("{:.0} kb/s", bits / 1e3)
            }
        })
    };
    let join =
        |parts: Vec<Option<String>>| parts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let size = number("file-size").map(|bytes| {
        if bytes >= 1e9 {
            format!("{:.2} GB", bytes / 1e9)
        } else {
            format!("{:.1} MB", bytes / 1e6)
        }
    });
    let fps = number("container-fps")
        .or_else(|| number("estimated-vf-fps"))
        .filter(|fps| *fps > 0.)
        .map(|fps| format!("{} fps", (fps * 1000.).round() / 1000.));
    let dimensions = get("video-params/w")
        .zip(get("video-params/h"))
        .map(|(w, h)| format!("{w}×{h}"));
    let channels = get("audio-params/channel-count").map(|count| match count.as_str() {
        "1" => "mono".to_owned(),
        "2" => "stereo".to_owned(),
        count => format!("{count} channels"),
    });
    let rate = number("audio-params/samplerate").map(|hz| format!("{} kHz", hz / 1000.));
    let dropped = number("frame-drop-count")
        .zip(number("decoder-frame-drop-count"))
        .map(|(output, decoder)| format!("{output} at output, {decoder} in decoding"));
    let rows = [
        ("Container", join(vec![get("file-format"), size])),
        (
            "Video",
            join(vec![
                get("video-format"),
                dimensions,
                fps,
                bitrate("video-bitrate"),
            ]),
        ),
        (
            "Color",
            join(vec![
                get("video-params/pixelformat"),
                get("video-params/colormatrix"),
                get("video-params/gamma"),
            ]),
        ),
        (
            "Decoder",
            if get("video-format").is_some() {
                get("hwdec-current")
                    .map(|hwdec| format!("Hardware ({hwdec})"))
                    .unwrap_or_else(|| "Software".to_owned())
            } else {
                String::new()
            },
        ),
        (
            "Audio",
            join(vec![
                get("audio-codec-name"),
                channels,
                rate,
                bitrate("audio-bitrate"),
            ]),
        ),
        ("Dropped frames", dropped.unwrap_or_default()),
        (
            "Buffered",
            number("demuxer-cache-duration")
                .map(|seconds| format!("{seconds:.1} s"))
                .unwrap_or_default(),
        ),
        (
            "A/V sync",
            number("avsync")
                .map(|seconds| format!("{:+.0} ms", seconds * 1000.))
                .unwrap_or_default(),
        ),
    ];
    rows.into_iter()
        .filter(|(_, value)| !value.is_empty())
        .collect()
}

/// Folders beside a video searched for its subtitles, in mpv's path-list
/// form, which separates entries with `;` on Windows and `:` elsewhere.
#[cfg(windows)]
pub(crate) const SUBTITLE_FOLDERS: &str = "subs;Subs;subtitles;Subtitles;sub;Sub";
#[cfg(not(windows))]
pub(crate) const SUBTITLE_FOLDERS: &str = "subs:Subs:subtitles:Subtitles:sub:Sub";

/// Whether an mpv `loop-file` value repeats: `inf`, `yes`, or a count.
pub fn looping(value: Option<&str>) -> bool {
    value.is_some_and(|value| !matches!(value, "" | "no" | "0" | "false"))
}

const OBSERVED_PROPERTIES: &[&str] = &[
    "pause",
    "time-pos",
    "duration",
    "volume",
    "mute",
    "speed",
    "eof-reached",
    "ab-loop-a",
    "ab-loop-b",
    "audio-delay",
    "sub-delay",
    "loop-file",
    "secondary-sid",
    "paused-for-cache",
    "track-list",
    "chapter-list",
];

fn update_cached_property(cache: &mut PlaybackSnapshot, name: &str, value: Option<&str>) {
    let number = |fallback| {
        value
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|n| n.is_finite())
            .unwrap_or(fallback)
    };
    let point = || {
        value
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|n| n.is_finite())
    };
    let flag = value == Some("yes");
    match name {
        "pause" => cache.paused = flag,
        "time-pos" => cache.position = number(0.).max(0.),
        "duration" => cache.duration = number(0.).max(0.),
        "volume" => cache.volume = number(100.),
        "mute" => cache.muted = flag,
        "speed" => cache.speed = number(1.),
        "eof-reached" => cache.eof = flag,
        "ab-loop-a" => cache.loop_start = point(),
        "ab-loop-b" => cache.loop_end = point(),
        "audio-delay" => cache.audio_delay = number(0.),
        "sub-delay" => cache.sub_delay = number(0.),
        "loop-file" => cache.loop_file = looping(value),
        "secondary-sid" => cache.secondary_sid = value.and_then(|id| id.parse().ok()),
        "paused-for-cache" => cache.buffering = flag,
        "track-list" => cache.tracks = parse_tracks(value.unwrap_or_default()),
        "chapter-list" => cache.chapters = parse_chapters(value.unwrap_or_default()),
        _ => {}
    }
}

fn parse_tracks(json: &str) -> Vec<Track> {
    serde_json::from_str::<Vec<Value>>(json)
        .unwrap_or_default()
        .into_iter()
        .map(|track| Track {
            id: track["id"].as_i64().unwrap_or_default(),
            kind: track["type"].as_str().unwrap_or_default().to_owned(),
            title: track["title"].as_str().unwrap_or_default().to_owned(),
            language: track["lang"].as_str().unwrap_or_default().to_owned(),
            selected: track["selected"].as_bool().unwrap_or(false),
            codec: track["codec"].as_str().map(str::to_owned),
            external_path: track["external-filename"].as_str().map(Into::into),
            rotation: track["demux-rotation"]
                .as_u64()
                .map_or(0, |degrees| (degrees % 360) as u16),
            width: track["demux-w"].as_u64().unwrap_or_default() as u32,
            height: track["demux-h"].as_u64().unwrap_or_default() as u32,
            albumart: track["albumart"].as_bool().unwrap_or(false),
            source: track["src-id"].as_i64(),
        })
        .collect()
}

fn library_candidates() -> Vec<OsString> {
    if let Some(path) = std::env::var_os("FLICK_MPV_LIBRARY") {
        return vec![path];
    }
    #[cfg(target_os = "linux")]
    let names = ["libmpv.so.2", "libmpv.so.1", "libmpv.so"];
    #[cfg(target_os = "macos")]
    let names = ["libmpv.2.dylib", "libmpv.1.dylib", "libmpv.dylib"];
    #[cfg(target_os = "windows")]
    let names = ["mpv-2.dll", "libmpv-2.dll", "mpv-1.dll"];
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    let names = ["libmpv.so"];

    // A copy shipped with Flick wins over one found on the search path, so a
    // bundled app never picks up a different libmpv by accident.
    let mut candidates: Vec<OsString> = Vec::new();
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        for name in names {
            #[cfg(target_os = "macos")]
            candidates.push(directory.join("../Frameworks").join(name).into_os_string());
            candidates.push(directory.join(name).into_os_string());
        }
    }
    candidates.extend(names.iter().map(OsString::from));
    #[cfg(target_os = "macos")]
    for directory in ["/opt/homebrew/lib", "/usr/local/lib"] {
        for name in names {
            candidates.push(PathBuf::from(directory).join(name).into_os_string());
        }
    }
    candidates
}

// mpv requires at least four-byte alignment for BGR0. The fallback buffer
// uses 64-byte pointer and stride alignment, mpv's fast path.
#[derive(Clone)]
#[repr(C, align(64))]
struct RenderBlock([u8; 64]);

#[derive(Default)]
struct RenderBuffer {
    width: u32,
    height: u32,
    stride: usize,
    /// Allocated only for [`Target::Aligned`] frames.
    blocks: Vec<RenderBlock>,
}

/// Where libmpv writes a frame before GPUI receives it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    /// Straight into the tightly packed frame handed to GPUI: no extra copy.
    Direct,
    /// Into a persistent 64-byte-aligned buffer, then copied row by row.
    Aligned,
}

impl Target {
    /// GPUI needs tightly packed rows and takes ownership of each frame, so
    /// libmpv renders straight into the frame whenever the allocation meets
    /// BGR0's four-byte pixel alignment. On Linux this beat the aligned copy
    /// at every measured size, even without 64-byte rows or pointers (see
    /// docs/VALIDATION.md). Rust only guarantees one-byte alignment for a
    /// byte vector, so the aligned buffer remains the fallback.
    fn choose(pointer: usize) -> Self {
        if pointer.is_multiple_of(4) {
            Self::Direct
        } else {
            Self::Aligned
        }
    }
}

/// A single-thread-bound libmpv instance. It is intentionally neither Send nor
/// Sync; callers do not need to uphold any hidden native threading contract.
pub struct Player {
    handle: NonNull<c_void>,
    renderer: *mut c_void,
    buffer: RefCell<RenderBuffer>,
    requested_entry: Cell<Option<i64>>,
    event_entry: Cell<Option<i64>>,
    file_loaded: Cell<bool>,
    playback_restarts: Cell<u64>,
    started_files: Cell<u64>,
    ended_files: Cell<u64>,
    /// The file queued after the loaded one for gapless playback: its
    /// playlist entry and source.
    next_entry: RefCell<Option<(i64, String)>>,
    /// The loaded file reached its end with a next file queued, which
    /// libmpv starts next.
    handing_off: Cell<bool>,
    /// The source libmpv went on to, until `load` takes it over, and
    /// whether it has loaded.
    advanced: RefCell<Option<(String, bool)>>,
    /// A queued entry withdrawn too late to stop libmpv starting it.
    withdrawn_entry: Cell<Option<i64>>,
    events_drained: Cell<bool>,
    cached: RefCell<PlaybackSnapshot>,
    metadata_dirty: Cell<bool>,
    operations: RefCell<Operations>,
    redraw_requested: Box<AtomicBool>,
    /// The observation watching the requested file for its first decoded
    /// picture, by reply ID; see [`Player::watch_for_picture`].
    picture_watch: Cell<Option<u64>>,
    /// Observations made so far, so each gets a fresh reply ID.
    picture_watches: Cell<u64>,
    /// When the requested file's first picture was decoded.
    decoded_at: Cell<Option<Instant>>,
    /// A synchronous render of the requested file has drawn its picture.
    pictured: Cell<bool>,
    /// Set by [`Player::render_in_background`]; owns the render context.
    render_thread: RefCell<Option<RenderThread>>,
    /// The render thread presents on the GPU.
    gpu: Cell<bool>,
    /// Openers for registered protocols. libmpv keeps protocols until the
    /// core is destroyed, and fields drop after `Drop::drop` destroys it.
    /// Each is boxed because libmpv holds a thin pointer to the Arc, which
    /// must not move when the vector grows.
    #[allow(clippy::vec_box)]
    protocols: RefCell<Vec<Box<Arc<StreamOpener>>>>,
    api: &'static Api,
    _main_thread: PhantomData<Rc<()>>,
}

impl Player {
    pub fn new() -> Result<Self> {
        // The playing video's libmpv messages, for reporting problems.
        match crate::logs::mpv_log()
            .as_deref()
            .and_then(std::path::Path::to_str)
        {
            Some(log) => Self::create(&[("log-file", log)]),
            None => Self::create(&[]),
        }
    }

    /// A silent player for poster frames and previews: no audio output,
    /// audio decoding, or subtitles.
    pub fn silent() -> Result<Self> {
        Self::create(&[
            ("ao", "null"),
            ("aid", "no"),
            ("sid", "no"),
            ("sub-auto", "no"),
            ("mute", "yes"),
        ])
    }

    fn create(extra: &[(&str, &str)]) -> Result<Self> {
        let api = Api::load()?;
        // SAFETY: the checked function pointer belongs to the loaded library.
        let handle = NonNull::new(unsafe { (api.create)() })
            .context("libmpv could not create a playback instance")?;
        let mut player = Self {
            handle,
            renderer: ptr::null_mut(),
            buffer: RefCell::new(RenderBuffer::default()),
            requested_entry: Cell::new(None),
            event_entry: Cell::new(None),
            file_loaded: Cell::new(false),
            playback_restarts: Cell::new(0),
            started_files: Cell::new(0),
            ended_files: Cell::new(0),
            next_entry: RefCell::new(None),
            handing_off: Cell::new(false),
            advanced: RefCell::new(None),
            withdrawn_entry: Cell::new(None),
            events_drained: Cell::new(false),
            cached: RefCell::new(PlaybackSnapshot::default()),
            metadata_dirty: Cell::new(true),
            operations: RefCell::new(Operations::default()),
            redraw_requested: Box::new(AtomicBool::new(false)),
            picture_watch: Cell::new(None),
            picture_watches: Cell::new(0),
            decoded_at: Cell::new(None),
            pictured: Cell::new(false),
            render_thread: RefCell::new(None),
            gpu: Cell::new(false),
            protocols: RefCell::new(Vec::new()),
            api,
            _main_thread: PhantomData,
        };
        // FLICK_HWDEC=no compares against pure software decoding.
        let hwdec = std::env::var("FLICK_HWDEC").unwrap_or_else(|_| "auto-copy".into());
        // Any failure after creating the handle drops player and releases it.
        for (name, value) in [
            ("config", "no"),
            ("terminal", "no"),
            // mpv's own keys (q quits, space pauses, and the rest) are never
            // loaded, while bindings scripts make with mp.add_key_binding,
            // which mpv counts as default bindings, still work; see
            // `scripts`. Keys reach libmpv only when scripts are on.
            ("input-builtin-bindings", "no"),
            ("input-default-bindings", "yes"),
            ("input-vo-keyboard", "no"),
            ("vo", "libmpv"),
            // Copy-back decoding keeps the software renderer's frame access.
            ("hwdec", hwdec.as_str()),
            ("vd-lavc-dr", "no"),
            // Software-decoded frames (MPEG-4 Part 2, VP8, MPEG-2) reach the
            // GPU through pixel buffer objects, asynchronously: about half
            // the instructions of a synchronous upload, with the same frames
            // shown. Hardware frames are mapped, not uploaded, so unchanged.
            ("opengl-pbo", "yes"),
            ("keep-open", "yes"),
            // The next song, when one is queued for gapless playback, opens
            // before the current one ends.
            ("prefetch-playlist", "yes"),
            ("idle", "yes"),
            ("osd-level", "0"),
            ("video-timing-offset", "0"),
            // The software renderer aborts on a rotated frame; Flick turns
            // the picture with filters instead. See `video_adjust`.
            ("video-rotate", "no"),
            // Load subtitles named like the video, such as `Film.en.srt`
            // beside `Film.mkv`, and those in a Subs folder, as IINA does.
            ("sub-auto", "fuzzy"),
            ("sub-file-paths", SUBTITLE_FOLDERS),
        ] {
            player.option(name, value)?;
        }
        // Normal builds use the platform audio device; smoke tests may use the
        // timed null audio device without changing production defaults.
        if std::env::var("FLICK_AUDIO").as_deref() == Ok("null") {
            player.option("ao", "null")?;
        }
        for (name, value) in extra {
            player.option(name, value)?;
        }
        // SAFETY: the handle is live, and all initialization options are set.
        player.api.check(
            unsafe { (player.api.initialize)(player.handle.as_ptr()) },
            "Initialize playback",
        )?;
        player.create_software_renderer()?;
        // Observations initialize themselves asynchronously. cached_snapshot
        // never waits for native property reads and is advanced by poll_events.
        for name in OBSERVED_PROPERTIES {
            let name = CString::new(*name)?;
            player.api.check(
                unsafe { (player.api.observe)(player.handle.as_ptr(), 0, name.as_ptr(), 1) },
                "Observe playback state",
            )?;
        }
        Ok(player)
    }

    /// libmpv's software renderer, used for synchronous renders and by the
    /// render thread unless it presents on the GPU.
    fn create_software_renderer(&mut self) -> Result<()> {
        let mut parameters = [
            RenderParam {
                kind: 1, // MPV_RENDER_PARAM_API_TYPE: char*
                data: c"sw".as_ptr().cast_mut().cast(),
            },
            RenderParam::end(),
        ];
        // SAFETY: output pointer and terminated params are valid for this call.
        let code = unsafe {
            (self.api.render_create)(
                &mut self.renderer,
                self.handle.as_ptr(),
                parameters.as_mut_ptr(),
            )
        };
        self.api.check(code, "Create software video renderer")?;
        ensure!(
            !self.renderer.is_null(),
            "libmpv returned no video renderer"
        );
        // SAFETY: the boxed atomic has a stable address across Player moves.
        // Drop unregisters this callback before releasing its storage.
        unsafe {
            (self.api.set_render_callback)(
                self.renderer,
                Some(request_redraw),
                (&*self.redraw_requested as *const AtomicBool)
                    .cast_mut()
                    .cast(),
            );
        }
        Ok(())
    }

    fn option(&self, name: &str, value: &str) -> Result<()> {
        let action = format!("Configure {name}={value}");
        let name = CString::new(name).context("Option name contains a NUL byte")?;
        let value = CString::new(value).context("Option value contains a NUL byte")?;
        // SAFETY: both C strings live through the call and the handle is live.
        self.api.check(
            unsafe { (self.api.set_option)(self.handle.as_ptr(), name.as_ptr(), value.as_ptr()) },
            &action,
        )
    }

    /// Run a native argument array, never a shell command or an mpv command
    /// string. Paths containing spaces therefore stay one argument.
    pub fn command(&self, args: &[&str]) -> Result<()> {
        ensure!(!args.is_empty(), "Playback command needs a name");
        if matches!(
            args[0],
            "loadfile" | "sub-add" | "sub-remove" | "audio-add" | "video-add" | "cycle"
        ) {
            self.metadata_dirty.set(true);
        }
        let strings: Vec<CString> = args
            .iter()
            .map(|arg| CString::new(*arg).context("Playback argument contains a NUL byte"))
            .collect::<Result<_>>()?;
        let mut pointers: Vec<*const c_char> = strings.iter().map(|arg| arg.as_ptr()).collect();
        pointers.push(ptr::null());
        // SAFETY: all strings and the NUL-terminated pointer array outlive the
        // synchronous call. libmpv copies arguments it needs to retain.
        self.api.check(
            unsafe { (self.api.command)(self.handle.as_ptr(), pointers.as_ptr()) },
            args[0],
        )
    }

    pub fn load(&self, path: &str) -> Result<()> {
        self.load_with_options(path, None)
    }

    #[cfg(target_os = "macos")]
    pub fn load_capture(&self, path: &str) -> Result<()> {
        let options = crate::capture_mac::MPV_OPTIONS
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join(",");
        self.load_with_options(path, Some(&options))
    }

    pub fn load_dvd_segment(&self, path: &str) -> Result<()> {
        self.load_with_options(
            path,
            Some(concat!(
                "demuxer-lavf-format=mpeg,demuxer-lavf-probesize=32768,",
                "demuxer-lavf-analyzeduration=0.3,cache=no,cache-pause=no,",
                "demuxer-readahead-secs=0.2,sid=no,sub-auto=no,keep-open=yes,ytdl=no"
            )),
        )
    }

    /// A Blu-ray segment: BDAV packets (192 bytes, with a 4-byte arrival
    /// time stamp), which FFmpeg's transport stream demuxer detects.
    pub fn load_bluray_segment(&self, path: &str) -> Result<()> {
        self.load_with_options(
            path,
            Some(concat!(
                "demuxer-lavf-format=mpegts,demuxer-lavf-probesize=1048576,",
                "demuxer-lavf-analyzeduration=0.5,cache=no,cache-pause=no,",
                "demuxer-readahead-secs=0.2,sub-auto=no,keep-open=yes,ytdl=no"
            )),
        )
    }

    fn load_with_options(&self, path: &str, options: Option<&str>) -> Result<()> {
        let advanced = self.advanced.borrow_mut().take();
        if let Some((source, loaded)) = advanced
            && source == path
            && self.ended_files.get() == 0
        {
            // libmpv is already playing it: take it over. The file that
            // ended stays in libmpv's playlist; drop it.
            if let Some(index) = self.playlist_index_before_current() {
                let _ = self.command(&["playlist-remove", &index.to_string()]);
            }
            if loaded {
                self.operations
                    .borrow_mut()
                    .completed
                    .push_back(PlayerEvent::FileLoaded);
            }
            return self.set_property("pause", "no");
        }
        *self.next_entry.borrow_mut() = None;
        self.handing_off.set(false);
        // Forget already queued events for the previous file. IDs below also
        // filter events emitted concurrently while the new command executes.
        let completions = self
            .poll_events()
            .into_iter()
            .filter(|event| matches!(event, PlayerEvent::OperationCompleted { .. }));
        self.operations.borrow_mut().completed.extend(completions);
        if let Some(options) = options {
            // mpv 0.38 added the insertion index before the options argument.
            if self
                .command(&["loadfile", path, "replace", "-1", options])
                .is_err()
            {
                self.command(&["loadfile", path, "replace", options])?;
            }
        } else {
            self.command(&["loadfile", path, "replace"])?;
        }
        let entry = self
            .property("playlist/0/id")
            .and_then(|value| value.parse().ok())
            .context("libmpv did not identify the requested playlist entry")?;
        self.requested_entry.set(Some(entry));
        self.reset_for_file();
        // A previous file may have been paused or held at EOF.
        self.set_property("pause", "no")
    }

    /// Forgets the previous file's state as a new one starts.
    fn reset_for_file(&self) {
        // The new file has decoded nothing yet; its watch starts with it.
        self.stop_picture_watch();
        self.decoded_at.set(None);
        self.pictured.set(false);
        // Replaced entries' later END_FILE events are filtered out. Keep both
        // lifecycle counts scoped to the newly requested entry as well.
        self.started_files.set(0);
        self.ended_files.set(0);
        self.events_drained.set(false);
        self.file_loaded.set(false);
        self.metadata_dirty.set(true);
        {
            let mut cache = self.cached.borrow_mut();
            cache.tracks.clear();
            cache.chapters.clear();
            cache.position = 0.;
            cache.duration = 0.;
        }
        if let Some(thread) = self.render_thread.borrow().as_ref() {
            let generation = thread.shared.generation.fetch_add(1, Ordering::AcqRel) + 1;
            thread.frames.advance_generation(generation);
            thread.shared.update(|state| {
                state.target = (0, 0);
                false
            });
        }
    }

    /// Queues `source` to play after the loaded file without a gap, as
    /// albums should, or withdraws the queued one with None. libmpv keeps
    /// its audio output open from one to the other; see
    /// [`PlayerEvent::Advanced`].
    pub fn set_next(&self, source: Option<&str>) -> Result<()> {
        let queued = self.next_entry.borrow().clone();
        if queued.as_ref().map(|(_, queued)| queued.as_str()) == source {
            return Ok(());
        }
        if let Some((entry, _)) = queued {
            *self.next_entry.borrow_mut() = None;
            if self.handing_off.replace(false) {
                // The loaded file already ended for it: say so now, and
                // keep libmpv from playing it unseen.
                self.withdrawn_entry.set(Some(entry));
                self.ended_files.set(self.ended_files.get().wrapping_add(1));
                self.operations
                    .borrow_mut()
                    .completed
                    .push_back(PlayerEvent::EndFile(EndReason::Eof));
            }
            if let Some(index) = self.playlist_index(entry) {
                self.command(&["playlist-remove", &index.to_string()])?;
            }
        }
        let Some(source) = source else {
            return Ok(());
        };
        // Held at its end, the loaded file would go on to it paused; the
        // queue opens the next song then instead.
        if self.requested_entry.get().is_none()
            || self.handing_off.get()
            || self.advanced.borrow().is_some()
            || self.property("eof-reached").as_deref() == Some("yes")
        {
            return Ok(());
        }
        self.command(&["loadfile", source, "append"])?;
        let count: usize = self
            .property("playlist-count")
            .and_then(|count| count.parse().ok())
            .context("libmpv did not report its playlist")?;
        let entry = self
            .property(&format!("playlist/{}/id", count.saturating_sub(1)))
            .and_then(|id| id.parse().ok())
            .context("libmpv did not identify the queued file")?;
        *self.next_entry.borrow_mut() = Some((entry, source.to_owned()));
        Ok(())
    }

    fn playlist_index(&self, entry: i64) -> Option<usize> {
        let count: usize = self.property("playlist-count")?.parse().ok()?;
        (0..count).find(|index| {
            self.property(&format!("playlist/{index}/id"))
                .and_then(|id| id.parse::<i64>().ok())
                == Some(entry)
        })
    }

    /// The entry before the one playing, which a gapless handoff leaves.
    fn playlist_index_before_current(&self) -> Option<usize> {
        let current: usize = self.property("playlist-pos")?.parse().ok()?;
        current.checked_sub(1)
    }

    pub fn set_property(&self, name: &str, value: &str) -> Result<()> {
        if matches!(name, "aid" | "vid" | "sid" | "secondary-sid") {
            self.metadata_dirty.set(true);
        }
        let property = CString::new(name).context("Property name contains a NUL byte")?;
        let value = CString::new(value).context("Property value contains a NUL byte")?;
        // SAFETY: C strings and initialized native handle live through the call.
        self.api.check(
            unsafe {
                (self.api.set_property)(self.handle.as_ptr(), property.as_ptr(), value.as_ptr())
            },
            &format!("Set {name}"),
        )
    }

    fn property(&self, name: &str) -> Option<String> {
        let name = CString::new(name).ok()?;
        // SAFETY: native return value is either NULL or an allocated C string.
        let value = unsafe { (self.api.get_property)(self.handle.as_ptr(), name.as_ptr()) };
        if value.is_null() {
            return None;
        }
        let owned = unsafe { CStr::from_ptr(value) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: mpv_free owns this allocation; no reference escapes above.
        unsafe { (self.api.free)(value.cast()) };
        Some(owned)
    }

    /// Scalar reads plus cached tracks/chapters. Existing callers retain the
    /// complete snapshot API without repeatedly parsing unchanged metadata.
    pub fn snapshot(&self) -> PlaybackSnapshot {
        if self.metadata_dirty.get() {
            self.refresh_metadata();
        }
        let mut snapshot = self.scalar_snapshot();
        let cache = self.cached.borrow();
        snapshot.tracks = cache.tracks.clone();
        snapshot.chapters = cache.chapters.clone();
        drop(cache);
        *self.cached.borrow_mut() = snapshot.clone();
        snapshot
    }

    /// Read only frequently changing scalar properties. Tracks and chapters
    /// are empty; use cached_snapshot or snapshot for complete metadata.
    pub fn scalar_snapshot(&self) -> PlaybackSnapshot {
        let number = |name, fallback| {
            self.property(name)
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite())
                .unwrap_or(fallback)
        };
        let flag = |name| self.property(name).as_deref() == Some("yes");
        // ab-loop-a/b read "no" when unset.
        let point = |name| {
            self.property(name)
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite())
        };
        PlaybackSnapshot {
            paused: flag("pause"),
            position: number("time-pos", 0.0).max(0.0),
            duration: number("duration", 0.0).max(0.0),
            volume: number("volume", 100.0),
            muted: flag("mute"),
            speed: number("speed", 1.0),
            tracks: Vec::new(),
            eof: flag("eof-reached"),
            chapters: Vec::new(),
            loop_start: point("ab-loop-a"),
            loop_end: point("ab-loop-b"),
            audio_delay: number("audio-delay", 0.0),
            sub_delay: number("sub-delay", 0.0),
            loop_file: looping(self.property("loop-file").as_deref()),
            secondary_sid: self
                .property("secondary-sid")
                .and_then(|id| id.parse().ok()),
            buffering: flag("paused-for-cache"),
        }
    }

    /// No native calls: returns the latest observed state. Call poll_events
    /// regularly; the initial observations arrive asynchronously.
    pub fn cached_snapshot(&self) -> PlaybackSnapshot {
        self.cached.borrow().clone()
    }

    /// Native discontinuities, not command acknowledgements. Restart events
    /// have no operation ID, so callers must also check the current position.
    pub fn playback_restarts(&self) -> u64 {
        self.playback_restarts.get()
    }

    /// Every accepted START_FILE for the requested entry has an END_FILE,
    /// emitted after native teardown. Also covers failed and never-started
    /// loads. Check native idle/empty separately, after stop and event polling.
    pub fn files_ended(&self) -> bool {
        self.events_drained.get()
            && !self.operations.borrow().poisoned
            && self.started_files.get() == self.ended_files.get()
    }

    /// Refresh just the position on the control worker, without reading track
    /// or chapter JSON. Observed properties can lag a native command reply.
    pub fn refresh_position(&self) -> Option<f64> {
        let position = self
            .property("time-pos")?
            .parse::<f64>()
            .ok()
            .filter(|position| position.is_finite())?
            .max(0.);
        self.cached.borrow_mut().position = position;
        Some(position)
    }

    pub fn refresh_metadata(&self) {
        let tracks = self
            .property("track-list")
            .map(|json| parse_tracks(&json))
            .unwrap_or_default();
        let chapters = self
            .property("chapter-list")
            .map(|json| parse_chapters(&json))
            .unwrap_or_default();
        let mut cache = self.cached.borrow_mut();
        cache.tracks = tracks;
        cache.chapters = chapters;
        self.metadata_dirty.set(false);
    }

    /// Enqueue a native async command. Completion order follows submission
    /// order, including across properties and seeks. Call poll_events to make
    /// progress. Synchronous command/property calls are separate ordering APIs.
    pub fn command_async(&self, args: &[&str]) -> Result<OperationId> {
        ensure!(!args.is_empty(), "Playback command needs a name");
        let args = args
            .iter()
            .map(|arg| CString::new(*arg).context("Playback argument contains a NUL byte"))
            .collect::<Result<_>>()?;
        self.enqueue_operation(Operation::Command(args))
    }

    pub fn set_property_async(&self, name: &str, value: &str) -> Result<OperationId> {
        self.enqueue_operation(Operation::Property(
            CString::new(name)?,
            CString::new(value)?,
        ))
    }

    /// Drag with exact=false; release with exact=true. This never unpauses.
    /// Only the newest pending contiguous seek survives coalescing.
    pub fn seek_async(&self, seconds: f64, exact: bool) -> Result<OperationId> {
        ensure!(seconds.is_finite(), "Seek position must be finite");
        self.enqueue_operation(Operation::Seek {
            seconds: seconds.max(0.),
            exact,
        })
    }

    pub fn operations_pending(&self) -> bool {
        let operations = self.operations.borrow();
        operations.active.is_some() || !operations.pending.is_empty()
    }

    fn enqueue_operation(&self, operation: Operation) -> Result<OperationId> {
        let id = self.operations.borrow_mut().enqueue(operation)?;
        self.start_next_operation();
        Ok(id)
    }

    fn start_next_operation(&self) {
        let mut operations = self.operations.borrow_mut();
        while operations.active.is_none() {
            let Some((id, operation)) = operations.pending.pop_front() else {
                break;
            };
            let code = match operation {
                Operation::Command(args) => {
                    let mut pointers: Vec<_> = args.iter().map(|s| s.as_ptr()).collect();
                    pointers.push(ptr::null());
                    // SAFETY: mpv copies the argument array during this call.
                    unsafe { (self.api.command_async)(self.handle.as_ptr(), id, pointers.as_ptr()) }
                }
                Operation::Property(name, value) => {
                    let mut string = value.as_ptr();
                    // MPV_FORMAT_STRING expects a char**, copied by the API.
                    unsafe {
                        (self.api.set_async)(
                            self.handle.as_ptr(),
                            id,
                            name.as_ptr(),
                            1,
                            (&mut string as *mut *const c_char).cast(),
                        )
                    }
                }
                Operation::Seek { seconds, exact } => {
                    let time = CString::new(format!("{seconds:.6}")).expect("finite seek");
                    let mode = if exact {
                        c"absolute+exact"
                    } else {
                        c"absolute+keyframes"
                    };
                    let pointers = [c"seek".as_ptr(), time.as_ptr(), mode.as_ptr(), ptr::null()];
                    unsafe { (self.api.command_async)(self.handle.as_ptr(), id, pointers.as_ptr()) }
                }
            };
            if code < 0 {
                operations
                    .completed
                    .push_back(PlayerEvent::OperationCompleted {
                        id,
                        result: OperationResult::Failed(self.api.error(code)),
                    });
            } else {
                operations.active = Some(id);
            }
        }
    }

    /// The video's display size after aspect correction, once known.
    pub fn video_size(&self) -> Option<(u32, u32)> {
        let dimension = |name| {
            self.property(name)
                .and_then(|value| value.parse::<u32>().ok())
                .filter(|value| *value > 0)
        };
        Some((dimension("video-params/dw")?, dimension("video-params/dh")?))
    }

    /// The media information panel's rows for the playing video.
    pub fn media_rows(&self) -> Vec<(&'static str, String)> {
        media_rows(|name| self.property(name))
    }

    /// Audio outputs, and the one in use.
    pub fn audio_devices(&self) -> (Vec<AudioDevice>, String) {
        (
            self.property("audio-device-list")
                .map(|json| parse_audio_devices(&json))
                .unwrap_or_default(),
            self.property("audio-device").unwrap_or_default(),
        )
    }

    /// The clockwise rotation in the playing video's metadata.
    pub fn file_rotation(&self) -> u16 {
        self.property("current-tracks/video/demux-rotation")
            .and_then(|value| value.parse::<u16>().ok())
            .map_or(0, |degrees| degrees % 360)
    }

    /// The size of the picture after filters, such as a turn.
    pub fn display_size(&self) -> Option<(u32, u32)> {
        let dimension = |name| {
            self.property(name)
                .and_then(|value| value.parse::<u32>().ok())
                .filter(|value| *value > 0)
        };
        Some((
            dimension("video-out-params/dw")?,
            dimension("video-out-params/dh")?,
        ))
    }

    /// The video codec's short name, such as `h264`.
    pub fn video_codec(&self) -> Option<String> {
        self.property("video-codec-name")
            .or_else(|| self.property("current-tracks/video/codec"))
            .filter(|value| !value.is_empty())
    }

    /// Frames mpv dropped because presentation fell behind.
    pub fn dropped_frames(&self) -> Option<u64> {
        self.property("frame-drop-count")?.parse().ok()
    }

    /// Read a libmpv diagnostic property without changing playback state.
    /// Unavailable properties stay `None`, rather than being reported as zero.
    pub fn diagnostic_property(&self, name: &str) -> Option<String> {
        self.property(name)
    }

    /// The active hardware decoder, or `None` while decoding in software.
    pub fn hardware_decoder(&self) -> Option<String> {
        self.property("hwdec-current")
            .filter(|value| !value.is_empty() && value != "no")
    }

    /// Drain queued events with a zero timeout; never wait for the next event.
    pub fn poll_events(&self) -> Vec<PlayerEvent> {
        let mut events: Vec<_> = self.operations.borrow_mut().completed.drain(..).collect();
        self.events_drained.set(false);
        // Bound work per UI tick, even if a malfunctioning input floods events.
        for _ in 0..256 {
            // SAFETY: the pointer is valid until the next wait_event call. All
            // event data is copied before the loop advances.
            let event = unsafe { (self.api.wait_event)(self.handle.as_ptr(), 0.0) };
            let Some(event) = (unsafe { event.as_ref() }) else {
                break;
            };
            match event.event_id {
                0 => {
                    self.events_drained.set(true);
                    break; // MPV_EVENT_NONE
                }
                6 => {
                    // START_FILE identifies subsequent FILE_LOADED events,
                    // which themselves carry no file or request identifier.
                    if let Some(start) = unsafe { event.data.cast::<StartFile>().as_ref() } {
                        self.event_entry.set(Some(start.playlist_entry_id));
                        let queued = self.next_entry.borrow().clone();
                        if let Some((entry, source)) = queued
                            && entry == start.playlist_entry_id
                            && self.handing_off.replace(false)
                        {
                            // The gapless handoff: this file is now the one
                            // Flick follows.
                            *self.next_entry.borrow_mut() = None;
                            self.requested_entry.set(Some(entry));
                            self.started_files.set(0);
                            self.ended_files.set(0);
                            self.reset_for_file();
                            *self.advanced.borrow_mut() = Some((source.clone(), false));
                            events.push(PlayerEvent::Advanced(source));
                        } else if self.withdrawn_entry.get() == Some(start.playlist_entry_id) {
                            // Withdrawn after the last file ended: libmpv
                            // must not play it unseen.
                            self.withdrawn_entry.set(None);
                            let _ = self.command(&["stop"]);
                            continue;
                        }
                        if self.requested_entry.get() == Some(start.playlist_entry_id) {
                            self.started_files
                                .set(self.started_files.get().wrapping_add(1));
                            self.watch_for_picture();
                        }
                    }
                }
                7 => {
                    // MPV_EVENT_END_FILE, with a stable reason/error prefix.
                    let mut reason = EndReason::Stop;
                    if let Some(end) = unsafe { event.data.cast::<EndFilePrefix>().as_ref() } {
                        if self.requested_entry.get() != Some(end.playlist_entry_id) {
                            continue;
                        }
                        self.file_loaded.set(false);
                        reason = EndReason::from_native(end.reason);
                        if self.next_entry.borrow().is_some() {
                            if reason == EndReason::Eof {
                                // libmpv goes on to the queued file; its
                                // START_FILE takes over.
                                self.handing_off.set(true);
                                continue;
                            }
                            // Ended any other way: libmpv must not go on.
                            let _ = self.set_next(None);
                        }
                        self.ended_files.set(self.ended_files.get().wrapping_add(1));
                        if reason == EndReason::Error {
                            events.push(PlayerEvent::Failed(format!(
                                "Playback failed: {}",
                                self.api.error(end.error)
                            )));
                        }
                    }
                    events.push(PlayerEvent::EndFile(reason));
                }
                8 if self.event_entry.get() == self.requested_entry.get() => {
                    self.file_loaded.set(true);
                    self.metadata_dirty.set(true);
                    if let Some((_, loaded)) = self.advanced.borrow_mut().as_mut() {
                        *loaded = true;
                    }
                    events.push(PlayerEvent::FileLoaded);
                }
                4 | 5 => {
                    let mut operations = self.operations.borrow_mut();
                    if operations.active == Some(event.reply_userdata) {
                        operations.active = None;
                        events.push(PlayerEvent::OperationCompleted {
                            id: event.reply_userdata,
                            result: if event.error < 0 {
                                OperationResult::Failed(self.api.error(event.error))
                            } else {
                                OperationResult::Completed
                            },
                        });
                    }
                    drop(operations);
                    self.start_next_operation();
                }
                21 if self.event_entry.get() == self.requested_entry.get() => {
                    // MPV_EVENT_PLAYBACK_RESTART (libmpv 0.37 client.h).
                    // COMMAND_REPLY can arrive before this and time-pos.
                    self.playback_restarts
                        .set(self.playback_restarts.get().wrapping_add(1));
                }
                22 => {
                    // SAFETY: event memory lives until the next wait_event;
                    // STRING values are char** per mpv_event_property ABI.
                    if let Some(property) = unsafe { event.data.cast::<EventProperty>().as_ref() }
                        && !property.name.is_null()
                    {
                        let name = unsafe { CStr::from_ptr(property.name) }.to_string_lossy();
                        let value = if property.format == 1 && !property.data.is_null() {
                            let string = unsafe { *property.data.cast::<*const c_char>() };
                            if string.is_null() {
                                None
                            } else {
                                Some(unsafe { CStr::from_ptr(string) }.to_string_lossy())
                            }
                        } else {
                            None
                        };
                        if event.reply_userdata == 0 {
                            update_cached_property(
                                &mut self.cached.borrow_mut(),
                                &name,
                                value.as_deref(),
                            );
                        } else if value.is_some()
                            && self.picture_watch.get() == Some(event.reply_userdata)
                        {
                            self.picture_decoded();
                        }
                    }
                }
                24 => {
                    // Lost async replies must not leave the ordered queue stuck.
                    let mut operations = self.operations.borrow_mut();
                    operations.poisoned = true;
                    if let Some(id) = operations.active.take() {
                        events.push(PlayerEvent::OperationCompleted {
                            id,
                            result: OperationResult::Failed(
                                "Playback event queue overflowed".into(),
                            ),
                        });
                    }
                    for (id, _) in operations.pending.drain(..) {
                        events.push(PlayerEvent::OperationCompleted {
                            id,
                            result: OperationResult::Failed(
                                "Playback event queue overflowed".into(),
                            ),
                        });
                    }
                    self.metadata_dirty.set(true);
                    events.push(PlayerEvent::Error(
                        "Playback event queue overflowed; some updates were lost".into(),
                    ));
                }
                _ if event.error < 0 => {
                    events.push(PlayerEvent::Error(self.api.error(event.error)));
                }
                _ => {}
            }
        }
        events.extend(self.operations.borrow_mut().completed.drain(..));
        events
    }

    /// Render only when a new frame or changed target size needs presentation.
    /// libmpv performs aspect-preserving scaling and letterboxing itself.
    /// After [`Player::render_in_background`], frames come from the render
    /// thread instead and this returns `None`.
    pub fn render(&self, width: u32, height: u32) -> Result<Option<VideoFrame>> {
        self.render_to(width, height, None)
    }

    fn render_to(
        &self,
        width: u32,
        height: u32,
        force: Option<Target>,
    ) -> Result<Option<VideoFrame>> {
        if width == 0 || height == 0 || !self.file_loaded.get() || self.renderer.is_null() {
            return Ok(None);
        }
        // Keep callback notifications even when libmpv's 200ms presentation
        // timeout has already promoted next_frame to cur_frame. In that case
        // update() returns no pending frame, but cur_frame still needs drawing.
        // Relying only on update() freezes paused seek previews at the old image.
        let requested = self.redraw_requested.swap(false, Ordering::AcqRel);
        // SAFETY: the renderer is live and only used on this Player's thread.
        let rendered = unsafe {
            render_frame(
                self.api,
                self.renderer,
                &mut self.buffer.borrow_mut(),
                requested,
                (width, height),
                force,
            )
        }?;
        Ok(rendered.map(|(mut frame, pending)| {
            let decoded = self.decoded_at.get().map(|at| at.elapsed());
            if shows_picture(decoded, pending, false) {
                self.pictured.set(true);
            }
            frame.picture = self.pictured.get();
            frame
        }))
    }

    /// Watches the requested file for its first decoded picture: libmpv's
    /// `video-params/pixelformat` exists only once this file's decoder has
    /// produced one, so a file whose video can't be decoded, or that has
    /// none, never reports it. (Before that, libmpv answers `video-params`
    /// with the container's width and height alone, so those say nothing.)
    /// A fresh observation each time, so libmpv reports the value for this
    /// file even when it equals the last file's, which a lasting
    /// observation could coalesce away. Called as the file starts, once the
    /// last file's video is gone.
    fn watch_for_picture(&self) {
        self.stop_picture_watch();
        let id = PICTURE_WATCH | self.picture_watches.get();
        self.picture_watches
            .set(self.picture_watches.get().wrapping_add(1) & !PICTURE_WATCH);
        // SAFETY: the handle is live and the name is NUL-terminated.
        // MPV_FORMAT_STRING; a missing value arrives as MPV_FORMAT_NONE.
        let name = c"video-params/pixelformat";
        let code = unsafe { (self.api.observe)(self.handle.as_ptr(), id, name.as_ptr(), 1) };
        if code < 0 {
            // Without the watch, a picture is only assumed once it settles.
            tracing::warn!(error = %self.api.error(code), "Could not watch for the first picture");
            self.picture_decoded();
        } else {
            self.picture_watch.set(Some(id));
        }
    }

    fn stop_picture_watch(&self) {
        if let Some(id) = self.picture_watch.take() {
            // SAFETY: the handle is live; unknown IDs are ignored.
            unsafe { (self.api.unobserve)(self.handle.as_ptr(), id) };
        }
    }

    /// The requested file's decoder produced its first picture. From now
    /// on a render of this load can count as its picture; see
    /// [`shows_picture`].
    fn picture_decoded(&self) {
        self.stop_picture_watch();
        if self.decoded_at.get().is_some() {
            return;
        }
        let now = Instant::now();
        self.decoded_at.set(Some(now));
        if let Some(thread) = self.render_thread.borrow().as_ref() {
            let generation = thread.shared.generation.load(Ordering::Acquire);
            thread.shared.update(|state| {
                state.decoded = Some((generation, now));
                // Render now: the picture may be waiting already.
                state.redraw = true;
                true
            });
        }
    }

    /// Moves rendering to a dedicated thread, so software scaling never
    /// blocks the caller. libmpv's update callback wakes the thread, which
    /// renders at the size set by [`Player::set_render_target`] and sends
    /// each frame with the load generation it belongs to. Upstream
    /// recommends separating client calls from rendering this way.
    ///
    /// With a `layer` on macOS or Wayland, the thread draws with libmpv's
    /// OpenGL renderer into surfaces shown on that layer instead, and
    /// decodes without copying frames back (see `gpu_present` and
    /// `wayland_video`). On X11 it draws the same way into textures it
    /// sends as frames, which the player paints (see `x11_video`). On
    /// Windows the layer is a window libmpv draws into
    /// itself, and the thread only reports each load's picture (see
    /// [`Player::start_window_output`]). If that can't start, it falls back
    /// to software.
    pub fn render_in_background(
        &mut self,
        layer: Option<Arc<VideoLayer>>,
    ) -> Result<RenderedFrames> {
        ensure!(
            !self.renderer.is_null(),
            "Rendering already moved to a thread"
        );
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some(layer) = layer.filter(|_| gpu_presentation_allowed()) {
            match self.start_gpu_thread(layer) {
                Ok(frames) => return Ok(frames),
                Err(error) => {
                    tracing::warn!(%error, "GPU video presentation is unavailable; drawing in software");
                    self.create_software_renderer()?;
                }
            }
        }
        #[cfg(target_os = "windows")]
        if let Some(layer) = layer.filter(|_| gpu_presentation_allowed()) {
            let started = layer
                .window()
                .context("The video window was not made")
                .and_then(|window| self.start_window_output(window, DIRECT3D11));
            match started {
                Ok(frames) => return Ok(frames),
                Err(error) => {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "Direct3D 11 video output is unavailable; drawing video in software"
                    );
                    if self.renderer.is_null() {
                        self.create_software_renderer()?;
                    }
                }
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let _ = layer;
        self.start_render_thread(Start::Software(SendPointer(self.renderer)))
    }

    fn start_render_thread(&mut self, start: Start) -> Result<RenderedFrames> {
        let shared = Arc::new(RenderShared::default());
        let (sender, receiver) = rendered_frames();
        let frames = sender.shared.clone();
        let api = self.api;
        let thread_shared = shared.clone();
        let join = thread::Builder::new()
            .name("flick-render".into())
            .spawn(move || render_thread(api, start, thread_shared, sender))
            .context("Start the video render thread")?;
        // The thread owns and frees the render context from here on.
        self.renderer = ptr::null_mut();
        *self.render_thread.borrow_mut() = Some(RenderThread {
            shared,
            frames,
            join: Some(join),
        });
        Ok(receiver)
    }

    /// Replaces the software renderer with an OpenGL one on the render
    /// thread. On failure the software renderer is gone; the caller makes
    /// another.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn start_gpu_thread(&mut self, layer: Arc<VideoLayer>) -> Result<RenderedFrames> {
        // libmpv has one renderer at a time.
        // SAFETY: the software renderer is live and used by no thread.
        unsafe {
            (self.api.set_render_callback)(self.renderer, None, ptr::null_mut());
            (self.api.render_free)(self.renderer);
        }
        self.renderer = ptr::null_mut();
        #[cfg(target_os = "linux")]
        let x11 = matches!(*layer, VideoLayer::X11(_));
        let (ready, started) = std::sync::mpsc::channel();
        let frames = self.start_render_thread(Start::Gpu {
            handle: SendPointer(self.handle.as_ptr()),
            layer,
            ready,
        })?;
        let outcome = started
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "The OpenGL renderer did not start".to_owned())
            .and_then(|result| result);
        if let Err(error) = outcome {
            // The thread has ended, or will once it notices the stop.
            drop(self.render_thread.borrow_mut().take());
            bail!("{error}");
        }
        // Decoded frames stay on the GPU: VideoToolbox surfaces, and on
        // Linux VAAPI's (or NVDEC's on NVIDIA), go straight to the OpenGL
        // renderer instead of being copied back.
        let hwdec = std::env::var("FLICK_HWDEC").unwrap_or_else(|_| "auto-safe".into());
        if let Err(error) = self.set_property("hwdec", &hwdec) {
            tracing::warn!(%error, "Could not choose zero-copy hardware decoding");
        }
        self.gpu.set(true);
        #[cfg(target_os = "macos")]
        tracing::info!("Presenting video on the GPU");
        // CI looks for these lines; see package-windows-linux.yml.
        #[cfg(target_os = "linux")]
        if x11 {
            tracing::info!(%hwdec, "Presenting video through a shared GPU texture on X11");
        } else {
            tracing::info!(%hwdec, "Presenting video on the GPU, on a Wayland subsurface");
        }
        Ok(frames)
    }

    /// Has libmpv draw into `window`, a native window handle, with its own
    /// `output` (Direct3D 11 on Windows) instead of rendering for a thread
    /// here; see `windows_video`. libmpv can't draw through its render API and into a
    /// window at once, so this frees the software renderer. The output
    /// opens at once, with a window shown before any video, so a machine
    /// where it can't start is known now; then libmpv is left as it was and
    /// the caller makes the software renderer again.
    ///
    /// The render thread then has nothing to draw: it reports each load's
    /// picture, once libmpv has had time to show it, so the player shows
    /// the window and paints nothing over it.
    #[cfg(any(target_os = "windows", test))]
    fn start_window_output(
        &mut self,
        window: isize,
        output: WindowOutput,
    ) -> Result<RenderedFrames> {
        ensure!(
            !self.renderer.is_null(),
            "Rendering already moved to a thread"
        );
        // SAFETY: the software renderer is live and used by no thread.
        unsafe {
            (self.api.set_render_callback)(self.renderer, None, ptr::null_mut());
            (self.api.render_free)(self.renderer);
        }
        self.renderer = ptr::null_mut();
        let hwdec = std::env::var("FLICK_HWDEC").unwrap_or_else(|_| output.hwdec.into());
        let vo = match self.open_window_output(window, output, &hwdec) {
            Ok(vo) => vo,
            Err(error) => {
                self.close_window_output();
                return Err(error);
            }
        };
        let frames = self.start_render_thread(Start::Window)?;
        self.gpu.set(true);
        tracing::info!(
            vo,
            gpu_api = output.api,
            hwdec,
            "Presenting video through libmpv's {} output",
            output.name
        );
        Ok(frames)
    }

    /// Points libmpv at `window` and opens its output there, returning the
    /// output's name.
    #[cfg(any(target_os = "windows", test))]
    fn open_window_output(
        &self,
        window: isize,
        output: WindowOutput,
        hwdec: &str,
    ) -> Result<String> {
        self.set_property("gpu-api", output.api)?;
        self.set_property("wid", &window.to_string())?;
        for (name, value) in WINDOW_OPTIONS {
            if let Err(error) = self.set_property(name, value) {
                tracing::debug!(%error, name, "libmpv window option not supported");
            }
        }
        if let Err(error) = self.set_property("hwdec", hwdec) {
            tracing::warn!(%error, "Could not choose zero-copy hardware decoding");
        }
        // A window from the start, not only once a video plays: the output
        // either works now or the player falls back now, and it stays open
        // from one video to the next. The output first: with force-window
        // on, libmpv opens the output it has at once, and vo=libmpv fails
        // without a render context, which turns force-window off again.
        self.set_property("vo", output.outputs)?;
        self.set_property("force-window", "yes")?;
        let deadline = Instant::now() + WINDOW_OUTPUT_TIMEOUT;
        loop {
            if let Some(vo) = self.property("current-vo").filter(|vo| !vo.is_empty()) {
                return Ok(vo);
            }
            // libmpv turns force-window off when no output in the list opens.
            ensure!(
                self.property("force-window").as_deref() != Some("no"),
                "libmpv could not open {} with {} (see mpv.log)",
                output.outputs,
                output.name
            );
            ensure!(
                Instant::now() < deadline,
                "libmpv's {} output did not open within {} seconds",
                output.name,
                WINDOW_OUTPUT_TIMEOUT.as_secs()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Undoes [`Player::open_window_output`], as far as it got, for the
    /// software renderer.
    #[cfg(any(target_os = "windows", test))]
    fn close_window_output(&self) {
        let hwdec = std::env::var("FLICK_HWDEC").unwrap_or_else(|_| "auto-copy".into());
        for (name, value) in [
            ("force-window", "no"),
            ("vo", "libmpv"),
            ("wid", "-1"),
            ("hwdec", hwdec.as_str()),
        ] {
            if let Err(error) = self.set_property(name, value) {
                tracing::warn!(%error, name, "Could not restore libmpv for software video");
            }
        }
    }

    /// Whether the render thread presents on the GPU, where libmpv's own
    /// rotation and picture adjustments work.
    pub fn gpu_presentation(&self) -> bool {
        self.gpu.get()
    }

    /// The physical size the render thread draws at; zero stops drawing,
    /// for example while the library is shown.
    pub fn set_render_target(&self, width: u32, height: u32) {
        let target = if self.file_loaded.get() {
            (width, height)
        } else {
            (0, 0)
        };
        if let Some(thread) = self.render_thread.borrow().as_ref() {
            thread.shared.update(|state| {
                let changed = state.target != target;
                state.target = target;
                changed
            });
            if target == (0, 0) {
                let generation = thread.shared.generation.load(Ordering::Acquire);
                thread.frames.advance_generation(generation);
            }
        }
    }

    /// Serves `protocol://…` URIs from streams made by `opener`, so they can
    /// be loaded like files.
    pub fn register_protocol(&self, protocol: &str, opener: Arc<StreamOpener>) -> Result<()> {
        let opener = Box::new(opener);
        register_stream(self.api, self.handle, protocol, &opener)?;
        self.protocols.borrow_mut().push(opener);
        Ok(())
    }

    /// The generation of frames for the file most recently loaded.
    pub fn frame_generation(&self) -> u64 {
        self.render_thread
            .borrow()
            .as_ref()
            .map_or(0, |thread| thread.shared.generation.load(Ordering::Acquire))
    }
}

/// Frames from the render thread: the load generation and the frame, or an
/// error message.
type FrameMessage = (u64, Result<VideoFrame, String>);

#[derive(Default)]
struct FrameMailbox {
    // Exclusive ownership of a Box transfers through atomic swap. No reader
    // borrows a queued frame: taking it removes its pointer from the slot.
    value: AtomicPtr<FrameMessage>,
    minimum_generation: AtomicU64,
    epoch: AtomicU64,
    producer_closed: AtomicBool,
    receiver_closed: AtomicBool,
    wake: tokio::sync::Notify,
}

impl FrameMailbox {
    fn clear(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        let old = self.value.swap(ptr::null_mut(), Ordering::AcqRel);
        if !old.is_null() {
            // SAFETY: swap exclusively acquired the slot's Box; no borrow of
            // queued values ever escapes another thread.
            drop(unsafe { Box::from_raw(old) });
        }
    }

    fn advance_generation(&self, generation: u64) {
        self.minimum_generation
            .fetch_max(generation, Ordering::AcqRel);
        self.clear();
    }
}

impl Drop for FrameMailbox {
    fn drop(&mut self) {
        self.clear();
    }
}

/// A capacity-one latest-frame mailbox. Publishing uses atomic swaps: the
/// renderer never waits for consumer capacity or a consumer-held lock.
/// Delivered pixels belong to the caller/GPUI and cannot be recycled here.
pub struct RenderedFrames {
    shared: Arc<FrameMailbox>,
}
struct FrameSender {
    shared: Arc<FrameMailbox>,
}

fn rendered_frames() -> (FrameSender, RenderedFrames) {
    let shared = Arc::new(FrameMailbox::default());
    (
        FrameSender {
            shared: shared.clone(),
        },
        RenderedFrames { shared },
    )
}

impl FrameSender {
    fn send(&mut self, epoch: u64, message: FrameMessage) -> Result<(), ()> {
        if self.shared.receiver_closed.load(Ordering::Acquire) {
            return Err(());
        }
        if message.0 < self.shared.minimum_generation.load(Ordering::Acquire)
            || epoch != self.shared.epoch.load(Ordering::Acquire)
        {
            return Ok(());
        }
        let value = Box::into_raw(Box::new(message));
        let old = self.shared.value.swap(value, Ordering::AcqRel);
        if !old.is_null() {
            // SAFETY: this swap transfers sole ownership of the old Box.
            drop(unsafe { Box::from_raw(old) });
        }
        // Clear/receiver-drop can race publication. Remove only OUR pointer;
        // a consumer or invalidator that already took it owns its destruction.
        if (self.shared.receiver_closed.load(Ordering::Acquire)
            || epoch != self.shared.epoch.load(Ordering::Acquire))
            && self
                .shared
                .value
                .compare_exchange(value, ptr::null_mut(), Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            // SAFETY: successful CAS exclusively recovered our Box.
            drop(unsafe { Box::from_raw(value) });
        }
        self.shared.wake.notify_one();
        Ok(())
    }
}

impl Drop for FrameSender {
    fn drop(&mut self) {
        self.shared.producer_closed.store(true, Ordering::Release);
        self.shared.wake.notify_one();
    }
}

impl RenderedFrames {
    pub fn try_recv(&mut self) -> Result<FrameMessage, tokio::sync::mpsc::error::TryRecvError> {
        use tokio::sync::mpsc::error::TryRecvError;
        loop {
            let value = self.shared.value.swap(ptr::null_mut(), Ordering::AcqRel);
            if !value.is_null() {
                // SAFETY: swap removed the Box, transferring exclusive ownership.
                let message = *unsafe { Box::from_raw(value) };
                if message.0 >= self.shared.minimum_generation.load(Ordering::Acquire) {
                    return Ok(message);
                }
                continue;
            }
            // Acquire close before a final slot check: publication precedes
            // producer close, so a final message cannot disappear at EOF.
            if self.shared.producer_closed.load(Ordering::Acquire) {
                let value = self.shared.value.swap(ptr::null_mut(), Ordering::AcqRel);
                if !value.is_null() {
                    let message = *unsafe { Box::from_raw(value) };
                    if message.0 >= self.shared.minimum_generation.load(Ordering::Acquire) {
                        return Ok(message);
                    }
                }
                return Err(TryRecvError::Disconnected);
            }
            return Err(TryRecvError::Empty);
        }
    }

    pub async fn recv(&mut self) -> Option<FrameMessage> {
        loop {
            // Register before inspecting the slot to avoid a missed publish or
            // shutdown notification between try_recv and await.
            let shared = self.shared.clone();
            let notified = shared.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            match self.try_recv() {
                Ok(message) => return Some(message),
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => return None,
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => notified.await,
            }
        }
    }
}

impl Drop for RenderedFrames {
    fn drop(&mut self) {
        self.shared.receiver_closed.store(true, Ordering::Release);
        self.shared.clear();
    }
}

/// A raw render context handed to the render thread, which becomes its only
/// user.
struct SendPointer(*mut c_void);

// SAFETY: libmpv render contexts may be used from any one thread at a time;
// after the handoff only the render thread touches this pointer.
unsafe impl Send for SendPointer {}

#[derive(Default)]
struct RenderState {
    target: (u32, u32),
    redraw: bool,
    /// libmpv asked for a render; even with nothing to draw into, the
    /// thread looks at what it has waiting.
    look: bool,
    stop: bool,
    /// The load generation whose first picture has been decoded, and when
    /// the render thread was told.
    decoded: Option<(u64, Instant)>,
}

#[derive(Default)]
struct RenderShared {
    state: Mutex<RenderState>,
    wake: Condvar,
    /// Incremented by each load, so frames from a replaced file are ignored.
    generation: AtomicU64,
}

impl RenderShared {
    /// Changes the state and wakes the render thread when `change` says so.
    fn update(&self, change: impl FnOnce(&mut RenderState) -> bool) {
        let wake = match self.state.lock() {
            Ok(mut state) => change(&mut state),
            Err(poisoned) => change(&mut poisoned.into_inner()),
        };
        if wake {
            self.wake.notify_one();
        }
    }
}

struct RenderThread {
    shared: Arc<RenderShared>,
    frames: Arc<FrameMailbox>,
    join: Option<thread::JoinHandle<()>>,
}

impl Drop for RenderThread {
    fn drop(&mut self) {
        self.shared.update(|state| {
            state.stop = true;
            true
        });
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

unsafe extern "C" fn wake_render_thread(context: *mut c_void) {
    // SAFETY: the context is the render thread's Arc<RenderShared>, which
    // the thread keeps alive until it unregisters this callback. A brief
    // lock is the only work done on libmpv's thread.
    let shared = unsafe { &*context.cast::<RenderShared>() };
    shared.update(|state| {
        state.redraw = true;
        state.look = true;
        true
    });
}

/// How the render thread gets its renderer.
enum Start {
    /// The software renderer made on the control thread.
    Software(SendPointer),
    /// libmpv's OpenGL renderer, made on the render thread for `handle`,
    /// drawing for `layer`. `ready` hears whether that worked; on failure
    /// the thread ends and the caller falls back to software.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    Gpu {
        handle: SendPointer,
        layer: Arc<VideoLayer>,
        ready: std::sync::mpsc::Sender<std::result::Result<(), String>>,
    },
    /// Nothing: libmpv draws into a window itself, and the thread reports
    /// each load's picture; see [`report_window_pictures`].
    #[cfg(any(target_os = "windows", test))]
    Window,
}

fn render_thread(
    api: &'static Api,
    start: Start,
    shared: Arc<RenderShared>,
    mut frames: FrameSender,
) {
    let mut backend = match start {
        Start::Software(renderer) => Backend::Software {
            renderer: renderer.0,
            buffer: RenderBuffer::default(),
        },
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        Start::Gpu {
            handle,
            layer,
            ready,
        } => match start_gpu_backend(api, handle.0, layer) {
            Ok(backend) => {
                let _ = ready.send(Ok(()));
                backend
            }
            Err(error) => {
                let _ = ready.send(Err(format!("{error:#}")));
                return;
            }
        },
        #[cfg(any(target_os = "windows", test))]
        Start::Window => {
            report_window_pictures(&shared, &mut frames);
            return;
        }
    };
    let renderer = backend.renderer();
    // SAFETY: the renderer is live, and the context outlives registration.
    unsafe {
        (api.set_render_callback)(
            renderer,
            Some(wake_render_thread),
            Arc::as_ptr(&shared).cast_mut().cast(),
        );
    }
    // What a GPU frame last reported: its load, whether it was a picture,
    // and its size. Only a change is worth waking the interface for.
    let mut reported: Option<(u64, bool, (u32, u32))> = None;
    let mut presented = (0u64, Instant::now());
    // The load generation whose picture a render has drawn; see
    // `shows_picture`. Every later render of that load draws it too,
    // redraws and resizes included.
    let mut pictured = None;
    // The load generation libmpv has handed a newly decoded frame during,
    // seen while rendering or, with nothing to draw into, by looking.
    let mut handed = None;
    // When a load whose picture was decoded but not yet seen drawn renders
    // again: once it has settled, then at that pace while renders fail.
    let mut next_settle: Option<(u64, Instant)> = None;
    loop {
        enum Next {
            Render((u32, u32), bool, Option<(u64, Instant)>),
            Look,
            Stop,
        }
        let next = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if state.stop {
                    break Next::Stop;
                }
                let visible = state.target.0 > 0 && state.target.1 > 0;
                let resized = state.target != backend.size();
                let generation = shared.generation.load(Ordering::Acquire);
                let settles = state
                    .decoded
                    .filter(|(decoded, _)| *decoded == generation && pictured != Some(generation))
                    .map(|(_, at)| match next_settle {
                        Some((settling, due)) if settling == generation => due,
                        _ => at + PICTURE_SETTLE,
                    });
                let settled = settles.is_some_and(|at| Instant::now() >= at);
                if visible && (state.redraw || resized || settled) {
                    if settled {
                        next_settle = Some((generation, Instant::now() + PICTURE_SETTLE));
                        state.redraw = true;
                    }
                    break Next::Render(
                        state.target,
                        std::mem::take(&mut state.redraw),
                        state.decoded,
                    );
                }
                // Nothing is drawn, but whether libmpv handed this load a
                // decoded frame still matters: left undrawn, the frame
                // becomes current at the flip timeout with no sign of it.
                // `redraw` stays set, so the frame is drawn once visible.
                if !visible && std::mem::take(&mut state.look) {
                    break Next::Look;
                }
                state = match settles.filter(|_| visible) {
                    Some(at) => {
                        let wait = at.saturating_duration_since(Instant::now());
                        match shared.wake.wait_timeout(state, wait) {
                            Ok((state, _)) => state,
                            Err(poisoned) => poisoned.into_inner().0,
                        }
                    }
                    None => shared.wake.wait(state).unwrap_or_else(|e| e.into_inner()),
                };
            }
        };
        let (target, requested, decoded) = match next {
            Next::Stop => break,
            Next::Look => {
                let generation = shared.generation.load(Ordering::Acquire);
                // A hidden player shows nothing; once visible again, its
                // first frame is reported, so the player knows it's there.
                reported = None;
                // SAFETY: this thread is the render context's only user.
                let pending = unsafe {
                    let updates = (api.render_update)(renderer);
                    pending_frame(api, renderer, updates)
                };
                if pending == Pending::Frame {
                    handed = Some(generation);
                }
                continue;
            }
            Next::Render(target, requested, decoded) => (target, requested, decoded),
        };
        let generation = shared.generation.load(Ordering::Acquire);
        let epoch = frames.shared.epoch.load(Ordering::Acquire);
        // SAFETY: this thread is the render context's only user.
        let result = unsafe { backend.render(api, requested, target) };
        let message = match result {
            Ok(Some((mut frame, pending))) => {
                if pending == Pending::Frame {
                    handed = Some(generation);
                }
                let decoded = decoded
                    .filter(|(decoded, _)| *decoded == generation)
                    .map(|(_, at)| at.elapsed());
                if pictured != Some(generation)
                    && shows_picture(decoded, pending, handed == Some(generation))
                {
                    pictured = Some(generation);
                }
                frame.picture = pictured == Some(generation);
                // Until this load's picture, a GPU render is only a black
                // fill; the layer keeps what it had, hidden by the player,
                // and the player keeps the texture it had.
                if frame.picture && shared.generation.load(Ordering::Acquire) == generation {
                    backend.present(&mut frame);
                    if backend.native() {
                        presented.0 += 1;
                        if presented.1.elapsed() >= Duration::from_secs(5) {
                            tracing::debug!(
                                frames = presented.0,
                                seconds = presented.1.elapsed().as_secs_f32(),
                                "Presented video frames on the GPU"
                            );
                            presented = (0, Instant::now());
                        }
                    }
                }
                Ok(frame)
            }
            Ok(None) => continue,
            Err(error) => Err(format!("{error:#}")),
        };
        // A target hidden or replaced while native rendering ran must not
        // repopulate an idle surface with an obsolete large image.
        let current_target = shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .target;
        if current_target != target || shared.generation.load(Ordering::Acquire) != generation {
            continue;
        }
        // A layer shows each frame by itself; a texture is painted by the
        // player, so every one is sent.
        if backend.on_layer() {
            match &message {
                Ok(frame) => {
                    let report = (generation, frame.picture, target);
                    if reported == Some(report) {
                        continue;
                    }
                    reported = Some(report);
                }
                Err(_) => reported = None,
            }
        }
        if frames.send(epoch, (generation, message)).is_err() {
            break;
        }
    }
    // SAFETY: this thread made the backend and is its only user.
    unsafe { backend.free(api) };
}

/// While libmpv draws into a window itself, sends the player a frame with
/// no pixels for each load's picture, [`WINDOW_PICTURE_SETTLE`] after it's
/// decoded and once the video area has a size, and again whenever that size
/// changes, as the GPU render thread does. The player then shows the window
/// and paints nothing over it.
#[cfg(any(target_os = "windows", test))]
fn report_window_pictures(shared: &RenderShared, frames: &mut FrameSender) {
    let mut reported: Option<(u64, (u32, u32))> = None;
    loop {
        let (generation, target) = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if state.stop {
                    return;
                }
                let generation = shared.generation.load(Ordering::Acquire);
                let visible = state.target.0 > 0 && state.target.1 > 0;
                if !visible {
                    // Shown again later, the picture is reported again.
                    reported = None;
                }
                let due = state
                    .decoded
                    .filter(|(decoded, _)| *decoded == generation)
                    .filter(|_| visible && reported != Some((generation, state.target)))
                    .map(|(_, at)| at + WINDOW_PICTURE_SETTLE);
                state = match due {
                    Some(due) if Instant::now() >= due => break (generation, state.target),
                    Some(due) => {
                        let wait = due.saturating_duration_since(Instant::now());
                        match shared.wake.wait_timeout(state, wait) {
                            Ok((state, _)) => state,
                            Err(poisoned) => poisoned.into_inner().0,
                        }
                    }
                    None => shared.wake.wait(state).unwrap_or_else(|e| e.into_inner()),
                };
            }
        };
        reported = Some((generation, target));
        let epoch = frames.shared.epoch.load(Ordering::Acquire);
        let frame = VideoFrame {
            width: target.0,
            height: target.1,
            pixels: Vec::new(),
            picture: true,
            native: true,
            texture: None,
        };
        if frames.send(epoch, (generation, Ok(frame))).is_err() {
            return;
        }
    }
}

/// Renders the current frame into a new packed BGRA frame when libmpv has a
/// new frame, the size changed, or a redraw was requested.
///
/// # Safety
///
/// `renderer` must be a live render context used by no other thread.
unsafe fn render_frame(
    api: &Api,
    renderer: *mut c_void,
    buffer: &mut RenderBuffer,
    requested: bool,
    (width, height): (u32, u32),
    force: Option<Target>,
) -> Result<Option<(VideoFrame, Pending)>> {
    ensure!(
        c_int::try_from(width).is_ok() && c_int::try_from(height).is_ok(),
        "The requested video dimensions cannot be represented by libmpv"
    );
    let resized = buffer.width != width || buffer.height != height;
    // SAFETY: guaranteed by the caller.
    let updates = unsafe { (api.render_update)(renderer) };
    if updates & 1 == 0 && !resized && !requested {
        return Ok(None);
    }
    if resized {
        tracing::debug!(width, height, "Video presentation resized");
    }
    // SAFETY: guaranteed by the caller.
    let pending = unsafe { pending_frame(api, renderer, updates) };
    buffer.width = width;
    buffer.height = height;
    let row_bytes = (width as usize)
        .checked_mul(4)
        .context("Video row size exceeds this platform's address space")?;
    let byte_count = row_bytes
        .checked_mul(height as usize)
        .context("Video frame size overflow")?;
    let mut pixels = Vec::<u8>::new();
    pixels
        .try_reserve_exact(byte_count)
        .context("Allocate video frame at display resolution")?;
    match force.unwrap_or_else(|| Target::choose(pixels.as_ptr().addr())) {
        Target::Direct => {
            // SAFETY: the reserved capacity holds row_bytes * height bytes
            // and outlives the call. Pointer and stride are at least
            // four-byte aligned (BGR0's pixel size).
            unsafe { render_into(api, renderer, pixels.as_mut_ptr(), row_bytes, width, height)? };
            // SAFETY: on success libmpv overwrites every byte from the
            // pointer to pointer + stride * height (libmpv render.h).
            unsafe { pixels.set_len(byte_count) };
            buffer.blocks = Vec::new();
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
        }
        Target::Aligned => {
            let stride = row_bytes
                .checked_add(63)
                .map(|bytes| bytes / 64 * 64)
                .context("Video row size exceeds this platform's address space")?;
            let blocks = stride
                .checked_mul(height as usize)
                .context("Video surface exceeds this platform's address space")?
                / 64;
            if buffer.stride != stride || buffer.blocks.len() != blocks {
                let additional = blocks.saturating_sub(buffer.blocks.len());
                buffer
                    .blocks
                    .try_reserve_exact(additional)
                    .context("Allocate video presentation surface")?;
                buffer.blocks.resize(blocks, RenderBlock([0; 64]));
                buffer.stride = stride;
            }
            // SAFETY: the block vector has 64-byte alignment and
            // stride * height writable bytes, including row padding.
            unsafe {
                render_into(
                    api,
                    renderer,
                    buffer.blocks.as_mut_ptr().cast(),
                    stride,
                    width,
                    height,
                )?
            };
            // SAFETY: RenderBlock has no padding, contains initialized u8
            // values, and the vector covers exactly stride * height bytes.
            let bytes = unsafe {
                std::slice::from_raw_parts(buffer.blocks.as_ptr().cast::<u8>(), blocks * 64)
            };
            copy_opaque_rows(&mut pixels, bytes, stride, row_bytes);
        }
    }
    // BGR0 leaves the fourth byte undefined, and every video frame is
    // opaque, including black letterbox bars. Set alpha rather than
    // exposing decoder/format-specific alpha semantics.
    Ok(Some((
        VideoFrame {
            width,
            height,
            pixels,
            // The caller knows; see `shows_picture`.
            picture: false,
            native: false,
            texture: None,
        },
        pending,
    )))
}

/// Renders the current frame into the next GPU surface, under the same
/// conditions as [`render_frame`]. The frame carries no pixels.
///
/// # Safety
///
/// `renderer` must be a live OpenGL render context used by no other thread,
/// whose OpenGL context is current on this one.
#[cfg(any(target_os = "macos", target_os = "linux"))]
unsafe fn render_gpu_frame(
    api: &Api,
    renderer: *mut c_void,
    presenter: &mut GpuPresenter,
    requested: bool,
    (width, height): (u32, u32),
) -> Result<Option<(VideoFrame, Pending)>> {
    #[repr(C)]
    struct Fbo {
        fbo: c_int,
        w: c_int,
        h: c_int,
        internal_format: c_int,
    }
    let (Ok(w), Ok(h)) = (c_int::try_from(width), c_int::try_from(height)) else {
        bail!("The requested video dimensions cannot be represented by libmpv");
    };
    let resized = presenter.size() != (width, height);
    // SAFETY: guaranteed by the caller.
    let updates = unsafe { (api.render_update)(renderer) };
    if updates & 1 == 0 && !resized && !requested {
        return Ok(None);
    }
    if resized {
        tracing::debug!(width, height, "GPU video presentation resized");
    }
    // SAFETY: guaranteed by the caller.
    let pending = unsafe { pending_frame(api, renderer, updates) };
    #[cfg(target_os = "macos")]
    let framebuffer = Some(presenter.begin((width, height))?);
    #[cfg(target_os = "linux")]
    let framebuffer = presenter.begin((width, height))?;
    // No texture is free on X11: libmpv's frame is skipped.
    let Some(framebuffer) = framebuffer else {
        return Ok(None);
    };
    let mut fbo = Fbo {
        fbo: framebuffer as c_int,
        w,
        h,
        internal_format: 0,
    };
    // libmpv's unflipped output puts the top of the picture in the
    // framebuffer's first row, which is the IOSurface's first row, the top
    // row Core Animation shows, and a shared texture's first row, the top
    // row GPUI samples on X11. A window's framebuffer, as on Wayland,
    // starts at the bottom row, so it needs a flip.
    #[cfg(target_os = "macos")]
    let mut flip: c_int = 0;
    #[cfg(target_os = "linux")]
    let mut flip: c_int = c_int::from(presenter.flip_y());
    let mut block_for_time: c_int = 0;
    let mut params = [
        RenderParam {
            kind: 3, // OPENGL_FBO: mpv_opengl_fbo*
            data: (&raw mut fbo).cast(),
        },
        RenderParam {
            kind: 4, // FLIP_Y: int*
            data: (&raw mut flip).cast(),
        },
        RenderParam {
            kind: 12, // BLOCK_FOR_TARGET_TIME: int*
            data: (&raw mut block_for_time).cast(),
        },
        RenderParam::end(),
    ];
    // SAFETY: all params outlive the call; guaranteed by the caller.
    api.check(
        unsafe { (api.render)(renderer, params.as_mut_ptr()) },
        "Render video frame",
    )?;
    presenter.finish();
    Ok(Some((
        VideoFrame {
            width,
            height,
            pixels: Vec::new(),
            picture: false,
            #[cfg(target_os = "macos")]
            native: true,
            #[cfg(target_os = "linux")]
            native: presenter.on_layer(),
            // Added once the frame is known to be a picture; see
            // `Backend::present`.
            texture: None,
        },
        pending,
    )))
}

/// What the render thread draws GPU frames into on Linux.
#[cfg(target_os = "linux")]
enum GpuPresenter {
    /// The video's Wayland sub-surface.
    Wayland(crate::wayland_video::Presenter),
    /// Textures shared with GPUI, on X11.
    X11(Box<crate::x11_video::Presenter>),
}

#[cfg(target_os = "linux")]
impl GpuPresenter {
    fn size(&self) -> (u32, u32) {
        match self {
            Self::Wayland(presenter) => presenter.size(),
            Self::X11(presenter) => presenter.size(),
        }
    }

    /// The framebuffer to draw into at `size`, or None to skip the frame.
    fn begin(&mut self, size: (u32, u32)) -> Result<Option<u32>> {
        match self {
            Self::Wayland(presenter) => presenter.begin(size).map(Some),
            Self::X11(presenter) => presenter.begin(size),
        }
    }

    fn finish(&self) {
        match self {
            Self::Wayland(presenter) => presenter.finish(),
            Self::X11(presenter) => presenter.finish(),
        }
    }

    /// Whether frames show on a layer by themselves, rather than being
    /// painted by the player.
    fn on_layer(&self) -> bool {
        matches!(self, Self::Wayland(_))
    }

    /// Whether libmpv draws upside down: a window's framebuffer starts at
    /// the bottom row, a texture's at the top.
    fn flip_y(&self) -> bool {
        matches!(self, Self::Wayland(_))
    }

    /// Shows the frame just drawn on the layer, or hands it on as a texture.
    fn present(&mut self, layer: &VideoLayer) -> Option<VideoTexture> {
        match (self, layer) {
            (Self::Wayland(presenter), VideoLayer::Wayland(surface)) => {
                presenter.present(surface);
                None
            }
            (Self::X11(presenter), _) => presenter.present(),
            (Self::Wayland(_), VideoLayer::X11(_)) => None,
        }
    }
}

/// Where the render thread draws.
enum Backend {
    /// libmpv's software renderer, into frames GPUI uploads.
    Software {
        renderer: *mut c_void,
        buffer: RenderBuffer,
    },
    /// libmpv's OpenGL renderer, into surfaces shown on a native layer, or
    /// on X11 into textures the player paints. The presenter drops before
    /// the layer it draws into.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    Gpu {
        renderer: *mut c_void,
        presenter: GpuPresenter,
        layer: Arc<VideoLayer>,
    },
}

impl Backend {
    fn renderer(&self) -> *mut c_void {
        match self {
            Backend::Software { renderer, .. } => *renderer,
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            Backend::Gpu { renderer, .. } => *renderer,
        }
    }

    fn size(&self) -> (u32, u32) {
        match self {
            Backend::Software { buffer, .. } => (buffer.width, buffer.height),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            Backend::Gpu { presenter, .. } => presenter.size(),
        }
    }

    /// Whether frames are drawn on the GPU.
    fn native(&self) -> bool {
        !matches!(self, Backend::Software { .. })
    }

    /// Whether frames show on a native layer by themselves, so the player
    /// needs to hear only when what is shown changes.
    fn on_layer(&self) -> bool {
        match self {
            Backend::Software { .. } => false,
            #[cfg(target_os = "macos")]
            Backend::Gpu { .. } => true,
            #[cfg(target_os = "linux")]
            Backend::Gpu { presenter, .. } => presenter.on_layer(),
        }
    }

    /// # Safety
    ///
    /// Called only on the render thread that made this backend.
    unsafe fn render(
        &mut self,
        api: &Api,
        requested: bool,
        target: (u32, u32),
    ) -> Result<Option<(VideoFrame, Pending)>> {
        match self {
            // SAFETY: guaranteed by the caller.
            Backend::Software { renderer, buffer } => unsafe {
                render_frame(api, *renderer, buffer, requested, target, None)
            },
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            Backend::Gpu {
                renderer,
                presenter,
                ..
            } => unsafe { render_gpu_frame(api, *renderer, presenter, requested, target) },
        }
    }

    /// Puts the frame just rendered on screen, when it goes to a layer, or
    /// gives `frame` its texture, when the player paints it.
    fn present(&mut self, frame: &mut VideoFrame) {
        #[cfg(target_os = "macos")]
        if let Backend::Gpu {
            presenter, layer, ..
        } = self
        {
            presenter.present(layer);
        }
        #[cfg(target_os = "linux")]
        if let Backend::Gpu {
            presenter, layer, ..
        } = self
        {
            frame.texture = presenter.present(layer);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = frame;
    }

    /// Releases the render context, then what it drew into.
    ///
    /// # Safety
    ///
    /// Called only on the render thread that made this backend.
    unsafe fn free(self, api: &Api) {
        let renderer = self.renderer();
        // SAFETY: unregister before freeing; the core is destroyed only after
        // this thread is joined. A GPU context is still current here.
        unsafe {
            (api.set_render_callback)(renderer, None, ptr::null_mut());
            (api.render_free)(renderer);
        }
        drop(self);
    }
}

/// Makes libmpv's OpenGL renderer for `handle`, with its own context
/// current on this thread.
#[cfg(target_os = "macos")]
fn start_gpu_backend(
    api: &Api,
    handle: *mut c_void,
    layer: Arc<crate::gpu_present::SharedLayer>,
) -> Result<Backend> {
    #[repr(C)]
    struct GlInit {
        get_proc_address: extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
        context: *mut c_void,
    }
    let context = crate::gpu_present::GlContext::new()?;
    let mut init = GlInit {
        get_proc_address: crate::gpu_present::GlContext::proc_address,
        context: ptr::null_mut(),
    };
    let mut params = [
        RenderParam {
            kind: 1, // API_TYPE: char*
            data: c"opengl".as_ptr().cast_mut().cast(),
        },
        RenderParam {
            kind: 2, // OPENGL_INIT_PARAMS: mpv_opengl_init_params*
            data: (&raw mut init).cast(),
        },
        RenderParam::end(),
    ];
    let mut renderer = ptr::null_mut();
    // SAFETY: the handle is live; params outlive the call; the context is
    // current on this thread, as libmpv requires.
    let code = unsafe { (api.render_create)(&mut renderer, handle, params.as_mut_ptr()) };
    api.check(code, "Create the OpenGL video renderer")?;
    ensure!(!renderer.is_null(), "libmpv returned no OpenGL renderer");
    Ok(Backend::Gpu {
        renderer,
        presenter: crate::gpu_present::Presenter::new(context),
        layer,
    })
}

/// Makes libmpv's OpenGL renderer for `handle`, drawing through EGL into
/// `layer`'s Wayland surface, or on X11 into textures shared with GPUI, with
/// its context current on this thread.
#[cfg(target_os = "linux")]
fn start_gpu_backend(api: &Api, handle: *mut c_void, layer: Arc<VideoLayer>) -> Result<Backend> {
    #[repr(C)]
    struct GlInit {
        get_proc_address: extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
        context: *mut c_void,
    }
    // Dropped on failure, on this thread, as it must be. The display is
    // the one libmpv's VAAPI decoder opens its own on, so decoded frames
    // can be imported into OpenGL without a copy: GPUI's wl_display
    // (WL_DISPLAY) on Wayland, and the render thread's Xlib display
    // (X11_DISPLAY) on X11.
    let (presenter, proc_address, display) = match &*layer {
        VideoLayer::Wayland(surface) => (
            GpuPresenter::Wayland(crate::wayland_video::Presenter::new(surface)?),
            crate::wayland_video::proc_address as extern "C" fn(_, _) -> _,
            RenderParam {
                kind: 9,
                data: surface.display(),
            },
        ),
        VideoLayer::X11(textures) => {
            let presenter = crate::x11_video::Presenter::new(textures)?;
            let display = RenderParam {
                kind: 8,
                data: presenter.x_display(),
            };
            (
                GpuPresenter::X11(Box::new(presenter)),
                crate::x11_video::proc_address as extern "C" fn(_, _) -> _,
                display,
            )
        }
    };
    let mut init = GlInit {
        get_proc_address: proc_address,
        context: ptr::null_mut(),
    };
    let mut params = [
        RenderParam {
            kind: 1, // API_TYPE: char*
            data: c"opengl".as_ptr().cast_mut().cast(),
        },
        RenderParam {
            kind: 2, // OPENGL_INIT_PARAMS: mpv_opengl_init_params*
            data: (&raw mut init).cast(),
        },
        display,
        RenderParam::end(),
    ];
    let mut renderer = ptr::null_mut();
    // SAFETY: the handle is live; params outlive the call; the context is
    // current on this thread, as libmpv requires. Each display outlives
    // the renderer: GPUI's for the app's life, the X display until the
    // presenter drops, after the renderer is freed.
    let code = unsafe { (api.render_create)(&mut renderer, handle, params.as_mut_ptr()) };
    api.check(code, "Create the OpenGL video renderer")?;
    ensure!(!renderer.is_null(), "libmpv returned no OpenGL renderer");
    Ok(Backend::Gpu {
        renderer,
        presenter,
        layer,
    })
}

/// Whether GPU presentation may be tried: `FLICK_PRESENTATION=software`
/// keeps the software renderer, for comparison and as a way out.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpu_presentation_allowed() -> bool {
    !matches!(
        std::env::var("FLICK_PRESENTATION").as_deref(),
        Ok("software" | "sw")
    )
}

/// What libmpv has waiting for the next render. `updates` is what
/// `mpv_render_context_update` just returned.
///
/// # Safety
///
/// `renderer` must be a live render context used by no other thread.
unsafe fn pending_frame(api: &Api, renderer: *mut c_void, updates: u64) -> Pending {
    #[repr(C)]
    struct FrameInfo {
        flags: u64,
        target_time: i64,
    }
    let mut info = FrameInfo {
        flags: 0,
        target_time: 0,
    };
    let code = api.render_get_info.map(|get_info| {
        // SAFETY: guaranteed by the caller; `info` outlives the call.
        // MPV_RENDER_PARAM_NEXT_FRAME_INFO: mpv_render_frame_info*.
        unsafe {
            get_info(
                renderer,
                RenderParam {
                    kind: 11,
                    data: (&raw mut info).cast(),
                },
            )
        }
    });
    if code.is_none_or(|code| code < 0) {
        // No frame information: a waiting frame (MPV_RENDER_UPDATE_FRAME)
        // counts as decoded.
        return if updates & 1 != 0 {
            Pending::Frame
        } else {
            Pending::Nothing
        };
    }
    // MPV_RENDER_FRAME_INFO_PRESENT, then MPV_RENDER_FRAME_INFO_REDRAW.
    if info.flags & 1 == 0 {
        Pending::Nothing
    } else if info.flags & 2 != 0 {
        Pending::Redraw
    } else {
        Pending::Frame
    }
}

/// Copy BGR0 rows and set alpha in the same pass. Padding is never copied;
/// color channels are preserved byte for byte, without color conversion.
fn copy_opaque_rows(pixels: &mut Vec<u8>, bytes: &[u8], stride: usize, row_bytes: usize) {
    let start = pixels.len();
    let length = bytes.len() / stride * row_bytes;
    assert!(pixels.capacity() - start >= length);
    for (row, output) in bytes
        .chunks_exact(stride)
        .zip(pixels.spare_capacity_mut()[..length].chunks_exact_mut(row_bytes))
    {
        for (pixel, output) in row[..row_bytes]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(output.as_chunks_mut::<4>().0.iter_mut())
        {
            output[0].write(pixel[0]);
            output[1].write(pixel[1]);
            output[2].write(pixel[2]);
            output[3].write(255);
        }
    }
    // SAFETY: every byte of the added packed rows was initialized above.
    unsafe { pixels.set_len(start + length) };
}

/// # Safety
///
/// `renderer` must be a live render context used by no other thread, and
/// `pixels` must be valid for writes of `stride * height` bytes and, like
/// `stride`, aligned to at least four bytes.
unsafe fn render_into(
    api: &Api,
    renderer: *mut c_void,
    pixels: *mut u8,
    stride: usize,
    width: u32,
    height: u32,
) -> Result<()> {
    let mut dimensions = [width as c_int, height as c_int];
    let mut stride = stride; // MPV_RENDER_PARAM_SW_STRIDE is size_t*.
    let mut block_for_time: c_int = 0;
    let mut params = [
        RenderParam {
            kind: 17, // SW_SIZE: int[2]
            data: dimensions.as_mut_ptr().cast(),
        },
        RenderParam {
            kind: 18, // SW_FORMAT: char*
            data: c"bgr0".as_ptr().cast_mut().cast(),
        },
        RenderParam {
            kind: 19, // SW_STRIDE: size_t*
            data: (&mut stride as *mut usize).cast(),
        },
        RenderParam {
            kind: 20, // SW_POINTER: pointer to writable pixels.
            data: pixels.cast(),
        },
        RenderParam {
            kind: 12, // BLOCK_FOR_TARGET_TIME: int*, don't sleep on UI.
            data: (&mut block_for_time as *mut c_int).cast(),
        },
        RenderParam::end(),
    ];
    // SAFETY: all params outlive this call; the caller guarantees the
    // target memory, alignment, and exclusive use of the renderer.
    api.check(
        unsafe { (api.render)(renderer, params.as_mut_ptr()) },
        "Render video frame",
    )
}

impl Drop for Player {
    fn drop(&mut self) {
        // The render thread frees its context; join it before the core goes.
        self.render_thread.get_mut().take();
        // SAFETY: the renderer must be freed before the core; the library is
        // still owned by self.api and outlives both operations, even when
        // initialization only partially succeeded. No callbacks retain self.
        unsafe {
            if !self.renderer.is_null() {
                (self.api.set_render_callback)(self.renderer, None, ptr::null_mut());
                (self.api.render_free)(self.renderer);
            }
            (self.api.terminate_destroy)(self.handle.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::thread;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    #[test]
    fn chapter_lists_parse_sort_and_skip_invalid_entries() {
        let chapters = parse_chapters(
            r#"[{"title":"Two","time":60.5},{"time":0},{"title":"Bad","time":-1},{"title":"x"}]"#,
        );
        assert_eq!(
            chapters,
            vec![
                Chapter {
                    title: String::new(),
                    time: 0.
                },
                Chapter {
                    title: "Two".into(),
                    time: 60.5
                },
            ]
        );
        assert!(parse_chapters("not json").is_empty());
    }

    fn frame_message(generation: u64) -> FrameMessage {
        (
            generation,
            Ok(VideoFrame {
                width: 1,
                height: 1,
                pixels: vec![generation as u8, 2, 3, 255],
                picture: true,
                native: false,
                texture: None,
            }),
        )
    }

    #[test]
    fn stalled_receiver_retains_only_newest_frame_and_generation() {
        let (mut sender, mut receiver) = rendered_frames();
        for generation in 0..50_000 {
            sender.send(0, frame_message(generation)).unwrap();
        }
        assert_eq!(receiver.try_recv().unwrap().0, 49_999);
        assert!(matches!(
            receiver.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));
        sender.send(0, frame_message(50_000)).unwrap();
        sender.shared.advance_generation(50_001);
        let epoch = sender.shared.epoch.load(Ordering::Acquire);
        // Both a stale generation and an in-flight frame from before invalidation are rejected.
        sender.send(epoch, frame_message(50_000)).unwrap();
        sender.send(epoch - 1, frame_message(50_001)).unwrap();
        assert!(receiver.try_recv().is_err());
        sender.send(epoch, frame_message(50_001)).unwrap();
        assert_eq!(receiver.try_recv().unwrap().0, 50_001);
    }

    #[tokio::test]
    async fn producer_shutdown_wakes_receiver_and_preserves_final_frame() {
        let (mut sender, mut receiver) = rendered_frames();
        sender.send(0, frame_message(9)).unwrap();
        drop(sender);
        assert_eq!(receiver.recv().await.unwrap().0, 9);
        assert!(
            tokio::time::timeout(Duration::from_secs(1), receiver.recv())
                .await
                .unwrap()
                .is_none()
        );
        let (sender, mut receiver) = rendered_frames();
        let done = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            drop(sender);
        });
        assert!(
            tokio::time::timeout(Duration::from_secs(1), receiver.recv())
                .await
                .unwrap()
                .is_none()
        );
        done.join().unwrap();
    }

    #[test]
    fn receiver_drop_never_blocks_producer_or_retains_pixels() {
        let (mut sender, receiver) = rendered_frames();
        sender.send(0, frame_message(1)).unwrap();
        drop(receiver);
        assert!(sender.shared.value.load(Ordering::Acquire).is_null());
        assert!(sender.send(0, frame_message(2)).is_err());
    }

    #[test]
    fn producer_consumer_and_invalidation_races_remain_bounded() {
        let (mut sender, mut receiver) = rendered_frames();
        let shared = sender.shared.clone();
        let (done, finished) = std::sync::mpsc::channel();
        let producer = thread::spawn(move || {
            for generation in 0..100_000 {
                let epoch = sender.shared.epoch.load(Ordering::Acquire);
                if sender.send(epoch, frame_message(generation)).is_err() {
                    break;
                }
            }
            done.send(()).unwrap();
        });
        let invalidator = thread::spawn(move || {
            for generation in (0..100_000).step_by(29) {
                shared.advance_generation(generation);
            }
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match receiver.try_recv() {
                Ok((_, frame)) => assert_eq!(frame.unwrap().pixels.len(), 4),
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
                Err(_) => thread::yield_now(),
            }
            assert!(
                Instant::now() < deadline,
                "Concurrent mailbox failed to finish"
            );
        }
        finished.recv_timeout(Duration::from_secs(1)).unwrap();
        producer.join().unwrap();
        invalidator.join().unwrap();
    }

    #[test]
    fn scrubs_coalesce_without_crossing_ordering_barriers_and_queues_are_bounded() -> Result<()> {
        let mut operations = Operations::default();
        let first = operations.enqueue(Operation::Seek {
            seconds: 1.,
            exact: false,
        })?;
        let second = operations.enqueue(Operation::Seek {
            seconds: 2.,
            exact: true,
        })?;
        assert_eq!(operations.pending.len(), 1);
        assert!(
            matches!(operations.completed.pop_front(), Some(PlayerEvent::OperationCompleted {
            id, result: OperationResult::Superseded }) if id == first)
        );
        let pause = operations.enqueue(Operation::Property(
            CString::new("pause")?,
            CString::new("yes")?,
        ))?;
        let third = operations.enqueue(Operation::Seek {
            seconds: 3.,
            exact: true,
        })?;
        assert_eq!(
            operations
                .pending
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            [second, pause, third]
        );
        while operations.pending.len() < MAX_PENDING_OPERATIONS {
            operations.enqueue(Operation::Command(vec![CString::new("stop")?]))?;
        }
        assert!(
            operations
                .enqueue(Operation::Command(vec![CString::new("stop")?]))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn undrained_completions_are_bounded_and_lost_native_order_rejects_new_work() -> Result<()> {
        let mut operations = Operations::default();
        for seconds in 0..MAX_PENDING_OPERATIONS {
            operations.enqueue(Operation::Seek {
                seconds: seconds as f64,
                exact: false,
            })?;
        }
        assert_eq!(operations.pending.len(), 1);
        assert_eq!(operations.completed.len(), MAX_PENDING_OPERATIONS - 1);
        operations.enqueue(Operation::Seek {
            seconds: 999.,
            exact: true,
        })?;
        assert!(
            operations
                .enqueue(Operation::Seek {
                    seconds: 1000.,
                    exact: true
                })
                .is_err()
        );
        assert_eq!(operations.completed.len(), MAX_PENDING_OPERATIONS);
        operations.completed.clear();
        operations.poisoned = true;
        assert!(
            operations
                .enqueue(Operation::Seek {
                    seconds: 1000.,
                    exact: true
                })
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn media_rows_join_what_is_known() {
        let values: std::collections::HashMap<&str, &str> = [
            ("file-format", "mp4"),
            ("file-size", "4900410"),
            ("video-format", "h264"),
            ("video-params/w", "1280"),
            ("video-params/h", "720"),
            ("container-fps", "23.976023"),
            ("video-bitrate", "4200000"),
            ("hwdec-current", "no"),
            ("audio-codec-name", "aac"),
            ("audio-params/channel-count", "2"),
            ("audio-params/samplerate", "48000"),
            ("audio-bitrate", "128000"),
            ("frame-drop-count", "0"),
            ("decoder-frame-drop-count", "2"),
            ("avsync", "-0.004"),
        ]
        .into();
        let rows = media_rows(|name| values.get(name).map(|value| (*value).to_owned()));
        assert_eq!(
            rows,
            [
                ("Container", "mp4 · 4.9 MB".to_owned()),
                (
                    "Video",
                    "h264 · 1280×720 · 23.976 fps · 4.2 Mb/s".to_owned()
                ),
                ("Decoder", "Software".to_owned()),
                ("Audio", "aac · stereo · 48 kHz · 128 kb/s".to_owned()),
                ("Dropped frames", "0 at output, 2 in decoding".to_owned()),
                ("A/V sync", "-4 ms".to_owned()),
            ]
        );
        assert!(media_rows(|_| None).is_empty());
        let devices = parse_audio_devices(
            r#"[{"name":"auto","description":"Autoselect device"},{"name":"coreaudio/BuiltIn","description":""},{"description":"no name"}]"#,
        );
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[1].description, "coreaudio/BuiltIn");
    }

    #[test]
    fn observed_snapshot_updates_scalars_tracks_and_chapters_without_polling_properties() {
        let mut snapshot = PlaybackSnapshot::default();
        update_cached_property(&mut snapshot, "time-pos", Some("12.5"));
        update_cached_property(&mut snapshot, "pause", Some("yes"));
        update_cached_property(
            &mut snapshot,
            "track-list",
            Some(r#"[{"id":4,"type":"audio","selected":true}]"#),
        );
        update_cached_property(
            &mut snapshot,
            "chapter-list",
            Some(r#"[{"time":3,"title":"x"}]"#),
        );
        assert_eq!(snapshot.position, 12.5);
        assert!(snapshot.paused);
        assert_eq!(snapshot.tracks[0].id, 4);
        assert!(snapshot.tracks[0].selected);
        assert_eq!(snapshot.chapters[0].time, 3.);
        update_cached_property(&mut snapshot, "sub-delay", Some("-0.300000"));
        update_cached_property(&mut snapshot, "loop-file", Some("inf"));
        assert_eq!(snapshot.sub_delay, -0.3);
        assert!(snapshot.loop_file);
        update_cached_property(&mut snapshot, "loop-file", Some("no"));
        assert!(!snapshot.loop_file);
        assert!(looping(Some("3")) && !looping(Some("0")) && !looping(None));
        update_cached_property(&mut snapshot, "secondary-sid", Some("3"));
        assert_eq!(snapshot.secondary_sid, Some(3));
        update_cached_property(&mut snapshot, "secondary-sid", Some("no"));
        assert_eq!(snapshot.secondary_sid, None);
        update_cached_property(&mut snapshot, "time-pos", Some("NaN"));
        update_cached_property(&mut snapshot, "track-list", None);
        update_cached_property(&mut snapshot, "ab-loop-a", Some("no"));
        assert_eq!(snapshot.position, 0.);
        assert!(snapshot.tracks.is_empty());
        assert!(snapshot.loop_start.is_none());
    }

    #[test]
    fn a_picture_counts_only_once_this_file_has_decoded_one() {
        let ms = Duration::from_millis;
        let all = [Pending::Nothing, Pending::Redraw, Pending::Frame];
        // Before the file's decoder produced a picture, nothing drawn is
        // its picture, not even a waiting frame: it may be the last file's.
        for pending in all {
            assert!(!shows_picture(None, pending, false));
            assert!(!shows_picture(None, pending, true));
        }
        // After it, a newly decoded frame is the file's own at once.
        assert!(shows_picture(Some(ms(0)), Pending::Frame, false));
        // Once libmpv has handed this load a decoded frame, its current
        // frame and redraws of it are the file's, waiting frame or not (a
        // paused file left undrawn past the flip timeout sends nothing
        // more, or only a redraw).
        for pending in all {
            assert!(shows_picture(Some(ms(0)), pending, true));
        }
        // Without one seen, a redraw may be the last file's frame, which
        // the new one waits behind: only once the picture has settled.
        for pending in [Pending::Nothing, Pending::Redraw] {
            assert!(!shows_picture(Some(ms(100)), pending, false));
            assert!(!shows_picture(Some(PICTURE_SETTLE - ms(1)), pending, false));
            assert!(shows_picture(Some(PICTURE_SETTLE), pending, false));
        }
        // The settle covers two of libmpv's 200 ms flip timeouts.
        assert!(PICTURE_SETTLE > ms(400));
    }

    #[test]
    fn end_reasons_follow_libmpv() {
        // mpv_end_file_reason; 1 is unused, and anything unknown is a stop.
        assert_eq!(EndReason::from_native(0), EndReason::Eof);
        assert_eq!(EndReason::from_native(2), EndReason::Stop);
        assert_eq!(EndReason::from_native(3), EndReason::Quit);
        assert_eq!(EndReason::from_native(4), EndReason::Error);
        assert_eq!(EndReason::from_native(5), EndReason::Redirect);
        assert_eq!(EndReason::from_native(1), EndReason::Stop);
        assert_eq!(EndReason::from_native(99), EndReason::Stop);
    }

    #[test]
    fn fused_aligned_copy_preserves_bgra_colors_skips_padding_and_sets_alpha() {
        let source = [
            1, 2, 3, 0, 4, 5, 6, 99, 88, 88, 88, 88, 7, 8, 9, 10, 11, 12, 13, 0, 77, 77, 77, 77,
        ];
        let mut pixels = Vec::with_capacity(16);
        copy_opaque_rows(&mut pixels, &source, 12, 8);
        assert_eq!(
            pixels,
            [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 11, 12, 13, 255]
        );
    }

    #[test]
    #[ignore = "requires native libmpv and generated FLICK_TEST_VIDEO"]
    fn real_async_controls_complete_in_order_report_errors_and_preserve_paused_final_seek()
    -> Result<()> {
        let player = Player::new()?;
        player.load(&std::env::var("FLICK_TEST_VIDEO")?)?;
        wait_for(&player, |p| {
            p.file_loaded.get() && p.cached_snapshot().duration > 0.
        })?;
        let pause = player.set_property_async("pause", "yes")?;
        let volume = player.set_property_async("volume", "31")?;
        let first_seek = player.seek_async(2., false)?;
        let superseded = player.seek_async(4., false)?;
        let final_seek = player.seek_async(8., true)?;
        let bad = player.set_property_async("flick-no-such-property", "yes")?;
        let speed = player.set_property_async("speed", "1.25")?;
        let mut completed = Vec::new();
        let mut replaced = Vec::new();
        let mut failed = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while player.operations_pending() {
            for event in player.poll_events() {
                match event {
                    PlayerEvent::OperationCompleted { id, result } => match result {
                        OperationResult::Superseded => replaced.push(id),
                        OperationResult::Completed => completed.push(id),
                        OperationResult::Failed(error) => {
                            assert_eq!(id, bad, "{error}");
                            failed.push(id);
                            completed.push(id);
                        }
                    },
                    PlayerEvent::Error(error) | PlayerEvent::Failed(error) => bail!(error),
                    _ => {}
                }
            }
            player.render(323, 183)?;
            ensure!(Instant::now() < deadline, "Async controls timed out");
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(completed, [pause, volume, final_seek, bad, speed]);
        assert_eq!(replaced, [first_seek, superseded]);
        assert_eq!(
            failed,
            [bad],
            "Invalid properties must produce a failed completion"
        );
        // Observe final state after async completion delivery.
        wait_for(&player, |p| {
            let state = p.cached_snapshot();
            state.paused
                && (state.position - 8.).abs() < 0.2
                && (state.volume - 31.).abs() < 0.1
                && (state.speed - 1.25).abs() < 0.01
        })?;
        let scalar = player.scalar_snapshot();
        assert!(scalar.tracks.is_empty() && scalar.chapters.is_empty());
        assert!(!player.snapshot().tracks.is_empty());
        Ok(())
    }

    fn wait_for(player: &Player, mut condition: impl FnMut(&Player) -> bool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            for event in player.poll_events() {
                if let PlayerEvent::Error(error) | PlayerEvent::Failed(error) = event {
                    bail!("{error}");
                }
            }
            player.render(323, 183)?;
            if condition(player) {
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "Native playback condition timed out"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Writes `seconds` of a 440 Hz tone as 16-bit stereo WAV, continuing
    /// the phase from `offset` seconds, so two files join seamlessly.
    fn write_tone(path: &std::path::Path, offset: f64, seconds: f64) -> Result<()> {
        const RATE: u32 = 44_100;
        let frames = (seconds * f64::from(RATE)) as u32;
        let mut wav = Vec::with_capacity(44 + frames as usize * 4);
        let data = frames * 4;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&RATE.to_le_bytes());
        wav.extend_from_slice(&(RATE * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data.to_le_bytes());
        for frame in 0..frames {
            let time = offset + f64::from(frame) / f64::from(RATE);
            let value = (12_000. * (std::f64::consts::TAU * 440. * time).sin()) as i16;
            wav.extend_from_slice(&value.to_le_bytes());
            wav.extend_from_slice(&value.to_le_bytes());
        }
        std::fs::write(path, wav)?;
        Ok(())
    }

    /// Where a recorded 440 Hz tone breaks: the samples where it jumps
    /// further than the tone can move in one sample, as a cut or a silence
    /// does, and the seconds of sound in all.
    fn tone_breaks(raw: &[u8]) -> (Vec<usize>, f64) {
        let left: Vec<i16> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|frame| i16::from_le_bytes([frame[0], frame[1]]))
            .collect();
        let first = left.iter().position(|v| v.abs() > 600).unwrap_or(0);
        let last = left.iter().rposition(|v| v.abs() > 600).unwrap_or(0);
        // 12000 × 2π × 440 / 44100 ≈ 752 at most between samples.
        let breaks = (first + 1..=last)
            .filter(|&i| (i32::from(left[i]) - i32::from(left[i - 1])).abs() > 900)
            .collect();
        (breaks, (last - first) as f64 / 44_100.)
    }

    /// Two songs queued with `set_next` play as one: libmpv goes on to the
    /// second without an end-of-file, loading it takes over instead of
    /// reloading, the audio output starts once and never stops between
    /// them, and the recorded sound is one unbroken tone. Opening the second
    /// at the end of the first, as Flick did before, starts the output
    /// again after it has drained.
    #[test]
    #[ignore = "requires native libmpv"]
    fn real_gapless_songs_join_without_a_break() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let first = folder.path().join("a.wav");
        let second = folder.path().join("b.wav");
        write_tone(&first, 0., 1.5)?;
        write_tone(&second, 1.5, 1.5)?;
        let (first, second) = (
            first.to_str().context("path")?.to_owned(),
            second.to_str().context("path")?.to_owned(),
        );
        // Plays both songs, gaplessly or by opening the second at the end
        // of the first, into a raw file (written as fast as it decodes) or
        // in real time. Returns the recording and how many times libmpv
        // started its audio output.
        let play = |gapless: bool, record: bool| -> Result<(Vec<u8>, usize)> {
            let output = folder.path().join(format!("out-{gapless}-{record}.raw"));
            let log = folder.path().join(format!("mpv-{gapless}-{record}.log"));
            let player = Player::new()?;
            player.set_property("log-file", log.to_str().context("path")?)?;
            player.set_property("msg-level", "all=v")?;
            if record {
                for (name, value) in [
                    ("ao", "pcm"),
                    ("ao-pcm-file", output.to_str().context("path")?),
                    ("ao-pcm-waveheader", "no"),
                    ("audio-format", "s16"),
                    ("audio-samplerate", "44100"),
                    ("audio-channels", "stereo"),
                ] {
                    player.set_property(name, value)?;
                }
            } else {
                player.set_property("ao", "null")?;
            }
            player.load(&first)?;
            if gapless {
                player.set_next(Some(&second))?;
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut advanced = false;
            let mut loaded_second = false;
            loop {
                ensure!(Instant::now() < deadline, "Timed out (gapless {gapless})");
                for event in player.poll_events() {
                    match event {
                        PlayerEvent::Error(error) | PlayerEvent::Failed(error) => bail!(error),
                        PlayerEvent::FileLoaded if advanced => loaded_second = true,
                        PlayerEvent::Advanced(source) => {
                            ensure!(source == second, "Advanced to {source}");
                            advanced = true;
                            // As the UI does: open it, which takes it over.
                            player.load(&second)?;
                            ensure!(
                                player.property("playlist-count").as_deref() == Some("1"),
                                "The finished song stayed in libmpv's playlist"
                            );
                        }
                        PlayerEvent::EndFile(reason) => {
                            ensure!(!gapless || advanced, "The first song ended: {reason:?}");
                        }
                        _ => {}
                    }
                }
                let snapshot = player.snapshot();
                if !gapless && !advanced && snapshot.eof {
                    player.load(&second)?;
                    advanced = true;
                    loaded_second = true;
                    continue;
                }
                if advanced && loaded_second && snapshot.eof && snapshot.duration > 0. {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
            drop(player);
            let starts = std::fs::read_to_string(&log)?
                .lines()
                .filter(|line| line.contains("starting AO"))
                .count();
            let recorded = if record {
                std::fs::read(&output)?
            } else {
                Vec::new()
            };
            Ok((recorded, starts))
        };
        let (recorded, _) = play(true, true)?;
        let (_, starts) = play(true, false)?;
        let (_, reload_starts) = play(false, false)?;
        let (breaks, sound) = tone_breaks(&recorded);
        ensure!(breaks.is_empty(), "The tone broke at samples {breaks:?}");
        ensure!(
            (sound - 3.).abs() < 0.01,
            "{sound} s of sound for 3 s of songs"
        );
        ensure!(starts == 1, "The audio output started {starts} times");
        ensure!(
            reload_starts == 2,
            "Reloading started the audio output {reload_starts} times"
        );
        Ok(())
    }

    /// Every audio effect, stereo mode, output channel choice, and pitch
    /// change is accepted by libmpv while a clip plays, with no error, and
    /// each visualization draws a picture for a file that has only sound.
    #[test]
    #[ignore = "requires native libmpv, FLICK_TEST_VIDEO (with sound), and FLICK_TEST_AUDIO"]
    fn real_audio_effects_and_visualizations() -> Result<()> {
        use crate::player_prefs::{Channels, PlayerPreferences, StereoMode, Visualization};
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let audio = std::env::var("FLICK_TEST_AUDIO")?;
        let player = Player::new()?;
        player.load(&clip)?;
        wait_for(&player, |player| player.snapshot().duration > 0.)?;
        let settle = |player: &Player| -> Result<()> {
            let until = Instant::now() + Duration::from_millis(300);
            wait_for(player, |_| Instant::now() >= until)
        };
        let mut preferences = PlayerPreferences {
            compressor: true,
            normalize: true,
            stereo_widen: true,
            headphones: true,
            spatializer: true,
            eq_preamp: 4,
            pitch: 3,
            pitch_correction: false,
            channels: Channels::Stereo,
            passthrough: true,
            ..Default::default()
        };
        preferences.step_band(0, 2);
        for mode in StereoMode::ALL {
            preferences.stereo_mode = mode;
            player.set_property("af", &preferences.audio_filter_chain())?;
            for (name, value) in preferences.properties() {
                player
                    .set_property(name, &value)
                    .with_context(|| format!("{name}={value}"))?;
            }
            settle(&player)
                .with_context(|| format!("{mode:?}: {}", preferences.audio_filter_chain()))?;
        }
        ensure!(
            !player.snapshot().paused,
            "Playback stopped with the effects on"
        );
        player.load(&audio)?;
        wait_for(&player, |player| player.snapshot().duration > 0.)?;
        for visualization in Visualization::ALL.into_iter().skip(1) {
            let graph = visualization.graph().context("No graph")?;
            player.set_property("lavfi-complex", &graph)?;
            let mut pictured = false;
            let until = Instant::now() + Duration::from_secs(4);
            wait_for(&player, |player| {
                pictured |= player
                    .render(320, 180)
                    .ok()
                    .flatten()
                    .is_some_and(|frame| frame.picture);
                pictured || Instant::now() >= until
            })
            .with_context(|| format!("{visualization:?}"))?;
            ensure!(pictured, "{visualization:?} drew no picture");
        }
        Ok(())
    }

    struct SubtitleFixture(PathBuf);

    impl SubtitleFixture {
        fn new() -> Result<Self> {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let path = std::env::temp_dir()
                .join(format!("flick-playback-{}-{stamp}.srt", std::process::id()));
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            file.write_all(b"1\n00:00:00,000 --> 00:00:03,000\nFlick subtitle integration test\n")?;
            Ok(Self(path))
        }
    }

    impl Drop for SubtitleFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// Exercise native output allocation above both former presentation limits.
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO"]
    fn real_presentation_has_no_fixed_resolution_cap() -> Result<()> {
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let player = Player::new()?;
        player.load(&clip)?;
        wait_for(&player, |p| {
            p.file_loaded.get() && p.snapshot().duration > 0.
        })?;
        player.set_property("pause", "yes")?;
        for (width, height) in [(10_000, 2), (7680, 4320)] {
            let frame = player
                .render(width, height)?
                .context("Missing resized video frame")?;
            assert_eq!((frame.width, frame.height), (width, height));
            assert_eq!(frame.pixels.len(), width as usize * height as usize * 4);
        }
        Ok(())
    }

    /// A registered protocol plays like a file, reading through callbacks.
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO"]
    fn real_custom_protocol_streams_play() -> Result<()> {
        struct FileStream {
            file: std::fs::File,
            size: u64,
            reads: Arc<std::sync::atomic::AtomicUsize>,
        }
        impl MediaStream for FileStream {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                use std::io::Read;
                self.reads.fetch_add(1, Ordering::Relaxed);
                self.file.read(buffer)
            }
            fn seek(&mut self, offset: u64) -> std::io::Result<u64> {
                use std::io::Seek;
                self.file.seek(std::io::SeekFrom::Start(offset))
            }
            fn size(&self) -> Option<u64> {
                Some(self.size)
            }
            fn canceller(&self) -> Arc<dyn Fn() + Send + Sync> {
                Arc::new(|| {})
            }
        }
        let clip = PathBuf::from(std::env::var("FLICK_TEST_VIDEO")?);
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let opened = reads.clone();
        let player = Player::new()?;
        player.register_protocol(
            "flicktest",
            Arc::new(move |uri: &str| {
                if uri != "flicktest://clip" {
                    return Err(std::io::Error::other("unknown stream"));
                }
                let file = std::fs::File::open(&clip)?;
                let size = file.metadata()?.len();
                Ok(Box::new(FileStream {
                    file,
                    size,
                    reads: opened.clone(),
                }) as Box<dyn MediaStream>)
            }),
        )?;
        player.load("flicktest://clip")?;
        wait_for(&player, |p| {
            p.file_loaded.get() && p.snapshot().position > 0.5
        })?;
        assert!(reads.load(Ordering::Relaxed) > 0);
        player.command(&["seek", "8", "absolute+exact"])?;
        wait_for(&player, |p| p.snapshot().position >= 8.)?;
        // An unknown stream fails like a missing file.
        player.load("flicktest://missing")?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if player
                .poll_events()
                .iter()
                .any(|event| matches!(event, PlayerEvent::Failed(_)))
            {
                break;
            }
            ensure!(Instant::now() < deadline, "Unknown stream did not fail");
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    /// The render thread delivers frames at the target size, stops at a zero
    /// target, tags frames with the load generation, and shuts down while
    /// playing.
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO"]
    fn real_render_thread_delivers_tagged_frames() -> Result<()> {
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let mut player = Player::new()?;
        let mut frames = player.render_in_background(None)?;
        assert!(
            player.render(320, 180)?.is_none(),
            "Synchronous rendering is off"
        );
        fn wait(
            player: &Player,
            frames: &mut RenderedFrames,
            size: (u32, u32),
            generation: u64,
        ) -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                for event in player.poll_events() {
                    if let PlayerEvent::Error(error) | PlayerEvent::Failed(error) = event {
                        bail!("{error}");
                    }
                }
                player.set_render_target(size.0, size.1);
                while let Ok((tag, frame)) = frames.try_recv() {
                    let frame = frame.map_err(anyhow::Error::msg)?;
                    if tag == generation && (frame.width, frame.height) == size {
                        assert_eq!(frame.pixels.len(), size.0 as usize * size.1 as usize * 4);
                        return Ok(());
                    }
                }
                ensure!(Instant::now() < deadline, "No frame from the render thread");
                thread::sleep(Duration::from_millis(10));
            }
        }
        player.load(&clip)?;
        let first = player.frame_generation();
        wait(&player, &mut frames, (321, 181), first)?;
        // A zero target stops rendering while playback continues.
        player.set_render_target(0, 0);
        thread::sleep(Duration::from_millis(300));
        while frames.try_recv().is_ok() {}
        thread::sleep(Duration::from_millis(300));
        assert!(frames.try_recv().is_err(), "Rendered with a zero target");
        player.load(&clip)?;
        let second = player.frame_generation();
        assert!(second > first);
        wait(&player, &mut frames, (640, 360), second)?;
        // A resize re-renders even when paused.
        player.set_property("pause", "yes")?;
        wait(&player, &mut frames, (480, 270), second)?;
        player.set_property("pause", "no")?;
        drop(player);
        Ok(())
    }

    /// Waits for the next message from a render thread, for at most `within`.
    fn next_frame(frames: &mut RenderedFrames, within: Duration) -> Option<FrameMessage> {
        let deadline = Instant::now() + within;
        loop {
            if let Ok(message) = frames.try_recv() {
                return Some(message);
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// With libmpv drawing into a window, the render thread reports each
    /// load's picture once it has settled and the video area has a size,
    /// once per size, again after being hidden, and never a load's before
    /// that load's own picture is decoded.
    #[test]
    fn window_pictures_are_reported_once_settled_and_per_size() {
        let shared = Arc::new(RenderShared::default());
        let (mut sender, mut frames) = rendered_frames();
        let reporter = {
            let shared = shared.clone();
            thread::spawn(move || report_window_pictures(&shared, &mut sender))
        };
        let quiet = Duration::from_millis(250);
        let soon = Duration::from_secs(3);
        let size = |message: Option<FrameMessage>| {
            let (generation, frame) = message.expect("A picture was reported");
            let frame = frame.expect("Reports never fail");
            assert!(frame.native && frame.picture && frame.pixels.is_empty());
            (generation, (frame.width, frame.height))
        };

        shared.generation.store(1, Ordering::Release);
        shared.update(|state| {
            state.target = (640, 360);
            true
        });
        assert!(
            next_frame(&mut frames, quiet).is_none(),
            "Reported before a picture was decoded"
        );
        let decoded = Instant::now();
        shared.update(|state| {
            state.decoded = Some((1, decoded));
            state.redraw = true;
            true
        });
        assert_eq!(size(next_frame(&mut frames, soon)), (1, (640, 360)));
        assert!(
            decoded.elapsed() >= WINDOW_PICTURE_SETTLE,
            "Reported unsettled"
        );

        // A redraw changes nothing shown; a new size does.
        shared.update(|state| {
            state.redraw = true;
            true
        });
        assert!(next_frame(&mut frames, quiet).is_none(), "Reported twice");
        shared.update(|state| {
            state.target = (800, 450);
            true
        });
        assert_eq!(size(next_frame(&mut frames, soon)), (1, (800, 450)));

        // Hidden, then shown again at the same size.
        shared.update(|state| {
            state.target = (0, 0);
            true
        });
        assert!(
            next_frame(&mut frames, quiet).is_none(),
            "Reported while hidden"
        );
        shared.update(|state| {
            state.target = (800, 450);
            true
        });
        assert_eq!(size(next_frame(&mut frames, soon)), (1, (800, 450)));

        // The next load waits for its own picture, not the last one's.
        shared.generation.store(2, Ordering::Release);
        shared.update(|state| {
            state.target = (640, 360);
            true
        });
        assert!(
            next_frame(&mut frames, quiet).is_none(),
            "Reported the last load's picture"
        );
        shared.update(|state| {
            state.decoded = Some((
                2,
                Instant::now()
                    .checked_sub(WINDOW_PICTURE_SETTLE)
                    .unwrap_or_else(Instant::now),
            ));
            true
        });
        assert_eq!(size(next_frame(&mut frames, soon)), (2, (640, 360)));

        shared.update(|state| {
            state.stop = true;
            true
        });
        reporter.join().expect("The reporter stops");
    }

    /// libmpv drawing into a window, with its null output standing in for
    /// Direct3D 11, which only Windows has: the output opens before any
    /// video, the player counts it as GPU presentation, and each load's
    /// picture arrives as a frame without pixels, after its decode.
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO"]
    fn real_window_output_opens_and_reports_each_picture() -> Result<()> {
        const NULL: WindowOutput = WindowOutput {
            name: "null",
            api: "auto",
            outputs: "null",
            hwdec: "auto-copy",
        };
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let mut player = Player::new()?;
        let mut frames = player.start_window_output(1, NULL)?;
        ensure!(player.gpu_presentation(), "Not counted as GPU presentation");
        ensure!(
            player.renderer.is_null(),
            "The software renderer is still there"
        );
        assert_eq!(player.property("current-vo").as_deref(), Some("null"));
        assert_eq!(player.property("wid").as_deref(), Some("1"));
        assert_eq!(player.property("input-cursor").as_deref(), Some("no"));
        let wait = |player: &Player, frames: &mut RenderedFrames| -> Result<u64> {
            let generation = player.frame_generation();
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                for event in player.poll_events() {
                    if let PlayerEvent::Error(error) | PlayerEvent::Failed(error) = event {
                        bail!("{error}");
                    }
                }
                player.set_render_target(640, 360);
                if let Some((tag, frame)) = next_frame(frames, Duration::from_millis(10)) {
                    let frame = frame.map_err(anyhow::Error::msg)?;
                    ensure!(frame.native && frame.picture && frame.pixels.is_empty());
                    ensure!(
                        player.decoded_at.get().is_some(),
                        "Reported before the picture was decoded"
                    );
                    if tag == generation {
                        return Ok(tag);
                    }
                }
                ensure!(Instant::now() < deadline, "No picture reported");
            }
        };
        player.load(&clip)?;
        let first = wait(&player, &mut frames)?;
        player.load(&clip)?;
        let second = wait(&player, &mut frames)?;
        ensure!(
            second > first,
            "The second load kept the first's generation"
        );
        drop(player);
        Ok(())
    }

    /// Where libmpv has no Direct3D 11 output, starting it fails and
    /// leaves libmpv as it was, and the software renderer that
    /// [`Player::render_in_background`] makes again draws the video.
    #[cfg(not(target_os = "windows"))]
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO"]
    fn real_window_output_falls_back_to_software_without_direct3d() -> Result<()> {
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let mut player = Player::new()?;
        let error = match player.start_window_output(1, DIRECT3D11) {
            Ok(_) => bail!("Direct3D 11 opened outside Windows"),
            Err(error) => error,
        };
        println!("As expected: {error:#}");
        ensure!(!player.gpu_presentation(), "Counted as GPU presentation");
        assert_eq!(player.property("vo").as_deref(), Some("libmpv"));
        assert_eq!(player.property("force-window").as_deref(), Some("no"));
        assert_eq!(player.property("wid").as_deref(), Some("-1"));
        player.create_software_renderer()?;
        let mut frames =
            player.start_render_thread(Start::Software(SendPointer(player.renderer)))?;
        player.load(&clip)?;
        let generation = player.frame_generation();
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            for event in player.poll_events() {
                if let PlayerEvent::Error(error) | PlayerEvent::Failed(error) = event {
                    bail!("{error}");
                }
            }
            player.set_render_target(320, 180);
            if let Some((tag, frame)) = next_frame(&mut frames, Duration::from_millis(10)) {
                let frame = frame.map_err(anyhow::Error::msg)?;
                if tag == generation && frame.picture {
                    ensure!(!frame.native, "A software frame claimed the GPU");
                    assert_eq!(frame.pixels.len(), 320 * 180 * 4);
                    break;
                }
            }
            ensure!(
                Instant::now() < deadline,
                "No software frame after the fallback"
            );
        }
        drop(player);
        Ok(())
    }

    /// GPU presentation: libmpv's OpenGL renderer draws into IOSurfaces
    /// shown on the layer, decoding with VideoToolbox without copying back.
    /// The fixture's top half is red and its bottom half blue, so the
    /// picture must reach the layer upright. Frames carry no pixels and are
    /// reported once per change, not once per frame, while playback keeps
    /// drawing new surfaces.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires native libmpv, a GPU, and FLICK_TEST_SPLIT (an H.264 clip, red over blue)"]
    fn real_gpu_presentation_shows_upright_frames_on_the_layer() -> Result<()> {
        let clip = std::env::var("FLICK_TEST_SPLIT")?;
        let layer = Arc::new(crate::gpu_present::SharedLayer::new()?);
        let mut player = Player::new()?;
        let mut frames = player.render_in_background(Some(layer.clone()))?;
        ensure!(player.gpu_presentation(), "GPU presentation did not start");
        player.load(&clip)?;
        let generation = player.frame_generation();
        let size = (640, 360);
        let mut reports = 0;
        let drain = |frames: &mut RenderedFrames, reports: &mut u32| -> Result<()> {
            while let Ok((tag, frame)) = frames.try_recv() {
                let frame = frame.map_err(anyhow::Error::msg)?;
                ensure!(
                    frame.native && frame.pixels.is_empty(),
                    "A GPU frame had pixels"
                );
                if tag == generation && frame.picture {
                    *reports += 1;
                }
            }
            Ok(())
        };
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            for event in player.poll_events() {
                if let PlayerEvent::Error(error) | PlayerEvent::Failed(error) = event {
                    bail!("{error}");
                }
            }
            player.set_render_target(size.0, size.1);
            drain(&mut frames, &mut reports)?;
            if reports > 0 && layer.read_shown().is_some() {
                break;
            }
            ensure!(Instant::now() < deadline, "No picture reached the layer");
            thread::sleep(Duration::from_millis(10));
        }
        let first = layer.read_shown().context("Nothing on the layer")?;
        thread::sleep(Duration::from_millis(600));
        let _ = player.poll_events();
        drain(&mut frames, &mut reports)?;
        ensure!(reports == 1, "Reported {reports} times for one picture");
        let (width, height, pixels) = layer.read_shown().context("Nothing on the layer")?;
        ensure!((width, height) == size, "Shown at {width}×{height}");
        ensure!(pixels != first.2, "Playback drew no new surface");
        let rgb = |x: u32, y: u32| {
            let at = ((y * width + x) * 4) as usize;
            (pixels[at + 2], pixels[at + 1], pixels[at])
        };
        let (top, bottom) = (rgb(width / 2, height / 4), rgb(width / 2, height * 3 / 4));
        ensure!(top.0 > 180 && top.2 < 80, "The top is not red: {top:?}");
        ensure!(
            bottom.2 > 180 && bottom.0 < 80,
            "The bottom is not blue: {bottom:?}"
        );
        let decoder = player.hardware_decoder();
        ensure!(
            decoder.as_deref() == Some("videotoolbox"),
            "Decoded with {decoder:?}, not zero-copy VideoToolbox"
        );
        drop(player);
        Ok(())
    }

    /// Each load's first picture is detected without libmpv's update flag.
    /// The render target stays zero until well after each file loads, as
    /// the player's can while its control worker reads the new file, so
    /// libmpv's flip timeout makes the decoded frame current before the
    /// first render and that render has no update flag. Covers a paused
    /// clip, the same clip again (same video parameters), a one-frame file
    /// and album art, and checks the colors: red, then blue, then red
    /// again, so the last file's frame never passes for the next one's. An
    /// audio file, a video whose decoder is unavailable, and a stream that
    /// loads but stalls before its first frame (libmpv knows its size, but
    /// has decoded nothing) never claim a picture. The undecodable video
    /// keeps its track listed but unselected, with the sound selected,
    /// which is what the player's audio-only check reads.
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO, FLICK_TEST_ONE_FRAME (red), FLICK_TEST_ALBUM_ART (blue cover), FLICK_TEST_AUDIO"]
    fn real_first_picture_is_detected_without_the_update_flag() -> Result<()> {
        let fixture = |name: &str| -> Result<String> {
            let path = std::env::var(name).with_context(|| format!("Set {name}"))?;
            ensure!(PathBuf::from(&path).is_file(), "Missing fixture {path}");
            Ok(path)
        };
        let clip = fixture("FLICK_TEST_VIDEO")?;
        let one_frame = fixture("FLICK_TEST_ONE_FRAME")?;
        let album_art = fixture("FLICK_TEST_ALBUM_ART")?;
        let audio = fixture("FLICK_TEST_AUDIO")?;
        let mut player = Player::new()?;
        // The clip, with reads inside its media data blocked until libmpv
        // cancels the stream: it loads, and no frame ever decodes.
        struct Stalled {
            file: std::fs::File,
            size: u64,
            at: u64,
            blocked: std::ops::Range<u64>,
            cancelled: Arc<AtomicBool>,
        }
        impl MediaStream for Stalled {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                use std::io::Read;
                if self.blocked.contains(&self.at) {
                    while !self.cancelled.load(Ordering::Acquire) {
                        thread::sleep(Duration::from_millis(10));
                    }
                    return Err(std::io::Error::other("cancelled"));
                }
                let room = if self.at < self.blocked.start {
                    (self.blocked.start - self.at) as usize
                } else {
                    buffer.len()
                };
                let length = buffer.len().min(room);
                let read = self.file.read(&mut buffer[..length])?;
                self.at += read as u64;
                Ok(read)
            }
            fn seek(&mut self, offset: u64) -> std::io::Result<u64> {
                use std::io::Seek;
                self.at = self.file.seek(std::io::SeekFrom::Start(offset))?;
                Ok(self.at)
            }
            fn size(&self) -> Option<u64> {
                Some(self.size)
            }
            fn canceller(&self) -> Arc<dyn Fn() + Send + Sync> {
                let cancelled = self.cancelled.clone();
                Arc::new(move || cancelled.store(true, Ordering::Release))
            }
        }
        // The `mdat` box's payload, from the clip's top-level boxes. Its
        // `moov` must come first (`+faststart`, as scripts/make-test-video.sh
        // writes), or libmpv can't load it without the blocked data.
        let bytes = std::fs::read(&clip)?;
        let mut at = 0usize;
        let mut media = None;
        let mut header_first = false;
        while at + 8 <= bytes.len() {
            let mut size = u32::from_be_bytes(bytes[at..at + 4].try_into()?) as usize;
            let mut header = 8;
            if size == 1 {
                size = u64::from_be_bytes(bytes[at + 8..at + 16].try_into()?) as usize;
                header = 16;
            }
            header_first |= &bytes[at + 4..at + 8] == b"moov";
            if &bytes[at + 4..at + 8] == b"mdat" {
                media = Some((at + header + 16) as u64..(at + size) as u64);
                break;
            }
            if size == 0 {
                break;
            }
            at += size;
        }
        let media = media.context("No media data in the clip")?;
        ensure!(
            header_first,
            "FLICK_TEST_VIDEO must be a fast-start clip; see scripts/make-test-video.sh"
        );
        let stalled_clip = PathBuf::from(&clip);
        player.register_protocol(
            "flickstall",
            Arc::new(move |_: &str| {
                let file = std::fs::File::open(&stalled_clip)?;
                let size = file.metadata()?.len();
                Ok(Box::new(Stalled {
                    file,
                    size,
                    at: 0,
                    blocked: media.clone(),
                    cancelled: Arc::new(AtomicBool::new(false)),
                }) as Box<dyn MediaStream>)
            }),
        )?;
        let mut frames = player.render_in_background(None)?;
        let size = (320, 180);
        // Loads `path` paused, keeps the target at zero until `hidden` after
        // FILE_LOADED, then shows it for `wait`. Returns the load's first
        // frame marked as its picture, if one arrives.
        let mut open =
            |path: &str, hidden: Duration, wait: Duration| -> Result<Option<VideoFrame>> {
                player.load(path)?;
                player.set_property("pause", "yes")?;
                let generation = player.frame_generation();
                let mut loaded = None;
                let deadline = Instant::now() + Duration::from_secs(8);
                while loaded.is_none_or(|at: Instant| at.elapsed() < hidden) {
                    for event in player.poll_events() {
                        match event {
                            PlayerEvent::FileLoaded => loaded = Some(Instant::now()),
                            PlayerEvent::Error(error) | PlayerEvent::Failed(error) => {
                                bail!("{path}: {error}")
                            }
                            _ => {}
                        }
                    }
                    player.set_render_target(0, 0);
                    ensure!(Instant::now() < deadline, "{path} did not load");
                    thread::sleep(Duration::from_millis(5));
                }
                while frames.try_recv().is_ok() {}
                let shown = Instant::now();
                let until = shown + wait;
                while Instant::now() < until {
                    for event in player.poll_events() {
                        if let PlayerEvent::Error(error) | PlayerEvent::Failed(error) = event {
                            bail!("{path}: {error}");
                        }
                    }
                    player.set_render_target(size.0, size.1);
                    while let Ok((tag, frame)) = frames.try_recv() {
                        let frame = frame.map_err(anyhow::Error::msg)?;
                        if tag == generation && frame.picture {
                            println!("{path}: picture {:?} after it was sized", shown.elapsed());
                            return Ok(Some(frame));
                        }
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(None)
            };
        // BGRA at the center of the frame.
        let center = |frame: &VideoFrame| {
            let at =
                (frame.height as usize / 2 * frame.width as usize + frame.width as usize / 2) * 4;
            [frame.pixels[at], frame.pixels[at + 1], frame.pixels[at + 2]]
        };
        let red = |[b, g, r]: [u8; 3]| r > 200 && g < 60 && b < 60;
        let blue = |[b, g, r]: [u8; 3]| b > 200 && g < 60 && r < 60;
        let hidden = Duration::from_millis(450);
        let wait = Duration::from_secs(3);
        let started = Instant::now();
        let frame = open(&clip, hidden, wait)?.context("Paused clip: no first picture")?;
        assert!(center(&frame).iter().any(|channel| *channel > 16));
        println!("paused clip: picture after {:?}", started.elapsed());
        let frame = open(&clip, hidden, wait)?.context("Same clip again: no first picture")?;
        assert!(center(&frame).iter().any(|channel| *channel > 16));
        let frame = open(&one_frame, hidden, wait)?.context("One-frame file: no picture")?;
        assert!(
            red(center(&frame)),
            "One-frame file showed {:?}",
            center(&frame)
        );
        let frame = open(&album_art, hidden, wait)?.context("Album art: no picture")?;
        assert!(
            blue(center(&frame)),
            "Album art showed {:?}",
            center(&frame)
        );
        // Shown at once too, as when the player sizes the video right away.
        let frame = open(&one_frame, Duration::ZERO, wait)?.context("One-frame file again")?;
        assert!(
            red(center(&frame)),
            "The last file's frame passed: {:?}",
            center(&frame)
        );
        let quiet = Duration::from_millis(1500);
        assert!(
            open(&audio, hidden, quiet)?.is_none(),
            "Audio claimed a picture"
        );
        assert!(
            open("flickstall://clip", hidden, quiet)?.is_none(),
            "A stream with nothing decoded claimed a picture"
        );
        player.set_property("vd", "flick-unavailable-decoder,-")?;
        assert!(
            open(&clip, hidden, quiet)?.is_none(),
            "An undecodable video claimed a picture"
        );
        let tracks = player.cached_snapshot().tracks;
        let selected = |kind: &str| tracks.iter().any(|t| t.kind == kind && t.selected);
        assert!(tracks.iter().any(|t| t.kind == "video"), "{tracks:?}");
        assert!(!selected("video") && selected("audio"), "{tracks:?}");
        player.set_property("vd", "")?;
        let frame = open(&clip, hidden, wait)?.context("Clip after recovery")?;
        assert!(center(&frame).iter().any(|channel| *channel > 16));
        Ok(())
    }

    /// Both presentation targets must produce identical pixels; timings show
    /// what the direct target saves. Run with --nocapture and a release build
    /// for meaningful numbers.
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO"]
    fn real_presentation_targets_match_and_report_cost() -> Result<()> {
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let player = Player::new()?;
        player.load(&clip)?;
        wait_for(&player, |p| {
            p.file_loaded.get() && p.snapshot().position > 0.2
        })?;
        player.set_property("pause", "yes")?;
        // Let the pause settle so every render below shows the same frame.
        for _ in 0..4 {
            player.poll_events();
            player.render(323, 183)?;
            thread::sleep(Duration::from_millis(150));
        }
        // 1917 px rows are not a multiple of 64 bytes.
        for (width, height) in [(1920, 1080), (1917, 1080), (3840, 2160)] {
            let mut frames = Vec::new();
            for target in [Target::Aligned, Target::Direct] {
                let rounds = 20;
                let mut elapsed = Duration::ZERO;
                let mut last = None;
                for _ in 0..rounds {
                    player.redraw_requested.store(true, Ordering::Release);
                    let started = Instant::now();
                    let frame = player
                        .render_to(width, height, Some(target))?
                        .context("Requested redraw produced no frame")?;
                    elapsed += started.elapsed();
                    last = Some(frame);
                }
                let frame = last.context("No frame rendered")?;
                assert_eq!(frame.pixels.len(), width as usize * height as usize * 4);
                assert!(frame.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
                println!(
                    "{width}x{height} {target:?}: {:.2} ms/frame",
                    elapsed.as_secs_f64() * 1000. / rounds as f64
                );
                frames.push(frame.pixels);
            }
            assert!(
                frames[0] == frames[1],
                "Direct and aligned targets rendered different pixels at {width}x{height}"
            );
        }
        println!("hardware decoder: {:?}", player.hardware_decoder());
        Ok(())
    }

    /// A timeline update alone does not prove that paused seeking displayed
    /// the target frame. This exercises the UI's deliberately slower paused
    /// polling with the generated moving test pattern and compares image bytes.
    #[test]
    #[ignore = "requires native libmpv and a moving-pattern FLICK_TEST_VIDEO"]
    fn real_paused_seek_updates_frame_content() -> Result<()> {
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let player = Player::new()?;
        player.load(&clip)?;
        let mut last_pixels = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            for event in player.poll_events() {
                if let PlayerEvent::Error(error) | PlayerEvent::Failed(error) = event {
                    bail!("{error}");
                }
            }
            if let Some(frame) = player.render(640, 360)? {
                last_pixels = frame.pixels;
            }
            let state = player.snapshot();
            if state.position >= 0.2 && !last_pixels.is_empty() {
                break;
            }
            ensure!(Instant::now() < deadline, "No initial test image");
            thread::sleep(Duration::from_millis(16));
        }
        player.set_property("pause", "yes")?;
        // Consume any last playback/pause redraws, so a change after seeking
        // cannot be mistaken for a frame already pending before the seek.
        for _ in 0..4 {
            player.poll_events();
            if let Some(frame) = player.render(640, 360)? {
                last_pixels = frame.pixels;
            }
            thread::sleep(Duration::from_millis(150));
        }
        let before = last_pixels;
        let target = player.snapshot().duration * 0.75;
        ensure!(target > 1.0, "Use a test clip at least 3 seconds long");
        player.command(&["seek", &target.to_string(), "absolute+exact"])?;
        // Model a temporarily busy UI thread. libmpv's 200ms flip timeout may
        // move the decoded target into cur_frame before the next render poll.
        // The callback notification must survive that transition.
        thread::sleep(Duration::from_millis(600));
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut changed_image = false;
        loop {
            player.poll_events();
            if let Some(frame) = player.render(640, 360)? {
                assert_eq!(frame.pixels.len(), before.len());
                changed_image |= frame.pixels != before;
            }
            let state = player.snapshot();
            assert!(state.paused, "Seeking must keep the user paused");
            if changed_image && (state.position - target).abs() < 0.15 {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "Paused seek updated the timeline but never displayed a changed video image"
            );
            thread::sleep(Duration::from_millis(150));
        }
        Ok(())
    }

    /// Flick's picture adjustments, subtitle delay, repeat, and screenshots
    /// against real libmpv: every filter chain is accepted, and a quarter
    /// turn swaps the saved screenshot's sides. The software renderer does
    /// not rotate, so this also shows the turn comes from the filters.
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO"]
    fn real_picture_adjustments_repeat_and_screenshot() -> Result<()> {
        use crate::video_adjust::{
            ASPECTS, CROPS, Color, Deinterlace, Effect, Target, VideoAdjust,
        };
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let player = Player::new()?;
        player.load(&clip)?;
        let render_for = |duration: Duration| -> Result<bool> {
            let deadline = Instant::now() + duration;
            let mut rendered = false;
            while Instant::now() < deadline {
                for event in player.poll_events() {
                    if let PlayerEvent::Error(error) | PlayerEvent::Failed(error) = event {
                        bail!("{error}");
                    }
                }
                rendered |= player.render(320, 180)?.is_some();
                thread::sleep(Duration::from_millis(16));
            }
            Ok(rendered)
        };
        ensure!(render_for(Duration::from_secs(2))?, "No initial frame");
        let (width, height) = player.video_size().context("No video size")?;
        // Every setting at once, then each rotation, must be accepted.
        let mut adjust = VideoAdjust::default();
        adjust.aspect = ASPECTS.len() - 1;
        adjust.crop = CROPS.len() - 1;
        adjust.flip = true;
        adjust.mirror = true;
        adjust.deinterlace = Deinterlace::Bwdif;
        adjust.zoom_steps = 2;
        for effect in Effect::ALL
            .into_iter()
            .filter(|effect| effect.in_software())
        {
            adjust.toggle_effect(effect);
        }
        for color in Color::ALL {
            adjust.step_color(color, 3);
        }
        for _ in 0..4 {
            adjust.rotate();
            for (name, value) in adjust.properties(Target::default()) {
                player.set_property(name, &value)?;
            }
            ensure!(
                render_for(Duration::from_millis(400))?,
                "No frame with {:?}",
                adjust.filters(0)
            );
        }
        // A quarter turn with nothing else.
        let mut turned = VideoAdjust::default();
        turned.rotate();
        for (name, value) in turned.properties(Target::default()) {
            player.set_property(name, &value)?;
        }
        player.set_property("sub-delay", "0.3")?;
        player.set_property("loop-file", "inf")?;
        render_for(Duration::from_millis(600))?;
        let snapshot = player.snapshot();
        ensure!(
            (snapshot.sub_delay - 0.3).abs() < 1e-6,
            "Subtitle delay not set"
        );
        ensure!(snapshot.loop_file, "Repeat not set");
        let folder = tempfile::tempdir()?;
        let shot =
            crate::screenshot::path(folder.path(), "Flick test", snapshot.position, "png", |p| {
                p.exists()
            });
        player.command(&[
            "screenshot-to-file",
            shot.to_str().context("Temporary path is not UTF-8")?,
            "subtitles",
        ])?;
        let png = std::fs::read(&shot)?;
        ensure!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "Not a PNG");
        let side = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
        assert_eq!(
            (side(16), side(20)),
            (height, width),
            "Screenshot not turned"
        );
        Ok(())
    }

    /// Live Text: Vision reads the burned-in timestamp of the generated
    /// clip from a screenshot of the frame on screen.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO"]
    fn real_live_text_reads_the_frame() -> Result<()> {
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let player = Player::new()?;
        player.load(&clip)?;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            player.poll_events();
            player.render(640, 360)?;
            thread::sleep(Duration::from_millis(16));
        }
        let folder = tempfile::tempdir()?;
        let shot = folder.path().join("frame.png");
        player.command(&[
            "screenshot-to-file",
            shot.to_str().context("Temporary path is not UTF-8")?,
            "subtitles",
        ])?;
        let lines = crate::live_text::recognize(&shot)?;
        println!("recognized: {lines:?}");
        ensure!(
            lines.iter().any(|line| line.contains("00:00")),
            "No timestamp among {lines:?}"
        );
        Ok(())
    }

    /// The subtitle Shadow setting draws a shadow: screenshots of the same
    /// subtitled frame differ with it on and off. Needs a clip with
    /// `--with-subtitles`, whose first line shows from 1 to 4 seconds.
    #[test]
    #[ignore = "requires native libmpv and a subtitled FLICK_TEST_VIDEO"]
    fn real_subtitle_shadow_is_visible() -> Result<()> {
        use crate::theme::SubtitleStyle;
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let player = Player::new()?;
        player.load(&clip)?;
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            player.poll_events();
            player.render(640, 360)?;
            thread::sleep(Duration::from_millis(16));
        }
        // Loading plays; hold one subtitled frame for both screenshots.
        player.set_property("pause", "yes")?;
        player.command(&["seek", "2", "absolute+exact"])?;
        let folder = tempfile::tempdir()?;
        let mut shots = Vec::new();
        for shadow in [false, true] {
            let style = SubtitleStyle {
                shadow,
                ..Default::default()
            };
            for (name, value) in style.properties() {
                let _ = player.set_property(name, &value);
            }
            let deadline = Instant::now() + Duration::from_millis(800);
            while Instant::now() < deadline {
                player.poll_events();
                player.render(640, 360)?;
                thread::sleep(Duration::from_millis(16));
            }
            let shot = folder.path().join(format!("shadow-{shadow}.png"));
            player.command(&[
                "screenshot-to-file",
                shot.to_str().context("Temporary path is not UTF-8")?,
                "subtitles",
            ])?;
            shots.push(image::open(&shot)?.to_rgba8());
        }
        let changed = shots[0]
            .pixels()
            .zip(shots[1].pixels())
            .filter(|(a, b)| a != b)
            .count();
        println!("pixels changed by the shadow: {changed}");
        ensure!(changed > 100, "The shadow changed only {changed} pixels");
        Ok(())
    }

    /// A file with rotation metadata, such as a phone video, made by
    /// `ffmpeg -display_rotation:v:0 90 -i clip.mp4 -c copy rotated.mp4`.
    /// The software renderer used to abort the process in `mp_image_crop`
    /// on its first frame. Now it renders, and the turn comes from the
    /// filter: a screenshot of the 1280×720 clip is 720×1280.
    #[test]
    #[ignore = "requires native libmpv and a rotated FLICK_ROTATED_VIDEO"]
    fn real_rotated_files_render_upright() -> Result<()> {
        let clip = std::env::var("FLICK_ROTATED_VIDEO")?;
        let player = Player::new()?;
        player.load(&clip)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut rotation = 0;
        let mut rendered = 0;
        while rendered < 10 {
            for event in player.poll_events() {
                if let PlayerEvent::Error(error) | PlayerEvent::Failed(error) = event {
                    bail!("{error}");
                }
            }
            let tracks = player.snapshot().tracks;
            let file = tracks
                .iter()
                .find(|track| track.kind == "video" && track.selected)
                .map_or(0, |track| track.rotation);
            if file != rotation {
                rotation = file;
                let filter = crate::video_adjust::rotation_filter(rotation).unwrap_or("");
                player.set_property("vf", filter)?;
            }
            if player.render(320, 320)?.is_some() {
                rendered += 1;
            }
            ensure!(Instant::now() < deadline, "Too few frames rendered");
            thread::sleep(Duration::from_millis(16));
        }
        assert_eq!(rotation, player.file_rotation());
        assert!(rotation == 90 || rotation == 270, "No rotation metadata");
        let (width, height) = player.video_size().context("No video size")?;
        assert_eq!(player.display_size(), Some((height, width)));
        let folder = tempfile::tempdir()?;
        let shot = folder.path().join("turned.png");
        player.command(&[
            "screenshot-to-file",
            shot.to_str().context("Temporary path is not UTF-8")?,
            "video",
        ])?;
        let png = std::fs::read(&shot)?;
        let side = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
        assert_eq!((side(16), side(20)), (height, width));
        Ok(())
    }

    /// Covers native event correlation, repeated core/render destruction,
    /// external subtitles, audio selection, and replay after keep-open EOF.
    #[test]
    #[ignore = "requires native libmpv and >=3s H.264/AAC FLICK_TEST_VIDEO"]
    fn real_lifecycle_replacement_subtitles_and_eof() -> Result<()> {
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        ensure!(PathBuf::from(&clip).is_file(), "Test clip does not exist");
        let subtitle = SubtitleFixture::new()?;
        for _ in 0..4 {
            let player = Player::new()?;
            for _ in 0..3 {
                player.load(&clip)?;
                // Allow the old file's native FILE_LOADED event to queue, then
                // replace it before the application consumes that event.
                thread::sleep(Duration::from_millis(60));
                let old_entry = player.requested_entry.get();
                player.load(&clip)?;
                assert_ne!(player.requested_entry.get(), old_entry);
                assert!(player.render(323, 183)?.is_none());
                let deadline = Instant::now() + Duration::from_secs(8);
                let mut loaded_events = 0;
                loop {
                    for event in player.poll_events() {
                        match event {
                            PlayerEvent::FileLoaded => {
                                loaded_events += 1;
                                assert!(player.snapshot().duration > 0.0);
                                // This failed with -12 when FILE_LOADED from
                                // the replaced file consumed the resume seek.
                                player.command(&["seek", "0.5", "absolute+exact"])?;
                            }
                            PlayerEvent::Error(error) | PlayerEvent::Failed(error) => {
                                bail!("{error}")
                            }
                            PlayerEvent::EndFile(_) => bail!("Replaced file's end event leaked"),
                            PlayerEvent::Advanced(_) | PlayerEvent::OperationCompleted { .. } => {}
                        }
                    }
                    if player.render(323, 183)?.is_some() && player.snapshot().position >= 0.45 {
                        break;
                    }
                    ensure!(
                        Instant::now() < deadline,
                        "Replacement did not render and resume"
                    );
                    thread::sleep(Duration::from_millis(5));
                }
                assert_eq!(loaded_events, 1, "Only the requested file should load");
            }
            let audio = player
                .snapshot()
                .tracks
                .into_iter()
                .find(|track| track.kind == "audio")
                .context("Test clip must have an audio track")?;
            player.set_property("aid", &audio.id.to_string())?;
            wait_for(&player, |player| {
                player
                    .snapshot()
                    .tracks
                    .iter()
                    .any(|track| track.kind == "audio" && track.id == audio.id && track.selected)
            })?;
            player.command(&[
                "sub-add",
                subtitle
                    .0
                    .to_str()
                    .context("Temporary subtitle path must be UTF-8")?,
                "select",
            ])?;
            wait_for(&player, |player| {
                player
                    .snapshot()
                    .tracks
                    .iter()
                    .any(|track| track.kind == "sub" && track.selected)
            })?;
            player.set_property("sid", "no")?;
            assert!(
                !player
                    .snapshot()
                    .tracks
                    .iter()
                    .any(|track| track.kind == "sub" && track.selected)
            );

            let duration = player.snapshot().duration;
            player.set_property("speed", "4")?;
            player.command(&["seek", &(duration - 0.3).to_string(), "absolute+exact"])?;
            player.set_property("pause", "no")?;
            wait_for(&player, |player| player.snapshot().eof)?;
            assert!(
                player.snapshot().duration > 0.0,
                "keep-open should retain the loaded file at EOF"
            );
            player.command(&["seek", "0", "absolute+exact"])?;
            player.set_property("pause", "no")?;
            wait_for(&player, |player| {
                let state = player.snapshot();
                !state.eof && !state.paused && state.position < duration * 0.5
            })?;
            // Drop while playing to exercise native render/core shutdown.
            drop(player);
        }
        Ok(())
    }

    /// Requires an installed libmpv and a generated >= 3s local video clip.
    /// Run with FLICK_AUDIO=null FLICK_TEST_VIDEO=/path/clip.mp4 cargo test
    /// playback::tests::real_playback -- --ignored --nocapture
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO"]
    fn real_playback() -> Result<()> {
        let clip = std::env::var("FLICK_TEST_VIDEO")
            .context("Set FLICK_TEST_VIDEO to a generated test clip")?;
        ensure!(PathBuf::from(&clip).is_file(), "Test clip does not exist");
        let player = Player::new()?;
        assert!(player.command(&["flick-invalid-command"]).is_err());
        assert!(player.command(&[]).is_err());
        assert!(player.set_property("pause", "yes\0no").is_err());
        player.load(&clip)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut loaded = false;
        let mut rendered = false;
        loop {
            for event in player.poll_events() {
                match event {
                    PlayerEvent::FileLoaded => loaded = true,
                    PlayerEvent::Error(error) | PlayerEvent::Failed(error) => bail!("{error}"),
                    PlayerEvent::EndFile(_)
                    | PlayerEvent::Advanced(_)
                    | PlayerEvent::OperationCompleted { .. } => {}
                }
            }
            if let Some(frame) = player.render(321, 181)? {
                assert_eq!((frame.width, frame.height), (321, 181));
                assert_eq!(frame.pixels.len(), 321 * 181 * 4);
                assert!(
                    frame
                        .pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|pixel| pixel[3] == 255)
                );
                // A generated test pattern must render actual image content,
                // rather than merely yielding a correctly sized black buffer.
                rendered |= frame
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[..3].iter().any(|channel| *channel > 32));
            }
            let snapshot = player.snapshot();
            if loaded && rendered && snapshot.position > 0.1 {
                assert!(snapshot.duration > 0.5);
                assert!(snapshot.tracks.iter().any(|track| track.kind == "video"));
                break;
            }
            ensure!(Instant::now() < deadline, "Timed out waiting for playback");
            thread::sleep(Duration::from_millis(10));
        }
        player.set_property("pause", "yes")?;
        assert!(player.snapshot().paused);
        player.set_property("volume", "37")?;
        player.set_property("speed", "1.5")?;
        let snapshot = player.snapshot();
        assert!((snapshot.volume - 37.0).abs() < 0.1);
        assert!((snapshot.speed - 1.5).abs() < 0.01);
        player.command(&["seek", "0.5", "absolute+exact"])?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            player.poll_events();
            player.render(320, 180)?;
            if (player.snapshot().position - 0.5).abs() < 0.15 {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "Seek did not reach the requested position"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let missing = format!("{clip}.flick-missing");
        ensure!(
            !PathBuf::from(&missing).exists(),
            "Missing-file fixture unexpectedly exists"
        );
        player.load(&missing)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut reported_error = false;
        let mut ended = false;
        while !reported_error || !ended {
            for event in player.poll_events() {
                match event {
                    PlayerEvent::Failed(_) => reported_error = true,
                    PlayerEvent::EndFile(_) => ended = true,
                    PlayerEvent::Error(_)
                    | PlayerEvent::FileLoaded
                    | PlayerEvent::Advanced(_)
                    | PlayerEvent::OperationCompleted { .. } => {}
                }
            }
            player.render(320, 180)?;
            ensure!(
                Instant::now() < deadline,
                "Missing file did not report a playback error and end event"
            );
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}
