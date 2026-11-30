//! GPU video presentation on Windows.
//!
//! GPUI draws each window through DirectComposition. Its visual tree sits
//! above the window's child windows (`CreateTargetForHwnd(hwnd, true)`), in
//! a premultiplied-alpha swap chain cleared to transparent every frame. So a
//! child window shows through wherever the player paints nothing, as the
//! layer beneath GPUI's view does on macOS (see `gpu_present`).
//!
//! The video is such a child window. libmpv draws into it itself with its
//! Direct3D 11 output (`vo=gpu-next`, `gpu-api=d3d11`), and `hwdec=d3d11va`
//! keeps decoded frames on the GPU from the decoder to the screen, as VLC's
//! Direct3D 11 output does. No frame reaches GPUI: a playing video costs no
//! image upload and no interface repaint. libmpv makes its own window inside
//! this one, on its own thread, and resizes its swap chain to fit.
//!
//! This window is disabled. Windows skips a disabled window, and everything
//! inside it, when it looks for the window under the pointer, so clicks and
//! pointer moves over the video reach GPUI's window beneath, and neither this
//! window nor libmpv's can take focus. GPUI keeps the keyboard.
//!
//! libmpv can't draw through its render API and into a window at once, so
//! for the playing video this replaces the software renderer (see
//! [`Player::render_in_background`](crate::playback::Player::render_in_background));
//! posters and previews keep theirs. Picture in picture moves this window
//! into its own with `SetParent`.

use anyhow::{Context, Result, bail};
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
};
use windows::Win32::Graphics::Dxgi::IDXGIAdapter;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GW_CHILD, GW_HWNDNEXT, GWLP_USERDATA, GetClientRect,
    GetParent, GetSystemMetrics, GetWindow, HTTRANSPARENT, MA_NOACTIVATE, RegisterClassExW,
    SET_WINDOW_POS_FLAGS, SM_REMOTESESSION, SWP_ASYNCWINDOWPOS, SWP_HIDEWINDOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetParent,
    SetWindowLongPtrW, SetWindowPos, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_NCHITTEST,
    WM_SIZE, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_DISABLED,
    WS_EX_NOPARENTNOTIFY,
};
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("FlickVideo");

/// What the player's control thread needs of the video window: its handle,
/// which libmpv gets as `wid`.
#[derive(Debug, Default)]
pub struct VideoHost {
    window: AtomicIsize,
}

impl VideoHost {
    /// The video window's handle, once made and until it's destroyed.
    pub fn window(&self) -> Option<isize> {
        Some(self.window.load(Ordering::Acquire)).filter(|window| *window != 0)
    }
}

/// Why libmpv's Direct3D 11 output can't go beneath GPUI's interface here,
/// decided once at startup: GPUI drawing without DirectComposition, where
/// a child window would cover the interface; a remote desktop session,
/// unless `FLICK_PRESENTATION=gpu`; or no Direct3D 11 device.
pub fn check() -> Result<()> {
    if std::env::var("GPUI_DISABLE_DIRECT_COMPOSITION")
        .is_ok_and(|value| value == "true" || value == "1")
    {
        bail!("GPUI draws without DirectComposition, so a video window would cover the controls");
    }
    let forced = std::env::var("FLICK_PRESENTATION").as_deref() == Ok("gpu");
    // SAFETY: a plain query.
    if !forced && unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0 {
        bail!("This is a remote desktop session; FLICK_PRESENTATION=gpu tries the GPU anyway");
    }
    // Without output pointers this only asks whether a device can be made.
    // SAFETY: every pointer argument is null or a live slice.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            None,
            None,
            None,
        )
    }
    .context("No Direct3D 11 device")?;
    Ok(())
}

/// The child window libmpv draws into, on the main thread. It's made inside
/// the first window it's attached to, hidden until the player shows a
/// picture there, and lives as long as the window that holds it.
pub struct VideoWindow {
    host: Arc<VideoHost>,
    /// Where it was last placed, in physical pixels in its parent's client
    /// area, so an unchanged frame moves nothing.
    placed: Cell<Option<(i32, i32, i32, i32)>>,
    shown: Cell<bool>,
}

