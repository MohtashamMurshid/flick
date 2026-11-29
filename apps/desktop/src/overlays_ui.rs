//! Feedback and overlays drawn over every view: the toast that shows status
//! messages, entrances for panels and menus, dialogs fading out, and the
//! target shown while files are dragged over the window.
//!
//! The state here decides what appears, when, and whether it animates. It is
//! plain data, tested without a window. `.claude/skills/gpui-motion` and
//! `.claude/skills/gpui-states` explain the rules: nothing the keyboard
//! starts animates, a toast's text can change without replaying its
//! entrance, and something on its way out takes no input.

use super::{chrome_ui::popover, *};
use crate::motion;
use gpui::{AnyElement, DispatchPhase, FileDropEvent, FontWeight, Rgba};

/// Where the toast is in its life.
#[derive(Clone, Debug, PartialEq)]
enum ToastPhase {
    Hidden,
    /// On screen. `animate` is whether its entrance plays.
    Shown {
        text: SharedString,
        animate: bool,
    },
    /// Fading out after its message ended.
    Leaving {
        text: SharedString,
        since: Instant,
    },
}

/// The status toast: one at a time, keyed on appearing, not on its text.
#[derive(Debug)]
pub(super) struct Toast {
    /// Counts appearances. An entrance is keyed on this, so it plays when a
    /// toast appears and not when a showing toast's text changes.
    generation: u64,
    phase: ToastPhase,
}

impl Default for Toast {
    fn default() -> Self {
        Self {
            generation: 0,
            phase: ToastPhase::Hidden,
        }
    }
}

/// What the toast host draws this frame.
#[derive(Debug, PartialEq)]
pub(super) enum ToastView<'a> {
    Shown {
        text: &'a SharedString,
        generation: u64,
        animate: bool,
    },
    Leaving {
        text: &'a SharedString,
        generation: u64,
    },
}

impl Toast {
    /// Follows the status message for this frame. A message appearing, or
    /// coming back while the last one fades, is a new toast. A new text
    /// while one shows only replaces the text, so a run of volume steps is
    /// one toast. With `reduce_motion`, a toast goes at once.
    pub(super) fn follow(
        &mut self,
        status: Option<&SharedString>,
        animate: bool,
        reduce_motion: bool,
        now: Instant,
    ) {
        let phase = std::mem::replace(&mut self.phase, ToastPhase::Hidden);
        self.phase = match (status, phase) {
            (Some(text), ToastPhase::Shown { animate, .. }) => ToastPhase::Shown {
                text: text.clone(),
                animate,
            },
            (Some(text), _) => {
                self.generation += 1;
                ToastPhase::Shown {
                    text: text.clone(),
                    animate: animate && !reduce_motion,
                }
            }
            (None, ToastPhase::Shown { text, .. }) if !reduce_motion => {
                ToastPhase::Leaving { text, since: now }
            }
            (None, ToastPhase::Leaving { text, since })
                if !reduce_motion && now.saturating_duration_since(since) < motion::NOTICE_OUT =>
            {
                ToastPhase::Leaving { text, since }
            }
            (None, _) => ToastPhase::Hidden,
        };
    }

    pub(super) fn view(&self) -> Option<ToastView<'_>> {
        match &self.phase {
            ToastPhase::Hidden => None,
            ToastPhase::Shown { text, animate } => Some(ToastView::Shown {
                text,
                generation: self.generation,
                animate: *animate,
            }),
            ToastPhase::Leaving { text, .. } => Some(ToastView::Leaving {
                text,
                generation: self.generation,
            }),
        }
    }

    /// A toast that has finished fading out, still waiting for a frame to
    /// remove it.
    pub(super) fn faded(&self, now: Instant) -> bool {
        matches!(&self.phase, ToastPhase::Leaving { since, .. }
            if now.saturating_duration_since(*since) >= motion::NOTICE_OUT)
    }
}

