//! A frame invalidates only this small view, independently of library/chrome.
use crate::playback::VideoTexture;
use gpui::{Context, IntoElement, ObjectFit, Render, RenderImage, Window, div, img, prelude::*};
use std::sync::Arc;

#[derive(Default)]
pub struct VideoFrameView {
    /// The newest software frame, uploaded by GPUI.
    pub frame: Option<Arc<RenderImage>>,
    /// The newest frame in a texture on the GPU, painted without a copy
    /// (on X11; see `x11_video`).
    pub texture: Option<VideoTexture>,
}

impl Render for VideoFrameView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("Video surface rendered");
        div()
            .size_full()
            .children(
                self.frame
                    .clone()
                    .map(|frame| img(frame).size_full().object_fit(ObjectFit::Contain)),
            )
            .children(self.texture.clone().map(texture))
    }
}

/// Paints a texture frame over the whole view, keeping its shape.
#[cfg(target_os = "linux")]
fn texture(frame: VideoTexture) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |bounds, (), window, _| frame.paint(bounds, window),
    )
    .size_full()
}

#[cfg(not(target_os = "linux"))]
fn texture(frame: VideoTexture) -> gpui::Empty {
    match frame {}
}
