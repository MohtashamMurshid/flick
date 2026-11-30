//! GPU video presentation on X11.
//!
//! X11 has no way to put a window beneath GPUI's drawing: a child window
//! always covers its parent's content, and the X server doesn't blend an ARGB
//! child over its siblings. So on X11 GPUI draws the video itself, as a
//! texture in its own Vulkan frame:
//!
//! - GPUI, patched for Flick (`vendor/gpui/FLICK_PATCH.md`, item 7), makes
//!   RGBA8 textures in the Vulkan context every window shares, in memory
//!   exported as opaque fds, and paints one in given bounds with
//!   `Window::paint_shared_texture`.
//! - The render thread owns an EGL context on its own connection to the X
//!   server. It imports each texture with `GL_EXT_memory_object_fd` and wraps
//!   it in a framebuffer, which libmpv's OpenGL renderer draws each frame
//!   into, as it draws into a window on Wayland (`wayland_video`) and into
//!   IOSurfaces on macOS (`gpu_present`). libmpv gets the X display too, so
//!   VAAPI frames reach OpenGL through EGL's dma-buf import, never copied
//!   back to memory.
//! - Each finished frame goes to the player in place of a software frame,
//!   as a [`Frame`]: the player keeps the newest and repaints, and GPUI
//!   samples the texture where the video goes. Nothing is copied or uploaded
//!   per frame, and libmpv scales on the GPU.
//!
//! OpenGL can import only memory from the same device and driver, so the
//! render thread first compares OpenGL's `GL_DEVICE_UUID_EXT` and
//! `GL_DRIVER_UUID_EXT` with Vulkan's, and imports a small texture as a
//! test. Any failure, here or in GPUI, leaves video in software, as on the
//! other platforms; so does `FLICK_PRESENTATION=software`.
//!
//! The two APIs share no GPU synchronization: Blade can't wait on or signal
//! an external semaphore, and Mesa's software OpenGL (llvmpipe) has no
//! `GL_EXT_semaphore_fd`. Instead the render thread keeps a small ring of
//! textures. It finishes each frame with `glFinish` before handing it on,
//! and draws only into a texture GPUI has stopped reading: one that no
//! [`Frame`], no scene, and no frame still on the GPU holds (see
//! `SharedTexture::in_use`). Vulkan keeps the textures in the `GENERAL`
//! layout, and both APIs use optimal tiling on the same dedicated
//! allocation, the arrangement drivers support for OpenGL–Vulkan interop
//! without semaphores.
//!
//! Textures are a little larger than the video area, rounded up to a
//! multiple of [`TEXTURE_STEP`] pixels, and GPUI paints the part libmpv drew.
//! Growing past them makes new ones at once; shrinking makes smaller ones
//! only after the size has held for [`SHRINK_AFTER`], so resizing a window
//! doesn't make new textures every frame.
//!
//! Picture in picture paints the same textures: its window renders the
//! player's frame view and shares the Vulkan context.

use crate::playback::VideoLayer;
use anyhow::{Context as _, Result, bail, ensure};
use gpui::{DevicePixels, SharedTexture, SharedTextureAllocator, SharedTextureRead, Size, Window};
use libloading::Library;
use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::fd::IntoRawFd as _;
use std::ptr;
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// Texture sides are multiples of this many pixels.
const TEXTURE_STEP: u32 = 256;
/// How long a smaller video area holds before the textures shrink to it.
const SHRINK_AFTER: Duration = Duration::from_secs(1);
/// At most this many textures: the newest frame, one waiting for the
/// interface, one on screen in each window, and one to draw into.
const MAX_TEXTURES: usize = 5;
/// How long the render thread waits for GPUI to finish with a texture
/// before it skips a frame.
const TEXTURE_WAIT: Duration = Duration::from_millis(50);

/// The GPU context the player's window draws with, where the render thread
/// makes the textures it draws video into. Shared with the render thread.
pub struct TextureLayer {
    allocator: SharedTextureAllocator,
}

/// The layer for video on the GPU in `window` when it is an X11 window:
/// None on Wayland, which has a sub-surface instead (see `native_video_ui`),
/// with `FLICK_PRESENTATION=software`, or where GPUI shares no textures.
pub fn layer(window: &Window) -> Option<Arc<VideoLayer>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let x11 = matches!(
        HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()),
        Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_))
    );
    if !x11 {
        return None;
    }
    if matches!(
        std::env::var("FLICK_PRESENTATION").as_deref(),
        Ok("software" | "sw")
    ) {
        tracing::info!("Drawing video in software, as FLICK_PRESENTATION asks");
        return None;
    }
    match window.shared_texture_allocator() {
        Some(allocator) => {
            tracing::debug!(gpu = %allocator.device_name(), "GPUI can share textures on X11");
            Some(Arc::new(VideoLayer::X11(TextureLayer { allocator })))
        }
        None => {
            tracing::info!("GPUI shares no textures on this window; drawing video in software");
            None
        }
    }
}

