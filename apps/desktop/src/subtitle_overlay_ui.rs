//! Native subtitles over the fitted AVPlayer picture: GPUI paints text, and
//! bitmaps go to Core Animation layers over the video, so a changing bitmap
//! never repaints the window.

use super::*;
use crate::native_subtitles::bitmap::{Bitmap, Fit};
use crate::native_video_ui::NativeVideo;
use crate::subtitles::{Caption, Display, Frame, Wake};
use crate::theme::{SubtitleBackground, SubtitleStyle};
use crate::video_geometry;
use gpui::{
    AnyElement, ContentMask, Hsla, TextAlign, TextRun, UnderlineStyle, fill, font, point, size,
};

#[derive(Default)]
pub(super) struct SubtitleOverlay {
    display: Display,
    target: Rc<Cell<(u32, u32)>>,
    layers: Rc<RefCell<BitmapLayers>>,
    wake: Option<(Wake, gpui::Task<()>)>,
}

/// The bitmaps in layers over the video, and what places them: the video
/// area and picture as last painted, and libmpv's settings.
#[derive(Default)]
struct BitmapLayers {
    bitmaps: Vec<Bitmap>,
    geometry: Option<(Bounds<Pixels>, Bounds<Pixels>)>,
    sub_pos: u32,
    scale: f32,
    sd: bool,
}

