//! Feedback and overlays drawn over every view: the toast that shows status
//! messages, entrances for panels and menus, dialogs fading out, and the
//! target shown while files are dragged over the window.
//!
//! The state here decides what appears, when, and whether it animates. It is
//! plain data, tested without a window. `.claude/skills/gpui-motion` and
//! `.claude/skills/gpui-states` explain the rules: nothing the keyboard
//! starts animates, a toast's text can change without replaying its
//! entrance, something on its way out takes no input, and Reduce Motion
//! applies to motion already running, not only to what appears next.

use super::{chrome_ui::popover, *};
use crate::motion;
use gpui::{
    AnyElement, DispatchPhase, Element, FileDropEvent, FontWeight, GlobalElementId, HitboxBehavior,
    HitboxId, InspectorElementId, LayoutId, MouseDownEvent, MouseMoveEvent, Rgba, ScrollWheelEvent,
    Subscription, anchored, point,
};

/// An opacity heading somewhere, timed from explicit instants so its
/// reversals can be tested. It can turn around mid-flight from wherever it
/// is, like [`motion::Fade`].
#[derive(Clone, Copy, Debug)]
struct Level {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
}

impl Level {
    fn at(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            start: now,
            duration: Duration::from_millis(1),
        }
    }

    fn value(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.start).as_secs_f32();
        let t = (elapsed / self.duration.as_secs_f32().max(f32::EPSILON)).min(1.);
        self.from + (self.to - self.from) * motion::ease_out()(t)
    }

    fn running(&self, now: Instant) -> bool {
        self.from != self.to && now.saturating_duration_since(self.start) < self.duration
    }

    /// Heads for `to` from where it is now, so turning around never blinks.
    fn retarget(&mut self, to: f32, duration: Duration, now: Instant) {
        if self.to == to {
            return;
        }
        *self = Self {
            from: self.value(now),
            to,
            start: now,
            duration,
        };
    }
}

/// The status toast: one at a time. Its opacity is kept here rather than in
/// an animation ID, so a message arriving while the last one fades out
/// turns the fade around from where it is instead of blinking to nothing.
#[derive(Debug)]
pub(super) struct Toast {
    /// What it says. Kept while it fades out after its message ended.
    text: Option<SharedString>,
    level: Level,
    /// The entrance slides as well as fades: a toast appearing from nothing
    /// in the library. Turning a fade-out around doesn't slide.
    slide: bool,
}

impl Default for Toast {
    fn default() -> Self {
        Self {
            text: None,
            level: Level::at(0., Instant::now()),
            slide: false,
        }
    }
}

/// What the toast host draws this frame.
#[derive(Debug, PartialEq)]
pub(super) struct ToastView<'a> {
    pub(super) text: &'a SharedString,
    pub(super) opacity: f32,
    /// How much of the entrance's slide is left, from 1 to 0.
    pub(super) slide: f32,
}

impl Toast {
    /// Follows the status message for this frame.
    ///
    /// - A message appearing fades in when `enter` is set (the pointer
    ///   started it, away from the video); otherwise it is simply there.
    /// - A new text while one shows only replaces the words. One started
    ///   from the keyboard also settles it at full opacity at once.
    /// - A message arriving while the last fades out turns that fade around
    ///   from its current opacity, or settles it at once from the keyboard.
    /// - With `reduce_motion`, even one already moving, it is there or gone.
    pub(super) fn follow(
        &mut self,
        status: Option<&SharedString>,
        enter: bool,
        reduce_motion: bool,
        now: Instant,
    ) {
        if reduce_motion {
            self.slide = false;
            self.text = status.cloned();
            self.level = Level::at(if status.is_some() { 1. } else { 0. }, now);
            return;
        }
        match status {
            Some(text) => {
                self.text = Some(text.clone());
                if self.level.to < 1. {
                    // Hidden, or fading out.
                    if enter {
                        self.slide = self.level.value(now) <= 0.;
                        self.level.retarget(1., motion::NOTICE_IN, now);
                    } else {
                        self.slide = false;
                        self.level = Level::at(1., now);
                    }
                } else if !enter && self.level.running(now) {
                    self.slide = false;
                    self.level = Level::at(1., now);
                }
            }
            None if self.level.to > 0. => {
                self.slide = false;
                self.level.retarget(0., motion::NOTICE_OUT, now);
            }
            None if !self.level.running(now) => self.text = None,
            None => {}
        }
    }