/// A finished video frame in a shared texture, for the player to paint:
/// libmpv drew its top-left [`Frame::size`] pixels. The texture isn't drawn
/// into again while this or a clone of it lives, nor while a scene or a
/// frame on the GPU that painted it does.
#[derive(Clone, Debug)]
pub struct Frame {
    read: SharedTextureRead,
    size: Size<DevicePixels>,
}

impl Frame {
    pub fn texture(&self) -> &SharedTexture {
        self.read.texture()
    }

    /// Paints the frame in `bounds`, keeping its shape, as the software
    /// path's image does (`ObjectFit::Contain`).
    pub fn paint(&self, bounds: gpui::Bounds<gpui::Pixels>, window: &mut Window) {
        let bounds = gpui::ObjectFit::Contain.get_bounds(bounds, self.size);
        window.paint_shared_texture(bounds, self.texture(), self.size);
    }
}

type EglDisplay = *mut c_void;
type EglConfig = *mut c_void;
type EglContext = *mut c_void;
type EglSurface = *mut c_void;

const EGL_TRUE: u32 = 1;
const EGL_NONE: i32 = 0x3038;
const EGL_DONT_CARE: i32 = -1;
const EGL_BLUE_SIZE: i32 = 0x3022;
const EGL_GREEN_SIZE: i32 = 0x3023;
const EGL_RED_SIZE: i32 = 0x3024;
const EGL_SURFACE_TYPE: i32 = 0x3033;
const EGL_RENDERABLE_TYPE: i32 = 0x3040;
const EGL_EXTENSIONS: i32 = 0x3055;
const EGL_HEIGHT: i32 = 0x3056;
const EGL_WIDTH: i32 = 0x3057;
const EGL_PBUFFER_BIT: i32 = 0x0001;
const EGL_OPENGL_BIT: i32 = 0x0008;
const EGL_OPENGL_ES3_BIT: i32 = 0x0040;
const EGL_OPENGL_ES_API: u32 = 0x30A0;
const EGL_OPENGL_API: u32 = 0x30A2;
/// Also `EGL_CONTEXT_CLIENT_VERSION`, for OpenGL ES.
const EGL_CONTEXT_MAJOR_VERSION: i32 = 0x3098;
const EGL_CONTEXT_MINOR_VERSION: i32 = 0x30FB;
const EGL_CONTEXT_OPENGL_PROFILE_MASK: i32 = 0x30FD;
const EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT: i32 = 0x0001;
const EGL_PLATFORM_X11: u32 = 0x31D5;

const GL_NO_ERROR: u32 = 0;
const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_RGBA8: u32 = 0x8058;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
const GL_VENDOR: u32 = 0x1F00;
const GL_RENDERER: u32 = 0x1F01;
const GL_VERSION: u32 = 0x1F02;
const GL_EXTENSIONS: u32 = 0x1F03;
const GL_NUM_EXTENSIONS: u32 = 0x821D;
const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
// GL_EXT_memory_object and GL_EXT_memory_object_fd.
const GL_TEXTURE_TILING_EXT: u32 = 0x9580;
const GL_DEDICATED_MEMORY_OBJECT_EXT: u32 = 0x9581;
const GL_OPTIMAL_TILING_EXT: i32 = 0x9584;
const GL_HANDLE_TYPE_OPAQUE_FD_EXT: u32 = 0x9586;
const GL_NUM_DEVICE_UUIDS_EXT: u32 = 0x9596;
const GL_DEVICE_UUID_EXT: u32 = 0x9597;
const GL_DRIVER_UUID_EXT: u32 = 0x9598;

/// EGL and Xlib, loaded once at run time, as libmpv is, so building Flick
/// needs neither and a system without them falls back to software.
struct Libraries {
    _egl: Library,
    _x11: Library,
    get_proc_address: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    /// EGL 1.5's; older EGLs only have `eglGetDisplay`.
    get_platform_display:
        Option<unsafe extern "C" fn(u32, *mut c_void, *const isize) -> EglDisplay>,
    get_display: unsafe extern "C" fn(*mut c_void) -> EglDisplay,
    initialize: unsafe extern "C" fn(EglDisplay, *mut i32, *mut i32) -> u32,
    terminate: unsafe extern "C" fn(EglDisplay) -> u32,
    query_string: unsafe extern "C" fn(EglDisplay, i32) -> *const c_char,
    bind_api: unsafe extern "C" fn(u32) -> u32,
    choose_config:
        unsafe extern "C" fn(EglDisplay, *const i32, *mut EglConfig, i32, *mut i32) -> u32,
    create_context:
        unsafe extern "C" fn(EglDisplay, EglConfig, EglContext, *const i32) -> EglContext,
    create_pbuffer_surface: unsafe extern "C" fn(EglDisplay, EglConfig, *const i32) -> EglSurface,
    make_current: unsafe extern "C" fn(EglDisplay, EglSurface, EglSurface, EglContext) -> u32,
    destroy_surface: unsafe extern "C" fn(EglDisplay, EglSurface) -> u32,
    destroy_context: unsafe extern "C" fn(EglDisplay, EglContext) -> u32,
    release_thread: Option<unsafe extern "C" fn() -> u32>,
    get_error: unsafe extern "C" fn() -> i32,
    x_init_threads: Option<unsafe extern "C" fn() -> c_int>,
    x_open_display: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    x_close_display: unsafe extern "C" fn(*mut c_void) -> c_int,
}

