//! GPU video presentation on Wayland.
//!
//! libmpv's OpenGL renderer draws each frame through EGL into a
//! `wl_egl_window` on the video's own Wayland surface, a sub-surface of
//! GPUI's window surface placed below it. GPUI draws only the interface,
//! over the video: Flick's Linux windows are transparent, GPUI clears them
//! to transparent black, and the player paints nothing opaque over the
//! video area while the picture is on the sub-surface, so the video shows
//! through there. Hardware-decoded frames stay on the GPU: VAAPI surfaces
//! reach the OpenGL renderer through EGL's dma-buf import, with no copy back
//! to memory, no software scaling, no per-frame image upload, and no GPUI
//! repaint for each video frame. The sub-surface is desynchronized, so the
//! compositor shows each video frame on its own commit, without waiting for
//! one of GPUI's.
//!
//! GPUI's raw window handle gives the display and the window's surface;
//! Flick binds `wl_subcompositor` and `wp_viewporter` itself, through its
//! own registry and event queue on GPUI's connection, so GPUI needs no
//! patch for this. The viewport maps the frame, drawn at the video area's
//! physical size, onto the area in the window's logical coordinates, at any
//! scale, fractional ones included.
//!
//! The render thread owns the EGL context and surface and commits each
//! frame with `eglSwapBuffers`. The main thread owns the sub-surface role:
//! it moves the video between the player and picture in picture, positions
//! it (a position takes effect with GPUI's next commit of the window, in
//! step with the interface), hides it by removing the role, and sizes the
//! video. Both threads commit the video surface, so a lock keeps their
//! commits apart.
//!
//! X11 has no way to put a window under GPUI's own drawing, so there GPUI
//! paints the video from textures it shares with OpenGL (see `x11_video`).
//! Any compositor or driver this can't start on keeps the software
//! renderer; the shared textures are not tried on Wayland.

use anyhow::{Context, Result, bail, ensure};
use libloading::Library;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::mem::ManuallyDrop;
use std::ptr::{self, NonNull};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_subcompositor::WlSubcompositor;
use wayland_client::protocol::wl_subsurface::WlSubsurface;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

/// The dispatcher for Flick's own queue on GPUI's connection. Nothing on it
/// sends an event Flick needs.
struct Events;

impl Dispatch<WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Events: WlCompositor);
delegate_noop!(Events: WlSubcompositor);
delegate_noop!(Events: WlSubsurface);
delegate_noop!(Events: WlRegion);
delegate_noop!(Events: WpViewporter);
delegate_noop!(Events: WpViewport);
// The video surface's enter, leave, and preferred-scale events: the
// viewport makes its buffer's scale irrelevant.
delegate_noop!(Events: ignore WlSurface);

/// The video's own surface, shared by the main thread, which sizes it, and
/// the render thread, which draws into it.
pub struct SharedSurface {
    /// Flick's handle on GPUI's connection. Never dropped: GPUI may close
    /// the connection first when the app ends, and dropping this handle
    /// touches it.
    connection: ManuallyDrop<Connection>,
    surface: WlSurface,
    viewport: WpViewport,
    /// Held for each commit of `surface`: the render thread's, inside
    /// `eglSwapBuffers`, and the main thread's when it resizes or maps it.
    commits: Mutex<()>,
}

impl SharedSurface {
    fn lock(&self) -> MutexGuard<'_, ()> {
        self.commits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// GPUI's `wl_display`, for EGL and for libmpv's VAAPI decoder.
    pub fn display(&self) -> *mut c_void {
        self.connection.backend().display_ptr().cast()
    }

    fn surface(&self) -> *mut c_void {
        self.surface.id().as_ptr().cast()
    }

    fn flush(&self) {
        // GPUI's event loop flushes too; a full socket only delays this.
        let _ = self.connection.flush();
    }
}

/// The video's sub-surface role in whichever window shows the video. Main
/// thread only.
pub struct VideoSubsurface {
    shared: Arc<SharedSurface>,
    queue: RefCell<EventQueue<Events>>,
    qh: QueueHandle<Events>,
    compositor: WlCompositor,
    subcompositor: WlSubcompositor,
    /// GPUI's surface for the window the video is in.
    parent: RefCell<Option<WlSurface>>,
    /// The role while the video is shown.
    role: RefCell<Option<WlSubsurface>>,
    /// Where the video goes in the parent, in its logical coordinates.
    wanted: Cell<Option<(i32, i32)>>,
    /// The position given to `role`.
    position: Cell<Option<(i32, i32)>>,
    /// The size given to the viewport.
    size: Cell<Option<(i32, i32)>>,
    visible: Cell<bool>,
}