/// Follows one overlay or notice: whether it is showing, when it appeared,
/// and whether that appearance animates. `key` tells one appearance from the
/// next: a menu at another position, a panel on the other side, or an error
/// with other words is a new appearance.
#[derive(Debug, Default)]
pub(super) struct Presence {
    key: Option<u64>,
    generation: u64,
    animate: bool,
    since: Option<Instant>,
}

impl Presence {
    /// Call once a frame with what is showing, `None` when nothing is.
    /// `animate` counts only when something new appears.
    pub(super) fn follow(&mut self, key: Option<u64>, animate: bool, now: Instant) {
        if key == self.key {
            return;
        }
        if key.is_some() {
            self.generation += 1;
            self.animate = animate;
            self.since = Some(now);
        } else {
            self.since = None;
        }
        self.key = key;
    }

    /// The generation to key an entrance on, while one should play.
    pub(super) fn entrance(&self) -> Option<u64> {
        (self.key.is_some() && self.animate).then_some(self.generation)
    }

    /// Opacity for a fade timed from the appearance, not from when the
    /// element was mounted, so a page switch or a virtual list remounting
    /// it never replays the fade.
    pub(super) fn opacity(&self, duration: Duration, now: Instant) -> f32 {
        match self.since {
            Some(since) if self.animate => {
                let t = now.saturating_duration_since(since).as_secs_f32()
                    / duration.as_secs_f32().max(f32::EPSILON);
                if t >= 1. { 1. } else { motion::ease_out()(t) }
            }
            _ => 1.,
        }
    }

    /// Still fading in: ask for another frame.
    pub(super) fn fading(&self, duration: Duration, now: Instant) -> bool {
        self.animate
            && self
                .since
                .is_some_and(|since| now.saturating_duration_since(since) < duration)
    }
}

/// How a dialog is drawn this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum DialogMotion {
    /// No entrance: reduce motion, opened from the keyboard, or already in.
    Static,
    /// Fading in; the entrance is keyed on the dialog, so it plays once.
    Enter,
    /// Fading out after it closed, inert. The number keys this exit.
    Closing(u64),
}

/// One dialog's open and closing phases. GPUI drops an element the frame it
/// stops being drawn, so the dialog's last contents are kept and drawn,
/// inert, while it fades out.
#[derive(Debug)]
pub(super) struct Dialog<V> {
    current: Option<V>,
    animate: bool,
    closing: Option<(V, u64)>,
    generation: u64,
}

impl<V> Default for Dialog<V> {
    fn default() -> Self {
        Self {
            current: None,
            animate: false,
            closing: None,
            generation: 0,
        }
    }
}

impl<V: Clone> Dialog<V> {
    /// Follows the dialog's contents for this frame. Returns the generation
    /// of a closing phase that just began, so its caller can end it after
    /// [`motion::DIALOG_OUT`].
    pub(super) fn follow(
        &mut self,
        open: Option<&V>,
        animate: bool,
        reduce_motion: bool,
    ) -> Option<u64> {
        match open {
            Some(view) => {
                if self.current.is_none() {
                    self.animate = animate && !reduce_motion;
                    // Opened again while fading out: the new one replaces it.
                    self.closing = None;
                }
                self.current = Some(view.clone());
                None
            }
            None => {
                let last = self.current.take()?;
                if reduce_motion {
                    return None;
                }
                self.generation += 1;
                self.closing = Some((last, self.generation));
                Some(self.generation)
            }
        }
    }

    /// The open dialog's contents.
    pub(super) fn current(&self) -> Option<&V> {
        self.current.as_ref()
    }

    pub(super) fn motion(&self) -> DialogMotion {
        if self.animate {
            DialogMotion::Enter
        } else {
            DialogMotion::Static
        }
    }

    /// The closed dialog still fading out.
    pub(super) fn closing(&self) -> Option<(&V, u64)> {
        self.closing
            .as_ref()
            .map(|(view, generation)| (view, *generation))
    }

    /// Ends the closing phase `generation` started. True when it was still
    /// running; a reopen since then has already replaced it.
    pub(super) fn finish(&mut self, generation: u64) -> bool {
        if self.closing.as_ref().is_some_and(|(_, g)| *g == generation) {
            self.closing = None;
            true
        } else {
            false
        }
    }
}