impl VideoWindow {
    pub fn new() -> Result<Self> {
        register_class()?;
        Ok(Self {
            host: Arc::default(),
            placed: Cell::new(None),
            shown: Cell::new(false),
        })
    }

    /// What libmpv is given.
    pub fn host(&self) -> Arc<VideoHost> {
        self.host.clone()
    }

    fn handle(&self) -> Option<HWND> {
        self.host.window().map(|window| HWND(window as *mut c_void))
    }

    /// Moves the video into `parent`, a top-level window's handle, beneath
    /// its interface; the first call makes it there.
    pub fn attach(&self, parent: isize) -> Result<()> {
        let parent = HWND(parent as *mut c_void);
        let Some(window) = self.handle() else {
            return self.create(parent);
        };
        // SAFETY: both are live windows on this thread.
        if unsafe { GetParent(window) }.ok() != Some(parent) {
            unsafe { SetParent(window, Some(parent)) }.context("Move the video window")?;
            self.placed.set(None);
        }
        Ok(())
    }

    fn create(&self, parent: HWND) -> Result<()> {
        // libmpv sizes its window and swap chain from this one's before a
        // video is placed, so it starts at its parent's size, not zero.
        let mut client = RECT::default();
        // SAFETY: a live window and a local rectangle.
        unsafe { GetClientRect(parent, &mut client) }.context("Measure the window for video")?;
        // SAFETY: the class is registered, and every pointer argument is
        // null or a static string.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_NOPARENTNOTIFY,
                CLASS,
                w!("Flick video"),
                WS_CHILD | WS_DISABLED | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                client.right.max(1),
                client.bottom.max(1),
                Some(parent),
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )
        }
        .context("Create the video window")?;
        // The window procedure releases this and forgets the handle when the
        // window goes, with its parent if not before.
        let host = Arc::into_raw(self.host.clone());
        // SAFETY: a live window of this process; see the window procedure.
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, host as isize) };
        self.host.window.store(window.0 as isize, Ordering::Release);
        self.placed.set(None);
        self.shown.set(false);
        Ok(())
    }

    /// Places the video at `bounds` in logical pixels from the attached
    /// window's top-left corner, with `scale` physical pixels to each.
    pub fn place(&self, left: f32, top: f32, width: f32, height: f32, scale: f32) {
        let Some(window) = self.handle() else {
            return;
        };
        let (x, y) = ((left * scale).round() as i32, (top * scale).round() as i32);
        let right = ((left + width) * scale).round() as i32;
        let bottom = ((top + height) * scale).round() as i32;
        let rect = (x, y, (right - x).max(1), (bottom - y).max(1));
        if self.placed.get() == Some(rect) {
            return;
        }
        // SAFETY: a live window on this thread.
        if unsafe { SetWindowPos(window, None, rect.0, rect.1, rect.2, rect.3, QUIET) }.is_ok() {
            self.placed.set(Some(rect));
        }
    }

    pub fn set_visible(&self, visible: bool) {
        let Some(window) = self.handle() else {
            return;
        };
        if self.shown.get() == visible {
            return;
        }
        let show = if visible {
            SWP_SHOWWINDOW
        } else {
            SWP_HIDEWINDOW
        };
        // SAFETY: a live window on this thread. Never activated.
        if unsafe {
            SetWindowPos(
                window,
                None,
                0,
                0,
                0,
                0,
                show | SWP_NOMOVE | SWP_NOSIZE | QUIET,
            )
        }
        .is_ok()
        {
            self.shown.set(visible);
        }
    }
}

/// Moves or shows a window without activating it or changing its order.
const QUIET: SET_WINDOW_POS_FLAGS =
    SET_WINDOW_POS_FLAGS(SWP_NOZORDER.0 | SWP_NOACTIVATE.0 | SWP_NOOWNERZORDER.0);