/// Makes the video's surface beneath `window`, GPUI's `wl_surface` for a
/// window on `display`, GPUI's `wl_display`. Hidden until
/// [`VideoSubsurface::set_visible`].
pub fn connect(
    display: NonNull<c_void>,
    window: NonNull<c_void>,
) -> Result<(Arc<SharedSurface>, VideoSubsurface)> {
    // SAFETY: GPUI's display outlives every window and is never closed
    // while the app runs. A foreign backend never closes it, and this one
    // is never dropped (see `SharedSurface::connection`).
    let backend = unsafe { Backend::from_foreign_display(display.as_ptr().cast()) };
    let connection = Connection::from_backend(backend);
    let (globals, queue) = registry_queue_init::<Events>(&connection)
        .context("Could not list the Wayland compositor's interfaces")?;
    let qh = queue.handle();
    let compositor: WlCompositor = globals
        .bind(&qh, 1..=4, ())
        .context("The compositor has no wl_compositor")?;
    let subcompositor: WlSubcompositor = globals
        .bind(&qh, 1..=1, ())
        .context("The compositor has no sub-surfaces (wl_subcompositor)")?;
    let viewporter: WpViewporter = globals
        .bind(&qh, 1..=1, ())
        .context("The compositor can't scale surfaces (wp_viewporter)")?;
    let surface = compositor.create_surface(&qh, ());
    let viewport = viewporter.get_viewport(&surface, &qh, ());
    viewporter.destroy();
    // The pointer always goes to GPUI's surface above, never the video.
    let region = compositor.create_region(&qh, ());
    surface.set_input_region(Some(&region));
    region.destroy();
    surface.commit();
    let shared = Arc::new(SharedSurface {
        connection: ManuallyDrop::new(connection),
        surface,
        viewport,
        commits: Mutex::new(()),
    });
    let video = VideoSubsurface {
        shared: shared.clone(),
        queue: RefCell::new(queue),
        qh,
        compositor,
        subcompositor,
        parent: RefCell::new(None),
        role: RefCell::new(None),
        wanted: Cell::new(None),
        position: Cell::new(None),
        size: Cell::new(None),
        visible: Cell::new(false),
    };
    video.attach(window)?;
    Ok((shared, video))
}

impl VideoSubsurface {
    /// Moves the video beneath `window`, GPUI's `wl_surface` for another
    /// (or the same) window.
    pub fn attach(&self, window: NonNull<c_void>) -> Result<()> {
        // SAFETY: GPUI's raw handle for a live window: its surface's proxy.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), window.as_ptr().cast()) }
            .context("The window's handle is not a Wayland surface")?;
        let same = self
            .parent
            .borrow()
            .as_ref()
            .is_some_and(|parent| parent.id() == id && parent.is_alive());
        if same {
            return Ok(());
        }
        let parent =
            WlSurface::from_id(&self.shared.connection, id).context("The window has closed")?;
        self.unmap();
        *self.parent.borrow_mut() = Some(parent);
        if self.visible.get() {
            self.map();
        }
        self.shared.flush();
        Ok(())
    }

    /// Places the video at `left`, `top`, `width`, `height`, in logical
    /// pixels from the window surface's top-left corner.
    pub fn place(&self, left: f64, top: f64, width: f64, height: f64) {
        self.drain();
        let Some((origin, size)) = covering(left, top, width, height) else {
            return;
        };
        if self.size.get() != Some(size) {
            // The video is opaque, so the compositor needn't draw what's
            // behind it.
            let region = self.compositor.create_region(&self.qh, ());
            region.add(0, 0, size.0, size.1);
            {
                let _commit = self.shared.lock();
                self.shared.viewport.set_destination(size.0, size.1);
                self.shared.surface.set_opaque_region(Some(&region));
                self.shared.surface.commit();
            }
            region.destroy();
            self.size.set(Some(size));
        }
        self.wanted.set(Some(origin));
        self.position_role();
        self.shared.flush();
    }

