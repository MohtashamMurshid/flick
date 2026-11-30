//! The player's GPU presentation surface, where the platform has one.
//!
//! On macOS the video is a native layer beneath GPUI's view (see
//! `gpu_present`); on Windows it's a child window beneath GPUI's
//! DirectComposition content, which libmpv draws into with Direct3D 11 (see
//! `windows_video`). The player places it over the video area, shows it
//! once the load's first picture is on it, and paints nothing opaque there.
//! Elsewhere there is none yet, and frames arrive as images instead.

use crate::playback::VideoLayer;
use gpui::{Bounds, Pixels, Window};
use std::sync::Arc;

pub struct NativeVideo {
    layer: Arc<VideoLayer>,
    #[cfg(target_os = "macos")]
    view: crate::gpu_present::VideoView,
    #[cfg(target_os = "windows")]
    window: crate::windows_video::VideoWindow,
}

impl NativeVideo {
    /// The surface, unless the platform has none or it can't be made.
    /// `FLICK_PRESENTATION=software` turns it off.
    pub fn new() -> Option<Self> {
        if matches!(
            std::env::var("FLICK_PRESENTATION").as_deref(),
            Ok("software" | "sw")
        ) {
            return None;
        }
        #[cfg(target_os = "macos")]
        {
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
        #[cfg(target_os = "windows")]
        {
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
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        None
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
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = window;
    }

    /// Places the video at `bounds`, in the attached window's coordinates,
    /// which has `scale` physical pixels to each.
    pub fn place(&self, bounds: Bounds<Pixels>, scale: f32) {
        #[cfg(target_os = "macos")]
        {
            let _ = scale;
            self.view.place(
                f64::from(f32::from(bounds.origin.x)),
                f64::from(f32::from(bounds.origin.y)),
                f64::from(f32::from(bounds.size.width)),
                f64::from(f32::from(bounds.size.height)),
            );
        }
        #[cfg(target_os = "windows")]
        self.window.place(
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
            scale,
        );
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = (bounds, scale);
    }

    pub fn set_visible(&self, visible: bool) {
        #[cfg(target_os = "macos")]
        self.view.set_visible(visible);
        #[cfg(target_os = "windows")]
        self.window.set_visible(visible);
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = visible;
    }
}