fn register_class() -> Result<()> {
    static REGISTERED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| {
            // SAFETY: the class name and procedure are static; no cursor or
            // background, since the window never has the pointer and GDI
            // can't draw into GPUI's window, which has no redirection
            // surface.
            unsafe {
                let class = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(procedure),
                    hInstance: GetModuleHandleW(None)
                        .map_err(|error| error.to_string())?
                        .into(),
                    lpszClassName: CLASS,
                    ..Default::default()
                };
                if RegisterClassExW(&class) == 0 {
                    return Err(windows::core::Error::from_win32().to_string());
                }
            }
            Ok(())
        })
        .clone()
        .map_err(|error| anyhow::anyhow!("Register the video window class: {error}"))
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // Never the window under the pointer, as well as disabled.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // libmpv covers it all; GDI could draw nothing that shows anyway.
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let width = i32::from((lparam.0 & 0xffff) as u16);
            let height = i32::from(((lparam.0 >> 16) & 0xffff) as u16);
            fill_children(window, width, height);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            // SAFETY: GWLP_USERDATA holds the Arc that `create` leaked, or
            // nothing; taking it out leaves nothing to release twice.
            let host = unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) } as *const VideoHost;
            if !host.is_null() {
                let host = unsafe { Arc::from_raw(host) };
                let _ = host.window.compare_exchange(
                    window.0 as isize,
                    0,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
            // SAFETY: the standard handling for this window's messages.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        // SAFETY: the standard handling for this window's messages.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Sizes the windows inside `window`, libmpv's, to fill it. They belong to
/// libmpv's thread, so without waiting for it.
fn fill_children(window: HWND, width: i32, height: i32) {
    // SAFETY: child windows of a live window; a child destroyed meanwhile
    // only makes a call fail.
    unsafe {
        let mut child = GetWindow(window, GW_CHILD);
        while let Ok(next) = child {
            let _ = SetWindowPos(next, None, 0, 0, width, height, QUIET | SWP_ASYNCWINDOWPOS);
            child = GetWindow(next, GW_HWNDNEXT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::POINT;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, DispatchMessageW, GA_ROOT, GetAncestor, GetMessageW, GetWindowRect, MSG,
        PM_REMOVE, PeekMessageW, PostThreadMessageW, WINDOW_EX_STYLE, WM_QUIT, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE, WindowFromPoint,
    };

    const PLAIN: PCWSTR = w!("FlickVideoTest");

    unsafe extern "system" fn plain(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: the standard handling for this window's messages.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// An ordinary window class, standing in for GPUI's and libmpv's.
    fn plain_class() {
        static REGISTERED: OnceLock<()> = OnceLock::new();
        REGISTERED.get_or_init(|| {
            // SAFETY: a static name and procedure.
            unsafe {
                let class = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(plain),
                    hInstance: GetModuleHandleW(None).unwrap().into(),
                    lpszClassName: PLAIN,
                    ..Default::default()
                };
                assert_ne!(RegisterClassExW(&class), 0, "Register the test class");
            }
        });
    }

    /// Handles this thread's messages until `done`, or fails after two
    /// seconds; a window on another thread may be waiting on them.
    fn pump_until(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !done() {
            assert!(Instant::now() < deadline, "Timed out");
            let mut message = MSG::default();
            // SAFETY: a local message, dispatched on the thread it's for.
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A frameless window that stays on top, standing in for GPUI's, at
    /// `x`, `y` on the screen. Tests run in parallel, so each uses its own
    /// part of the screen.
    fn top_level(x: i32, y: i32, width: i32, height: i32) -> HWND {
        plain_class();
        // SAFETY: a registered class and null pointers.
        unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PLAIN,
                w!("Flick video test"),
                WS_POPUP | WS_VISIBLE,
                x,
                y,
                width,
                height,
                None,
                None,
                Some(GetModuleHandleW(None).unwrap().into()),
                None,
            )
        }
        .expect("A top-level window for the test")
    }

    fn rect(window: HWND) -> (i32, i32, i32, i32) {
        let mut placed = RECT::default();
        // SAFETY: a live window and a local rectangle.
        unsafe { GetWindowRect(window, &mut placed) }.unwrap();
        (placed.left, placed.top, placed.right, placed.bottom)
    }

    /// The structure libmpv makes: its own window inside the video window,
    /// on another thread. The pointer over it still finds the top-level
    /// window, which is GPUI's, and libmpv's window follows the video
    /// window's size. Reparenting keeps libmpv's window inside it.
    #[test]
    fn pointer_passes_through_the_video_window_and_libmpvs() {
        let video = VideoWindow::new().unwrap();
        let parent = top_level(100, 100, 400, 300);
        let other = top_level(600, 100, 400, 300);
        video.attach(parent.0 as isize).unwrap();
        let container = video.handle().expect("The video window was made");
        assert_eq!(
            video.host().window(),
            Some(container.0 as isize),
            "libmpv gets the window's handle"
        );
        video.place(20., 10., 200., 100., 1.);
        video.set_visible(true);

        // libmpv's window, on its own thread with its own message loop.
        let (sender, receiver) = mpsc::channel();
        let container_handle = container.0 as isize;
        let libmpv = std::thread::spawn(move || {
            let container = HWND(container_handle as *mut c_void);
            let mut client = RECT::default();
            // SAFETY: the test's windows outlive this thread's use of them.
            unsafe {
                GetClientRect(container, &mut client).unwrap();
                let window = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PLAIN,
                    w!("libmpv"),
                    WS_CHILD | WS_VISIBLE,
                    0,
                    0,
                    client.right,
                    client.bottom,
                    Some(container),
                    None,
                    Some(GetModuleHandleW(None).unwrap().into()),
                    None,
                )
                .unwrap();
                sender
                    .send((window.0 as isize, GetCurrentThreadId()))
                    .unwrap();
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).as_bool() {
                    DispatchMessageW(&message);
                }
                let _ = DestroyWindow(window);
            }
        });
        let mut made = None;
        pump_until(|| {
            made = made.or_else(|| receiver.try_recv().ok());
            made.is_some()
        });
        let (inner, thread) = made.unwrap();
        let inner = HWND(inner as *mut c_void);
        assert_eq!(
            rect(inner),
            (120, 110, 320, 210),
            "libmpv's window fills the video's"
        );

        // The video area's middle, in screen pixels: a frameless window's
        // client area starts at its corner.
        let point = POINT { x: 220, y: 160 };
        // SAFETY: plain queries.
        let under = unsafe { WindowFromPoint(point) };
        assert_eq!(
            under, parent,
            "The pointer over the video found {under:?}, not the top-level window"
        );
        assert_eq!(unsafe { GetAncestor(inner, GA_ROOT) }, parent);

        // A new size reaches libmpv's window without waiting for its thread.
        video.place(20., 10., 300., 150., 1.);
        pump_until(|| rect(inner) == (120, 110, 420, 260));

        // Picture in picture: the video, libmpv's window inside, moves.
        video.attach(other.0 as isize).unwrap();
        video.place(0., 0., 400., 300., 1.);
        assert_eq!(unsafe { GetAncestor(inner, GA_ROOT) }, other);
        assert_eq!(rect(container), (600, 100, 1000, 400));
        pump_until(|| rect(inner) == (600, 100, 1000, 400));

        // SAFETY: the thread's ID came from itself; the windows are ours.
        unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) }.unwrap();
        pump_until(|| libmpv.is_finished());
        libmpv.join().unwrap();
        // The video window goes with the window holding it, and says so.
        unsafe {
            DestroyWindow(other).unwrap();
            DestroyWindow(parent).unwrap();
        }
        assert_eq!(video.host().window(), None);
    }

    #[test]
    fn placement_rounds_to_whole_physical_pixels() {
        let video = VideoWindow::new().unwrap();
        let parent = top_level(100, 450, 400, 250);
        video.attach(parent.0 as isize).unwrap();
        // Hidden, so it never covers the other test's pointer.
        video.place(10.3, 20.6, 100.4, 50.2, 1.5);
        let (left, top, right, bottom) = rect(video.handle().unwrap());
        // 15.45 → 15, 30.9 → 31, right 166.05 → 166, bottom 106.2 → 106.
        assert_eq!(
            (left - 100, top - 450, right - 100, bottom - 450),
            (15, 31, 166, 106)
        );
        // Unchanged bounds move nothing; a new parent places it again.
        video.place(10.3, 20.6, 100.4, 50.2, 1.5);
        assert_eq!(video.placed.get(), Some((15, 31, 151, 75)));
        unsafe { DestroyWindow(parent).unwrap() };
    }
}