impl Libraries {
    fn get() -> Result<&'static Self> {
        static LOADED: OnceLock<std::result::Result<Libraries, String>> = OnceLock::new();
        LOADED
            .get_or_init(|| Self::load().map_err(|error| format!("{error:#}")))
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))
    }

    fn load() -> Result<Self> {
        // SAFETY: the system's EGL and Xlib, whose entry points have these C
        // signatures. Both stay loaded for the process's life.
        unsafe {
            let egl = Library::new("libEGL.so.1").context("EGL (libEGL.so.1) is not installed")?;
            let x11 = Library::new("libX11.so.6").context("Xlib (libX11.so.6) is not installed")?;
            Ok(Self {
                get_proc_address: *egl.get(b"eglGetProcAddress\0")?,
                get_platform_display: egl.get(b"eglGetPlatformDisplay\0").ok().map(|f| *f),
                get_display: *egl.get(b"eglGetDisplay\0")?,
                initialize: *egl.get(b"eglInitialize\0")?,
                terminate: *egl.get(b"eglTerminate\0")?,
                query_string: *egl.get(b"eglQueryString\0")?,
                bind_api: *egl.get(b"eglBindAPI\0")?,
                choose_config: *egl.get(b"eglChooseConfig\0")?,
                create_context: *egl.get(b"eglCreateContext\0")?,
                create_pbuffer_surface: *egl.get(b"eglCreatePbufferSurface\0")?,
                make_current: *egl.get(b"eglMakeCurrent\0")?,
                destroy_surface: *egl.get(b"eglDestroySurface\0")?,
                destroy_context: *egl.get(b"eglDestroyContext\0")?,
                release_thread: egl.get(b"eglReleaseThread\0").ok().map(|f| *f),
                get_error: *egl.get(b"eglGetError\0")?,
                x_init_threads: x11.get(b"XInitThreads\0").ok().map(|f| *f),
                x_open_display: *x11.get(b"XOpenDisplay\0")?,
                x_close_display: *x11.get(b"XCloseDisplay\0")?,
                _egl: egl,
                _x11: x11,
            })
        }
    }

    /// The thread's last EGL error, for messages.
    fn error(&self) -> String {
        // SAFETY: no arguments; reads this thread's EGL state.
        format!("EGL error {:#x}", unsafe { (self.get_error)() })
    }
}

/// libmpv's `get_proc_address`: OpenGL entry points from EGL.
pub extern "C" fn proc_address(_context: *mut c_void, name: *const c_char) -> *mut c_void {
    match Libraries::get() {
        // SAFETY: libmpv passes a NUL-terminated name.
        Ok(libraries) if !name.is_null() => unsafe { (libraries.get_proc_address)(name) },
        _ => ptr::null_mut(),
    }
}

/// The OpenGL entry points the render thread uses itself, from EGL.
struct Gl {
    get_string: unsafe extern "C" fn(u32) -> *const u8,
    get_string_i: unsafe extern "C" fn(u32, u32) -> *const u8,
    get_integer_v: unsafe extern "C" fn(u32, *mut i32),
    get_error: unsafe extern "C" fn() -> u32,
    finish: unsafe extern "C" fn(),
    clear_color: unsafe extern "C" fn(f32, f32, f32, f32),
    clear: unsafe extern "C" fn(u32),
    gen_textures: unsafe extern "C" fn(i32, *mut u32),
    delete_textures: unsafe extern "C" fn(i32, *const u32),
    bind_texture: unsafe extern "C" fn(u32, u32),
    tex_parameter_i: unsafe extern "C" fn(u32, u32, i32),
    gen_framebuffers: unsafe extern "C" fn(i32, *mut u32),
    delete_framebuffers: unsafe extern "C" fn(i32, *const u32),
    bind_framebuffer: unsafe extern "C" fn(u32, u32),
    framebuffer_texture_2d: unsafe extern "C" fn(u32, u32, u32, u32, i32),
    check_framebuffer_status: unsafe extern "C" fn(u32) -> u32,
    // GL_EXT_memory_object and GL_EXT_memory_object_fd.
    get_unsigned_byte_v: unsafe extern "C" fn(u32, *mut u8),
    get_unsigned_byte_i_v: unsafe extern "C" fn(u32, u32, *mut u8),
    create_memory_objects: unsafe extern "C" fn(i32, *mut u32),
    delete_memory_objects: unsafe extern "C" fn(i32, *const u32),
    memory_object_parameter_iv: unsafe extern "C" fn(u32, u32, *const i32),
    import_memory_fd: unsafe extern "C" fn(u32, u64, u32, i32),
    tex_storage_mem_2d: unsafe extern "C" fn(u32, i32, u32, i32, i32, u32, u64),
}

