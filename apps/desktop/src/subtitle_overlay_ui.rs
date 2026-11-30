//! Paint native text subtitles over the visible AVPlayer picture.

use super::*;
use crate::subtitles::{Caption, Display, Wake};
use crate::theme::{SubtitleBackground, SubtitleStyle};
use crate::video_geometry;
use gpui::{
    AnyElement, ContentMask, Hsla, TextAlign, TextRun, UnderlineStyle, fill, font, point, size,
};

#[derive(Default)]
pub(super) struct SubtitleOverlay {
    display: Display,
    wake: Option<(Wake, gpui::Task<()>)>,
}

impl Flick {
    pub(super) fn refresh_subtitles(&mut self, cx: &mut Context<Self>) {
        let (display, wake) = self
            .player
            .as_ref()
            .map(Player::subtitle_frame)
            .unwrap_or_default();
        if self.subtitles.display != display {
            self.subtitles.display = display;
            cx.notify();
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
                    cx.background_executor()
                        .timer(Duration::from_millis(10))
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
        if !self.native_picture_shown() || self.subtitles.display.is_empty() {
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
        let primary = self.subtitles.display.primary.clone();
        let secondary = self.subtitles.display.secondary.clone();
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    let scale = window.scale_factor();
                    let target = flick_core::presentation::target_size(
                        f32::from(bounds.size.width),
                        f32::from(bounds.size.height),
                        scale,
                    );
                    let Some(layout) = video_geometry::layout(target, video, geometry) else {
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