    pub fn set_visible(&self, visible: bool) {
        if self.visible.replace(visible) == visible {
            return;
        }
        if visible {
            self.map();
        } else {
            self.unmap();
        }
        self.shared.flush();
    }

    /// Gives the video the sub-surface role in the parent, below it,
    /// showing the last frame drawn.
    fn map(&self) {
        if self.role.borrow().is_some() {
            return;
        }
        let parent = self.parent.borrow();
        let Some(parent) = parent.as_ref().filter(|parent| parent.is_alive()) else {
            return;
        };
        let role = self
            .subcompositor
            .get_subsurface(&self.shared.surface, parent, &self.qh, ());
        role.place_below(parent);
        // Frames are shown as they're committed, not with GPUI's commits.
        role.set_desync();
        *self.role.borrow_mut() = Some(role);
        self.position.set(None);
        self.position_role();
        // The parent's next commit maps the video with its position and
        // stacking. Committing the video too covers compositors that map a
        // desynchronized sub-surface only on its own commit.
        let _commit = self.shared.lock();
        self.shared.surface.commit();
    }

    /// Takes the role away, which hides the video at once.
    fn unmap(&self) {
        if let Some(role) = self.role.borrow_mut().take() {
            role.destroy();
        }
        self.position.set(None);
    }

    fn position_role(&self) {
        let (Some(role), Some(origin)) = (self.role.borrow().clone(), self.wanted.get()) else {
            return;
        };
        if self.position.get() != Some(origin) {
            role.set_position(origin.0, origin.1);
            self.position.set(Some(origin));
        }
    }

    /// Handles the video surface's events already read from the socket,
    /// so they don't pile up. GPUI's event loop does the reading.
    fn drain(&self) {
        if let Err(error) = self.queue.borrow_mut().dispatch_pending(&mut Events) {
            tracing::debug!(%error, "Could not handle the video surface's events");
        }
    }
}

/// The whole-pixel rectangle covering `left`, `top`, `width`, `height`, as
/// an origin and a size, so a fractional edge leaves no transparent seam.
/// None when it is empty or out of range.
fn covering(left: f64, top: f64, width: f64, height: f64) -> Option<((i32, i32), (i32, i32))> {
    let whole = |value: f64| {
        (value.is_finite() && value >= f64::from(i32::MIN) && value <= f64::from(i32::MAX))
            .then_some(value as i32)
    };
    let x = whole(left.floor())?;
    let y = whole(top.floor())?;
    let width = whole((left + width).ceil())?.checked_sub(x)?;
    let height = whole((top + height).ceil())?.checked_sub(y)?;
    (width > 0 && height > 0).then_some(((x, y), (width, height)))
}

type EglDisplay = *mut c_void;
type EglConfig = *mut c_void;
type EglContext = *mut c_void;
type EglSurface = *mut c_void;

const EGL_TRUE: u32 = 1;
const EGL_NONE: i32 = 0x3038;
const EGL_ALPHA_SIZE: i32 = 0x3021;
const EGL_BLUE_SIZE: i32 = 0x3022;
const EGL_GREEN_SIZE: i32 = 0x3023;
const EGL_RED_SIZE: i32 = 0x3024;
const EGL_SURFACE_TYPE: i32 = 0x3033;
const EGL_RENDERABLE_TYPE: i32 = 0x3040;
const EGL_WINDOW_BIT: i32 = 0x0004;
const EGL_OPENGL_ES2_BIT: i32 = 0x0004;
const EGL_OPENGL_BIT: i32 = 0x0008;
const EGL_OPENGL_ES3_BIT: i32 = 0x0040;
const EGL_OPENGL_ES_API: u32 = 0x30A0;
const EGL_OPENGL_API: u32 = 0x30A2;
/// Also `EGL_CONTEXT_CLIENT_VERSION`, for OpenGL ES.
const EGL_CONTEXT_MAJOR_VERSION: i32 = 0x3098;
const EGL_CONTEXT_MINOR_VERSION: i32 = 0x30FB;
const EGL_CONTEXT_OPENGL_PROFILE_MASK: i32 = 0x30FD;
const EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT: i32 = 0x0001;
const EGL_PLATFORM_WAYLAND: u32 = 0x31D8;

