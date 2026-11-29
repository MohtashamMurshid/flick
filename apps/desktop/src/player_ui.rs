//! Playback view: the video surface with style-specific overlay controls.

use super::{
    chrome_ui::{flat_placeholder, notice, spinner, thumbnail, video_glass},
    *,
};
use crate::motion::{self, Shift};
use crate::player_prefs::{ControlsChoice, EQ_BANDS, EQ_PRESETS};
use crate::video_adjust::{ASPECTS, CROPS, Color};
use gpui::{AnyElement, FontWeight, Rgba, linear_color_stop, linear_gradient};

/// Fraction of the video's duration at `time`, for timeline markers.
fn timeline_fraction(time: f64, duration: f64) -> f32 {
    if duration > 0. {
        (time / duration).clamp(0., 1.) as f32
    } else {
        0.
    }
}

const ON_VIDEO: u32 = 0xffffff;
const ON_VIDEO_HOVER: u32 = 0xffffff26;

/// The timeline preview's frame, and the box it reserves before the first
/// preview decodes.
const PREVIEW_WIDTH: f32 = 192.;
const PREVIEW_HEIGHT: f32 = PREVIEW_WIDTH * 9. / 16.;
/// The preview card's padding on each side.
const PREVIEW_PAD: f32 = 4.;
/// The least room the preview card keeps from the window's edges.
const PREVIEW_MARGIN: f32 = 8.;
/// The timeline, for its knob's hover style.
const TIMELINE_GROUP: &str = "player-timeline";

/// The open request the player shows, from a load libmpv accepted to its
/// first frame. The player draws from this, never from the dismissible error
/// banner, so dismissing the banner can't make a failed open look pending.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum OpenState {
    /// Nothing is opening.
    #[default]
    Idle,
    /// Waiting for the first frame. Nothing shows until
    /// [`motion::LOADING_DELAY`] passes, so fast opens never flash.
    Opening,
    /// The first frame arrived, or the file has no picture to wait for.
    Shown,
    /// The open failed before its first frame, for this reason. It stays
    /// until another open starts or the person goes back.
    Failed(String),
}

impl OpenState {
    pub(super) fn opening(&self) -> bool {
        matches!(self, Self::Opening)
    }