impl Gl {
    /// Loads every entry point. EGL hands out a stub even for functions the
    /// context lacks, so the caller checks the extensions too.
    fn load(libraries: &Libraries) -> Result<Self> {
        /// # Safety
        ///
        /// `T` must be the `extern "C"` function pointer type of `name`.
        unsafe fn get<T: Copy>(libraries: &Libraries, name: &CStr) -> Result<T> {
            // SAFETY: a NUL-terminated name.
            let address = unsafe { (libraries.get_proc_address)(name.as_ptr()) };
            ensure!(
                !address.is_null(),
                "OpenGL has no {}",
                name.to_string_lossy()
            );
            assert_eq!(size_of::<T>(), size_of::<*mut c_void>());
            // SAFETY: a function's address, as the caller's type.
            Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&address) })
        }
        // SAFETY: each name with its signature from the OpenGL registry.
        unsafe {
            Ok(Self {
                get_string: get(libraries, c"glGetString")?,
                get_string_i: get(libraries, c"glGetStringi")?,
                get_integer_v: get(libraries, c"glGetIntegerv")?,
                get_error: get(libraries, c"glGetError")?,
                finish: get(libraries, c"glFinish")?,
                clear_color: get(libraries, c"glClearColor")?,
                clear: get(libraries, c"glClear")?,
                gen_textures: get(libraries, c"glGenTextures")?,
                delete_textures: get(libraries, c"glDeleteTextures")?,
                bind_texture: get(libraries, c"glBindTexture")?,
                tex_parameter_i: get(libraries, c"glTexParameteri")?,
                gen_framebuffers: get(libraries, c"glGenFramebuffers")?,
                delete_framebuffers: get(libraries, c"glDeleteFramebuffers")?,
                bind_framebuffer: get(libraries, c"glBindFramebuffer")?,
                framebuffer_texture_2d: get(libraries, c"glFramebufferTexture2D")?,
                check_framebuffer_status: get(libraries, c"glCheckFramebufferStatus")?,
                get_unsigned_byte_v: get(libraries, c"glGetUnsignedBytevEXT")?,
                get_unsigned_byte_i_v: get(libraries, c"glGetUnsignedBytei_vEXT")?,
                create_memory_objects: get(libraries, c"glCreateMemoryObjectsEXT")?,
                delete_memory_objects: get(libraries, c"glDeleteMemoryObjectsEXT")?,
                memory_object_parameter_iv: get(libraries, c"glMemoryObjectParameterivEXT")?,
                import_memory_fd: get(libraries, c"glImportMemoryFdEXT")?,
                tex_storage_mem_2d: get(libraries, c"glTexStorageMem2DEXT")?,
            })
        }
    }

    /// One of `glGetString`'s strings, or an empty one.
    fn string(&self, name: u32) -> String {
        // SAFETY: a context is current; the string is NUL-terminated and
        // static for the context's life.
        unsafe {
            let value = (self.get_string)(name);
            if value.is_null() {
                String::new()
            } else {
                CStr::from_ptr(value.cast()).to_string_lossy().into_owned()
            }
        }
    }

    /// The context's extensions, listed one by one as OpenGL 3 does, or
    /// from the one string older contexts have.
    fn extensions(&self) -> Vec<String> {
        let mut count = 0;
        // SAFETY: a context is current; the output is valid.
        unsafe { (self.get_integer_v)(GL_NUM_EXTENSIONS, &mut count) };
        self.clear_errors();
        if count <= 0 {
            return self
                .string(GL_EXTENSIONS)
                .split_ascii_whitespace()
                .map(str::to_owned)
                .collect();
        }
        (0..count as u32)
            .filter_map(|index| {
                // SAFETY: an index below GL_NUM_EXTENSIONS.
                let name = unsafe { (self.get_string_i)(GL_EXTENSIONS, index) };
                // SAFETY: a NUL-terminated string OpenGL keeps.
                (!name.is_null()).then(|| {
                    unsafe { CStr::from_ptr(name.cast()) }
                        .to_string_lossy()
                        .into_owned()
                })
            })
            .collect()
    }

    /// OpenGL's devices' UUIDs and its driver's.
    fn uuids(&self) -> (Vec<[u8; 16]>, [u8; 16]) {
        let mut count = 0;
        let mut driver = [0; 16];
        // SAFETY: a context with GL_EXT_memory_object is current; each output
        // holds GL_UUID_SIZE_EXT (16) bytes.
        let devices = unsafe {
            (self.get_integer_v)(GL_NUM_DEVICE_UUIDS_EXT, &mut count);
            (self.get_unsigned_byte_v)(GL_DRIVER_UUID_EXT, driver.as_mut_ptr());
            (0..count.max(1) as u32)
                .map(|index| {
                    let mut device = [0; 16];
                    (self.get_unsigned_byte_i_v)(GL_DEVICE_UUID_EXT, index, device.as_mut_ptr());
                    device
                })
                .collect()
        };
        self.clear_errors();
        (devices, driver)
    }

    /// Fails with what OpenGL reported since the last check, if anything.
    fn check(&self, what: &str) -> Result<()> {
        let mut errors = Vec::new();
        for _ in 0..8 {
            // SAFETY: a context is current.
            match unsafe { (self.get_error)() } {
                GL_NO_ERROR => break,
                error => errors.push(format!("{error:#x}")),
            }
        }
        ensure!(
            errors.is_empty(),
            "OpenGL failed to {what} (error {})",
            errors.join(", ")
        );
        Ok(())
    }

    fn clear_errors(&self) {
        let _ = self.check("");
    }
}

