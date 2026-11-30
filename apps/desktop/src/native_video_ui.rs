//! The player's GPU presentation surface, where the platform has one.
//!
//! On macOS the video is a native layer beneath GPUI's view (see
//! `gpu_present`); the player places it over the video area, shows it once
//! the load's first picture is on it, and paints nothing opaque there.
//! Elsewhere there is none yet, and frames arrive as images instead.

use crate::playback::VideoLayer;
use gpui::{Bounds, Pixels, Window};
use std::sync::Arc;

pub struct NativeVideo {
    layer: Arc<VideoLayer>,
    #[cfg(target_os = "macos")]
    view: crate::gpu_present::VideoView,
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
        #[cfg(not(target_os = "macos"))]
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
        #[cfg(not(target_os = "macos"))]
        let _ = window;
    }

    /// Places the video at `bounds`, in the attached window's coordinates.
    pub fn place(&self, bounds: Bounds<Pixels>) {
        #[cfg(target_os = "macos")]
        self.view.place(
            f64::from(f32::from(bounds.origin.x)),
            f64::from(f32::from(bounds.origin.y)),
            f64::from(f32::from(bounds.size.width)),
            f64::from(f32::from(bounds.size.height)),
        );
        #[cfg(not(target_os = "macos"))]
        let _ = bounds;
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
        #[cfg(not(target_os = "macos"))]
        let _ = visible;
    }
}