    /// The first frame arrived (or the file turned out to have no picture).
    /// A failure reported before it is handed back for the banner, since the
    /// video plays after all.
    pub(super) fn shown(&mut self) -> Option<String> {
        match std::mem::replace(self, Self::Shown) {
            Self::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// An error from libmpv about the loaded video. While its open is
    /// waiting or has failed, it becomes that open's failure (the newest
    /// reason wins). Otherwise it is handed back for the banner.
    pub(super) fn fail(&mut self, reason: String) -> Option<String> {
        match self {
            Self::Opening | Self::Failed(_) => {
                *self = Self::Failed(reason);
                None
            }
            Self::Idle | Self::Shown => Some(reason),
        }
    }
}

/// The timeline preview card's left edge, relative to the timeline, so the
/// card stays centered on the pointer but never leaves the window. All in
/// window pixels; `area` is the player's left edge and width.
fn preview_left(fraction: f32, timeline: (f32, f32), area: (f32, f32), card: f32) -> f32 {
    let (timeline_x, timeline_width) = timeline;
    let (area_x, area_width) = area;
    let half = card / 2.;
    let lowest = area_x + PREVIEW_MARGIN + half;
    let highest = area_x + area_width - PREVIEW_MARGIN - half;
    let center = timeline_x + fraction.clamp(0., 1.) * timeline_width;
    let center = if highest >= lowest {
        center.clamp(lowest, highest)
    } else {
        // A window narrower than the card: center it in the window.
        area_x + area_width / 2.
    };
    center - half - timeline_x
}

/// Player chrome at `opacity`, drawn `slide` pixels lower as it fades. The
/// slide is paint-only, so nothing relayouts while it moves.
fn hud_layer(element: impl IntoElement, opacity: f32, slide: f32) -> AnyElement {
    Shift::new(div().absolute().inset_0().child(element))
        .opacity(opacity)
        .offset(0., (1. - opacity) * slide)
        .into_any_element()
}

/// "Buffering…" with the shared spinner, on video. `size` is the text size.
pub(super) fn buffering_pill(t: &Theme, id: &'static str, size: f32) -> Div {
    h_flex()
        .gap(px(size * 0.6))
        .px(px(size * 1.1))
        .py(px(size * 0.55))
        .rounded_full()
        .bg(rgba(0x000000b3))
        .text_color(rgb(ON_VIDEO))
        .text_size(t.font(size))
        .font_weight(FontWeight::SEMIBOLD)
        .child(spinner(t, id, size, rgb(ON_VIDEO)))
        .child("Buffering…")
}

/// Height from the window bottom covered by the playback controls.
pub(super) fn controls_height(style: Style) -> f32 {
    match style {
        Style::Mac => 128.,
        Style::Windows => 116.,
        Style::Gnome => 78.,
        Style::Cloudflare => 84.,
        Style::Vercel => 112.,
        Style::Linear => 72.,
        Style::PostHog => 68.,
    }
}

/// A timeline's track height and colors.
struct TimelineLook {
    height: f32,
    track: Rgba,
    fill: Rgba,
    /// Chapter marks.
    mark: Rgba,
}

fn timeline_look(t: &Theme, style: Style) -> TimelineLook {
    let on_video = TimelineLook {
        height: 4.,
        track: rgba(0xffffff40),
        fill: t.accent,
        mark: rgba(0xffffffcc),
    };
    let mark = Rgba { a: 0.6, ..t.text };
    match style {
        Style::Mac => TimelineLook {
            fill: rgb(ON_VIDEO),
            ..on_video
        },
        Style::Windows | Style::Gnome => on_video,
        // Kumo's Meter: an 8 px bar of kumo-fill.
        Style::Cloudflare => TimelineLook {
            height: 8.,
            track: if t.dark { rgb(0x262626) } else { rgb(0xe5e5e5) },
            fill: t.accent,
            mark,
        },
        // Geist's Progress: gray-200 behind the gray-1000 value.
        Style::Vercel => TimelineLook {
            height: 6.,
            track: if t.dark { rgb(0x1f1f1f) } else { rgb(0xebebeb) },
            fill: t.accent,
            mark,
        },
        Style::Linear => TimelineLook {
            height: 4.,
            track: Rgba { a: 0.12, ..t.text },
            fill: t.accent,
            mark,
        },
        // The session replay seekbar: 6 px of border-primary, played in
        // translucent orange.
        Style::PostHog => TimelineLook {
            height: 6.,
            track: t.border,
            fill: rgba(0xec6f1ab3),
            mark,
        },
    }
}

impl Flick {
    pub(super) fn player_frame(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.theme().clone();
        // The controls' fade reverses from wherever it is, so moving the
        // pointer mid-hide never blinks them. Fully hidden, they aren't drawn
        // at all, so nothing invisible takes clicks.
        self.follow_controls(t.reduce_motion);
        let hud = self.controls_fade.frame(window);
        let show = self.controls_fade.visible();
        self.follow_timeline_preview(window, t.reduce_motion);
        let buffering = self.buffering_fade.frame(window);
        let controls_height = controls_height(self.controls_style(cx));
        let menu = self.menu_panel(cx);
        div()
            .relative()
            .size_full()
            .bg(rgb(0x000000))
            .child(self.video_surface(cx))
            .when(show, |d| {
                d.child(hud_layer(self.player_titlebar(window, cx), hud, 0.))
            })
            .when(show && self.file_loaded, |d| {
                d.child(hud_layer(
                    self.player_controls(window, cx),
                    hud,
                    motion::SLIDE,
                ))
            })
            .when_some(self.error.clone(), |d, error| {
                d.child(
                    h_flex()
                        .absolute()
                        .top(px(t.titlebar_height.max(44.) + 8.))
                        .left(px(16.))
                        .right(px(16.))
                        .child(
                            notice(&t, true, error)
                                .bg(t.popover)
                                .child(self.icon_button(
                                    "dismiss-error",
                                    "x",
                                    "Dismiss",
                                    cx,
                                    |this, w, cx| this.handle(Control::DismissError, w, cx),
                                )),
                        ),
                )
            })
            .when_some(menu, |d, panel| {
                d.child(
                    div()
                        .absolute()
                        .right(px(16.))
                        .bottom(px(controls_height + 8.))
                        .child(panel),
                )
            })
            // Picture in picture shows its own; here it would sit on the
            // placeholder.
            .when(buffering > 0. && self.pip.is_none(), |d| {
                d.child(
                    h_flex()
                        .absolute()
                        .inset_0()
                        .justify_center()
                        .child(buffering_pill(&t, "buffering-spinner", 14.).opacity(buffering)),
                )
            })
            .when_some(self.up_next_card(cx), |d, card| {
                d.child(
                    div()
                        .absolute()
                        .right(px(16.))
                        .bottom(px(controls_height + 8.))
                        .child(card),
                )
            })
            .when_some(self.status.as_ref(), |d, (text, _)| {
                let pill = h_flex()
                    .top(px(t.titlebar_height.max(44.) + 12.))
                    .left_0()
                    .right_0()
                    .justify_center()
                    .child(
                        div()
                            .px_3()
                            .py_1p5()
                            .rounded_full()
                            .bg(rgba(0x000000b3))
                            .text_color(rgb(ON_VIDEO))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text.clone()),
                    );
                if t.reduce_motion {
                    d.child(pill)
                } else {
                    d.child(pill.with_animation(
                        ("status-fade", self.status_count),
                        Animation::new(Duration::from_millis(140)),
                        |pill, delta| pill.opacity(delta),
                    ))
                }
            })
            .into_any_element()
    }

    /// Points the controls' fade at `controls_shown`, from wherever it is:
    /// in over [`motion::HUD_IN`] when the pointer moves, out over
    /// [`motion::HUD_OUT`] when it rests. Reduced motion shows and hides
    /// them at once.
    pub(super) fn follow_controls(&mut self, reduce_motion: bool) {
        let (to, duration) = if self.controls_shown {
            (1., motion::HUD_IN)
        } else {
            (0., motion::HUD_OUT)
        };
        self.controls_fade.retarget(to, duration, reduce_motion);
    }

    /// Keeps the timeline preview's fade in step with the hovered position:
    /// it fades in over [`motion::PREVIEW_IN`] where the pointer is, and out
    /// over [`motion::PREVIEW_OUT`] where it last was.
    fn follow_timeline_preview(&mut self, window: &mut Window, reduce_motion: bool) {
        match self.hover {
            Some(at) => {
                self.preview_at = Some(at);
                self.preview_fade
                    .retarget(1., motion::PREVIEW_IN, reduce_motion);
            }
            None => self
                .preview_fade
                .retarget(0., motion::PREVIEW_OUT, reduce_motion),
        }
        self.preview_fade.frame(window);
        if !self.preview_fade.visible() {
            self.preview_at = None;
        }
    }

    fn video_surface(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = cx.theme().clone();
        let video_bounds = self.video_bounds.clone();
        div()
            .id("video")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, _| video_bounds.set(bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_scroll_wheel(cx.listener(|this, event: &gpui::ScrollWheelEvent, _, cx| {
                this.scroll_video(event, cx)
            }))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.focus.focus(window);
                if event.click_count() == 2 {
                    if this.accepts_video_double_click() {
                        window.toggle_fullscreen();
                    }
                } else if this.menu.take().is_some() {
                    cx.notify();
                }
            }))
            .when(self.pip.is_some(), |d| {
                d.child(
                    v_flex()
                        .items_center()
                        .gap_3()
                        .text_color(rgb(ON_VIDEO))
                        .child(icon("picture-in-picture", 40., rgba(0xffffffb3)))
                        .child(
                            div()
                                .text_size(t.font(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Playing in picture in picture"),
                        )
                        .child(self.button(
                            "pip-return",
                            Some("maximize"),
                            "Show Here",
                            true,
                            cx,
                            |this, _, cx| this.close_pip(true, cx),
                        )),
                )
            })
            .when(self.pip.is_none(), |d| {
                // Keep the retained surface out of the placeholder's flex row.
                d.child(div().absolute().inset_0().child(self.video_frame.clone()))
            })
            .when(self.frame.is_none() && self.pip.is_none(), |d| {
                d.children(self.open_status(cx))
            })
    }

    /// What the player shows before its first frame: nothing for a fast
    /// open, "Opening …" with a spinner once [`motion::LOADING_DELAY`] has
    /// passed, or the failure with Try Again and Back. The first frame
    /// replaces it at once, with no animation.
    fn open_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = cx.theme().clone();
        let title = self.source().map(Source::title).unwrap_or_default();
        let column = || {
            v_flex()
                .items_center()
                .gap_3()
                .max_w(px(560.))
                .px_6()
                .text_color(rgb(ON_VIDEO))
        };
        let heading = |text: String| {
            div()
                .max_w_full()
                .truncate()
                .text_size(t.font(20.))
                .font_weight(if t.style == Style::Gnome {
                    FontWeight::BOLD
                } else {
                    FontWeight::SEMIBOLD
                })
                .child(text)
        };
        let back = |id: &'static str, primary: bool| {
            self.button(id, None, "Back", primary, cx, |this, window, cx| {
                this.handle(Control::Library, window, cx)
            })
        };
        match &self.open_state {
            OpenState::Opening if self.open_delay.visible() => Some(motion::enter(
                column()
                    .child(spinner(&t, "opening-spinner", 28., rgba(0xffffffb3)))
                    .child(heading(format!("Opening {title}…")))
                    .child(back("opening-back", false)),
                ("opening", self.open_generation),
                motion::NOTICE_IN,
                0.,
                t.reduce_motion,
            )),
            OpenState::Opening | OpenState::Idle => None,
            OpenState::Failed(reason) => Some(
                column()
                    .child(icon("circle-alert", 40., rgba(0xffffffb3)))
                    .child(heading(if title.is_empty() {
                        "Unable to open video".into()
                    } else {
                        format!("Unable to open {title}")
                    }))
                    .child(
                        div()
                            .max_w_full()
                            .text_center()
                            .text_size(t.font(13.))
                            .text_color(rgba(0xffffffb3))
                            .line_clamp(4)
                            .child(reason.clone()),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .when(self.source().is_some(), |d| {
                                d.child(self.button(
                                    "open-retry",
                                    None,
                                    "Try Again",
                                    true,
                                    cx,
                                    |this, window, cx| this.retry_open(window, cx),
                                ))
                            })
                            .child(back("open-failed-back", self.source().is_none())),
                    )
                    .into_any_element(),
            ),
            // Playing, with no picture to show: a file without a video track.
            OpenState::Shown => Some(
                column()
                    .child(icon("audio-lines", 40., rgba(0xffffffb3)))
                    .child(heading(title.to_string()))
                    .into_any_element(),
            ),
        }
    }

    /// The layout of the player controls: the interface style's own, or
    /// the one chosen in Settings › Playback.
    pub(super) fn controls_style(&self, cx: &App) -> Style {
        match self.store.data.player.controls {
            ControlsChoice::Style => cx.theme().style,
            ControlsChoice::Floating => Style::Mac,
            ControlsChoice::Bar => Style::Windows,
            ControlsChoice::Compact => Style::Gnome,
        }
    }

    fn overlay_button(
        &self,
        id: &'static str,
        name: &'static str,
        tooltip: impl Into<SharedString>,
        control: Control,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let size = if cx.theme().style == Style::Windows {
            36.
        } else {
            32.
        };
        self.tinted_icon_button(
            id,
            name,
            tooltip,
            size,
            rgb(ON_VIDEO),
            rgba(ON_VIDEO_HOVER),
            None,
            cx,
            move |this, w, cx| this.handle(control, w, cx),
        )
    }

    /// A button in the playback controls. The company styles draw their
    /// controls on their own surfaces, with their ghost icon buttons.
    fn bar_button(
        &self,
        id: &'static str,
        name: &'static str,
        tooltip: impl Into<SharedString>,
        control: Control,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme();
        if !self.controls_style(cx).is_company() {
            return self.overlay_button(id, name, tooltip, control, cx);
        }
        self.tinted_icon_button(
            id,
            name,
            tooltip,
            t.spec.icon_button,
            t.text,
            t.control_hover,
            None,
            cx,
            move |this, w, cx| this.handle(control, w, cx),
        )
    }

    /// A labeled overlay button, used when "Show button labels" is on.
    fn overlay_label_button(
        &self,
        id: &'static str,
        name: &'static str,
        label: &'static str,
        control: Control,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let el = h_flex()
            .id(id)
            .relative()
            .flex_none()
            .gap_1p5()
            .h(px(30.))
            .px_2p5()
            .rounded(px(t.radius))
            .bg(rgba(0x00000066))
            .text_color(rgb(ON_VIDEO))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(ON_VIDEO_HOVER)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.handle(control, window, cx);
            }))
            .child(icon(name, 16., rgb(ON_VIDEO)))
            .child(label);
        self.focusable(el, &id.into(), None, t.radius, (0., 0.), cx)
    }

    fn player_titlebar(&self, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let title = self.source().map(Source::title).unwrap_or_default();
        let labels = self.store.data.appearance.show_labels;
        let back = if labels {
            self.overlay_label_button("player-back", "arrow-left", "Library", Control::Library, cx)
        } else {
            self.overlay_button(
                "player-back",
                "arrow-left",
                "Back to Library",
                Control::Library,
                cx,
            )
        };
        let keys = if labels {
            self.overlay_label_button("player-keys", "keyboard", "Shortcuts", Control::Keys, cx)
        } else {
            self.overlay_button(
                "player-keys",
                "keyboard",
                "Keyboard shortcuts (?)",
                Control::Keys,
                cx,
            )
        };
        let info = self.overlay_button(
            "player-info",
            "info",
            "Media information (I)",
            Control::Info,
            cx,
        );
        let queue = self.overlay_button(
            "player-queue",
            "list",
            "Queue and chapters",
            Control::Queue,
            cx,
        );
        let keys = h_flex().gap_1().child(queue).child(info).child(keys);
        let controls = self.window_controls(window, true, cx);
        let bar = div()
            .id("player-titlebar")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(t.titlebar_height.max(44.)))
            .flex()
            .items_center()
            .gap_2()
            .text_color(rgb(ON_VIDEO))
            .bg(linear_gradient(
                180.,
                linear_color_stop(rgba(0x000000b3), 0.),
                linear_color_stop(rgba(0x00000000), 1.),
            ));
        let centered_title = |weight| {
            div()
                .absolute()
                .left(px(120.))
                .right(px(120.))
                .text_center()
                .font_weight(weight)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(title.clone())
        };
        let bar = match t.style {
            // macOS 27 sets the buttons over video on glass.
            Style::Mac => {
                let on_glass = |el: Div| video_glass(el.flex_none().p(px(2.)).rounded_full());
                bar.px_3()
                    .child(div().w(px(self.traffic_light_space())))
                    .when_some(controls, |d, c| d.child(div().mr_2().child(c)))
                    .child(centered_title(FontWeight::SEMIBOLD))
                    .child(on_glass(div().child(back)))
                    .child(div().flex_1())
                    .child(on_glass(keys))
            }
            Style::Windows => bar
                .pl(px(8. + self.traffic_light_space()))
                .child(back)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(t.font(12.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(format!("{title} – Flick")),
                )
                .child(keys)
                .when_some(controls, |d, c| d.child(c)),
            Style::Gnome => bar
                .px_1p5()
                .pl(px(6. + self.traffic_light_space()))
                .child(back)
                .child(centered_title(FontWeight::BOLD))
                .child(div().flex_1())
                .child(keys)
                .when_some(controls, |d, c| d.child(c)),
            // The company styles show where the video sits: Library, then
            // its title, in each one's breadcrumb form.
            Style::Cloudflare | Style::Vercel | Style::Linear | Style::PostHog => {
                let separator = match t.style {
                    Style::Vercel | Style::PostHog => "/",
                    _ => "›",
                };
                bar.pl(px(8. + self.traffic_light_space()))
                    .pr_2()
                    .child(back)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap_2()
                            .text_size(t.font(t.text_size))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(rgba(0xffffffb3))
                                    .child("Library"),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(rgba(0xffffff80))
                                    .child(separator),
                            )
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .font_weight(if t.style == Style::PostHog {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .child(title.clone()),
                            ),
                    )
                    .child(keys)
                    .when_some(controls, |d, c| d.child(c))
            }
        };
        self.titlebar_area(bar, cx)
    }

    fn play_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let style = self.controls_style(cx);
        let playing = self.playing();
        let (name, tip) = if playing {
            ("pause", "Pause (Space)")
        } else {
            ("play", "Play (Space)")
        };
        // Size, fill, icon color, hover fill, and corner radius (`None` is
        // round).
        let (size, bg, fg, hover, radius): (f32, Rgba, Rgba, Rgba, Option<f32>) = match style {
            Style::Mac => (
                40.,
                rgba(0x00000000),
                rgb(ON_VIDEO),
                rgba(ON_VIDEO_HOVER),
                None,
            ),
            Style::Windows => (44., t.accent, t.on_accent, rgba(ON_VIDEO_HOVER), None),
            Style::Gnome => (
                38.,
                rgba(0xffffff26),
                rgb(ON_VIDEO),
                rgba(ON_VIDEO_HOVER),
                None,
            ),
            // Kumo's and Geist's primary buttons, square.
            Style::Cloudflare => (36., t.accent, t.on_accent, t.accent_tint(0.85), Some(8.)),
            Style::Vercel => (32., t.accent, t.on_accent, t.accent_tint(0.85), Some(6.)),
            Style::Linear => (32., rgba(0x00000000), t.text, t.control_hover, Some(6.)),
            // The session replay controller's large tertiary play button.
            Style::PostHog => (40., rgba(0x00000000), t.text, t.control_hover, Some(6.)),
        };
        let el = div()
            .id("play")
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(size))
            .map(|d| match radius {
                Some(radius) => d.rounded(px(radius)),
                None => d.rounded_full(),
            })
            .bg(bg)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .tooltip(move |_, cx| cx.new(|_| Hint(tip.into())).into())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.handle(Control::Play, window, cx);
            }))
            .child(icon(
                name,
                match style {
                    Style::Mac | Style::PostHog => 26.,
                    Style::Vercel | Style::Linear => 16.,
                    _ => 20.,
                },
                fg,
            ));
        self.focusable(
            el,
            &"play".into(),
            Some(tip.into()),
            radius.unwrap_or(size / 2.),
            (0., 0.),
            cx,
        )
    }

    fn timeline_bar(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let style = self.controls_style(cx);
        let timeline = self.timeline.clone();
        let progress = if self.snapshot.duration > 0. {
            (self.snapshot.position / self.snapshot.duration).clamp(0., 1.) as f32
        } else {
            0.
        };
        let look = timeline_look(t, style);
        let fill = look.fill;
        let round = |size: f32, color: Rgba| div().size(px(size)).rounded_full().bg(color);
        // The styles that keep their knob out of sight until a press also
        // show it while the pointer is over the timeline, so it's clear
        // where a press lands. A hover style, so it can't get stuck on.
        let on_hover = |knob: Div| {
            if self.scrubbing {
                knob
            } else {
                knob.opacity(0.)
                    .group_hover(TIMELINE_GROUP, |s| s.opacity(1.))
            }
        };
        let knob = match style {
            Style::Mac => Some(on_hover(round(12., rgb(ON_VIDEO))).into_any_element()),
            Style::Windows => Some(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(18.))
                    .rounded_full()
                    .bg(rgb(0x454545))
                    .child(div().size(px(10.)).rounded_full().bg(t.accent))
                    .into_any_element(),
            ),
            Style::Gnome => Some(round(14., rgb(ON_VIDEO)).shadow_sm().into_any_element()),
            Style::Cloudflare | Style::Vercel => Some(
                on_hover(
                    round(12., rgb(0xffffff))
                        .border_1()
                        .border_color(t.border)
                        .shadow_sm(),
                )
                .into_any_element(),
            ),
            Style::Linear => Some(round(10., rgb(0xffffff)).shadow_sm().into_any_element()),
            // PostHog's seekbar thumb: 15 px of accent in a surface ring.
            Style::PostHog => Some(
                round(15., t.accent)
                    .border_2()
                    .border_color(t.surface)
                    .into_any_element(),
            ),
        };
        let knob_size = match style {
            Style::Mac | Style::Cloudflare | Style::Vercel => 12.,
            Style::Windows => 18.,
            Style::Gnome => 14.,
            Style::Linear => 10.,
            Style::PostHog => 15.,
        };
        let track = look.height;
        let duration = self.snapshot.duration;
        let chapters = self
            .snapshot
            .chapters
            .iter()
            .filter(|chapter| chapter.time > 0. && chapter.time < duration)
            .map(|chapter| {
                div()
                    .absolute()
                    .top(px(track / 2. - 4.))
                    .left(relative(timeline_fraction(chapter.time, duration)))
                    .w(px(2.))
                    .h(px(8.))
                    .rounded_full()
                    .bg(look.mark)
            })
            .collect::<Vec<_>>();
        let loop_span = self.snapshot.loop_start.map(|start| {
            let a = timeline_fraction(start, duration);
            let b = self
                .snapshot
                .loop_end
                .map_or(a, |end| timeline_fraction(end, duration));
            div()
                .absolute()
                .top(px(track / 2. - 4.))
                .left(relative(a))
                .w(relative((b - a).max(0.)))
                .min_w(px(2.))
                .h(px(8.))
                .rounded(px(2.))
                .border_1()
                .border_color(t.accent)
                .bg(t.accent_tint(0.35))
        });
        div()
            .id("timeline")
            .group(TIMELINE_GROUP)
            .relative()
            .h(px(20.))
            .flex_1()
            .cursor_pointer()
            .flex()
            .items_center()
            .child(
                canvas(move |bounds, _, _| timeline.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(track))
                    .rounded_full()
                    .bg(look.track)
                    .child(div().w(relative(progress)).h_full().rounded_full().bg(fill))
                    .children(chapters)
                    .children(loop_span)
                    .when_some(knob, |d, knob| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(track / 2. - knob_size / 2.))
                                .left(relative(progress))
                                .ml(px(-knob_size / 2.))
                                .child(knob),
                        )
                    }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    this.control_pressed = true;
                    this.scrubbing = true;
                    this.seek_at(e.position.x, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                if this.scrubbing {
                    this.seek_at(e.position.x, cx);
                } else {
                    this.hover_timeline(e.position.x, cx);
                }
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    this.hover = None;
                    if let Some(previews) = &this.previews {
                        previews.cancel();
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_scrub(cx)),
            )
            .when_some(self.timeline_preview(cx), |d, preview| d.child(preview))
    }

    /// The frame and time under the pointer, above the timeline. The frame's
    /// box is there from the first hover, so the card doesn't jump when the
    /// first preview decodes, and the card stays inside the window.
    fn timeline_preview(&self, cx: &Context<Self>) -> Option<Div> {
        let (fraction, time) = self.preview_at?;
        let opacity = self.preview_fade.value();
        let t = cx.theme();
        let card = PREVIEW_WIDTH + PREVIEW_PAD * 2.;
        let timeline = self.timeline.get();
        let area = self.video_bounds.get();
        let left = preview_left(
            fraction,
            (f32::from(timeline.origin.x), f32::from(timeline.size.width)),
            (f32::from(area.origin.x), f32::from(area.size.width)),
            card,
        );
        let chapter = self
            .snapshot
            .chapters
            .iter()
            .rev()
            .find(|chapter| chapter.time <= time && !chapter.title.is_empty())
            .map(|chapter| chapter.title.clone());
        let frame = match self.preview_image.clone() {
            Some(image) => img(image)
                .w(px(PREVIEW_WIDTH))
                .h(px(PREVIEW_HEIGHT))
                .rounded(px(t.radius))
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div()
                .w(px(PREVIEW_WIDTH))
                .h(px(PREVIEW_HEIGHT))
                .rounded(px(t.radius))
                .bg(rgba(0xffffff12))
                .into_any_element(),
        };
        Some(
            div()
                .absolute()
                .bottom(px(22.))
                .left(px(left))
                .opacity(opacity)
                .child(
                    v_flex()
                        .w(px(card))
                        .p(px(PREVIEW_PAD))
                        .gap_1()
                        .items_center()
                        .rounded(px(t.radius + 2.))
                        .bg(rgba(0x000000d9))
                        .border_1()
                        .border_color(rgba(0xffffff26))
                        .shadow_lg()
                        .text_color(rgb(ON_VIDEO))
                        .child(frame)
                        .when_some(chapter, |d, chapter| {
                            d.child(
                                div()
                                    .max_w(px(PREVIEW_WIDTH))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(t.font(11.))
                                    .child(chapter),
                            )
                        })
                        .child(
                            div()
                                .text_size(t.font(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format_time(time)),
                        ),
                ),
        )
    }

    fn volume_slider(&self, width: f32, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let volume_bounds = self.volume_bounds.clone();
        let max = f64::from(self.store.data.player.max_volume);
        let volume = (self.snapshot.volume / max).clamp(0., 1.) as f32;
        let style = self.controls_style(cx);
        let company = style.is_company();
        let fill = match (self.snapshot.muted, company) {
            (true, false) => rgba(0xffffff66),
            (true, true) => Rgba { a: 0.4, ..t.text },
            (false, _) if t.style == Style::Mac => rgb(ON_VIDEO),
            (false, _) => t.accent,
        };
        let track = if company {
            timeline_look(t, style).track
        } else {
            rgba(0xffffff40)
        };
        div()
            .id("volume-slider")
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(20.))
            .cursor_pointer()
            .flex()
            .items_center()
            .tooltip(|_, cx| cx.new(|_| Hint("Volume".into())).into())
            .child(
                canvas(
                    move |bounds, _, _| volume_bounds.set(bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .w_full()
                    .h(px(if company { 4. } else { 3. }))
                    .rounded_full()
                    .bg(track)
                    .child(div().w(relative(volume)).h_full().rounded_full().bg(fill)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    this.control_pressed = true;
                    this.changing_volume = true;
                    this.volume_at(e.position.x, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                if this.changing_volume {
                    this.volume_at(e.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.changing_volume = false),
            )
    }

    fn speed_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let company = self.controls_style(cx).is_company();
        let (fg, hover) = if company {
            (t.text, t.control_hover)
        } else {
            (rgb(ON_VIDEO), rgba(ON_VIDEO_HOVER))
        };
        let el = div()
            .id("speed")
            .relative()
            .flex_none()
            .h(px(30.))
            .px_2()
            .flex()
            .items_center()
            .rounded(px(t.radius))
            .cursor_pointer()
            .text_size(t.font(12.))
            .text_color(fg)
            .when(company, |d| d.font_weight(FontWeight::MEDIUM))
            .when(t.style == Style::Vercel, |d| d.font_family(t.mono.clone()))
            .hover(move |s| s.bg(hover))
            .tooltip(|_, cx| cx.new(|_| Hint("Playback speed".into())).into())
            .child(format!("{}×", self.snapshot.speed))
            .on_click(cx.listener(|this, _, window, cx| this.handle(Control::Speed, window, cx)));
        self.focusable(
            el,
            &"speed".into(),
            Some("Playback speed".into()),
            t.radius,
            (0., 0.),
            cx,
        )
    }

    fn player_controls(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let style = self.controls_style(cx);
        let fullscreen = window.is_fullscreen();
        let position = format_time(self.snapshot.position);
        let duration = format_time(self.snapshot.duration);
        let remaining = format!(
            "-{}",
            format_time((self.snapshot.duration - self.snapshot.position).max(0.))
        );
        let time = |text: String| {
            div()
                .flex_none()
                .min_w(px(44.))
                .text_size(t.font(11.5))
                .text_color(if style.is_company() {
                    t.muted
                } else {
                    rgba(0xffffffc0)
                })
                .when(style == Style::Vercel, |d| {
                    d.font_family(t.mono.clone()).text_size(t.font(12.))
                })
                .child(text)
        };
        let mute = self.bar_button(
            "mute",
            if self.snapshot.muted {
                "volume-x"
            } else {
                "volume-2"
            },
            if self.snapshot.muted {
                "Unmute (M)"
            } else {
                "Mute (M)"
            },
            Control::Mute,
            cx,
        );
        // The arrow icons show 10; other steps use plain arrows.
        let step = self.store.data.player.seek_step;
        let (back_icon, forward_icon) = if step == 10 {
            ("rotate-ccw", "rotate-cw")
        } else {
            ("seek-back", "seek-forward")
        };
        let back = self.bar_button(
            "back",
            back_icon,
            format!("Back {step} seconds (←)"),
            Control::Back,
            cx,
        );
        let forward = self.bar_button(
            "forward",
            forward_icon,
            format!("Forward {step} seconds (→)"),
            Control::Forward,
            cx,
        );
        let tracks = self.bar_button(
            "tracks",
            "captions",
            "Audio & subtitles",
            Control::Tracks,
            cx,
        );
        let video = self.bar_button("video", "sliders", "Video adjustments", Control::Video, cx);
        // Saves the frame as the Screenshot shortcut does, unless Settings ›
        // Screenshots hides it.
        let screenshot = self.store.data.player.screenshot_button.then(|| {
            let binding = self.store.data.shortcuts.binding(Shortcut::Screenshot);
            let tip = if binding.is_empty() {
                "Save a screenshot".to_owned()
            } else {
                format!("Save a screenshot ({})", crate::shortcuts::display(binding))
            };
            self.bar_button(
                "screenshot",
                "camera",
                tip,
                Control::Shortcut(Shortcut::Screenshot),
                cx,
            )
        });
        let pip = self.bar_button(
            "pip",
            "picture-in-picture",
            "Picture in picture (P)",
            Control::Pip,
            cx,
        );
        let full = self.bar_button(
            "fullscreen",
            if fullscreen { "minimize" } else { "maximize" },
            if fullscreen {
                "Exit fullscreen (F)"
            } else {
                "Fullscreen (F)"
            },
            Control::Fullscreen,
            cx,
        );
        let swallow =
            cx.listener(|this, _: &gpui::MouseDownEvent, _, _| this.control_pressed = true);
        match style {
            Style::Mac => h_flex()
                .absolute()
                .bottom(px(24.))
                .left_0()
                .right_0()
                .justify_center()
                .child(
                    v_flex()
                        .id("player-hud")
                        .w(relative(0.72))
                        .max_w(px(640.))
                        .px_4()
                        .pt_2()
                        .pb_3()
                        .gap_1()
                        .rounded(px(24.))
                        .map(video_glass)
                        .text_color(rgb(ON_VIDEO))
                        .on_mouse_down(MouseButton::Left, swallow)
                        .child(
                            h_flex()
                                .child(
                                    h_flex()
                                        .w(px(192.))
                                        .gap_1()
                                        .child(mute)
                                        .child(self.volume_slider(72., cx))
                                        // The right column is full at the
                                        // smallest window, so the camera
                                        // sits after the volume.
                                        .when_some(screenshot, |d, b| d.child(b.ml_2())),
                                )
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .justify_center()
                                        .gap_3()
                                        .child(back)
                                        .child(self.play_button(cx))
                                        .child(forward),
                                )
                                .child(
                                    h_flex()
                                        .w(px(192.))
                                        .justify_end()
                                        .gap_1()
                                        .child(self.speed_button(cx))
                                        .child(tracks)
                                        .child(video)
                                        .child(pip)
                                        .child(full),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(time(position))
                                .child(self.timeline_bar(cx))
                                .child(time(remaining).text_right()),
                        ),
                )
                .into_any_element(),
            Style::Windows => {
                let title = self.source().map(Source::title).unwrap_or_default();
                v_flex()
                    .id("player-bar")
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .px_5()
                    .pt_3()
                    .pb_3()
                    .gap_2()
                    .bg(rgba(0x202020e6))
                    .border_t_1()
                    .border_color(rgba(0xffffff17))
                    .text_color(rgb(ON_VIDEO))
                    .on_mouse_down(MouseButton::Left, swallow)
                    .child(
                        h_flex()
                            .gap_3()
                            .child(time(position))
                            .child(self.timeline_bar(cx))
                            .child(time(duration).text_right()),
                    )
                    .child(
                        h_flex()
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap_3()
                                    .child(match self.path.as_deref() {
                                        Some(path) => self.poster(path, &title, 44., 44., 4., cx),
                                        None => {
                                            thumbnail(&title, 44., 44., 4., flat_placeholder(t))
                                        }
                                    })
                                    .child(
                                        v_flex()
                                            .min_w(px(0.))
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .child(title),
                                            )
                                            .child(
                                                div()
                                                    .text_size(t.font(12.))
                                                    .text_color(rgba(0xffffffb3))
                                                    .child("Now playing"),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(back)
                                    .child(self.play_button(cx))
                                    .child(forward),
                            )
                            .child(
                                h_flex()
                                    .flex_1()
                                    .justify_end()
                                    .gap_1()
                                    .child(self.speed_button(cx))
                                    .child(tracks)
                                    .child(video)
                                    .when_some(screenshot, |d, b| d.child(b))
                                    .child(pip)
                                    .child(mute)
                                    .child(self.volume_slider(88., cx))
                                    .child(full),
                            ),
                    )
                    .into_any_element()
            }
            Style::Gnome => h_flex()
                .id("player-osd")
                .absolute()
                .bottom(px(12.))
                .left(px(12.))
                .right(px(12.))
                .h(px(54.))
                .px_2()
                .gap_2()
                .rounded(px(14.))
                .bg(rgba(0x000000bf))
                .text_color(rgb(ON_VIDEO))
                .on_mouse_down(MouseButton::Left, swallow)
                .child(self.play_button(cx))
                .child(back)
                .child(forward)
                .child(time(position))
                .child(self.timeline_bar(cx))
                .child(time(duration).text_right())
                .child(self.speed_button(cx))
                .child(mute)
                .child(self.volume_slider(72., cx))
                .child(tracks)
                .child(video)
                .when_some(screenshot, |d, b| d.child(b))
                .child(pip)
                .child(full)
                .into_any_element(),
            // A floating Kumo surface: base fill, a line ring, rounded-xl.
            Style::Cloudflare => h_flex()
                .absolute()
                .bottom(px(16.))
                .left(px(16.))
                .right(px(16.))
                .justify_center()
                .child(
                    h_flex()
                        .id("player-bar")
                        .w_full()
                        .max_w(px(920.))
                        .h(px(60.))
                        .px_3()
                        .gap_1()
                        .rounded(px(12.))
                        .bg(t.surface)
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .text_color(t.text)
                        .on_mouse_down(MouseButton::Left, swallow)
                        .child(self.play_button(cx))
                        .child(back)
                        .child(forward)
                        .child(div().w_2())
                        .child(time(position))
                        .child(self.timeline_bar(cx))
                        .child(time(duration).text_right())
                        .child(div().w_2())
                        .child(self.speed_button(cx))
                        .child(mute)
                        .child(self.volume_slider(64., cx))
                        .child(tracks)
                        .child(video)
                        .when_some(screenshot, |d, b| d.child(b))
                        .child(pip)
                        .child(full),
                )
                .into_any_element(),
            // A Geist material: the timeline over a row of ghost buttons,
            // with the primary play button and Geist Mono times.
            Style::Vercel => h_flex()
                .absolute()
                .bottom(px(24.))
                .left_0()
                .right_0()
                .justify_center()
                .child(
                    v_flex()
                        .id("player-bar")
                        .w(relative(0.72))
                        .max_w(px(760.))
                        .px_4()
                        .pt_3()
                        .pb_3()
                        .gap_2()
                        .rounded(px(12.))
                        .bg(t.surface)
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .text_color(t.text)
                        .on_mouse_down(MouseButton::Left, swallow)
                        .child(h_flex().child(self.timeline_bar(cx)))
                        .child(
                            h_flex()
                                .gap_1()
                                .child(self.play_button(cx))
                                .child(back)
                                .child(forward)
                                .child(
                                    div()
                                        .ml_2()
                                        .font_family(t.mono.clone())
                                        .text_size(t.font(12.))
                                        .text_color(t.muted)
                                        .child(format!("{position} / {duration}")),
                                )
                                .child(div().flex_1())
                                .child(self.speed_button(cx))
                                .child(tracks)
                                .child(video)
                                .when_some(screenshot, |d, b| d.child(b))
                                .child(pip)
                                .child(mute)
                                .child(self.volume_slider(64., cx))
                                .child(full),
                        ),
                )
                .into_any_element(),
            // One compact bar in Linear's popover colors.
            Style::Linear => h_flex()
                .absolute()
                .bottom(px(20.))
                .left_0()
                .right_0()
                .justify_center()
                .child(
                    h_flex()
                        .id("player-bar")
                        .w(relative(0.76))
                        .max_w(px(820.))
                        .h(px(44.))
                        .px_1p5()
                        .gap_0p5()
                        .rounded(px(10.))
                        .bg(t.popover)
                        .border_1()
                        .border_color(if t.dark { rgba(0xffffff14) } else { t.border })
                        .shadow_lg()
                        .text_color(t.text)
                        .on_mouse_down(MouseButton::Left, swallow)
                        .child(self.play_button(cx))
                        .child(back)
                        .child(forward)
                        .child(div().w_1())
                        .child(time(position))
                        .child(self.timeline_bar(cx))
                        .child(time(remaining).text_right())
                        .child(div().w_1())
                        .child(self.speed_button(cx))
                        .child(mute)
                        .child(self.volume_slider(56., cx))
                        .child(tracks)
                        .child(video)
                        .when_some(screenshot, |d, b| d.child(b))
                        .child(pip)
                        .child(full),
                )
                .into_any_element(),
            // PostHog's session replay controller: docked along the bottom on
            // the surface color, the seekbar across the top, then the buttons.
            Style::PostHog => v_flex()
                .id("player-bar")
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .bg(t.surface)
                .border_t_1()
                .border_color(t.border)
                .text_color(t.text)
                .on_mouse_down(MouseButton::Left, swallow)
                .child(h_flex().px_2().child(self.timeline_bar(cx)))
                .child(
                    h_flex()
                        .px_2()
                        .pb_1()
                        .gap_0p5()
                        .child(back)
                        .child(self.play_button(cx))
                        .child(forward)
                        .child(
                            div()
                                .ml_2()
                                .text_size(t.font(13.))
                                .text_color(t.muted)
                                .child(format!("{position} / {duration}")),
                        )
                        .child(div().flex_1())
                        .child(self.speed_button(cx))
                        .child(tracks)
                        .child(video)
                        .when_some(screenshot, |d, b| d.child(b))
                        .child(pip)
                        .child(mute)
                        .child(self.volume_slider(64., cx))
                        .child(full),
                )
                .into_any_element(),
        }
    }

    /// The next episode's countdown, with Play Now and Cancel.
    fn up_next_card(&self, cx: &Context<Self>) -> Option<Div> {
        let (path, started) = self.up_next.as_ref()?;
        let t = cx.theme();
        let left = super::UP_NEXT_DELAY
            .saturating_sub(started.elapsed())
            .as_secs_f32()
            .ceil();
        let next = path.clone();
        Some(
            v_flex()
                .w(px(300.))
                .gap_2()
                .p_3()
                .rounded(px(t.card_radius))
                .bg(t.popover)
                .border_1()
                .border_color(t.border)
                .shadow_lg()
                .text_color(t.text)
                .child(
                    div()
                        .text_size(t.font(12.))
                        .text_color(t.muted)
                        .child(format!("Up next in {left:.0} s")),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(file_title(path)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(self.button(
                            "up-next-cancel",
                            None,
                            "Cancel",
                            false,
                            cx,
                            |this, _, cx| {
                                this.up_next = None;
                                cx.notify();
                            },
                        ))
                        .child(self.button(
                            "up-next-play",
                            Some("play"),
                            "Play Now",
                            true,
                            cx,
                            move |this, w, cx| {
                                this.persist();
                                this.open(next.clone(), w, cx);
                            },
                        )),
                ),
        )
    }

    /// OpenSubtitles search: query, results, and their state.
    fn subtitle_search_view(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let search = &self.subtitle_search;
        let mut view = v_flex().gap_2().px_1().pb_1().child(
            h_flex()
                .gap_2()
                .child(self.text_field(&self.subtitle_query, cx).flex_1())
                .child(self.button(
                    "subtitle-search",
                    Some("search"),
                    "Search",
                    true,
                    cx,
                    |this, _, cx| this.search_subtitles(cx),
                )),
        );
        let note = |text: String, color| {
            div()
                .px_1()
                .text_size(t.font(12.))
                .text_color(color)
                .child(text)
        };
        match &search.results {
            None if search.searching => view = view.child(note("Searching…".into(), t.muted)),
            None => {}
            Some(Err(error)) => {
                view = view.child(note(error.clone(), t.danger));
                if self.store.data.subtitle_key().is_empty() {
                    view = view.child(self.button(
                        "subtitle-settings",
                        Some("palette"),
                        "Open Settings",
                        false,
                        cx,
                        |this, w, cx| this.show_page(Page::Settings, w, cx),
                    ));
                }
            }
            Some(Ok(results)) if results.is_empty() => {
                view = view.child(note(
                    "No subtitles found. Try another title or language.".into(),
                    t.muted,
                ));
            }
            Some(Ok(results)) => {
                for (index, result) in results.iter().take(30).enumerate() {
                    let id = ElementId::from(("subtitle-result", index));
                    let downloading = search.downloading == Some(result.file_id);
                    let choice = result.clone();
                    let mut detail = vec![result.language.to_uppercase()];
                    if result.hash_match {
                        detail.push("Exact match".into());
                    }
                    if result.hearing_impaired {
                        detail.push("SDH".into());
                    }
                    detail.push(format!("{} downloads", result.downloads));
                    let row = v_flex()
                        .id(id.clone())
                        .relative()
                        .px_2()
                        .py_1p5()
                        .rounded(px(t.radius))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.selection))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.download_subtitle(choice.clone(), cx)
                        }))
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(result.release.clone()),
                        )
                        .child(
                            div()
                                .text_size(t.font(11.5))
                                .text_color(if result.hash_match {
                                    t.accent_text
                                } else {
                                    t.muted
                                })
                                .child(if downloading {
                                    "Downloading…".to_owned()
                                } else {
                                    detail.join(" · ")
                                }),
                        );
                    view = view.child(self.focusable(row, &id, None, t.radius, (-2., -2.), cx));
                }
            }
        }
        view.child(
            h_flex()
                .justify_between()
                .pt_1()
                .child(self.button(
                    "subtitle-back",
                    Some("arrow-left"),
                    "Back",
                    false,
                    cx,
                    |this, _, cx| {
                        this.menu = Some(Menu::Tracks);
                        cx.notify();
                    },
                ))
                .child(
                    div()
                        .text_size(t.font(11.))
                        .text_color(t.muted)
                        .child("From OpenSubtitles.com"),
                ),
        )
    }

    /// Audio delay in 50 ms steps, or subtitle delay in 100 ms steps, with
    /// a reset.
    fn delay_row(&self, subtitles: bool, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let (delay, label, property, earlier, later) = if subtitles {
            (
                self.snapshot.sub_delay,
                "Subtitle delay",
                "sub-delay",
                Shortcut::SubtitleDelayDown,
                Shortcut::SubtitleDelayUp,
            )
        } else {
            (
                self.snapshot.audio_delay,
                "Audio delay",
                "audio-delay",
                Shortcut::AudioDelayDown,
                Shortcut::AudioDelayUp,
            )
        };
        h_flex()
            .gap_1()
            .px_2()
            .py_1()
            .child(
                div()
                    .flex_1()
                    .child(format!("{label} {:+.0} ms", delay * 1000.)),
            )
            .child(self.icon_button(
                (property, 0usize),
                "minus",
                earlier.label(),
                cx,
                move |this, w, cx| this.shortcut(earlier, w, cx),
            ))
            .child(self.icon_button(
                (property, 1usize),
                "plus",
                later.label(),
                cx,
                move |this, w, cx| this.shortcut(later, w, cx),
            ))
            .when(delay.abs() > 0.0005, |d| {
                d.child(self.icon_button(
                    (property, 2usize),
                    "rotate-ccw",
                    format!("Reset {}", label.to_lowercase()),
                    cx,
                    move |this, _, cx| this.property(property, "0", cx),
                ))
            })
            .text_color(t.text)
    }

    /// A color setting with a stepper, such as "Brightness +10".
    fn color_row(&self, index: usize, color: Color, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let value = self.video_adjust.color(color);
        let name = color.label();
        h_flex()
            .gap_1()
            .px_2()
            .py_1()
            .child(div().flex_1().child(if value == 0 {
                format!("{name} 0")
            } else {
                format!("{name} {value:+}")
            }))
            .child(self.icon_button(
                ("color-less", index),
                "minus",
                format!("Less {}", name.to_lowercase()),
                cx,
                move |this, _, cx| this.adjust_video(|v| v.step_color(color, -1), cx),
            ))
            .child(self.icon_button(
                ("color-more", index),
                "plus",
                format!("More {}", name.to_lowercase()),
                cx,
                move |this, _, cx| this.adjust_video(|v| v.step_color(color, 1), cx),
            ))
            .text_color(t.text)
    }

    fn menu_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu?;
        let t = cx.theme().clone();
        let title = match menu {
            Menu::Tracks => "Audio & subtitles",
            Menu::Speed => "Speed",
            Menu::Info => "Media information",
            Menu::Queue => "Queue",
            Menu::Equalizer => "Equalizer",
            Menu::Video => "Video",
            Menu::Keys => "Keyboard shortcuts",
            Menu::FindSubtitles => "Find subtitles",
        };
        let option = |id: SharedString, label: String, selected: bool| {
            let id = ElementId::from(id);
            let el = h_flex()
                .id(id.clone())
                .relative()
                .gap_2()
                .p_2()
                .rounded(px(t.radius))
                .cursor_pointer()
                .hover(|s| s.bg(t.selection))
                .child(
                    div()
                        .size(px(16.))
                        .when(selected, |d| d.child(icon("check", 16., t.accent))),
                )
                .child(label);
            self.focusable(el, &id, None, t.radius, (-2., -2.), cx)
        };
        let mut panel = super::chrome_ui::popover(&t)
            .id("panel")
            .occlude()
            .p_1p5()
            .w(px(300.))
            .max_h(px(380.))
            .overflow_y_scroll()
            .text_size(t.font(13.))
            .child(
                div()
                    .px_2()
                    .py_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            );
        match menu {
            Menu::Tracks => {
                // Remote videos only, first so it is never below the fold:
                // switching reloads at the current position.
                if let Some(current) = self.remote_quality() {
                    panel = panel.child(
                        div()
                            .px_2()
                            .pt_2()
                            .pb_1()
                            .text_size(t.font(11.))
                            .text_color(t.muted)
                            .child("Quality"),
                    );
                    for quality in self.quality_choices() {
                        panel = panel.child(
                            option(
                                format!("quality-{quality}").into(),
                                quality.label().into(),
                                quality == current,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.switch_quality(quality, window, cx),
                            )),
                        );
                    }
                }
                // A remote transcode carries one audio stream; the others
                // are asked of the server, which reloads like a tier switch.
                let (server_audio, current_audio) = self.remote_audio_choices();
                for (kind, title) in [("audio", "Audio"), ("sub", "Subtitles")] {
                    panel = panel.child(
                        div()
                            .px_2()
                            .pt_2()
                            .pb_1()
                            .text_size(t.font(11.))
                            .text_color(t.muted)
                            .child(title),
                    );
                    if kind == "audio" {
                        for audio in &server_audio {
                            let track = audio.track;
                            panel = panel.child(
                                option(
                                    format!("remote-audio-{track}").into(),
                                    crate::source::audio_track_label(audio),
                                    current_audio == Some(track),
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.switch_remote_audio(track, window, cx)
                                    },
                                )),
                            );
                        }
                    }
                    let libmpv_tracks = kind != "audio" || server_audio.is_empty();
                    for track in self
                        .snapshot
                        .tracks
                        .iter()
                        .filter(|track| libmpv_tracks && track.kind == kind)
                    {
                        let id = track.id.to_string();
                        let property = if kind == "audio" { "aid" } else { "sid" };
                        let selected =
                            track.selected && Some(track.id) != self.snapshot.secondary_sid;
                        panel = panel.child(
                            option(
                                format!("{property}-{id}").into(),
                                track_label(track),
                                selected,
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.property(property, &id, cx)),
                            ),
                        );
                    }
                    if kind == "audio" {
                        panel = panel.child(self.delay_row(false, cx));
                        let (devices, current) = self.player_audio_devices();
                        if devices.len() > 1 {
                            panel = panel.child(
                                div()
                                    .px_2()
                                    .pt_2()
                                    .pb_1()
                                    .text_size(t.font(11.))
                                    .text_color(t.muted)
                                    .child("Output"),
                            );
                            for (index, device) in devices.into_iter().enumerate() {
                                let name = device.name.clone();
                                panel = panel.child(
                                    option(
                                        format!("audio-device-{index}").into(),
                                        device.description,
                                        device.name == current,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.property("audio-device", &name, cx)
                                        },
                                    )),
                                );
                            }
                        }
                    }
                    if kind == "sub" {
                        // Subtitles kept on the remote library's server.
                        for (which, label, state) in self.remote_subtitle_choices() {
                            let id = match which {
                                crate::remote_client::SubtitleRef::Sidecar(n) => {
                                    format!("remote-sub-s{n}")
                                }
                                crate::remote_client::SubtitleRef::Embedded(n) => {
                                    format!("remote-sub-e{n}")
                                }
                            };
                            let label = match state {
                                Some(remote_library_ui::SubtitleLoad::Loading) => {
                                    format!("{label} · Loading…")
                                }
                                Some(remote_library_ui::SubtitleLoad::Failed) => {
                                    format!("{label} · Failed, try again")
                                }
                                // Once added it is a track listed above.
                                Some(remote_library_ui::SubtitleLoad::Loaded) => continue,
                                None => format!("{label} · On server"),
                            };
                            panel =
                                panel.child(option(id.into(), label, false).on_click(cx.listener(
                                    move |this, _, _, cx| this.load_remote_subtitle(which, cx),
                                )));
                        }
                        let secondary = self.snapshot.secondary_sid;
                        let off = !self
                            .snapshot
                            .tracks
                            .iter()
                            .any(|t| t.kind == "sub" && t.selected && Some(t.id) != secondary);
                        panel = panel.child(option("subs-off".into(), "Off".into(), off).on_click(
                            cx.listener(|this, _, _, cx| this.property("sid", "no", cx)),
                        ));
                        panel = panel.child(self.delay_row(true, cx));
                        // A second track shown with the first, as IINA does.
                        let subs: Vec<_> = self
                            .snapshot
                            .tracks
                            .iter()
                            .filter(|track| track.kind == "sub")
                            .cloned()
                            .collect();
                        if !subs.is_empty() {
                            panel = panel.child(
                                div()
                                    .px_2()
                                    .pt_2()
                                    .pb_1()
                                    .text_size(t.font(11.))
                                    .text_color(t.muted)
                                    .child("Second subtitles"),
                            );
                            for track in subs {
                                let id = track.id.to_string();
                                panel = panel.child(
                                    option(
                                        format!("secondary-sid-{id}").into(),
                                        track_label(&track),
                                        secondary == Some(track.id),
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.property("secondary-sid", &id, cx)
                                        },
                                    )),
                                );
                            }
                            panel = panel.child(
                                option("secondary-off".into(), "Off".into(), secondary.is_none())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.property("secondary-sid", "no", cx)
                                    })),
                            );
                        }
                    }
                }
                panel = panel.child(
                    div()
                        .mt_2()
                        .pt_2()
                        .px_1()
                        .pb_1()
                        .border_t_1()
                        .border_color(t.border)
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(self.button(
                            "load-subtitle",
                            Some("captions"),
                            "Load Subtitles…",
                            false,
                            cx,
                            |this, w, cx| this.handle(Control::Subtitle, w, cx),
                        ))
                        .child(self.button(
                            "load-audio",
                            Some("audio-lines"),
                            "Load Audio…",
                            false,
                            cx,
                            |this, w, cx| this.handle(Control::AudioFile, w, cx),
                        ))
                        .child(self.button(
                            "find-subtitles",
                            Some("search"),
                            "Find Online…",
                            false,
                            cx,
                            |this, w, cx| this.find_subtitles(w, cx),
                        ))
                        .child(self.button(
                            "open-equalizer",
                            Some("sliders"),
                            "Equalizer…",
                            false,
                            cx,
                            |this, w, cx| this.handle(Control::Equalizer, w, cx),
                        )),
                );
            }
            Menu::FindSubtitles => {
                panel = panel.child(self.subtitle_search_view(cx));
            }
            Menu::Queue => {
                let heading = |text: &'static str| {
                    div()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .text_size(t.font(11.))
                        .text_color(t.muted)
                        .child(text)
                };
                let chapters = self.snapshot.chapters.clone();
                if !chapters.is_empty() {
                    let position = self.snapshot.position;
                    let current = chapters
                        .iter()
                        .rposition(|chapter| chapter.time <= position + 0.25);
                    panel = panel.child(heading("Chapters"));
                    for (index, chapter) in chapters.into_iter().enumerate() {
                        let title = if chapter.title.is_empty() {
                            format!("Chapter {}", index + 1)
                        } else {
                            chapter.title
                        };
                        let time = chapter.time;
                        panel = panel.child(
                            option(
                                format!("chapter-{index}").into(),
                                format!("{title} · {}", format_time(time)),
                                current == Some(index),
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.handle(Control::SeekTo(time), window, cx)
                                },
                            )),
                        );
                    }
                }
                let items = self.queue.items().to_vec();
                let playing = self.queue.current();
                if !items.is_empty() {
                    panel = panel.child(heading("Videos"));
                }
                let count = items.len();
                for (index, path) in items.into_iter().enumerate().take(200) {
                    let current = playing == Some(index);
                    let open = path.clone();
                    let mut row = h_flex().child(
                        option(format!("queue-{index}").into(), file_title(&path), current)
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.path.as_deref() != Some(open.as_path()) {
                                    this.persist();
                                    this.open(open.clone(), window, cx);
                                }
                            })),
                    );
                    if !current {
                        row = row
                            .when(index > 0, |row| {
                                row.child(self.icon_button(
                                    ("queue-up", index),
                                    "chevron-up",
                                    "Move up",
                                    cx,
                                    move |this, _, cx| {
                                        this.queue.move_item(index, -1);
                                        cx.notify();
                                    },
                                ))
                            })
                            .when(index + 1 < count, |row| {
                                row.child(self.icon_button(
                                    ("queue-down", index),
                                    "chevron-down",
                                    "Move down",
                                    cx,
                                    move |this, _, cx| {
                                        this.queue.move_item(index, 1);
                                        cx.notify();
                                    },
                                ))
                            })
                            .child(self.icon_button(
                                ("queue-remove", index),
                                "x",
                                "Remove from the queue",
                                cx,
                                move |this, _, cx| {
                                    this.queue.remove(index);
                                    cx.notify();
                                },
                            ));
                    }
                    panel = panel.child(row);
                }
                if count > 1 {
                    panel = panel
                        .child(div().mt_1().border_t_1().border_color(t.border))
                        .child(
                            option(
                                "queue-shuffle".into(),
                                "Shuffle".into(),
                                self.queue.shuffled(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                let on = !this.queue.shuffled();
                                let seed = getrandom::u64().unwrap_or(0x2545_f491_4f6c_dd1d);
                                this.queue.set_shuffle(on, seed);
                                cx.notify();
                            })),
                        )
                        .child(
                            option(
                                "queue-repeat".into(),
                                "Repeat all".into(),
                                self.queue.repeat,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.queue.repeat = !this.queue.repeat;
                                cx.notify();
                            })),
                        );
                }
                if count == 0 && self.snapshot.chapters.is_empty() {
                    panel = panel.child(
                        div()
                            .px_2()
                            .pb_2()
                            .text_color(t.muted)
                            .child("Nothing is queued after this video."),
                    );
                }
            }
            Menu::Info => {
                let rows = self.player_media_rows();
                if rows.is_empty() {
                    panel = panel.child(
                        div()
                            .px_2()
                            .pb_2()
                            .text_color(t.muted)
                            .child("Reading the video…"),
                    );
                }
                for (label, value) in rows {
                    panel = panel.child(
                        v_flex()
                            .px_2()
                            .py_1()
                            .child(
                                div()
                                    .text_size(t.font(11.))
                                    .text_color(t.muted)
                                    .child(label),
                            )
                            .child(value),
                    );
                }
            }
            Menu::Equalizer => {
                let preferences = self.store.data.player.clone();
                let mut presets = div().px_1().pb_1().flex().flex_wrap().gap_1();
                for (index, (name, gains)) in EQ_PRESETS.into_iter().enumerate() {
                    presets = presets.child(self.button(
                        ("eq-preset", index),
                        None,
                        name,
                        preferences.equalizer == gains,
                        cx,
                        move |this, _, cx| this.set_player(|p| p.equalizer = gains, cx),
                    ));
                }
                panel = panel.child(presets);
                for (band, frequency) in EQ_BANDS.into_iter().enumerate() {
                    let gain = preferences.equalizer[band];
                    let label = if frequency >= 1000 {
                        format!("{} kHz", frequency / 1000)
                    } else {
                        format!("{frequency} Hz")
                    };
                    panel = panel.child(
                        h_flex()
                            .gap_1()
                            .px_2()
                            .py_0p5()
                            .child(div().flex_1().child(format!("{label}  {gain:+} dB")))
                            .child(self.icon_button(
                                ("eq-less", band),
                                "minus",
                                format!("Lower {label}"),
                                cx,
                                move |this, _, cx| this.set_player(|p| p.step_band(band, -1), cx),
                            ))
                            .child(self.icon_button(
                                ("eq-more", band),
                                "plus",
                                format!("Raise {label}"),
                                cx,
                                move |this, _, cx| this.set_player(|p| p.step_band(band, 1), cx),
                            )),
                    );
                }
                panel = panel.child(h_flex().pt_1().child(self.button(
                    "equalizer-back",
                    Some("arrow-left"),
                    "Back",
                    false,
                    cx,
                    |this, _, cx| {
                        this.menu = Some(Menu::Tracks);
                        cx.notify();
                    },
                )));
            }
            Menu::Speed => {
                let current = self.snapshot.speed;
                for (index, speed) in super::SPEEDS.into_iter().enumerate() {
                    panel = panel.child(
                        option(
                            format!("speed-{index}").into(),
                            if speed == 1. {
                                "Normal".to_owned()
                            } else {
                                format!("{speed}×")
                            },
                            (current - speed).abs() < 0.01,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.handle(Control::SetSpeed(speed), window, cx)
                            },
                        )),
                    );
                }
            }
            Menu::Video => {
                let adjust = self.video_adjust.clone();
                let heading = |text: &'static str| {
                    div()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .text_size(t.font(11.))
                        .text_color(t.muted)
                        .child(text)
                };
                let mut aspects = div().px_1().pb_1().flex().flex_wrap().gap_1();
                for (index, (label, _)) in ASPECTS.iter().enumerate() {
                    aspects = aspects.child(self.button(
                        ("aspect", index),
                        None,
                        *label,
                        adjust.aspect == index,
                        cx,
                        move |this, _, cx| this.adjust_video(|v| v.aspect = index, cx),
                    ));
                }
                let mut crops = div().px_1().pb_1().flex().flex_wrap().gap_1();
                for (index, (label, _)) in CROPS.iter().enumerate() {
                    crops = crops.child(self.button(
                        ("crop", index),
                        None,
                        *label,
                        adjust.crop == index,
                        cx,
                        move |this, _, cx| this.adjust_video(|v| v.crop = index, cx),
                    ));
                }
                panel = panel
                    .child(heading("Aspect ratio"))
                    .child(aspects)
                    .child(heading("Crop"))
                    .child(crops)
                    .child(heading("Orientation"))
                    .child(
                        h_flex()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .child(
                                div()
                                    .flex_1()
                                    .child(format!("Rotation {}°", adjust.rotation)),
                            )
                            .child(self.button(
                                "video-rotate",
                                None,
                                "Rotate 90°",
                                false,
                                cx,
                                |this, _, cx| this.adjust_video(|v| v.rotate(), cx),
                            )),
                    )
                    .child(
                        option("video-flip".into(), "Flip upside down".into(), adjust.flip)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.adjust_video(|v| v.flip = !v.flip, cx)
                            })),
                    )
                    .child(
                        option("video-mirror".into(), "Mirror".into(), adjust.mirror).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.adjust_video(|v| v.mirror = !v.mirror, cx)
                            }),
                        ),
                    )
                    .child(heading("Picture"))
                    .child(
                        option(
                            "video-deinterlace".into(),
                            "Deinterlace".into(),
                            adjust.deinterlace,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.adjust_video(|v| v.deinterlace = !v.deinterlace, cx)
                        })),
                    );
                for (index, color) in Color::ALL.into_iter().enumerate() {
                    panel = panel.child(self.color_row(index, color, cx));
                }
                if !adjust.is_default() {
                    panel = panel.child(
                        div()
                            .mt_2()
                            .pt_2()
                            .px_1()
                            .pb_1()
                            .border_t_1()
                            .border_color(t.border)
                            .child(self.button(
                                "video-reset",
                                Some("rotate-ccw"),
                                "Reset All",
                                false,
                                cx,
                                |this, _, cx| this.adjust_video(|v| *v = Default::default(), cx),
                            )),
                    );
                }
            }
            Menu::Keys => {
                let bindings = &self.store.data.shortcuts;
                let rows = Shortcut::ALL
                    .into_iter()
                    .filter(|shortcut| !bindings.binding(*shortcut).is_empty())
                    .map(|shortcut| {
                        (
                            crate::shortcuts::display(bindings.binding(shortcut)),
                            shortcut.label(),
                        )
                    })
                    .chain([("0 – 9".to_owned(), "Jump to 0–90%")]);
                for (key, action) in rows {
                    panel = panel.child(
                        h_flex()
                            .justify_between()
                            .gap_4()
                            .px_2()
                            .py_1p5()
                            .child(action)
                            .child(div().text_size(t.font(12.)).text_color(t.muted).child(key)),
                    );
                }
                panel = panel.child(
                    div()
                        .px_2()
                        .pt_2()
                        .text_size(t.font(11.))
                        .text_color(t.muted)
                        .child("Change these in Keyboard Shortcuts."),
                );
            }
        }
        Some(panel.into_any_element())
    }
}