/// EGL and `libwayland-egl`, loaded once at run time, as libmpv is, so
/// building Flick needs neither and a system without them falls back to
/// software.
struct Libraries {
    _egl: Library,
    _wayland: Library,
    get_proc_address: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    /// EGL 1.5's; older EGLs only have `eglGetDisplay`.
    get_platform_display:
        Option<unsafe extern "C" fn(u32, *mut c_void, *const isize) -> EglDisplay>,
    get_display: unsafe extern "C" fn(*mut c_void) -> EglDisplay,
    initialize: unsafe extern "C" fn(EglDisplay, *mut i32, *mut i32) -> u32,
    bind_api: unsafe extern "C" fn(u32) -> u32,
    choose_config:
        unsafe extern "C" fn(EglDisplay, *const i32, *mut EglConfig, i32, *mut i32) -> u32,
    get_config_attrib: unsafe extern "C" fn(EglDisplay, EglConfig, i32, *mut i32) -> u32,
    create_context:
        unsafe extern "C" fn(EglDisplay, EglConfig, EglContext, *const i32) -> EglContext,
    create_window_surface:
        unsafe extern "C" fn(EglDisplay, EglConfig, *mut c_void, *const i32) -> EglSurface,
    make_current: unsafe extern "C" fn(EglDisplay, EglSurface, EglSurface, EglContext) -> u32,
    swap_interval: unsafe extern "C" fn(EglDisplay, i32) -> u32,
    swap_buffers: unsafe extern "C" fn(EglDisplay, EglSurface) -> u32,
    destroy_surface: unsafe extern "C" fn(EglDisplay, EglSurface) -> u32,
    destroy_context: unsafe extern "C" fn(EglDisplay, EglContext) -> u32,
    get_error: unsafe extern "C" fn() -> i32,
    window_create: unsafe extern "C" fn(*mut c_void, c_int, c_int) -> *mut c_void,
    window_resize: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, c_int),
    window_destroy: unsafe extern "C" fn(*mut c_void),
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
        // SAFETY: the system's EGL and libwayland-egl, whose entry points
        // have these C signatures. Both stay loaded for the process's life.
        unsafe {
            let egl = Library::new("libEGL.so.1").context("EGL (libEGL.so.1) is not installed")?;
            let wayland = Library::new("libwayland-egl.so.1")
                .context("libwayland-egl.so.1 is not installed")?;
            Ok(Self {
                get_proc_address: *egl.get(b"eglGetProcAddress\0")?,
                get_platform_display: egl.get(b"eglGetPlatformDisplay\0").ok().map(|f| *f),
                get_display: *egl.get(b"eglGetDisplay\0")?,
                initialize: *egl.get(b"eglInitialize\0")?,
                bind_api: *egl.get(b"eglBindAPI\0")?,
                choose_config: *egl.get(b"eglChooseConfig\0")?,
                get_config_attrib: *egl.get(b"eglGetConfigAttrib\0")?,
                create_context: *egl.get(b"eglCreateContext\0")?,
                create_window_surface: *egl.get(b"eglCreateWindowSurface\0")?,
                make_current: *egl.get(b"eglMakeCurrent\0")?,
                swap_interval: *egl.get(b"eglSwapInterval\0")?,
                swap_buffers: *egl.get(b"eglSwapBuffers\0")?,
                destroy_surface: *egl.get(b"eglDestroySurface\0")?,
                destroy_context: *egl.get(b"eglDestroyContext\0")?,
                get_error: *egl.get(b"eglGetError\0")?,
                window_create: *wayland.get(b"wl_egl_window_create\0")?,
                window_resize: *wayland.get(b"wl_egl_window_resize\0")?,
                window_destroy: *wayland.get(b"wl_egl_window_destroy\0")?,
                _egl: egl,
                _wayland: wayland,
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

/// The EGL context and the window surface the render thread draws each
/// frame into. Made, used, and dropped on the render thread only, after
/// libmpv's renderer is freed.
pub struct Presenter {
    libraries: &'static Libraries,
    display: EglDisplay,
    context: EglContext,
    surface: EglSurface,
    window: *mut c_void,
    size: (u32, u32),
    /// A swap has failed and said so; later failures stay quiet.
    failed: Cell<bool>,
}

impl Presenter {
    /// Makes an OpenGL (or OpenGL ES) context drawing into `layer`'s
    /// surface, current on this thread.
    pub fn new(layer: &SharedSurface) -> Result<Self> {
        let libraries = Libraries::get()?;
        // SAFETY: GPUI's live wl_display, for the Wayland platform.
        let display = unsafe {
            match libraries.get_platform_display {
                Some(get) => get(EGL_PLATFORM_WAYLAND, layer.display(), ptr::null()),
                None => (libraries.get_display)(layer.display()),
            }
        };
        ensure!(!display.is_null(), "EGL has no display for Wayland");
        let (mut major, mut minor) = (0, 0);
        // SAFETY: a display EGL returned; outputs are valid.
        let started = unsafe { (libraries.initialize)(display, &mut major, &mut minor) };
        ensure!(
            started == EGL_TRUE,
            "EGL could not start ({})",
            libraries.error()
        );
        let mut presenter = Self {
            libraries,
            display,
            context: ptr::null_mut(),
            surface: ptr::null_mut(),
            window: ptr::null_mut(),
            size: (1, 1),
            failed: Cell::new(false),
        };
        // From here, dropping `presenter` releases what was made.
        let (config, context, api) = presenter.make_context()?;
        presenter.context = context;
        // SAFETY: the video's live wl_surface; a size of at least 1×1.
        presenter.window = unsafe { (libraries.window_create)(layer.surface(), 1, 1) };
        ensure!(
            !presenter.window.is_null(),
            "Could not make an EGL window on the video surface"
        );
        // SAFETY: the display, config, and native window are live.
        presenter.surface = unsafe {
            (libraries.create_window_surface)(display, config, presenter.window, ptr::null())
        };
        ensure!(
            !presenter.surface.is_null(),
            "Could not make the EGL video surface ({})",
            libraries.error()
        );
        // SAFETY: all live, made on this thread.
        let current = unsafe {
            (libraries.make_current)(display, presenter.surface, presenter.surface, context)
        };
        ensure!(
            current == EGL_TRUE,
            "Could not use the EGL context ({})",
            libraries.error()
        );
        // libmpv paces frames itself. A swap that waited for the
        // compositor's frame callback would block for as long as the window
        // is hidden or minimized, and with it the render thread.
        // SAFETY: the display is initialized and the context is current.
        unsafe { (libraries.swap_interval)(display, 0) };
        tracing::info!(egl = %format!("{major}.{minor}"), api, "Drawing video with EGL");
        Ok(presenter)
    }

    /// The first context that can be made, from OpenGL 3.2 core down to
    /// OpenGL ES 2, as mpv's own Wayland output tries them, with its
    /// config and name.
    fn make_context(&self) -> Result<(EglConfig, EglContext, &'static str)> {
        let core = [
            EGL_CONTEXT_MAJOR_VERSION,
            3,
            EGL_CONTEXT_MINOR_VERSION,
            2,
            EGL_CONTEXT_OPENGL_PROFILE_MASK,
            EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
            EGL_NONE,
        ];
        let choices: [(&'static str, u32, i32, &[i32]); 4] = [
            ("OpenGL 3.2 core", EGL_OPENGL_API, EGL_OPENGL_BIT, &core),
            ("OpenGL", EGL_OPENGL_API, EGL_OPENGL_BIT, &[EGL_NONE]),
            (
                "OpenGL ES 3",
                EGL_OPENGL_ES_API,
                EGL_OPENGL_ES3_BIT,
                &[EGL_CONTEXT_MAJOR_VERSION, 3, EGL_NONE],
            ),
            (
                "OpenGL ES 2",
                EGL_OPENGL_ES_API,
                EGL_OPENGL_ES2_BIT,
                &[EGL_CONTEXT_MAJOR_VERSION, 2, EGL_NONE],
            ),
        ];
        let libraries = self.libraries;
        for (name, api, renderable, attributes) in choices {
            // SAFETY: binds this thread's API, used for the context below.
            if unsafe { (libraries.bind_api)(api) } != EGL_TRUE {
                continue;
            }
            let Some(config) = self.choose_config(renderable) else {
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
            "EGL has no OpenGL or OpenGL ES context for video ({})",
            self.libraries.error()
        )
    }

    /// A window config for `renderable`, 8-bit RGB without alpha by
    /// preference, which the compositor shows without blending.
    fn choose_config(&self, renderable: i32) -> Option<EglConfig> {
        let attributes = [
            EGL_SURFACE_TYPE,
            EGL_WINDOW_BIT,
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
        let mut configs = [ptr::null_mut(); 64];
        let mut count = 0;
        // SAFETY: the list ends with EGL_NONE; the output holds 64 configs.
        let chosen = unsafe {
            (self.libraries.choose_config)(
                self.display,
                attributes.as_ptr(),
                configs.as_mut_ptr(),
                configs.len() as i32,
                &mut count,
            )
        };
        let configs = configs.get(..usize::try_from(count).ok()?)?;
        if chosen != EGL_TRUE || configs.is_empty() {
            return None;
        }
        let attribute = |config: EglConfig, name: i32| {
            let mut value = -1;
            // SAFETY: one of the display's configs; the output is valid.
            unsafe { (self.libraries.get_config_attrib)(self.display, config, name, &mut value) };
            value
        };
        let eight_bit = |config: EglConfig| {
            [EGL_RED_SIZE, EGL_GREEN_SIZE, EGL_BLUE_SIZE]
                .into_iter()
                .all(|name| attribute(config, name) == 8)
        };
        // EGL sorts deeper colors first, such as 10-bit RGB.
        configs
            .iter()
            .copied()
            .find(|&config| eight_bit(config) && attribute(config, EGL_ALPHA_SIZE) == 0)
            .or_else(|| configs.iter().copied().find(|&config| eight_bit(config)))
            .or(configs.first().copied())
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The framebuffer to draw the next frame into at `size`: the window's
    /// own, resized when the size changes.
    pub fn begin(&mut self, size: (u32, u32)) -> Result<u32> {
        if size != self.size {
            let (Ok(width), Ok(height)) = (c_int::try_from(size.0), c_int::try_from(size.1)) else {
                bail!("The video surface can't be {}×{}", size.0, size.1);
            };
            ensure!(width > 0 && height > 0, "A video surface needs a size");
            // SAFETY: the EGL window is live; EGL draws at the new size
            // from the next frame on.
            unsafe { (self.libraries.window_resize)(self.window, width, height, 0, 0) };
            self.size = size;
        }
        Ok(0)
    }

    /// Nothing to do: `eglSwapBuffers` submits the drawing.
    pub fn finish(&self) {}

    /// Commits the frame last drawn to the video surface.
    pub fn present(&self, layer: &SharedSurface) {
        let _commit = layer.lock();
        // SAFETY: the context is current on this thread and the surface is
        // its draw surface.
        let swapped = unsafe { (self.libraries.swap_buffers)(self.display, self.surface) };
        if swapped != EGL_TRUE && !self.failed.replace(true) {
            tracing::warn!(error = %self.libraries.error(), "Could not present a video frame");
        }
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        let libraries = self.libraries;
        // SAFETY: each was made on this thread and is used by nothing else
        // now; the EGL surface goes before the window it draws into.
        unsafe {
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
            if !self.window.is_null() {
                (libraries.window_destroy)(self.window);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::covering;

    #[test]
    fn covering_rounds_outward_so_no_seam_shows() {
        assert_eq!(covering(0., 0., 1280., 720.), Some(((0, 0), (1280, 720))));
        assert_eq!(
            covering(10.5, 20.25, 100.25, 50.5),
            Some(((10, 20), (101, 51)))
        );
        assert_eq!(covering(-0.5, -0.5, 1., 1.), Some(((-1, -1), (2, 2))));
    }

    #[test]
    fn covering_refuses_empty_and_unrepresentable_areas() {
        assert_eq!(covering(0., 0., 0., 10.), None);
        assert_eq!(covering(0., 0., 10., -1.), None);
        assert_eq!(covering(f64::NAN, 0., 10., 10.), None);
        assert_eq!(covering(0., 0., f64::INFINITY, 10.), None);
        assert_eq!(covering(f64::from(i32::MAX), 0., 10., 10.), None);
    }
}