/// Player panels open beside the button that opened them: the title bar's
/// at the top right, the control bar's above it.
pub(super) fn panel_from_titlebar(menu: Menu) -> bool {
    matches!(menu, Menu::Queue | Menu::Info | Menu::Keys)
}

/// A context menu's identity: a menu opened somewhere else is a new one.
fn point_key(point: gpui::Point<Pixels>) -> u64 {
    (u64::from(f32::from(point.x).to_bits()) << 32) | u64::from(f32::from(point.y).to_bits())
}

fn text_key(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// The motion state of everything in this module.
#[derive(Default)]
pub(super) struct Overlays {
    pub(super) toast: Toast,
    /// The open player panel.
    pub(super) panel: Presence,
    /// Where the title bar's panel buttons were last drawn.
    pub(super) panel_trigger: Rc<Cell<Bounds<Pixels>>>,
    /// A card's, a remote card's, or a Downloads row's context menu.
    pub(super) card_menu: Presence,
    pub(super) search_menu: Presence,
    /// The library's error banner, keyed on its words.
    pub(super) error: Presence,
    pub(super) update_notice: Presence,
    pub(super) transfers_notice: Presence,
    pub(super) library_dialog: Dialog<library_files_ui::LibraryDeleteView>,
    pub(super) transfer_dialog: Dialog<library_ui::PendingDelete>,
    /// The last input was a key press. Anything it opens appears at once.
    pub(super) keyboard_input: bool,
}

impl Flick {
    /// Brings overlay and notice state up to date before a frame is built.
    /// Runs first in `render`, so an open or close from the event that led
    /// to this frame is seen with the input that caused it.
    pub(super) fn follow_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let reduce_motion = cx.theme().reduce_motion;
        // Pointer-started overlays may animate; keyboard-started ones never do.
        let pointer = !self.overlays.keyboard_input && !reduce_motion;
        let status = self.status.as_ref().map(|(text, _)| text);
        self.overlays
            .toast
            .follow(status, pointer, reduce_motion, now);

        let panel = self
            .menu
            .filter(|_| self.view == View::Player)
            .map(|menu| u64::from(panel_from_titlebar(menu)));
        self.overlays.panel.follow(panel, pointer, now);
        let menu_at = self
            .card_menu
            .as_ref()
            .map(|menu| menu.position)
            .or_else(|| self.remote_ui.menu.as_ref().map(|menu| menu.position))
            .or_else(|| self.transfer_menu.as_ref().map(|menu| menu.position));
        self.overlays
            .card_menu
            .follow(menu_at.map(point_key), pointer, now);
        let search = self.view == View::Library
            && self.search_menu
            && self.palette.is_none()
            && !self.query.trim().is_empty();
        self.overlays
            .search_menu
            .follow(search.then_some(0), pointer, now);

        // Notices come from the system as often as from input, so they fade
        // in unless motion is reduced.
        let library = self.view == View::Library;
        let error = self.error.as_deref().filter(|_| library).map(text_key);
        self.overlays.error.follow(error, !reduce_motion, now);
        let update = (library && self.announced_update().is_some()).then_some(0);
        self.overlays
            .update_notice
            .follow(update, !reduce_motion, now);
        let unavailable = library
            && matches!(
                self.transfer_availability,
                crate::services::TransferAvailability::Unavailable { .. }
            );
        self.overlays
            .transfers_notice
            .follow(unavailable.then_some(0), !reduce_motion, now);

        let library_dialog = self.library_delete_view();
        if let Some(generation) =
            self.overlays
                .library_dialog
                .follow(library_dialog.as_ref(), pointer, reduce_motion)
        {
            self.dialog_closed(window, cx, move |this| {
                this.overlays.library_dialog.finish(generation)
            });
        }
        let transfer_dialog = self.pending_transfer_delete();
        if let Some(generation) =
            self.overlays
                .transfer_dialog
                .follow(transfer_dialog.as_ref(), pointer, reduce_motion)
        {
            self.dialog_closed(window, cx, move |this| {
                this.overlays.transfer_dialog.finish(generation)
            });
        }
    }

    /// A dialog closed and is fading out. Focus leaves it now, not when the
    /// fade ends, and the fading copy goes after [`motion::DIALOG_OUT`].
    fn dialog_closed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        finish: impl FnOnce(&mut Self) -> bool + 'static,
    ) {
        if window
            .focused(cx)
            .is_some_and(|focused| self.is_control_handle(&focused))
        {
            self.focus.focus(window);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(motion::DIALOG_OUT).await;
            let _ = this.update(cx, |this, cx| {
                if finish(this) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The open dialogs, and any still fading out beneath them.
    pub(super) fn dialog_layers(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let overlays = &self.overlays;
        let mut layers = Vec::new();
        if let Some((view, generation)) = overlays.library_dialog.closing() {
            layers.push(self.library_delete_dialog(view, DialogMotion::Closing(generation), cx));
        }
        if let Some((pending, generation)) = overlays.transfer_dialog.closing() {
            layers.push(self.transfer_delete_dialog(
                pending,
                DialogMotion::Closing(generation),
                cx,
            ));
        }
        if let Some(view) = overlays.library_dialog.current() {
            layers.push(self.library_delete_dialog(view, overlays.library_dialog.motion(), cx));
        }
        if let Some(pending) = overlays.transfer_dialog.current() {
            layers.push(self.transfer_delete_dialog(
                pending,
                overlays.transfer_dialog.motion(),
                cx,
            ));
        }
        layers
    }

    /// The status toast: bottom center over the library, under the title
    /// bar over a video. It takes no input, so it never covers a click.
    pub(super) fn toast_host(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let view = self.overlays.toast.view()?;
        let t = cx.theme();
        let over_video = self.view == View::Player;
        let room = f32::from(window.viewport_size().width)
            - if self.view == View::Library {
                t.sidebar_width
            } else {
                0.
            };
        let width = (room - 32.).clamp(160., 520.);
        let text = match &view {
            ToastView::Shown { text, .. } | ToastView::Leaving { text, .. } => (*text).clone(),
        };
        let pill = if over_video {
            div()
                .px_3()
                .py_1p5()
                .rounded(px(16.))
                .bg(rgba(0x000000b3))
                .text_color(rgb(0xffffff))
                .font_weight(FontWeight::SEMIBOLD)
        } else {
            popover(t)
                .px_3()
                .py_2()
                .text_size(t.font(t.text_size))
                .font_weight(FontWeight::MEDIUM)
        }
        .max_w(px(width))
        .child(text);
        let host = h_flex().absolute().left_0().right_0().justify_center();
        let host = match self.view {
            View::Player => host.top(px(t.titlebar_height.max(44.) + 12.)),
            // Centered on the page, beside the sidebar.
            View::Library => host.left(px(t.sidebar_width)).bottom(px(24.)),
            View::Onboarding => host.bottom(px(24.)),
        }
        .child(pill);
        // From the edge it sits against.
        let travel = if over_video {
            -motion::SLIDE
        } else {
            motion::SLIDE
        };
        Some(match view {
            ToastView::Shown {
                generation,
                animate: true,
                ..
            } => motion::enter(
                host,
                ("toast-in", generation),
                motion::NOTICE_IN,
                travel,
                false,
            ),
            ToastView::Shown { .. } => host.into_any_element(),
            ToastView::Leaving { generation, .. } => motion::exit(
                host,
                ("toast-out", generation),
                motion::NOTICE_OUT,
                0.,
                false,
            ),
        })
    }

    /// While files are dragged over the window: an accent ring, a light
    /// tint, and what dropping does. Shown exactly where a drop lands on the
    /// window's `on_drop`, and styled only: it doesn't animate.
    pub(super) fn drop_target(&self, cx: &App) -> Vec<AnyElement> {
        let t = cx.theme();
        let label = if self.view == View::Library {
            "Drop to add to library"
        } else {
            "Drop to play"
        };
        let target = div()
            .absolute()
            .inset_0()
            .p(px(6.))
            .invisible()
            // GPUI applies drag styles only to an element with a hit area.
            // This one blocks nothing, and exists only during a drag, so
            // it's hovered exactly where the window's `on_drop` would get
            // the drop: not over a dialog or menu.
            .when(cx.has_active_drag(), |target| {
                target.on_mouse_move(|_, _, _| {})
            })
            .drag_over::<ExternalPaths>(|style, _, _, _| style.visible())
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(t.card_radius.max(8.)))
                    .border_2()
                    .border_color(t.accent)
                    .bg(Rgba {
                        a: 0.08,
                        ..t.accent
                    })
                    .child(
                        popover(t)
                            .px_4()
                            .py_2()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t.case(label)),
                    ),
            );
        // GPUI redraws on every drag move and on the drop, but not when the
        // drag leaves the window, which would leave the target showing.
        let exit = canvas(
            |_, _, _| {},
            |_, _, window, _| {
                window.on_mouse_event(|event: &FileDropEvent, phase, window, _| {
                    if phase == DispatchPhase::Bubble && matches!(event, FileDropEvent::Exited) {
                        window.refresh();
                    }
                });
            },
        )
        .absolute()
        .size_0();
        vec![target.into_any_element(), exit.into_any_element()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(toast: &Toast) -> Option<(String, u64, bool)> {
        match toast.view()? {
            ToastView::Shown {
                text,
                generation,
                animate,
            } => Some((text.to_string(), generation, animate)),
            ToastView::Leaving { .. } => None,
        }
    }

    #[test]
    fn a_toast_replays_its_entrance_only_when_it_appears() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut toast = Toast::default();
        toast.follow(None, true, false, t0);
        assert_eq!(toast.view(), None);
        // Appearing starts entrance 1.
        toast.follow(Some(&"Volume 51%".into()), true, false, t0);
        assert_eq!(shown(&toast), Some(("Volume 51%".into(), 1, true)));
        // Scroll-wheel steps change the words, not the entrance.
        for step in 52..60 {
            toast.follow(Some(&format!("Volume {step}%").into()), true, false, t0);
        }
        assert_eq!(shown(&toast), Some(("Volume 59%".into(), 1, true)));
        // The message ends: the last words fade out.
        toast.follow(None, true, false, t0 + ms(1500));
        assert!(matches!(
            toast.view(),
            Some(ToastView::Leaving { generation: 1, .. })
        ));
        assert!(!toast.faded(t0 + ms(1550)));
        // A message during the fade is a new toast with a new entrance.
        toast.follow(Some(&"Plays next".into()), true, false, t0 + ms(1560));
        assert_eq!(shown(&toast), Some(("Plays next".into(), 2, true)));
        // It ends and finishes fading; the next frame removes it.
        toast.follow(None, true, false, t0 + ms(3000));
        assert!(toast.faded(t0 + ms(3000) + motion::NOTICE_OUT));
        toast.follow(None, true, false, t0 + ms(3000) + motion::NOTICE_OUT);
        assert_eq!(toast.view(), None);
    }

    #[test]
    fn keyboard_and_reduced_motion_toasts_appear_and_go_at_once() {
        let t0 = Instant::now();
        let mut toast = Toast::default();
        // A key press: no entrance, even if the toast later updates from
        // the pointer.
        toast.follow(Some(&"2×".into()), false, false, t0);
        assert_eq!(shown(&toast), Some(("2×".into(), 1, false)));
        toast.follow(Some(&"1.5×".into()), true, false, t0);
        assert_eq!(shown(&toast), Some(("1.5×".into(), 1, false)));
        // Reduce motion: no entrance and no fade out.
        let mut toast = Toast::default();
        toast.follow(Some(&"Moved to Trash".into()), true, true, t0);
        assert_eq!(shown(&toast), Some(("Moved to Trash".into(), 1, false)));
        toast.follow(None, true, true, t0);
        assert_eq!(toast.view(), None);
    }

    #[test]
    fn a_presence_counts_appearances_by_key() {
        let t0 = Instant::now();
        let mut menu = Presence::default();
        assert_eq!(menu.entrance(), None);
        menu.follow(Some(7), true, t0);
        assert_eq!(menu.entrance(), Some(1));
        // Still open: the same entrance.
        menu.follow(Some(7), false, t0);
        assert_eq!(menu.entrance(), Some(1));
        // Opened at another position in the same frame: a new entrance.
        menu.follow(Some(9), true, t0);
        assert_eq!(menu.entrance(), Some(2));
        // Opened from the keyboard: none.
        menu.follow(None, true, t0);
        menu.follow(Some(9), false, t0);
        assert_eq!(menu.entrance(), None);
    }

    #[test]
    fn a_notice_fade_is_timed_from_its_appearance() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut notice = Presence::default();
        notice.follow(Some(1), true, t0);
        assert_eq!(notice.opacity(motion::NOTICE_IN, t0), 0.);
        assert!(notice.fading(motion::NOTICE_IN, t0 + ms(80)));
        let mid = notice.opacity(motion::NOTICE_IN, t0 + ms(80));
        assert!(mid > 0.5 && mid < 1., "{mid}");
        assert_eq!(notice.opacity(motion::NOTICE_IN, t0 + ms(400)), 1.);
        assert!(!notice.fading(motion::NOTICE_IN, t0 + ms(400)));
        // Following again (a remount, a page switch) doesn't restart it.
        notice.follow(Some(1), true, t0 + ms(400));
        assert_eq!(notice.opacity(motion::NOTICE_IN, t0 + ms(400)), 1.);
        // Other words replace it: it fades in again.
        notice.follow(Some(2), true, t0 + ms(500));
        assert_eq!(notice.opacity(motion::NOTICE_IN, t0 + ms(500)), 0.);
        // Without animation it is simply there.
        let mut still = Presence::default();
        still.follow(Some(1), false, t0);
        assert_eq!(still.opacity(motion::NOTICE_IN, t0), 1.);
        assert!(!still.fading(motion::NOTICE_IN, t0));
    }

    #[test]
    fn a_dialog_fades_out_with_its_last_contents_and_only_its_own_timer_ends_it() {
        let mut dialog = Dialog::<&str>::default();
        assert_eq!(dialog.follow(None, true, false), None);
        assert_eq!(dialog.follow(Some(&"Checking…"), true, false), None);
        assert_eq!(dialog.motion(), DialogMotion::Enter);
        assert_eq!(dialog.follow(Some(&"Move to Trash?"), true, false), None);
        // Closing keeps the last contents for the fade.
        let first = dialog.follow(None, true, false).expect("closing begins");
        assert_eq!(dialog.closing(), Some((&"Move to Trash?", first)));
        assert_eq!(dialog.current(), None);
        // Reopened from the keyboard during the fade: the fading copy goes,
        // and the new one has no entrance.
        assert_eq!(dialog.follow(Some(&"Checking…"), false, false), None);
        assert_eq!(dialog.closing(), None);
        assert_eq!(dialog.motion(), DialogMotion::Static);
        // The first close's timer finds nothing of its own to end.
        assert!(!dialog.finish(first));
        let second = dialog.follow(None, true, false).expect("closing begins");
        assert_ne!(first, second);
        assert!(!dialog.finish(first));
        assert!(dialog.finish(second));
        assert_eq!(dialog.closing(), None);
        // Reduce motion: no entrance and no closing phase.
        dialog.follow(Some(&"Checking…"), true, true);
        assert_eq!(dialog.motion(), DialogMotion::Static);
        assert_eq!(dialog.follow(None, true, true), None);
        assert_eq!(dialog.closing(), None);
    }

    #[test]
    fn title_bar_panels_open_from_the_top() {
        assert!(panel_from_titlebar(Menu::Queue));
        assert!(panel_from_titlebar(Menu::Info));
        assert!(panel_from_titlebar(Menu::Keys));
        assert!(!panel_from_titlebar(Menu::Tracks));
        assert!(!panel_from_titlebar(Menu::Speed));
        assert!(!panel_from_titlebar(Menu::Equalizer));
    }
}
