//! Picture in picture: the playing video in a small window that stays above
//! other windows, so the library stays usable while playback continues.
//!
//! GPUI 0.2.2 cannot change a window's level after creation, so this is a
//! separate pop-up window: a floating panel on macOS, a tool window on
//! Windows, and a notification-type window on X11, which window managers
//! keep above others. Wayland has no always-on-top request; there it is an
//! ordinary small window. The main view keeps the player; this window draws
//! its frames and asks it to render at this window's size.

use super::*;
use crate::i18n::{tr, trf};
use crate::motion::{self, Fade};
use gpui::{
    App, WeakEntity, WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowHandle,
    WindowKind, WindowOptions, point, size,
};

const PIP_SIZE: (f32, f32) = (480., 270.);
const PIP_MARGIN: f32 = 24.;

pub(super) struct PipView {
    a11y: crate::a11y::Tree,
    flick: WeakEntity<Flick>,
    focus: FocusHandle,
    /// The hover controls and their dimmer; reverses from where it is when
    /// the pointer comes back mid-fade.
    chrome: Fade,
}

impl Flick {
    /// Opens picture in picture, or returns to the player if it is open.
    pub(super) fn toggle_pip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pip.is_some() {
            self.close_pip(true, cx);
            return;
        }
        if self.source().is_none() || !self.file_loaded {
            return;
        }
        let display = window.display(cx);
        let area = display
            .as_ref()
            .map(|display| display.bounds())
            .unwrap_or_else(|| window.bounds());
        let (width, height) = PIP_SIZE;
        let origin = point(
            area.right() - px(width + PIP_MARGIN),
            area.bottom() - px(height + PIP_MARGIN * 2.),
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                origin,
                size(px(width), px(height)),
            ))),
            titlebar: None,
            kind: WindowKind::PopUp,
            focus: false,
            is_movable: true,
            is_resizable: true,
            is_minimizable: false,
            display_id: display.as_ref().map(|display| display.id()),
            window_min_size: Some(size(px(240.), px(135.))),
            window_decorations: Some(WindowDecorations::Client),
            // On Wayland the video is a sub-surface beneath this window
            // (see `wayland_video`), which shows through only where a
            // transparent window paints nothing, even with server-side
            // decorations.
            window_background: if cfg!(target_os = "linux") {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            },
            app_id: Some("flick".into()),
            #[cfg(windows)]
            show: false,
            ..Default::default()
        };
        let flick = cx.entity().downgrade();
        // The window's first render reads this view, so open it after this
        // update finishes.
        App::defer(cx, move |cx| {
            let view = flick.clone();
            let opened = cx.open_window(options, |window, cx| {
                cx.new(|cx| PipView::new(view, window, cx))
            });
            let _ = flick.update(cx, |this, cx| {
                match opened {
                    // The main window's placeholder already says where
                    // the video went.
                    Ok(handle) => {
                        this.pip = Some(handle);
                        let native = this.native_video.clone();
                        let _ = handle.update(cx, |_, window, _| {
                            if let Some(native) = native {
                                native.attach(window);
                            }
                            #[cfg(windows)]
                            window.activate_window();
                        });
                    }
                    Err(error) => {
                        this.error = Some(trf(
                            "Picture in picture could not open. {0}",
                            &[&format_args!("{:#}", error)],
                        ));
                    }
                }
                cx.notify();
            });
        });
    }

    /// Closes the window. With `restore`, the main window shows the player.
    pub(super) fn close_pip(&mut self, restore: bool, cx: &mut Context<Self>) {
        let Some(handle) = self.pip.take() else {
            return;
        };
        // Its own Back to Flick button and Escape call this while GPUI is
        // updating that window, when it cannot be updated again, so remove
        // it once the event is handled. Frames shared with the window leave
        // its sprite atlas with it.
        // The video goes back to the main window before its window closes.
        // Restoring focuses the main window there too: its own menu can
        // call this while GPUI is updating it.
        let native = self.native_video.clone();
        let main = self.main_window;
        let restored = (restore && self.source().is_some()).then(|| self.focus.clone());
        App::defer(cx, move |cx| {
            if let (Some(native), Some(main)) = (native, main) {
                let _ = main.update(cx, |_, window, _| native.attach(window));
            }
            if let (Some(focus), Some(main)) = (restored, main) {
                let _ = main.update(cx, |_, window, _| {
                    focus.focus(window);
                    window.activate_window();
                });
            }
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
        if restore && self.source().is_some() {
            self.view = View::Player;
            // As in `leave_library_for_player`.
            self.capturing = None;
            self.settings_menu.close();
            self.clear_settings_search(cx);
        }
        cx.notify();
    }

    /// Releases a replaced frame from the picture-in-picture window too.
    pub(super) fn drop_pip_image(&self, image: &Arc<RenderImage>, cx: &mut App) {
        if let Some(handle) = self.pip {
            let image = image.clone();
            let _ = handle.update(cx, |_, window, _| window.drop_image(image));
        }
    }

    /// The physical size frames render at while picture in picture is open.
    pub(super) fn pip_target(&self, cx: &mut App) -> Option<(u32, u32)> {
        let handle = self.pip?;
        let (bounds, scale) = handle
            .update(cx, |_, window, _| {
                (window.viewport_size(), window.scale_factor())
            })
            .ok()?;
        Some(flick_core::presentation::target_size(
            f32::from(bounds.width),
            f32::from(bounds.height),
            scale,
        ))
    }
}

impl PipView {
    fn new(flick: WeakEntity<Flick>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if let Some(flick) = flick.upgrade() {
            // Redraw whenever the player publishes a frame or state.
            cx.observe(&flick, |_, _, cx| cx.notify()).detach();
        }
        window.set_window_title("Picture in Picture — Flick");
        // Windows destroys a window's child windows with it, the video's
        // and libmpv's among them, so the video goes back to the main
        // window first, however this one is closed.
        #[cfg(target_os = "windows")]
        {
            let flick = flick.clone();
            window.on_window_should_close(cx, move |_, cx| {
                let held = flick.upgrade().map(|flick| {
                    let flick = flick.read(cx);
                    (flick.native_video.clone(), flick.main_window)
                });
                if let Some((Some(native), Some(main))) = held {
                    let _ = main.update(cx, |_, window, _| native.attach(window));
                }
                true
            });
        }
        let focus = cx.focus_handle();
        focus.focus(window);
        Self {
            a11y: Default::default(),
            flick,
            focus,
            chrome: Fade::at(0.),
        }
    }

    fn flick(&self, cx: &mut App, f: impl FnOnce(&mut Flick, &mut Context<Flick>)) {
        if let Some(flick) = self.flick.upgrade() {
            flick.update(cx, f);
        }
    }
}

impl Render for PipView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.a11y.begin(window, cx);
        let covered = if self.chrome.visible() { 48. } else { 0. };
        let (frame, playing, title, mut buffering, native, subtitles) = self
            .flick
            .upgrade()
            .map(|flick| {
                let flick = flick.read(cx);
                (
                    Some(flick.video_frame.clone()),
                    flick.playing(),
                    flick.source().map(Source::title).unwrap_or_default(),
                    flick.buffering_fade.clone(),
                    flick
                        .native_video
                        .clone()
                        .filter(|_| flick.native_picture_shown()),
                    flick.subtitle_overlay(covered),
                )
            })
            .unwrap_or_else(|| (None, false, String::new(), Fade::at(0.), None, None));
        let t = cx.theme().clone();
        // Reduce motion turned on mid-fade lands both fades where they are
        // heading, on this render.
        if t.reduce_motion {
            self.chrome.settle();
            buffering.settle();
        }
        // Both fades run on their own clocks; this view asks for its own
        // frames while they move.
        let chrome = self.chrome.frame(window);
        let buffering = buffering.frame(window);
        // On their way out the controls are inert: no clicks, hovers, or
        // tooltips. A press then moves the window, as it does elsewhere.
        let accessible = crate::announce::screen_reader_active();
        let live = accessible || self.chrome.target() > 0.;
        let control = |id: &'static str, name: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(36.))
                .rounded_full()
                .bg(rgba(0x00000099))
                .when(live, |d| {
                    d.hover(|s| s.bg(rgba(0x000000cc)))
                        .cursor_pointer()
                        .tooltip(move |_, cx| cx.new(|_| Hint(label.into())).into())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                })
                .child(icon(name, 18., rgb(0xffffff)))
        };
        div()
            .id("pip")
            .relative()
            .size_full()
            // Over a picture on the GPU layer, nothing opaque is painted.
            .when(native.is_none(), |d| d.bg(rgb(0x000000)))
            .when_some(native, |d, native| {
                let flick = self.flick.clone();
                d.child(
                    canvas(
                        move |bounds, window, cx| {
                            if let Some(flick) = flick.upgrade() {
                                flick.read(cx).place_native_picture(&native, bounds, window);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
            })
            .font_family(t.font.clone())
            .text_color(rgb(0xffffff))
            .track_focus(&self.focus)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                let reduce_motion = cx.theme().reduce_motion;
                if *hovered {
                    this.chrome.retarget(1., motion::PANEL_IN, reduce_motion);
                } else {
                    this.chrome.retarget(0., motion::PANEL_OUT, reduce_motion);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    // A press while the controls fade out counts as the
                    // pointer coming back.
                    if this.chrome.target() == 0. {
                        this.chrome
                            .retarget(1., motion::PANEL_IN, cx.theme().reduce_motion);
                        cx.notify();
                    }
                    window.start_window_move();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "space" => this.flick(cx, |flick, cx| {
                        flick.command(&["cycle", "pause"], cx);
                    }),
                    "escape" => this.flick(cx, |flick, cx| flick.close_pip(true, cx)),
                    _ => return,
                }
                let _ = window;
                cx.stop_propagation();
            }))
            .when_some(frame, |d, frame| d.child(frame))
            .children(subtitles)
            .when(buffering > 0., |d| {
                d.child(h_flex().absolute().inset_0().justify_center().child(
                    player_ui::buffering_pill(&t, "pip-buffering-spinner", 12.).opacity(buffering),
                ))
            })
            .when(accessible || self.chrome.visible(), |d| {
                d.child(
                    v_flex()
                        .absolute()
                        .inset_0()
                        .justify_between()
                        .p_2()
                        .bg(rgba(0x00000040))
                        .opacity(if accessible { 1. } else { chrome })
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_size(t.font(12.))
                                        .child(title),
                                )
                                .child(
                                    control("pip-return", "maximize", tr("Back to Flick (Esc)"))
                                        .when(live, |d| {
                                            d.a11y_click(
                                                A11y::button(
                                                    "pip-return",
                                                    tr("Back to Flick (Esc)"),
                                                ),
                                                cx.listener(|this, _, _, cx| {
                                                    this.flick(cx, |flick, cx| {
                                                        flick.close_pip(true, cx)
                                                    })
                                                }),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            h_flex().justify_center().child(
                                control(
                                    "pip-play",
                                    if playing { "pause" } else { "play" },
                                    if playing {
                                        tr("Pause (Space)")
                                    } else {
                                        tr("Play (Space)")
                                    },
                                )
                                .when(live, |d| {
                                    // A button named for what it does, as
                                    // in the player's controls.
                                    d.a11y_click(
                                        A11y::button(
                                            "pip-play",
                                            if playing {
                                                tr("Pause (Space)")
                                            } else {
                                                tr("Play (Space)")
                                            },
                                        ),
                                        cx.listener(|this, _, _, cx| {
                                            this.flick(cx, |flick, cx| {
                                                flick.command(&["cycle", "pause"], cx);
                                            })
                                        }),
                                    )
                                }),
                            ),
                        ),
                )
            })
    }
}

impl Focusable for PipView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub(super) type PipHandle = WindowHandle<PipView>;