/// A shared texture as OpenGL sees it: the memory object it was imported
/// into, the texture on that memory, and a framebuffer drawing into it.
struct Slot {
    texture: SharedTexture,
    memory: u32,
    gl_texture: u32,
    framebuffer: u32,
}

/// The EGL context and the shared textures the render thread draws each
/// frame into. Made, used, and dropped on the render thread only, after
/// libmpv's renderer is freed.
pub struct Presenter {
    libraries: &'static Libraries,
    gl: Gl,
    /// The render thread's own connection to the X server, for EGL and for
    /// libmpv's VAAPI decoder.
    x_display: *mut c_void,
    display: EglDisplay,
    context: EglContext,
    /// A 1×1 pbuffer, or none where EGL has surfaceless contexts.
    surface: EglSurface,
    allocator: SharedTextureAllocator,
    slots: Vec<Slot>,
    /// The size every texture in `slots` has.
    texture_size: (u32, u32),
    /// The size libmpv draws at, in each texture's top-left corner.
    size: (u32, u32),
    /// The slot drawn into last, not yet handed on.
    drawn: Option<usize>,
    /// A smaller texture size the video area fits, and since when.
    smaller: Option<((u32, u32), Instant)>,
    /// A frame was skipped for want of a free texture, and said so.
    starved: Cell<bool>,
}

impl Presenter {
    /// Makes an OpenGL (or OpenGL ES 3) context on its own connection to
    /// the X server, current on this thread, and checks that it can draw
    /// into `layer`'s textures.
    pub fn new(layer: &TextureLayer) -> Result<Self> {
        let libraries = Libraries::get()?;
        let gl = Gl::load(libraries)?;
        // SAFETY: called before this thread uses Xlib; later libXs do it
        // themselves when the display opens.
        if let Some(init_threads) = libraries.x_init_threads {
            unsafe { init_threads() };
        }
        // SAFETY: opens $DISPLAY, the server GPUI is connected to.
        let x_display = unsafe { (libraries.x_open_display)(ptr::null()) };
        ensure!(!x_display.is_null(), "Could not connect to the X server");
        // SAFETY: a live Xlib display, for the X11 platform.
        let display = unsafe {
            match libraries.get_platform_display {
                Some(get) => get(EGL_PLATFORM_X11, x_display, ptr::null()),
                None => (libraries.get_display)(x_display),
            }
        };
        if display.is_null() {
            // SAFETY: opened above and used by nothing else.
            unsafe { (libraries.x_close_display)(x_display) };
            bail!("EGL has no display for X11");
        }
        let (mut major, mut minor) = (0, 0);
        // SAFETY: a display EGL returned; outputs are valid.
        let started = unsafe { (libraries.initialize)(display, &mut major, &mut minor) };
        if started != EGL_TRUE {
            let error = libraries.error();
            // SAFETY: opened above and used by nothing else.
            unsafe { (libraries.x_close_display)(x_display) };
            bail!("EGL could not start ({error})");
        }
        let mut presenter = Self {
            libraries,
            gl,
            x_display,
            display,
            context: ptr::null_mut(),
            surface: ptr::null_mut(),
            allocator: layer.allocator.clone(),
            slots: Vec::new(),
            texture_size: (0, 0),
            size: (1, 1),
            drawn: None,
            smaller: None,
            starved: Cell::new(false),
        };
        // From here, dropping `presenter` releases what was made.
        let surfaceless = presenter
            .egl_extensions()
            .contains("EGL_KHR_surfaceless_context");
        let (config, context, api) = presenter.make_context(surfaceless)?;
        presenter.context = context;
        if !surfaceless {
            let attributes = [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE];
            // SAFETY: an initialized display and one of its pbuffer configs;
            // the list ends with EGL_NONE.
            presenter.surface =
                unsafe { (libraries.create_pbuffer_surface)(display, config, attributes.as_ptr()) };
            ensure!(
                !presenter.surface.is_null(),
                "Could not make an EGL pbuffer ({})",
                libraries.error()
            );
        }
        // SAFETY: all live, made on this thread; no surface is allowed with
        // EGL_KHR_surfaceless_context.
        let current = unsafe {
            (libraries.make_current)(display, presenter.surface, presenter.surface, context)
        };
        ensure!(
            current == EGL_TRUE,
            "Could not use the EGL context ({})",
            libraries.error()
        );
        presenter.check_sharing()?;
        tracing::info!(
            egl = %format!("{major}.{minor}"),
            api,
            renderer = %presenter.gl.string(GL_RENDERER),
            vulkan = %presenter.allocator.device_name(),
            "Drawing video with EGL into textures shared with GPUI"
        );
        Ok(presenter)
    }