    pub(super) fn view(&self, now: Instant) -> Option<ToastView<'_>> {
        let text = self.text.as_ref()?;
        let opacity = self.level.value(now);
        Some(ToastView {
            text,
            opacity,
            slide: if self.slide { 1. - opacity } else { 0. },
        })
    }

    /// Still fading, or faded out and waiting for a frame to remove it.
    pub(super) fn needs_frame(&self, now: Instant) -> bool {
        self.level.running(now) || (self.text.is_some() && self.level.to <= 0.)
    }
}

/// Follows one overlay or notice: whether it is showing, when it appeared,
/// and whether that appearance animates. `key` tells one appearance from the
/// next: a menu at another position, another player panel, or an error with
/// other words is a new appearance.
#[derive(Debug, Default)]
pub(super) struct Presence {
    key: Option<u64>,
    generation: u64,
    animate: bool,
    since: Option<Instant>,
}

impl Presence {
    /// Call once a frame with what is showing, `None` when nothing is.
    /// `animate` counts only when something new appears, so each
    /// replacement takes the input that caused it. `reduce_motion` also
    /// stops an entrance already running.
    pub(super) fn follow(
        &mut self,
        key: Option<u64>,
        animate: bool,
        reduce_motion: bool,
        now: Instant,
    ) {
        if reduce_motion {
            self.animate = false;
        }
        if key == self.key {
            return;
        }
        if key.is_some() {
            self.generation += 1;
            self.animate = animate && !reduce_motion;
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
    /// Fading in, in place. The number keys this opening's entrance.
    Enter(u64),
    /// A closed dialog fading out. It draws only, and takes no input. The
    /// number keys this exit.
    Closing(u64),
}

/// How a dialog that was open this frame went away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum DialogClosed {
    /// Gone at once: closed from the keyboard, or with Reduce Motion on.
    AtOnce,
    /// A copy fades out; end it after [`motion::DIALOG_OUT`] with this
    /// generation.
    Fading(u64),
}

/// One dialog's open and closing phases. GPUI drops an element the frame it
/// stops being drawn, so the dialog's last contents are kept and drawn,
/// inert, while it fades out.
#[derive(Debug)]
pub(super) struct Dialog<V> {
    current: Option<V>,
    /// The open dialog's entrance, while it has one.
    entrance: Option<u64>,
    closing: Option<(V, u64)>,
    /// Counts openings and closings, so each keys its own animation.
    generation: u64,
}

impl<V> Default for Dialog<V> {
    fn default() -> Self {
        Self {
            current: None,
            entrance: None,
            closing: None,
            generation: 0,
        }
    }
}

impl<V: Clone> Dialog<V> {
    /// Follows the dialog's contents for this frame. `animate` is whether
    /// the last input was the pointer. Reports every close, however it
    /// happened, so focus can leave the dialog on that frame.
    pub(super) fn follow(
        &mut self,
        open: Option<&V>,
        animate: bool,
        reduce_motion: bool,
    ) -> Option<DialogClosed> {
        if reduce_motion {
            // Motion already running stops too.
            self.entrance = None;
            self.closing = None;
        }
        match open {
            Some(view) => {
                if self.current.is_none() {
                    // Opened again while fading out: the new one replaces it.
                    self.closing = None;
                    self.generation += 1;
                    self.entrance = (animate && !reduce_motion).then_some(self.generation);
                }
                self.current = Some(view.clone());
                None
            }
            None => {
                let last = self.current.take()?;
                self.entrance = None;
                if !animate || reduce_motion {
                    return Some(DialogClosed::AtOnce);
                }
                self.generation += 1;
                self.closing = Some((last, self.generation));
                Some(DialogClosed::Fading(self.generation))
            }
        }
    }

    /// The open dialog's contents.
    pub(super) fn current(&self) -> Option<&V> {
        self.current.as_ref()
    }