/// A track's title, its language, or its number.
fn track_label(track: &crate::playback::Track) -> String {
    if !track.title.is_empty() {
        track.title.clone()
    } else if !track.language.is_empty() {
        track.language.clone()
    } else {
        format!("Track {}", track.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_open_stays_failed_until_the_next_open() {
        let mut open = OpenState::Opening;
        assert!(open.opening());
        // A playback error while waiting fails this open, in place.
        assert_eq!(
            open.fail("Playback failed: unrecognized file format".into()),
            None
        );
        assert_eq!(
            open,
            OpenState::Failed("Playback failed: unrecognized file format".into())
        );
        // Dismissing the banner doesn't touch it, so nothing here can make it
        // look pending again. A later error replaces the reason.
        assert_eq!(
            open.fail("This file could not be opened: /a.mp4".into()),
            None
        );
        assert_eq!(
            open,
            OpenState::Failed("This file could not be opened: /a.mp4".into())
        );
        // The next accepted load starts over.
        open = OpenState::Opening;
        assert_eq!(open.shown(), None);
        assert_eq!(open, OpenState::Shown);
    }

    #[test]
    fn errors_after_the_first_frame_go_to_the_banner() {
        let mut open = OpenState::Opening;
        assert_eq!(open.shown(), None);
        assert_eq!(
            open.fail("Playback event queue overflowed".into()),
            Some("Playback event queue overflowed".into())
        );
        assert_eq!(open, OpenState::Shown);
        // With nothing opening, errors are the banner's too.
        let mut idle = OpenState::Idle;
        assert_eq!(idle.fail("x".into()), Some("x".into()));
        assert_eq!(idle, OpenState::Idle);
    }

    #[test]
    fn a_frame_after_a_failure_wins_and_hands_the_reason_to_the_banner() {
        let mut open = OpenState::Opening;
        assert_eq!(open.fail("Could not display this video. x".into()), None);
        assert_eq!(open.shown(), Some("Could not display this video. x".into()));
        assert_eq!(open, OpenState::Shown);
        assert!(!open.opening());
    }

    #[test]
    fn the_timeline_preview_stays_inside_the_window() {
        let card = PREVIEW_WIDTH + PREVIEW_PAD * 2.;
        // A 1000 px window with a timeline from x = 100 to 900.
        let (timeline, area) = ((100., 800.), (0., 1000.));
        // In the middle it centers on the pointer.
        let left = preview_left(0.5, timeline, area, card);
        assert_eq!(left + 100. + card / 2., 500.);
        // At the very start it stops at the left margin instead of clipping.
        let left = preview_left(0., timeline, area, card);
        assert_eq!(left + 100., PREVIEW_MARGIN);
        // At the very end it stops at the right margin.
        let left = preview_left(1., timeline, area, card);
        assert_eq!(left + 100. + card, 1000. - PREVIEW_MARGIN);
        // A timeline that runs edge to edge clamps the same way.
        let left = preview_left(0.01, (0., 1000.), area, card);
        assert_eq!(left, PREVIEW_MARGIN);
        // A window narrower than the card centers it.
        let left = preview_left(0.9, (10., 160.), (0., 180.), card);
        assert_eq!(left + 10. + card / 2., 90.);
    }
}