    fn egl_extensions(&self) -> String {
        // SAFETY: an initialized display; the string is NUL-terminated and
        // lives as long as the display.
        unsafe {
            let value = (self.libraries.query_string)(self.display, EGL_EXTENSIONS);
            if value.is_null() {
                String::new()
            } else {
                CStr::from_ptr(value).to_string_lossy().into_owned()
            }
        }
    }

    /// The first context that can be made, from OpenGL 3.2 core down to
    /// OpenGL ES 3, with its config and name. OpenGL ES 2 has no sized
    /// texture storage, which importing needs.
    fn make_context(&self, surfaceless: bool) -> Result<(EglConfig, EglContext, &'static str)> {
        let core = [
            EGL_CONTEXT_MAJOR_VERSION,
            3,
            EGL_CONTEXT_MINOR_VERSION,
            2,
            EGL_CONTEXT_OPENGL_PROFILE_MASK,
            EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
            EGL_NONE,
        ];
        let choices: [(&'static str, u32, i32, &[i32]); 3] = [
            ("OpenGL 3.2 core", EGL_OPENGL_API, EGL_OPENGL_BIT, &core),
            ("OpenGL", EGL_OPENGL_API, EGL_OPENGL_BIT, &[EGL_NONE]),
            (
                "OpenGL ES 3",
                EGL_OPENGL_ES_API,
                EGL_OPENGL_ES3_BIT,
                &[EGL_CONTEXT_MAJOR_VERSION, 3, EGL_NONE],
            ),
        ];
        let libraries = self.libraries;
        for (name, api, renderable, attributes) in choices {
            // SAFETY: binds this thread's API, used for the context below.
            if unsafe { (libraries.bind_api)(api) } != EGL_TRUE {
                continue;
            }
            let Some(config) = self.choose_config(renderable, surfaceless) else {
                continue;
            };
            // SAFETY: an initialized display and one of its configs; the
            // attribute list ends with EGL_NONE.
            let context = unsafe {
                (libraries.create_context)(
                    self.display,
                    config,
                    ptr::null_mut(),
                    attributes.as_ptr(),
                )
            };
            if !context.is_null() {
                return Ok((config, context, name));
            }
        }
        bail!(
            "EGL has no OpenGL or OpenGL ES 3 context for video ({})",
            libraries.error()
        )
    }

    /// An 8-bit RGB config for `renderable` that can make a pbuffer, or,
    /// when no surface is needed, any such config.
    fn choose_config(&self, renderable: i32, surfaceless: bool) -> Option<EglConfig> {
        let surface_types: &[i32] = if surfaceless {
            &[EGL_PBUFFER_BIT, EGL_DONT_CARE]
        } else {
            &[EGL_PBUFFER_BIT]
        };
        surface_types.iter().find_map(|&surface_type| {
            let attributes = [
                EGL_SURFACE_TYPE,
                surface_type,
                EGL_RENDERABLE_TYPE,
                renderable,
                EGL_RED_SIZE,
                8,
                EGL_GREEN_SIZE,
                8,
                EGL_BLUE_SIZE,
                8,
                EGL_NONE,
            ];
            let mut config = ptr::null_mut();
            let mut count = 0;
            // SAFETY: the list ends with EGL_NONE; the output holds one
            // config.
            let chosen = unsafe {
                (self.libraries.choose_config)(
                    self.display,
                    attributes.as_ptr(),
                    &mut config,
                    1,
                    &mut count,
                )
            };
            (chosen == EGL_TRUE && count > 0 && !config.is_null()).then_some(config)
        })
    }

    /// Whether OpenGL can draw into GPUI's textures: it has the extensions,
    /// it is on the same device and driver as Vulkan, and a small texture
    /// imports into a complete framebuffer.
    fn check_sharing(&mut self) -> Result<()> {
        let renderer = self.gl.string(GL_RENDERER);
        let extensions = self.gl.extensions();
        for needed in ["GL_EXT_memory_object", "GL_EXT_memory_object_fd"] {
            ensure!(
                extensions.iter().any(|name| name == needed),
                "OpenGL ({renderer}) can't import Vulkan's memory: it has no {needed}"
            );
        }
        let (devices, driver) = self.gl.uuids();
        let vulkan_device = self.allocator.device_uuid();
        let vulkan_driver = self.allocator.driver_uuid();
        tracing::debug!(
            gl_vendor = %self.gl.string(GL_VENDOR),
            gl_version = %self.gl.string(GL_VERSION),
            gl_devices = ?devices.iter().map(|uuid| hex(uuid)).collect::<Vec<_>>(),
            gl_driver = %hex(&driver),
            vulkan_device = %hex(&vulkan_device),
            vulkan_driver = %hex(&vulkan_driver),
            "OpenGL and Vulkan devices"
        );
        ensure!(
            devices.contains(&vulkan_device),
            "OpenGL ({renderer}) is not on GPUI's Vulkan device ({})",
            self.allocator.device_name()
        );
        ensure!(
            driver == vulkan_driver,
            "OpenGL ({renderer}) and GPUI's Vulkan ({}) are different drivers",
            self.allocator.device_name()
        );
        let slot = self
            .import((64, 64))
            .context("Could not import a test texture from Vulkan")?;
        self.release(slot);
        Ok(())
    }

    /// Makes a texture of `size` in GPUI's context and imports it, cleared
    /// to black.
    fn import(&self, (width, height): (u32, u32)) -> Result<Slot> {
        let texture = self.allocator.allocate(gpui::size(
            DevicePixels(width as i32),
            DevicePixels(height as i32),
        ))?;
        let mut slot = Slot {
            texture,
            memory: 0,
            gl_texture: 0,
            framebuffer: 0,
        };
        match self.attach(&mut slot) {
            Ok(()) => Ok(slot),
            Err(error) => {
                self.release(slot);
                Err(error)
            }
        }
    }

    fn attach(&self, slot: &mut Slot) -> Result<()> {
        let gl = &self.gl;
        let size = slot.texture.size();
        let fd = slot.texture.memory_fd()?;
        self.gl.clear_errors();
        // SAFETY: the context is current on this thread; outputs are valid.
        // OpenGL takes the fd, even if the import then fails (Mesa closes it
        // either way), so it is never closed here.
        unsafe {
            (gl.create_memory_objects)(1, &mut slot.memory);
            if slot.texture.dedicated() {
                let dedicated = 1;
                (gl.memory_object_parameter_iv)(
                    slot.memory,
                    GL_DEDICATED_MEMORY_OBJECT_EXT,
                    &dedicated,
                );
            }
            (gl.import_memory_fd)(
                slot.memory,
                slot.texture.allocation_size(),
                GL_HANDLE_TYPE_OPAQUE_FD_EXT,
                fd.into_raw_fd(),
            );
        }
        gl.check("import a texture's memory")?;
        // SAFETY: as above; the storage matches Vulkan's image: one level of
        // RGBA8 at the same size, with optimal tiling, at offset 0.
        unsafe {
            (gl.gen_textures)(1, &mut slot.gl_texture);
            (gl.bind_texture)(GL_TEXTURE_2D, slot.gl_texture);
            (gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_TILING_EXT, GL_OPTIMAL_TILING_EXT);
            (gl.tex_storage_mem_2d)(
                GL_TEXTURE_2D,
                1,
                GL_RGBA8,
                size.width.0,
                size.height.0,
                slot.memory,
                0,
            );
            (gl.bind_texture)(GL_TEXTURE_2D, 0);
        }
        gl.check("put a texture on imported memory")?;
        // SAFETY: as above.
        let status = unsafe {
            (gl.gen_framebuffers)(1, &mut slot.framebuffer);
            (gl.bind_framebuffer)(GL_FRAMEBUFFER, slot.framebuffer);
            (gl.framebuffer_texture_2d)(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                slot.gl_texture,
                0,
            );
            let status = (gl.check_framebuffer_status)(GL_FRAMEBUFFER);
            if status == GL_FRAMEBUFFER_COMPLETE {
                // Black until libmpv draws, never what the memory held.
                (gl.clear_color)(0., 0., 0., 1.);
                (gl.clear)(GL_COLOR_BUFFER_BIT);
                (gl.finish)();
            }
            (gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            status
        };
        ensure!(
            status == GL_FRAMEBUFFER_COMPLETE,
            "OpenGL can't draw into an imported texture (framebuffer status {status:#x})"
        );
        gl.check("draw into an imported texture")
    }

    /// Deletes OpenGL's objects for `slot`; GPUI frees the texture once
    /// nothing paints it.
    fn release(&self, slot: Slot) {
        let gl = &self.gl;
        // SAFETY: the context is current on this thread; zero names are
        // ignored.
        unsafe {
            (gl.delete_framebuffers)(1, &slot.framebuffer);
            (gl.delete_textures)(1, &slot.gl_texture);
            (gl.delete_memory_objects)(1, &slot.memory);
        }
        gl.clear_errors();
    }

    /// The Xlib display, for libmpv's VAAPI decoder.
    pub fn x_display(&self) -> *mut c_void {
        self.x_display
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The framebuffer to draw the next frame into at `size`: a texture's
    /// that GPUI no longer reads. None when every texture is still read
    /// after a short wait; then libmpv's frame is skipped.
    pub fn begin(&mut self, size: (u32, u32)) -> Result<Option<u32>> {
        ensure!(
            size.0 > 0 && size.1 > 0,
            "A video texture can't be {}×{}",
            size.0,
            size.1
        );
        self.fit(size)?;
        // A skipped frame counts as drawn at this size, so a resize doesn't
        // retry at once; the next frame draws at it.
        self.size = size;
        let Some(index) = self.free_slot()? else {
            if !self.starved.replace(true) {
                tracing::warn!(
                    textures = self.slots.len(),
                    "Every video texture is still being painted; skipping video frames"
                );
            }
            return Ok(None);
        };
        self.drawn = Some(index);
        Ok(Some(self.slots[index].framebuffer))
    }

    /// Makes textures for a video area of `size`: larger ones at once, and
    /// smaller ones once it has stayed smaller for [`SHRINK_AFTER`].
    fn fit(&mut self, size: (u32, u32)) -> Result<()> {
        let wanted = texture_size(size)?;
        let grow = size.0 > self.texture_size.0 || size.1 > self.texture_size.1;
        if !grow && wanted == self.texture_size {
            self.smaller = None;
            return Ok(());
        }
        if !grow {
            let since = match self.smaller {
                Some((smaller, since)) if smaller == wanted => since,
                _ => {
                    self.smaller = Some((wanted, Instant::now()));
                    return Ok(());
                }
            };
            if since.elapsed() < SHRINK_AFTER {
                return Ok(());
            }
        }
        tracing::debug!(
            from = ?self.texture_size,
            to = ?wanted,
            "Making new video textures"
        );
        self.smaller = None;
        self.drawn = None;
        for slot in std::mem::take(&mut self.slots) {
            self.release(slot);
        }
        self.texture_size = wanted;
        Ok(())
    }

    /// A texture GPUI has stopped reading, made if there are fewer than
    /// [`MAX_TEXTURES`]; otherwise waits up to [`TEXTURE_WAIT`] for one.
    fn free_slot(&mut self) -> Result<Option<usize>> {
        let deadline = Instant::now() + TEXTURE_WAIT;
        loop {
            if let Some(index) = self.slots.iter().position(|slot| !slot.texture.in_use()) {
                self.starved.set(false);
                return Ok(Some(index));
            }
            if self.slots.len() < MAX_TEXTURES {
                match self.import(self.texture_size) {
                    Ok(slot) => {
                        self.slots.push(slot);
                        return Ok(Some(self.slots.len() - 1));
                    }
                    // With a texture to come back to, wait for it instead.
                    Err(error) if !self.slots.is_empty() => {
                        tracing::warn!(
                            error = format!("{error:#}"),
                            "Could not make another video texture"
                        );
                    }
                    Err(error) => return Err(error),
                }
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Finishes the frame just drawn, so GPUI never samples it half done.
    pub fn finish(&self) {
        // SAFETY: the context is current on this thread.
        unsafe { (self.gl.finish)() };
    }

    /// The frame just drawn, for the player to paint.
    pub fn present(&mut self) -> Option<Frame> {
        let slot = self.slots.get(self.drawn.take()?)?;
        Some(Frame {
            read: slot.texture.read(),
            size: gpui::size(
                DevicePixels(self.size.0 as i32),
                DevicePixels(self.size.1 as i32),
            ),
        })
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        let libraries = self.libraries;
        // SAFETY: each was made on this thread and is used by nothing else
        // now; the context is current until it is released here, and the X
        // display closes after EGL is done with it.
        unsafe {
            if !self.context.is_null() {
                for slot in std::mem::take(&mut self.slots) {
                    self.release(slot);
                }
            }
            (libraries.make_current)(
                self.display,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            if !self.surface.is_null() {
                (libraries.destroy_surface)(self.display, self.surface);
            }
            if !self.context.is_null() {
                (libraries.destroy_context)(self.display, self.context);
            }
            (libraries.terminate)(self.display);
            if let Some(release_thread) = libraries.release_thread {
                release_thread();
            }
            (libraries.x_close_display)(self.x_display);
        }
    }
}

/// The size of the textures for a video area of `size`: each side rounded
/// up to a multiple of [`TEXTURE_STEP`].
fn texture_size((width, height): (u32, u32)) -> Result<(u32, u32)> {
    let round = |side: u32| {
        side.checked_next_multiple_of(TEXTURE_STEP)
            .filter(|&side| side <= 16384)
            .with_context(|| format!("A video texture can't be {width}×{height}"))
    };
    Ok((round(width.max(1))?, round(height.max(1))?))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textures_round_up_to_whole_steps() {
        assert_eq!(texture_size((1, 1)).unwrap(), (256, 256));
        assert_eq!(texture_size((256, 257)).unwrap(), (256, 512));
        assert_eq!(texture_size((1920, 1080)).unwrap(), (2048, 1280));
        assert_eq!(texture_size((16384, 16384)).unwrap(), (16384, 16384));
        assert!(texture_size((16385, 1)).is_err());
        assert!(texture_size((u32::MAX, 1)).is_err());
    }

    #[test]
    fn shared_handles_cross_threads() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<TextureLayer>();
        send_sync::<Frame>();
        send_sync::<VideoLayer>();
    }

    #[test]
    fn hex_spells_uuids() {
        assert_eq!(hex(&[0, 0x0f, 0xa0, 0xff]), "000fa0ff");
    }
}
