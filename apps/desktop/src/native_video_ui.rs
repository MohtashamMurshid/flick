//! The player's GPU presentation surface, where the platform has one.
//!
//! On macOS the video is a native layer beneath GPUI's view (see
//! `gpu_present`); on Wayland it is a sub-surface beneath GPUI's window
//! surface (see `wayland_video`); on Windows it's a child window beneath
//! GPUI's DirectComposition content, which libmpv draws into with Direct3D 11
//! (see `windows_video`). The player places it over the video area, shows it
//! once the load's first picture is on it, and paints nothing opaque there.
//! X11 has none: frames arrive as textures GPUI paints (see `x11_video`), or
//! as images in software, as they do elsewhere.

use crate::playback::VideoLayer;
use gpui::{Bounds, Pixels, Window};
use std::sync::Arc;

pub struct NativeVideo {
    layer: Arc<VideoLayer>,
    #[cfg(target_os = "macos")]
    view: crate::gpu_present::VideoView,
    #[cfg(target_os = "linux")]
    subsurface: crate::wayland_video::VideoSubsurface,
    #[cfg(target_os = "windows")]
    window: crate::windows_video::VideoWindow,
}

impl NativeVideo {
    /// The surface for video in `window`, unless the platform has none or
    /// it can't be made. `FLICK_PRESENTATION=software` turns it off.
    pub fn new(window: &Window) -> Option<Self> {
        if matches!(
            std::env::var("FLICK_PRESENTATION").as_deref(),
            Ok("software" | "sw")
        ) {
            return None;
        }
        #[cfg(target_os = "macos")]
        {
            let _ = window;
            let made = crate::gpu_present::SharedLayer::new().and_then(|layer| {
                let view = crate::gpu_present::VideoView::new(&layer)?;
                Ok(Self {
                    layer: Arc::new(layer),
                    view,
                })
            });
            match made {
                Ok(native) => Some(native),
                Err(error) => {
                    tracing::warn!(%error, "Could not make the GPU video surface");
                    None
                }
            }
        }
        #[cfg(target_os = "linux")]
        {
            if wayland::is_x11(window) {
                // X11 has no surface beneath GPUI's drawing; `x11_video`
                // decides how video is drawn there.
                return None;
            }
            let made = wayland::handles(window).and_then(|(display, surface)| {
                let (layer, subsurface) = crate::wayland_video::connect(display, surface)?;
                Ok(Self {
                    layer: Arc::new(VideoLayer::Wayland(layer)),
                    subsurface,
                })
            });
            match made {
                Ok(native) => Some(native),
                Err(error) => {
                    tracing::info!(%error, "Drawing video in software");
                    None
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            let _ = window;
            let made = crate::windows_video::check()
                .and_then(|()| crate::windows_video::VideoWindow::new());
            match made {
                Ok(window) => Some(Self {
                    layer: window.host(),
                    window,
                }),
                Err(error) => {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "Direct3D 11 video output is unavailable; drawing video in software"
                    );
                    None
                }
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            let _ = window;
            None
        }
    }

    /// What the render thread presents on.
    pub fn layer(&self) -> Arc<VideoLayer> {
        self.layer.clone()
    }

    /// Moves the video into `window`, beneath its interface.
    pub fn attach(&self, window: &Window) {
        #[cfg(target_os = "macos")]
        {
            use raw_window_handle::HasWindowHandle;
            let view = HasWindowHandle::window_handle(window)
                .ok()
                .and_then(|handle| match handle.as_raw() {
                    raw_window_handle::RawWindowHandle::AppKit(handle) => {
                        Some(handle.ns_view.as_ptr())
                    }
                    _ => None,
                });
            match view.map(|view| self.view.attach(view)) {
                Some(Ok(())) => {}
                Some(Err(error)) => {
                    tracing::warn!(%error, "Could not place the video in its window")
                }
                None => tracing::warn!("The window has no native view for video"),
            }
        }
        #[cfg(target_os = "linux")]
        if let Err(error) =
            wayland::handles(window).and_then(|(_, surface)| self.subsurface.attach(surface))
        {
            tracing::warn!(%error, "Could not place the video in its window");
        }
        #[cfg(target_os = "windows")]
        {
            use raw_window_handle::HasWindowHandle;
            let parent =
                HasWindowHandle::window_handle(window)
                    .ok()
                    .and_then(|handle| match handle.as_raw() {
                        raw_window_handle::RawWindowHandle::Win32(handle) => {
                            Some(handle.hwnd.get())
                        }
                        _ => None,
                    });
            match parent.map(|parent| self.window.attach(parent)) {
                Some(Ok(())) => {}
                Some(Err(error)) => {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "Could not place the video in its window"
                    )
                }
                None => tracing::warn!("The window has no native handle for video"),
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let _ = window;
    }

    /// Places the video at `bounds`, in the attached window's coordinates,
    /// which has `scale` physical pixels to each.
    pub fn place(&self, bounds: Bounds<Pixels>, scale: f32) {
        let (left, top, width, height) = (
            f64::from(f32::from(bounds.origin.x)),
            f64::from(f32::from(bounds.origin.y)),
            f64::from(f32::from(bounds.size.width)),
            f64::from(f32::from(bounds.size.height)),
        );
        #[cfg(target_os = "macos")]
        self.view.place(left, top, width, height);
        #[cfg(target_os = "linux")]
        self.subsurface.place(left, top, width, height);
        #[cfg(target_os = "windows")]
        self.window
            .place(left as f32, top as f32, width as f32, height as f32, scale);
        #[cfg(not(target_os = "windows"))]
        let _ = scale;
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let _ = (left, top, width, height);
    }

    /// Shows subtitle bitmaps over the video, each at bounds relative to
    /// the video's top-left corner, in Core Animation layers of their own.
    pub fn show_subtitles(
        &self,
        images: &[(&crate::native_subtitles::bitmap::Bitmap, Bounds<Pixels>)],
    ) {
        #[cfg(target_os = "macos")]
        {
            use crate::gpu_present::{CGPoint, CGRect, CGSize, SubtitleImage};
            let images: Vec<_> = images
                .iter()
                .map(|(bitmap, bounds)| SubtitleImage {
                    pixels: bitmap.pixels.clone(),
                    width: bitmap.width as usize,
                    height: bitmap.height as usize,
                    frame: CGRect {
                        origin: CGPoint {
                            x: f64::from(f32::from(bounds.origin.x)),
                            y: f64::from(f32::from(bounds.origin.y)),
                        },
                        size: CGSize {
                            width: f64::from(f32::from(bounds.size.width)),
                            height: f64::from(f32::from(bounds.size.height)),
                        },
                    },
                })
                .collect();
            self.view.show_subtitles(&images);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = images;
    }

    pub fn set_visible(&self, visible: bool) {
        #[cfg(target_os = "macos")]
        self.view.set_visible(visible);
        #[cfg(target_os = "linux")]
        self.subsurface.set_visible(visible);
        #[cfg(target_os = "windows")]
        self.window.set_visible(visible);
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let _ = visible;
    }
}

#[cfg(target_os = "linux")]
mod wayland {
    use anyhow::{Result, bail};
    use gpui::Window;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use std::ffi::c_void;
    use std::ptr::NonNull;

    /// Whether the window is on X11.
    pub(super) fn is_x11(window: &Window) -> bool {
        matches!(
            HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()),
            Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_))
        )
    }

    /// The window's `wl_display` and `wl_surface`, or why it has none.
    pub(super) fn handles(window: &Window) -> Result<(NonNull<c_void>, NonNull<c_void>)> {
        let surface = match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Wayland(handle)) => handle.surface,
            Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) => {
                bail!("X11 has no surface beneath GPUI's drawing")
            }
            Ok(_) => bail!("The window is not a Wayland window"),
            Err(error) => bail!("The window has no handle ({error})"),
        };
        let display = match HasDisplayHandle::display_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawDisplayHandle::Wayland(handle)) => handle.display,
            Ok(_) => bail!("The window is not on a Wayland display"),
            Err(error) => bail!("The window has no display handle ({error})"),
        };
        Ok((display, surface))
    }
}