impl BitmapLayers {
    fn place(&self, native: &NativeVideo) {
        let images: Vec<_> = self
            .geometry
            .map(|(area, picture)| {
                self.bitmaps
                    .iter()
                    .map(|bitmap| {
                        let bounds =
                            bitmap_bounds(bitmap, picture, self.sub_pos, self.scale, self.sd);
                        (
                            bitmap,
                            Bounds::new(bounds.origin - area.origin, bounds.size),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        native.show_subtitles(&images);
    }
}

impl Flick {
    /// libmpv's `sub-pos`: the user's position, lowered while the controls
    /// show. Flick zeroes it briefly to send it again.
    fn subtitle_pos(&self) -> u32 {
        match self.subtitle_position {
            0 => self.store.data.appearance.subtitles.position,
            position => position,
        }
    }

    /// libmpv stretches Blu-ray graphics on SD video, like DVD's.
    fn sd_video(&self) -> bool {
        self.snapshot
            .tracks
            .iter()
            .find(|track| track.kind == "video")
            .is_some_and(|track| track.width == 720 && matches!(track.height, 480 | 576))
    }

    pub(super) fn refresh_subtitles(&mut self, cx: &mut Context<Self>) {
        let prefs = &self.store.data.appearance.subtitles;
        let frame = Frame {
            size: self.subtitles.target.get(),
            scale: prefs.scale,
            position: self.subtitle_pos(),
            restyle: prefs.override_styled,
        };
        let (display, wake) = self
            .player
            .as_ref()
            .map(|player| player.subtitle_frame(frame))
            .unwrap_or_default();
        if self.subtitles.display != display {
            let text = display.primary != self.subtitles.display.primary
                || display.secondary != self.subtitles.display.secondary;
            self.subtitles.display = display;
            let mut layers = self.subtitles.layers.borrow_mut();
            layers.bitmaps = self.subtitles.display.bitmaps.clone();
            layers.sub_pos = self.subtitle_pos();
            layers.scale = self.store.data.appearance.subtitles.scale;
            layers.sd = self.sd_video();
            if let Some(native) = &self.native_video {
                layers.place(native);
            }
            // Bitmaps need GPUI only to learn where the picture is.
            if text || (layers.geometry.is_none() && !layers.bitmaps.is_empty()) {
                cx.notify();
            }
        }
        if self.subtitles.wake.as_ref().map(|(pending, _)| *pending) == wake {
            return;
        }
        self.subtitles.wake = None;
        let boundary = match wake {
            Some(Wake::Boundary(time)) => Some(time),
            _ => None,
        };
        let observer = self
            .player
            .as_ref()
            .and_then(|player| player.watch_subtitle_boundary(boundary));
        let Some(wake) = wake else { return };
        self.subtitles.wake = Some((
            wake,
            cx.spawn(async move |this, cx| {
                if let Some(observer) = observer {
                    let _ = observer.await;
                } else {
                    let ms = if matches!(wake, Wake::Animated) {
                        32
                    } else {
                        10
                    };
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await;
                }
                let _ = this.update(cx, |this, cx| {
                    this.subtitles.wake = None;
                    if matches!(wake, Wake::Boundary(_))
                        && let Some(player) = &this.player
                    {
                        let _ = player.watch_subtitle_boundary(None);
                    }
                    this.refresh_subtitles(cx);
                });
            }),
        ));
    }

    pub(super) fn subtitle_overlay(&self, covered: f32) -> Option<AnyElement> {
        if !self.native_picture_shown() {
            return None;
        }
        let player = self.player.as_ref()?;
        let (mut video, geometry) = player.native_video_geometry()?;
        if !video.supports_layout() {
            // AVPlayer can still fit a display transform outside our layout.
            video = video_geometry::VideoSize {
                pixels: player.display_size()?,
                pixel_aspect: 1.,
                rotation: 0,
            };
        }
        let prefs = self.store.data.appearance.subtitles.clone();
        let sub_pos = self.subtitle_pos();
        let sd = self.sd_video();
        let target = self.subtitles.target.clone();
        let layers = self.subtitles.layers.clone();
        let native = self.native_video.clone();
        let primary = self.subtitles.display.primary.clone();
        let secondary = self.subtitles.display.secondary.clone();
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    let scale = window.scale_factor();
                    let area = flick_core::presentation::target_size(
                        f32::from(bounds.size.width),
                        f32::from(bounds.size.height),
                        scale,
                    );
                    let Some(layout) = video_geometry::layout(area, video, geometry) else {
                        return;
                    };
                    let rect = layout.visible;
                    let picture = Bounds::new(
                        point(
                            bounds.left() + px(rect.x as f32 / scale),
                            bounds.top() + px(rect.y as f32 / scale),
                        ),
                        size(
                            px(rect.width as f32 / scale),
                            px(rect.height as f32 / scale),
                        ),
                    );
                    let height = f32::from(picture.size.height);
                    let pixel_scale = window.scale_factor();
                    let width = f32::from(picture.size.width);
                    let scale = pixel_scale.min(4096. / width).min(2160. / height);
                    target.set((
                        (width * scale).round() as u32,
                        (height * scale).round() as u32,
                    ));
                    // A resize or the controls moving places the bitmaps again.
                    {
                        let mut layers = layers.borrow_mut();
                        layers.geometry = Some((bounds, picture));
                        layers.sub_pos = sub_pos;
                        layers.scale = prefs.scale;
                        layers.sd = sd;
                        if let Some(native) = &native {
                            layers.place(native);
                        }
                    }
                    if primary.is_empty() && secondary.is_empty() {
                        return;
                    }
                    let font_size = px((height * 0.058 * prefs.scale).max(9.));
                    let line_height = font_size * 1.2;
                    let margin = (picture.size.height * 0.035).max(px(4.));
                    let width = picture.size.width * 0.92;
                    let bottom = (picture.top()
                        + picture.size.height * (prefs.position as f32 / 100.)
                        - margin)
                        .min(bounds.bottom() - px(covered));
                    let bounds = Bounds::new(
                        point(picture.center().x - width / 2., picture.top()),
                        size(width, picture.size.height),
                    );
                    window.with_content_mask(Some(ContentMask { bounds: picture }), |window| {
                        let mut paint = |captions: &[Arc<Caption>], mut bottom| {
                            for caption in captions.iter().rev() {
                                bottom = paint_caption(
                                    caption,
                                    &prefs,
                                    bounds,
                                    bottom,
                                    font_size,
                                    line_height,
                                    window,
                                    cx,
                                );
                            }
                            bottom
                        };
                        let top = paint(&primary, bottom);
                        paint(&secondary, top - font_size * 0.25);
                    });
                },
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }
}

/// Where libmpv puts a bitmap (`sd_lavc.c`, `osd_rescale_bitmaps`):
/// lower-half images rise with `sub-pos` until they reach the top, the
/// plane maps onto the picture by its fit, and `sub-scale` grows each
/// image about its center. libass already applied both to its images.
/// Like libmpv's, they may reach into the black bars.
fn bitmap_bounds(
    bitmap: &Bitmap,
    picture: Bounds<Pixels>,
    sub_pos: u32,
    sub_scale: f32,
    sd: bool,
) -> Bounds<Pixels> {
    let (plane_w, plane_h) = (bitmap.plane.0 as f32, bitmap.plane.1 as f32);
    let (w, h) = (bitmap.width as f32, bitmap.height as f32);
    let (x, mut y) = (bitmap.x as f32, bitmap.y as f32);
    let rendered = bitmap.fit == Fit::Rendered;
    if !rendered && sub_pos < 100 && y >= (bitmap.plane.1 / 2) as f32 {
        let offset = (100 - sub_pos) as f32 / 100. * plane_h;
        y = ((y - offset).max(0.) + h).min(plane_h) - h;
    }
    let (picture_w, picture_h) = (
        f32::from(picture.size.width),
        f32::from(picture.size.height),
    );
    let yscale = picture_h / plane_h;
    let (xscale, left) = if bitmap.fit == Fit::Height && !sd {
        (yscale, (picture_w - plane_w * yscale) / 2.)
    } else {
        (picture_w / plane_w, 0.)
    };
    let mut rect = (left + x * xscale, y * yscale, w * xscale, h * yscale);
    if !rendered && sub_scale != 1. {
        let grow = (sub_scale - 1.) / 2.;
        rect = (
            rect.0 - rect.2 * grow,
            rect.1 - rect.3 * grow,
            rect.2 * sub_scale,
            rect.3 * sub_scale,
        );
    }
    Bounds::new(
        picture.origin + point(px(rect.0), px(rect.1)),
        size(px(rect.2), px(rect.3)),
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "GPUI paint context and subtitle metrics"
)]
fn paint_caption(
    caption: &Caption,
    style: &SubtitleStyle,
    bounds: Bounds<Pixels>,
    bottom: Pixels,
    font_size: Pixels,
    line_height: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Pixels {
    let family: SharedString = if style.font.is_empty() {
        "Arial".into()
    } else {
        style.font.clone().into()
    };
    let color: Hsla = rgb(style.color).into();
    let boxed = style.background == SubtitleBackground::Box;
    let runs: Vec<_> = caption
        .spans
        .iter()
        .map(|span| {
            let mut font = font(family.clone());
            if span.bold {
                font = font.bold();
            }
            if span.italic {
                font = font.italic();
            }
            TextRun {
                len: span.len,
                font,
                color,
                background_color: None,
                underline: span.underline.then_some(UnderlineStyle {
                    color: Some(color),
                    thickness: px(1.),
                    wavy: false,
                }),
                strikethrough: None,
            }
        })
        .collect();
    let text = SharedString::from(caption.text.clone());
    let Ok(lines) = window.text_system().shape_text(
        text.clone(),
        font_size,
        &runs,
        Some(bounds.size.width),
        None,
    ) else {
        return bottom;
    };
    let height = |line: &gpui::WrappedLine| line_height * (line.wrap_boundaries().len() + 1);
    let top = bottom
        - lines
            .iter()
            .fold(px(0.), |total, line| total + height(line));
    let mut y = top;

    if !boxed && (style.outline > 0. || style.shadow) {
        let shadows: Vec<_> = runs
            .into_iter()
            .map(|mut run| {
                run.color = rgb(0x000000).into();
                if let Some(underline) = &mut run.underline {
                    underline.color = Some(run.color);
                }
                run
            })
            .collect();
        if let Ok(edges) = window.text_system().shape_text(
            text,
            font_size,
            &shadows,
            Some(bounds.size.width),
            None,
        ) {
            let radius = font_size * (style.outline / 55.);
            for line in &edges {
                if style.shadow {
                    let offset = (font_size * 0.07).max(px(1.));
                    let _ = line.paint(
                        point(bounds.left() + offset, y + offset),
                        line_height,
                        TextAlign::Center,
                        Some(bounds),
                        window,
                        cx,
                    );
                }
                if style.outline > 0. {
                    for (x, dy) in [
                        (1., 0.),
                        (-1., 0.),
                        (0., 1.),
                        (0., -1.),
                        (0.707, 0.707),
                        (-0.707, 0.707),
                        (0.707, -0.707),
                        (-0.707, -0.707),
                    ] {
                        let _ = line.paint(
                            point(bounds.left() + radius * x, y + radius * dy),
                            line_height,
                            TextAlign::Center,
                            Some(bounds),
                            window,
                            cx,
                        );
                    }
                }
                y += height(line);
            }
        }
    }

    y = top;
    for line in &lines {
        let origin = point(bounds.left(), y);
        if boxed && line.width() > px(0.) {
            let width = line.width() + font_size * 0.4;
            let box_bounds = Bounds::new(
                point(bounds.center().x - width / 2., y),
                size(width, height(line)),
            );
            window.paint_quad(fill(box_bounds, rgba(0x000000b3)));
        }
        let _ = line.paint(
            origin,
            line_height,
            TextAlign::Center,
            Some(bounds),
            window,
            cx,
        );
        y += height(line);
    }
    top
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap(plane: (u32, u32), rect: (u32, u32, u32, u32), fit: Fit) -> Bitmap {
        let bytes = vec![255; (rect.2 * rect.3 * 4) as usize];
        Bitmap::new(plane, rect, fit, bytes).unwrap()
    }

    fn assert_rect(bounds: Bounds<Pixels>, expected: [f32; 4]) {
        let actual = [
            bounds.origin.x,
            bounds.origin.y,
            bounds.size.width,
            bounds.size.height,
        ]
        .map(f32::from);
        for (actual, expected) in actual.iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 0.01,
                "{actual:?} != {expected:?}"
            );
        }
    }

    #[test]
    fn places_bitmaps_where_libmpv_does() {
        // A 1920×800 encode that kept its Blu-ray's 1920×1080 graphics.
        let picture = Bounds::new(point(px(0.), px(100.)), size(px(960.), px(400.)));
        let pgs = bitmap((1920, 1080), (660, 900, 600, 108), Fit::Height);
        let s = 400. / 1080.;
        let left = (960. - 1920. * s) / 2.;
        assert_rect(
            bitmap_bounds(&pgs, picture, 100, 1., false),
            [left + 660. * s, 100. + 900. * s, 600. * s, 108. * s],
        );
        // On SD video Blu-ray graphics stretch, as DVD subpictures always do.
        let (sx, sy) = (960. / 1920., 400. / 1080.);
        assert_rect(
            bitmap_bounds(&pgs, picture, 100, 1., true),
            [660. * sx, 100. + 900. * sy, 600. * sx, 108. * sy],
        );
        let dvd = bitmap((720, 480), (60, 400, 600, 40), Fit::Stretch);
        let (sx, sy) = (960. / 720., 400. / 480.);
        assert_rect(
            bitmap_bounds(&dvd, picture, 100, 1., false),
            [60. * sx, 100. + 400. * sy, 600. * sx, 40. * sy],
        );

        // sub-pos 85 raises lower-half images by 15% of the plane only.
        assert_rect(
            bitmap_bounds(&pgs, picture, 85, 1., false),
            [left + 660. * s, 100. + 738. * s, 600. * s, 108. * s],
        );
        let sign = bitmap((1920, 1080), (660, 40, 600, 108), Fit::Height);
        assert_rect(
            bitmap_bounds(&sign, picture, 85, 1., false),
            [left + 660. * s, 100. + 40. * s, 600. * s, 108. * s],
        );
        // It stops at the top of the plane.
        assert_rect(
            bitmap_bounds(&pgs, picture, 0, 1., false),
            [left + 660. * s, 100., 600. * s, 108. * s],
        );

        // sub-scale grows each image about its center.
        assert_rect(
            bitmap_bounds(&pgs, picture, 100, 1.5, false),
            [
                left + 660. * s - 150. * s,
                100. + 900. * s - 27. * s,
                900. * s,
                162. * s,
            ],
        );

        // libass applied the position and scale itself.
        let ass = bitmap((1920, 800), (100, 700, 400, 50), Fit::Rendered);
        assert_rect(
            bitmap_bounds(&ass, picture, 50, 2., false),
            [50., 100. + 350., 200., 25.],
        );
    }
}