    pub(super) fn motion(&self) -> DialogMotion {
        match self.entrance {
            Some(generation) => DialogMotion::Enter(generation),
            None => DialogMotion::Static,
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

/// A player panel's identity. Each menu is its own panel, so Media
/// Information opened during Queue's entrance is a new appearance.
pub(super) fn panel_key(menu: Menu) -> u64 {
    menu as u64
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

/// Keys that only modify another. Releasing one alone reaches keystroke
/// interceptors, but it isn't a key press that opens anything, and a
/// Shift-click mustn't count as the keyboard.
fn modifier_only(key: &str) -> bool {
    matches!(key, "shift" | "control" | "alt" | "platform" | "function")
}

/// How far a title-bar panel hangs below its buttons, and how close it may
/// come to the window's edge.
const PANEL_GAP: f32 = 6.;
const PANEL_MARGIN: f32 = 8.;

/// The motion state of everything in this module.
#[derive(Default)]
pub(super) struct Overlays {
    pub(super) toast: Toast,
    /// The open player panel.
    pub(super) panel: Presence,
    /// Where the title bar's panel buttons are this frame: cleared before
    /// each frame and set when the title bar is laid out, before the panel
    /// is placed. `None` while the title bar isn't drawn.
    pub(super) panel_trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// A card's, a remote card's, or a Downloads row's context menu.
    pub(super) card_menu: Presence,
    pub(super) search_menu: Presence,
    /// The error notice, keyed on its words.
    pub(super) error: Presence,
    pub(super) update_notice: Presence,
    pub(super) transfers_notice: Presence,
    pub(super) library_dialog: Dialog<library_files_ui::LibraryDeleteView>,
    pub(super) transfer_dialog: Dialog<library_ui::PendingDelete>,
    /// The last input was a key press, so anything it opens appears at once.
    /// Set by a keystroke interceptor, which sees keys bound to actions
    /// too, and cleared by window-level pointer listeners, which overlays
    /// covering the root can't block.
    keyboard: Rc<Cell<bool>>,
    /// During a file drag: a hit area right above the root's, so it is
    /// hovered exactly where the root accepts the drop.
    drop_probe: Rc<Cell<Option<HitboxId>>>,
    _keystrokes: Option<Subscription>,
}

impl Overlays {
    /// Starts watching this window's key presses.
    pub(super) fn new(window: &Window, cx: &mut App) -> Self {
        let keyboard = Rc::new(Cell::new(false));
        let handle = window.window_handle();
        let watch = keyboard.clone();
        // Interceptors run before GPUI dispatches a key's action, so ⌘V
        // into a field counts as the keyboard.
        let keystrokes = cx.intercept_keystrokes(move |event, window, _| {
            if window.window_handle() == handle && !modifier_only(&event.keystroke.key) {
                watch.set(true);
            }
        });
        Self {
            keyboard,
            _keystrokes: Some(keystrokes),
            ..Self::default()
        }
    }
}

impl Flick {
    /// Brings overlay and notice state up to date before a frame is built.
    /// Runs first in `render`, so an open or close from the event that led
    /// to this frame is seen with the input that caused it.
    pub(super) fn follow_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let reduce_motion = cx.theme().reduce_motion;
        // Measured again by whatever draws them this frame.
        self.overlays.panel_trigger.set(None);
        self.overlays.drop_probe.set(None);
        // Pointer-started overlays may animate; keyboard-started ones never do.
        let pointer = !self.overlays.keyboard.get() && !reduce_motion;
        let status = self.status.as_ref().map(|(text, _)| text);
        // Over a video, feedback appears at once and only fades out.
        let toast_enters = pointer && self.view != View::Player;
        self.overlays
            .toast
            .follow(status, toast_enters, reduce_motion, now);

        let panel = self
            .menu
            .filter(|_| self.view == View::Player)
            .map(panel_key);
        self.overlays
            .panel
            .follow(panel, pointer, reduce_motion, now);
        let menu_at = self
            .card_menu
            .as_ref()
            .map(|menu| menu.position)
            .or_else(|| self.remote_ui.menu.as_ref().map(|menu| menu.position))
            .or_else(|| self.transfer_menu.as_ref().map(|menu| menu.position));
        self.overlays
            .card_menu
            .follow(menu_at.map(point_key), pointer, reduce_motion, now);
        let search = self.view == View::Library
            && self.search_menu
            && self.palette.is_none()
            && !self.query.trim().is_empty();
        self.overlays
            .search_menu
            .follow(search.then_some(0), pointer, reduce_motion, now);

        // Notices follow their condition in every view, so one that stayed
        // up while a video played doesn't fade in again on the way back.
        // They come from the system as often as from input, so they fade in
        // unless motion is reduced. Only the library draws their fade.
        let error = self.error.as_deref().map(text_key);
        self.overlays.error.follow(error, true, reduce_motion, now);
        let update = self.announced_update().is_some().then_some(0);
        self.overlays
            .update_notice
            .follow(update, true, reduce_motion, now);
        let unavailable = matches!(
            self.transfer_availability,
            crate::services::TransferAvailability::Unavailable { .. }
        );
        self.overlays
            .transfers_notice
            .follow(unavailable.then_some(0), true, reduce_motion, now);

        let library_dialog = self.library_delete_view();
        if let Some(closed) =
            self.overlays
                .library_dialog
                .follow(library_dialog.as_ref(), pointer, reduce_motion)
        {
            self.dialog_closed(closed, window, cx, |this, generation| {
                this.overlays.library_dialog.finish(generation)
            });
        }
        let transfer_dialog = self.pending_transfer_delete();
        if let Some(closed) =
            self.overlays
                .transfer_dialog
                .follow(transfer_dialog.as_ref(), pointer, reduce_motion)
        {
            self.dialog_closed(closed, window, cx, |this, generation| {
                this.overlays.transfer_dialog.finish(generation)
            });
        }
    }

    /// A dialog closed, however it closed: a button, a key, its transfer
    /// going away, or with Reduce Motion on. Focus returns to the window on
    /// this frame, so it never stays on a control that is no longer drawn,
    /// and a fading copy goes after [`motion::DIALOG_OUT`].
    fn dialog_closed(
        &mut self,
        closed: DialogClosed,
        window: &mut Window,
        cx: &mut Context<Self>,
        finish: impl FnOnce(&mut Self, u64) -> bool + 'static,
    ) {
        self.focus.focus(window);
        let DialogClosed::Fading(generation) = closed else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(motion::DIALOG_OUT).await;
            let _ = this.update(cx, |this, cx| {
                if finish(this, generation) {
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

    /// Clears the last-input flag on any press, move, or scroll anywhere in
    /// the window. Window-level listeners run whatever is under the
    /// pointer, so a click inside a menu, the palette, or a dialog counts.
    pub(super) fn pointer_watch(&self) -> AnyElement {
        fn watch<E: gpui::MouseEvent>(window: &mut Window, keyboard: &Rc<Cell<bool>>) {
            let keyboard = keyboard.clone();
            window.on_mouse_event(move |_: &E, phase, _, _| {
                if phase == DispatchPhase::Capture {
                    keyboard.set(false);
                }
            });
        }
        let keyboard = self.overlays.keyboard.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                watch::<MouseDownEvent>(window, &keyboard);
                watch::<MouseMoveEvent>(window, &keyboard);
                watch::<ScrollWheelEvent>(window, &keyboard);
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// The status toast: bottom center over the library, under the title
    /// bar over a video. It takes no input, so it never covers a click.
    pub(super) fn toast_host(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let now = Instant::now();
        let view = self.overlays.toast.view(now)?;
        if self.overlays.toast.needs_frame(now) {
            window.request_animation_frame();
        }
        let t = cx.theme();
        let over_video = self.view == View::Player;
        let room = f32::from(window.viewport_size().width)
            - if self.view == View::Library {
                t.sidebar_width
            } else {
                0.
            };
        let width = (room - 32.).clamp(160., 520.);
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
        .child(view.text.clone());
        let host = h_flex().absolute().left_0().right_0().justify_center();
        let host = match self.view {
            View::Player => host.top(px(t.titlebar_height.max(44.) + 12.)),
            // Centered on the page, beside the sidebar.
            View::Library => host.left(px(t.sidebar_width)).bottom(px(24.)),
            View::Onboarding => host.bottom(px(24.)),
        }
        .child(pill);
        if view.opacity >= 1. {
            return Some(host.into_any_element());
        }
        // Rises from the bottom edge it sits against.
        Some(
            motion::Shift::new(host)
                .opacity(view.opacity)
                .offset(0., motion::SLIDE * view.slide)
                .into_any_element(),
        )
    }

    /// What dropping files does here: add them to the library, or play the
    /// first. The root's `on_drop` and the drop prompt both ask this.
    pub(super) fn drop_adds_to_library(&self) -> bool {
        self.view == View::Library
    }

    /// A hit area the size of the root, drawn as the root's first child
    /// during a file drag. Nothing sits between it and the root's own, so
    /// it is hovered exactly when the root's `on_drop` would take the drop:
    /// not under a dialog, menu, palette, or player panel.
    pub(super) fn drop_probe(&self, cx: &App) -> Option<AnyElement> {
        if !cx.has_active_drag() {
            return None;
        }
        let probe = self.overlays.drop_probe.clone();
        Some(
            canvas(
                move |bounds, window, _| {
                    probe.set(Some(
                        window.insert_hitbox(bounds, HitboxBehavior::Normal).id,
                    ));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// While files are dragged over the window: an accent ring, a light
    /// tint, and what dropping does. Drawn only where [`Self::drop_probe`]
    /// is hovered, so it says what the root's `on_drop` will do, and styled
    /// only: it doesn't animate, and it has no hit area of its own.
    pub(super) fn drop_target(&self, cx: &App) -> Vec<AnyElement> {
        if !cx.has_active_drag() {
            return Vec::new();
        }
        let t = cx.theme();
        let label = if self.drop_adds_to_library() {
            "Drop to add to library"
        } else {
            "Drop to play"
        };
        let target = div().absolute().inset_0().p(px(6.)).child(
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
        let prompt = WhereProbeHovered {
            probe: self.overlays.drop_probe.clone(),
            child: Some(target.into_any_element()),
        };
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
        vec![prompt.into_any_element(), exit.into_any_element()]
    }
}

/// Places a title-bar panel under the buttons that opened it. The buttons
/// are measured as the title bar is laid out, earlier in the same frame,
/// and this reads them when it is placed, so the panel is never drawn where
/// the buttons were a frame ago. Without a measurement (the title bar isn't
/// drawn), it uses `fallback` as its top-right corner.
pub(super) fn under_trigger(
    trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    fallback: gpui::Point<Pixels>,
    panel: AnyElement,
) -> AnyElement {
    UnderTrigger {
        trigger,
        fallback,
        child: Some(
            anchored()
                .anchor(gpui::Corner::TopRight)
                .snap_to_window_with_margin(px(PANEL_MARGIN))
                .child(panel)
                .into_any_element(),
        ),
    }
    .into_any_element()
}

/// See [`under_trigger`]. Its child is an `anchored()` with no position, so
/// it anchors at its own origin, which this moves in prepaint.
struct UnderTrigger {
    trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    fallback: gpui::Point<Pixels>,
    child: Option<AnyElement>,
}

impl IntoElement for UnderTrigger {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for UnderTrigger {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut child = self.child.take().expect("request_layout runs once");
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // Window coordinates, so a client-side window frame doesn't shift
        // it. GPUI snaps only what overflows the window, so keep the margin
        // here when the buttons reach the window's edge.
        let corner = match self.trigger.get() {
            Some(trigger) => point(
                trigger
                    .right()
                    .min(window.viewport_size().width - px(PANEL_MARGIN)),
                trigger.bottom() + px(PANEL_GAP),
            ),
            None => self.fallback,
        };
        window.with_element_offset(corner - bounds.origin, |window| child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

/// Paints its child only while the probe's hit area is hovered. Hit
/// testing for a frame runs between prepaint and paint, so the answer is
/// this frame's. A pointer move that changes it redraws.
struct WhereProbeHovered {
    probe: Rc<Cell<Option<HitboxId>>>,
    child: Option<AnyElement>,
}

impl IntoElement for WhereProbeHovered {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for WhereProbeHovered {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut child = self.child.take().expect("request_layout runs once");
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let probe = self.probe.clone();
        let hovered = move |window: &Window| probe.get().is_some_and(|id| id.is_hovered(window));
        let shown = hovered(window);
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, _| {
            if phase == DispatchPhase::Capture && hovered(window) != shown {
                window.refresh();
            }
        });
        if shown {
            child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn text(toast: &Toast, now: Instant) -> Option<String> {
        toast.view(now).map(|view| view.text.to_string())
    }

    fn opacity(toast: &Toast, now: Instant) -> f32 {
        toast.view(now).map_or(0., |view| view.opacity)
    }

    #[test]
    fn a_toast_over_the_video_has_no_entrance_and_only_fades_out() {
        let t0 = Instant::now();
        let mut toast = Toast::default();
        toast.follow(None, false, false, t0);
        assert_eq!(toast.view(t0), None);
        // A scroll-wheel volume step over the video: there at once.
        toast.follow(Some(&"Volume 51%".into()), false, false, t0);
        assert_eq!(opacity(&toast, t0), 1.);
        assert_eq!(toast.view(t0).map(|view| view.slide), Some(0.));
        assert!(!toast.needs_frame(t0));
        // A run of steps changes the words, at full opacity.
        for step in 52..60 {
            toast.follow(Some(&format!("Volume {step}%").into()), false, false, t0);
        }
        assert_eq!(text(&toast, t0).as_deref(), Some("Volume 59%"));
        assert_eq!(opacity(&toast, t0), 1.);
        // The message ends: the last words fade out.
        let end = t0 + ms(1500);
        toast.follow(None, false, false, end);
        let mid = opacity(&toast, end + ms(30));
        assert!(mid > 0. && mid < 1., "{mid}");
        assert_eq!(text(&toast, end + ms(30)).as_deref(), Some("Volume 59%"));
        // Faded: the next frame removes it.
        let gone = end + motion::NOTICE_OUT;
        assert!(toast.needs_frame(gone));
        toast.follow(None, false, false, gone);
        assert_eq!(toast.view(gone), None);
        assert!(!toast.needs_frame(gone));
    }

    #[test]
    fn a_library_toast_fades_in_once_across_text_updates() {
        let t0 = Instant::now();
        let mut toast = Toast::default();
        toast.follow(Some(&"Preparing 720p…".into()), true, false, t0);
        assert_eq!(opacity(&toast, t0), 0.);
        assert_eq!(toast.view(t0).map(|view| view.slide), Some(1.));
        let early = opacity(&toast, t0 + ms(40));
        // New words from the pointer keep the same entrance going.
        toast.follow(
            Some(&"Preparing 720p… 40%".into()),
            true,
            false,
            t0 + ms(40),
        );
        assert_eq!(opacity(&toast, t0 + ms(40)), early);
        assert!(opacity(&toast, t0 + ms(80)) > early);
        assert_eq!(opacity(&toast, t0 + motion::NOTICE_IN), 1.);
    }

    #[test]
    fn a_toast_reverses_from_its_current_opacity() {
        let t0 = Instant::now();
        let mut toast = Toast::default();
        toast.follow(Some(&"Moved to Trash".into()), true, false, t0);
        let end = t0 + ms(1500);
        toast.follow(None, true, false, end);
        let turn = end + ms(40);
        let before = opacity(&toast, turn);
        assert!(before > 0. && before < 1., "{before}");
        // A message during the fade-out turns it around from where it is:
        // no blink to nothing, and no slide.
        toast.follow(Some(&"Plays next".into()), true, false, turn);
        assert!((opacity(&toast, turn) - before).abs() < 1e-4);
        assert_eq!(toast.view(turn).map(|view| view.slide), Some(0.));
        assert_eq!(text(&toast, turn).as_deref(), Some("Plays next"));
        assert!(opacity(&toast, turn + ms(40)) > before);
        assert_eq!(opacity(&toast, turn + motion::NOTICE_IN), 1.);
        // From the keyboard, the same turn-around settles at once.
        let end = turn + ms(1500);
        toast.follow(None, true, false, end);
        toast.follow(Some(&"2×".into()), false, false, end + ms(40));
        assert_eq!(opacity(&toast, end + ms(40)), 1.);
    }

    #[test]
    fn a_keyboard_update_settles_a_toast_entering_from_the_pointer() {
        let t0 = Instant::now();
        let mut toast = Toast::default();
        toast.follow(Some(&"Added to queue".into()), true, false, t0);
        assert!(opacity(&toast, t0 + ms(20)) < 1.);
        toast.follow(Some(&"Plays next".into()), false, false, t0 + ms(20));
        assert_eq!(opacity(&toast, t0 + ms(20)), 1.);
        assert!(!toast.needs_frame(t0 + ms(20)));
    }

    #[test]
    fn reduced_motion_toasts_appear_and_go_at_once_even_mid_fade() {
        let t0 = Instant::now();
        let mut toast = Toast::default();
        toast.follow(Some(&"Moved to Trash".into()), true, true, t0);
        assert_eq!(opacity(&toast, t0), 1.);
        toast.follow(None, true, true, t0);
        assert_eq!(toast.view(t0), None);
        // Reduce Motion turned on while a toast fades in: it settles.
        toast.follow(Some(&"Moved to Trash".into()), true, false, t0);
        assert_eq!(opacity(&toast, t0), 0.);
        toast.follow(Some(&"Moved to Trash".into()), true, true, t0 + ms(10));
        assert_eq!(opacity(&toast, t0 + ms(10)), 1.);
        // And while one fades out: it goes.
        toast.follow(None, true, false, t0 + ms(20));
        toast.follow(None, true, true, t0 + ms(30));
        assert_eq!(toast.view(t0 + ms(30)), None);
    }

    #[test]
    fn a_presence_counts_appearances_by_key() {
        let t0 = Instant::now();
        let mut menu = Presence::default();
        assert_eq!(menu.entrance(), None);
        menu.follow(Some(7), true, false, t0);
        assert_eq!(menu.entrance(), Some(1));
        // Still open: the same entrance.
        menu.follow(Some(7), false, false, t0);
        assert_eq!(menu.entrance(), Some(1));
        // Opened at another position in the same frame: a new entrance.
        menu.follow(Some(9), true, false, t0);
        assert_eq!(menu.entrance(), Some(2));
        // Opened from the keyboard: none.
        menu.follow(None, true, false, t0);
        menu.follow(Some(9), false, false, t0);
        assert_eq!(menu.entrance(), None);
        // Reduce Motion turned on during an entrance stops it.
        menu.follow(Some(3), true, false, t0);
        assert!(menu.entrance().is_some());
        menu.follow(Some(3), true, true, t0);
        assert_eq!(menu.entrance(), None);
    }

    #[test]
    fn each_player_panel_is_its_own_appearance() {
        use std::collections::HashSet;
        let menus = [
            Menu::Tracks,
            Menu::Speed,
            Menu::Info,
            Menu::Equalizer,
            Menu::Queue,
            Menu::Video,
            Menu::Keys,
            Menu::FindSubtitles,
        ];
        let keys: HashSet<u64> = menus.iter().copied().map(panel_key).collect();
        assert_eq!(keys.len(), menus.len());
        // Queue and Info both hang from the title bar, but Info opened
        // during Queue's entrance is a new panel, with its own input.
        let t0 = Instant::now();
        let mut panel = Presence::default();
        panel.follow(Some(panel_key(Menu::Queue)), true, false, t0);
        let queue = panel.entrance().expect("the pointer opened Queue");
        panel.follow(Some(panel_key(Menu::Info)), false, false, t0 + ms(40));
        assert_eq!(panel.entrance(), None, "the keyboard opened Info");
        panel.follow(Some(panel_key(Menu::Queue)), true, false, t0 + ms(80));
        assert!(panel.entrance().is_some_and(|entrance| entrance != queue));
    }

    #[test]
    fn a_notice_fade_is_timed_from_its_appearance() {
        let t0 = Instant::now();
        let mut notice = Presence::default();
        notice.follow(Some(1), true, false, t0);
        assert_eq!(notice.opacity(motion::NOTICE_IN, t0), 0.);
        assert!(notice.fading(motion::NOTICE_IN, t0 + ms(80)));
        let mid = notice.opacity(motion::NOTICE_IN, t0 + ms(80));
        assert!(mid > 0.5 && mid < 1., "{mid}");
        assert_eq!(notice.opacity(motion::NOTICE_IN, t0 + ms(400)), 1.);
        assert!(!notice.fading(motion::NOTICE_IN, t0 + ms(400)));
        // Following again (a remount, a page switch, a video played and
        // left) doesn't restart it.
        notice.follow(Some(1), true, false, t0 + ms(400));
        assert_eq!(notice.opacity(motion::NOTICE_IN, t0 + ms(400)), 1.);
        // Other words replace it: it fades in again.
        notice.follow(Some(2), true, false, t0 + ms(500));
        assert_eq!(notice.opacity(motion::NOTICE_IN, t0 + ms(500)), 0.);
        // Reduce Motion turned on mid-fade: it is simply there.
        notice.follow(Some(2), true, true, t0 + ms(520));
        assert_eq!(notice.opacity(motion::NOTICE_IN, t0 + ms(520)), 1.);
        assert!(!notice.fading(motion::NOTICE_IN, t0 + ms(520)));
        // Without animation it is simply there.
        let mut still = Presence::default();
        still.follow(Some(1), false, false, t0);
        assert_eq!(still.opacity(motion::NOTICE_IN, t0), 1.);
        assert!(!still.fading(motion::NOTICE_IN, t0));
    }

    #[test]
    fn a_dialog_fades_out_with_its_last_contents_and_only_its_own_timer_ends_it() {
        let mut dialog = Dialog::<&str>::default();
        assert_eq!(dialog.follow(None, true, false), None);
        assert_eq!(dialog.follow(Some(&"Checking…"), true, false), None);
        let DialogMotion::Enter(first_entrance) = dialog.motion() else {
            panic!("the pointer opened it: {:?}", dialog.motion());
        };
        assert_eq!(dialog.follow(Some(&"Move to Trash?"), true, false), None);
        assert_eq!(dialog.motion(), DialogMotion::Enter(first_entrance));
        // Closing from the pointer keeps the last contents for the fade.
        let Some(DialogClosed::Fading(first)) = dialog.follow(None, true, false) else {
            panic!("closing begins");
        };
        assert_eq!(dialog.closing(), Some((&"Move to Trash?", first)));
        assert_eq!(dialog.current(), None);
        // Reopened from the keyboard during the fade: the fading copy goes,
        // and the new one has no entrance.
        assert_eq!(dialog.follow(Some(&"Checking…"), false, false), None);
        assert_eq!(dialog.closing(), None);
        assert_eq!(dialog.motion(), DialogMotion::Static);
        // The first close's timer finds nothing of its own to end.
        assert!(!dialog.finish(first));
        let Some(DialogClosed::Fading(second)) = dialog.follow(None, true, false) else {
            panic!("closing begins");
        };
        assert_ne!(first, second);
        assert!(!dialog.finish(first));
        assert!(dialog.finish(second));
        assert_eq!(dialog.closing(), None);
        // Each pointer opening keys its own entrance.
        dialog.follow(Some(&"Checking…"), true, false);
        assert!(
            matches!(dialog.motion(), DialogMotion::Enter(g) if g != first_entrance),
            "{:?}",
            dialog.motion()
        );
    }

    #[test]
    fn a_dialog_closed_from_the_keyboard_has_no_closing_phase() {
        let mut dialog = Dialog::<&str>::default();
        dialog.follow(Some(&"Delete Files?"), true, false);
        // Escape, or Enter or Space on Cancel: gone at once.
        assert_eq!(
            dialog.follow(None, false, false),
            Some(DialogClosed::AtOnce)
        );
        assert_eq!(dialog.closing(), None);
        assert_eq!(dialog.current(), None);
    }

    #[test]
    fn every_dialog_close_is_reported_so_focus_returns() {
        // Each way a dialog goes away reports a close, and the caller moves
        // focus to the window for every report (`Flick::dialog_closed`).
        let close = |animate: bool, reduce_motion: bool| {
            let mut dialog = Dialog::<&str>::default();
            dialog.follow(Some(&"Delete File"), true, false);
            dialog.follow(None, animate, reduce_motion)
        };
        // A button clicked: a fading copy.
        assert!(matches!(close(true, false), Some(DialogClosed::Fading(_))));
        // A key: at once.
        assert_eq!(close(false, false), Some(DialogClosed::AtOnce));
        // Reduce Motion: at once.
        assert_eq!(close(true, true), Some(DialogClosed::AtOnce));
        // Its transfer went away with no input: still a close.
        let mut dialog = Dialog::<&str>::default();
        dialog.follow(Some(&"Delete Files?"), true, false);
        assert!(dialog.follow(None, true, false).is_some());
        // Nothing open: nothing to report, so focus is left alone.
        assert_eq!(dialog.follow(None, true, false), None);
    }

    #[test]
    fn reduce_motion_stops_a_dialog_already_moving() {
        let mut dialog = Dialog::<&str>::default();
        dialog.follow(Some(&"Delete File"), true, false);
        assert!(matches!(dialog.motion(), DialogMotion::Enter(_)));
        // Turned on during the entrance: drawn as it is.
        dialog.follow(Some(&"Delete File"), true, true);
        assert_eq!(dialog.motion(), DialogMotion::Static);
        // Turned on during a fade-out: the copy goes.
        let mut dialog = Dialog::<&str>::default();
        dialog.follow(Some(&"Delete File"), true, false);
        let Some(DialogClosed::Fading(generation)) = dialog.follow(None, true, false) else {
            panic!("closing begins");
        };
        dialog.follow(None, true, true);
        assert_eq!(dialog.closing(), None);
        assert!(!dialog.finish(generation));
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

    #[test]
    fn modifier_releases_are_not_key_presses() {
        for key in ["shift", "control", "alt", "platform", "function"] {
            assert!(modifier_only(key));
        }
        for key in ["escape", "enter", "space", "v", "k", "up"] {
            assert!(!modifier_only(key));
        }
    }
}
