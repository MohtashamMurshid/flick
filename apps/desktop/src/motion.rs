//! Shared motion for Flick's interface: easing curves, durations, a fade that
//! can reverse mid-flight, and a paint-only slide. `.claude/skills/gpui-motion`
//! explains when to animate and why these values.
//!
//! Everything here respects reduce motion through the caller: check
//! `Theme::reduce_motion` and skip the animation (don't wrap the element) when
//! it is set. Never animate with `Duration::ZERO`; GPUI divides by the
//! duration and asserts the result.

// The motion batches (player, overlays, library states) are the callers.
// Remove this once every item below has one.
#![allow(dead_code)]

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Point, Styled, Window, point, px,
};
use std::time::{Duration, Instant};

/// Menus and small popovers opening.
pub const MENU_IN: Duration = Duration::from_millis(120);
/// Menus and small popovers closing.
pub const MENU_OUT: Duration = Duration::from_millis(90);
/// Player panels and picture-in-picture chrome opening.
pub const PANEL_IN: Duration = Duration::from_millis(150);
/// Player panels and picture-in-picture chrome closing.
pub const PANEL_OUT: Duration = Duration::from_millis(100);
/// Dialogs and their dimmer opening.
pub const DIALOG_IN: Duration = Duration::from_millis(180);
/// Dialogs and their dimmer closing.
pub const DIALOG_OUT: Duration = Duration::from_millis(120);
/// Toasts and inline notices arriving.
pub const NOTICE_IN: Duration = Duration::from_millis(160);
/// Toasts and inline notices leaving.
pub const NOTICE_OUT: Duration = Duration::from_millis(120);
/// The player's controls appearing.
pub const HUD_IN: Duration = Duration::from_millis(120);
/// The player's controls hiding: faster than they appear.
pub const HUD_OUT: Duration = Duration::from_millis(100);
/// A loading indicator waits this long, so fast operations never flash one.
pub const LOADING_DELAY: Duration = Duration::from_millis(250);
/// "Opening …" waits this long after a load starts, so a local video that
/// opens at once never flashes it (`gpui-states` §6).
pub const OPEN_DELAY: Duration = Duration::from_millis(300);
/// Once shown, a loading indicator stays at least this long, so it doesn't flicker.
pub const LOADING_MIN: Duration = Duration::from_millis(400);
/// Buffering must last this long before it's shown.
pub const BUFFERING_SHOW: Duration = Duration::from_millis(300);
/// Buffering must have ended this long before its indicator goes away.
pub const BUFFERING_HIDE: Duration = Duration::from_millis(250);
/// The timeline's hover preview appearing.
pub const PREVIEW_IN: Duration = Duration::from_millis(110);
/// The timeline's hover preview leaving.
pub const PREVIEW_OUT: Duration = Duration::from_millis(90);
/// A clicked switch's knob crossing its track.
pub const SWITCH_SLIDE: Duration = Duration::from_millis(120);
/// How far overlays travel on the way in, toward their resting place.
pub const SLIDE: f32 = 6.;

/// CSS-style `cubic-bezier(x1, y1, x2, y2)` as a GPUI easing function.
/// Clamped, because GPUI asserts eased values stay within 0..=1.
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> impl Fn(f32) -> f32 + Clone {
    let (cx, cy) = (3.0 * x1, 3.0 * y1);
    let (bx, by) = (3.0 * (x2 - x1) - cx, 3.0 * (y2 - y1) - cy);
    let (ax, ay) = (1.0 - cx - bx, 1.0 - cy - by);
    move |x: f32| {
        if x.is_nan() || x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        let sample_x = |t: f32| ((ax * t + bx) * t + cx) * t;
        let slope_x = |t: f32| (3.0 * ax * t + 2.0 * bx) * t + cx;
        // Newton-Raphson first, then bisection where the slope is flat.
        let mut t = x;
        for _ in 0..8 {
            let error = sample_x(t) - x;
            let slope = slope_x(t);
            if error.abs() < 1e-5 || slope.abs() < 1e-6 {
                break;
            }
            t -= error / slope;
        }
        if !(0.0..=1.0).contains(&t) || (sample_x(t) - x).abs() >= 1e-5 {
            let (mut lo, mut hi) = (0.0f32, 1.0f32);
            t = x;
            for _ in 0..40 {
                let value = sample_x(t);
                if (value - x).abs() < 1e-5 {
                    break;
                }
                if value < x {
                    lo = t;
                } else {
                    hi = t;
                }
                t = (lo + hi) / 2.0;
            }
        }
        (((ay * t + by) * t + cy) * t).clamp(0.0, 1.0)
    }
}

/// Entering and exiting: starts fast and settles. Use for every open and close.
pub fn ease_out() -> impl Fn(f32) -> f32 + Clone {
    cubic_bezier(0.23, 1.0, 0.32, 1.0)
}

/// Moving or resizing something already on screen.
pub fn ease_in_out() -> impl Fn(f32) -> f32 + Clone {
    cubic_bezier(0.77, 0.0, 0.175, 1.0)
}

/// A color or opacity change on something that stays put (CSS `ease`).
pub fn ease() -> impl Fn(f32) -> f32 + Clone {
    cubic_bezier(0.25, 0.1, 0.25, 1.0)
}

/// A value fading between two levels that can be retargeted mid-flight
/// without jumping. GPUI's `with_animation` restarts from zero when its ID
/// changes, so anything that can reverse before it finishes (the player's
/// controls, hover chrome) keeps a `Fade` instead.
#[derive(Clone, Debug)]
pub struct Fade {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
}

impl Fade {
    /// Resting at `value`.
    pub fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now(),
            duration: Duration::from_millis(1),
        }
    }

    /// The level now, eased with [`ease_out`].
    pub fn value(&self) -> f32 {
        self.value_at(Instant::now())
    }

    /// The level at `now`.
    pub fn value_at(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.start).as_secs_f32();
        let t = (elapsed / self.duration.as_secs_f32().max(f32::EPSILON)).min(1.0);
        self.from + (self.to - self.from) * ease_out()(t)
    }

    /// Where the fade is heading.
    pub fn target(&self) -> f32 {
        self.to
    }

    /// Still moving.
    pub fn running(&self) -> bool {
        self.running_at(Instant::now())
    }

    /// Still moving at `now`.
    pub fn running_at(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) < self.duration && self.from != self.to
    }

    /// Showing or on its way out: heading above zero, or still fading
    /// down to it. Once this is false the value is zero and stays there, so
    /// the element can stop being drawn (and hit tested).
    pub fn visible(&self) -> bool {
        self.visible_at(Instant::now())
    }

    fn visible_at(&self, now: Instant) -> bool {
        self.to > 0. || (self.running_at(now) && self.value_at(now) > 0.)
    }

    /// Head for `to` from wherever the fade is now. With `instant` (reduce
    /// motion), jump there.
    pub fn retarget(&mut self, to: f32, duration: Duration, instant: bool) {
        self.retarget_at(to, duration, instant, Instant::now());
    }

    /// [`Fade::retarget`] at `now`.
    pub fn retarget_at(&mut self, to: f32, duration: Duration, instant: bool, now: Instant) {
        if instant || duration.is_zero() {
            *self = Self::at(to);
            return;
        }
        if (self.to - to).abs() < f32::EPSILON {
            return;
        }
        self.from = self.value_at(now);
        self.to = to;
        self.start = now;
        self.duration = duration;
    }

    /// Lands where it is heading at once, for reduce motion turned on while
    /// it was moving.
    pub fn settle(&mut self) {
        if self.running() {
            *self = Self::at(self.to);
        }
    }

    /// The level for this frame. Asks for another frame while still moving,
    /// so the view keeps re-rendering until the fade settles.
    pub fn frame(&self, window: &mut Window) -> f32 {
        if self.running() {
            window.request_animation_frame();
        }
        self.value()
    }
}

/// Fades and slides a child at paint time, without touching layout: the
/// child keeps its place in the layout and is drawn `offset` away from it,
/// hit areas included. Animate it with `with_animation`; see [`enter`].
/// Its opacity replaces any opacity the child sets itself.
pub struct Shift<E> {
    child: Option<E>,
    offset: Point<Pixels>,
    opacity: f32,
}

impl<E: Styled + IntoElement + 'static> Shift<E> {
    pub fn new(child: E) -> Self {
        Self {
            child: Some(child),
            offset: point(px(0.), px(0.)),
            opacity: 1.,
        }
    }

    pub fn offset(mut self, x: f32, y: f32) -> Self {
        self.offset = point(px(x), px(y));
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }
}

impl<E: Styled + IntoElement + 'static> IntoElement for Shift<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: Styled + IntoElement + 'static> Element for Shift<E> {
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
        let child = self.child.take().expect("request_layout runs once");
        let mut child = child.opacity(self.opacity).into_any_element();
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
        window.with_element_offset(self.offset, |window| child.prepaint(window, cx));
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

/// An overlay's entrance: fade in while sliding `travel` pixels along y to
/// rest (positive starts below, negative above). With `reduce_motion`, the
/// element is returned as it is. Key `id` on something that changes when the
/// overlay opens (an open counter), never on something that changes every
/// frame.
pub fn enter<E: Styled + IntoElement + 'static>(
    element: E,
    id: impl Into<ElementId>,
    duration: Duration,
    travel: f32,
    reduce_motion: bool,
) -> AnyElement {
    use gpui::{Animation, AnimationExt};
    if reduce_motion || duration.is_zero() {
        return element.into_any_element();
    }
    Shift::new(element)
        .with_animation(
            id,
            Animation::new(duration).with_easing(ease_out()),
            move |shift, v| shift.opacity(v).offset(0., travel * (1. - v)),
        )
        .into_any_element()
}

/// An overlay's exit, for a closing phase that keeps the element on screen
/// for `duration`: fade out and drift `travel` pixels. Make the element inert
/// (no handlers) before passing it here.
pub fn exit<E: Styled + IntoElement + 'static>(
    element: E,
    id: impl Into<ElementId>,
    duration: Duration,
    travel: f32,
    reduce_motion: bool,
) -> AnyElement {
    use gpui::{Animation, AnimationExt};
    if reduce_motion || duration.is_zero() {
        return element.into_any_element();
    }
    Shift::new(element)
        .with_animation(
            id,
            Animation::new(duration).with_easing(ease_out()),
            move |shift, v| shift.opacity(1. - v).offset(0., travel * v),
        )
        .into_any_element()
}

/// Shows a loading state only after [`LOADING_DELAY`], and keeps it for at
/// least [`LOADING_MIN`] once shown, so fast work shows nothing and slow work
/// doesn't flicker. [`Delayed::update_with`] gives the same with hysteresis
/// on both edges, for unstable signals such as buffering.
#[derive(Clone, Debug, Default)]
pub struct Delayed {
    /// When the current stretch of work began.
    started: Option<Instant>,
    /// When the indicator came up.
    shown: Option<Instant>,
    /// When the work ended while the indicator was up.
    cleared: Option<Instant>,
}

impl Delayed {
    /// Feed the current state every frame or tick; returns whether to show
    /// the indicator. It comes up once the work has lasted
    /// [`LOADING_DELAY`] and stays at least [`LOADING_MIN`].
    pub fn update(&mut self, busy: bool) -> bool {
        self.update_at(
            busy,
            Instant::now(),
            LOADING_DELAY,
            LOADING_MIN,
            Duration::ZERO,
        )
    }

    /// The same with its own delay, such as [`OPEN_DELAY`] for opening a
    /// video. Once shown, it still stays at least [`LOADING_MIN`].
    pub fn update_after(&mut self, busy: bool, show_after: Duration) -> bool {
        self.update_at(
            busy,
            Instant::now(),
            show_after,
            LOADING_MIN,
            Duration::ZERO,
        )
    }

    /// Hysteresis on both edges, for signals that flicker (mpv's
    /// `paused-for-cache` on a network stream): the indicator comes up once
    /// the work has lasted `show_after` without a break, and goes away only
    /// once it has been over for `hide_after` without a break. Use
    /// [`BUFFERING_SHOW`] and [`BUFFERING_HIDE`] for buffering.
    pub fn update_with(&mut self, busy: bool, show_after: Duration, hide_after: Duration) -> bool {
        self.update_at(busy, Instant::now(), show_after, Duration::ZERO, hide_after)
    }

    fn update_at(
        &mut self,
        busy: bool,
        now: Instant,
        show_after: Duration,
        min_shown: Duration,
        hide_after: Duration,
    ) -> bool {
        if busy {
            self.cleared = None;
            let started = *self.started.get_or_insert(now);
            if self.shown.is_none() && now.saturating_duration_since(started) >= show_after {
                self.shown = Some(now);
            }
        } else {
            self.started = None;
            if let Some(shown) = self.shown {
                let cleared = *self.cleared.get_or_insert(now);
                if now.saturating_duration_since(shown) >= min_shown
                    && now.saturating_duration_since(cleared) >= hide_after
                {
                    self.shown = None;
                    self.cleared = None;
                }
            }
        }
        self.shown.is_some()
    }

    /// Whether the indicator is up (between `update` calls).
    pub fn visible(&self) -> bool {
        self.shown.is_some()
    }

    /// When [`Delayed::update`] next changes its answer by time alone, from
    /// the instants it recorded: the delay's end while the work runs unseen,
    /// or the minimum's end once it's over but still shown.
    pub fn next_change(&self) -> Option<Instant> {
        match (self.started, self.shown) {
            (Some(started), None) => Some(started + LOADING_DELAY),
            (None, Some(shown)) => Some(shown + LOADING_MIN),
            _ => None,
        }
    }

    /// True while an `update` call could still change the answer by time
    /// alone; ask for another frame (or tick) while this holds.
    pub fn pending(&self) -> bool {
        self.started.is_some() != self.shown.is_some()
    }

    /// Forget everything, for a new operation.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_start_at_zero_end_at_one_and_rise() {
        let curves: Vec<Box<dyn Fn(f32) -> f32>> = vec![
            Box::new(ease_out()),
            Box::new(ease_in_out()),
            Box::new(ease()),
        ];
        for curve in curves {
            assert_eq!(curve(0.0), 0.0);
            assert_eq!(curve(1.0), 1.0);
            assert_eq!(curve(f32::NAN), 0.0);
            let mut previous = 0.0;
            for i in 0..=1000 {
                let value = curve(i as f32 / 1000.0);
                assert!((0.0..=1.0).contains(&value));
                assert!(value + 1e-4 >= previous, "not rising at {i}");
                previous = value;
            }
        }
        // CSS reference: `ease` at 0.5 is 0.8024.
        assert!((ease()(0.5) - 0.8024).abs() < 1e-3);
        // The strong ease-out is most of the way there by a quarter.
        assert!(ease_out()(0.25) > 0.7);
    }

    #[test]
    fn a_fade_reverses_from_where_it_is() {
        let start = Instant::now();
        let mut fade = Fade::at(0.0);
        fade.retarget_at(1.0, Duration::from_millis(200), false, start);
        let halfway = fade.value_at(start + Duration::from_millis(100));
        assert!(halfway > 0.5 && halfway < 1.0, "{halfway}");
        // Reverse at the halfway point: no jump back to 0 or 1.
        let turn = start + Duration::from_millis(100);
        fade.retarget_at(0.0, Duration::from_millis(200), false, turn);
        assert!((fade.value_at(turn) - halfway).abs() < 1e-4);
        assert_eq!(fade.value_at(turn + Duration::from_millis(400)), 0.0);
        assert_eq!(fade.target(), 0.0);
        // Retargeting to where it's already heading changes nothing.
        let before = fade.clone();
        fade.retarget_at(0.0, Duration::from_millis(900), false, turn);
        assert_eq!(fade.start, before.start);
        // Reduce motion jumps.
        fade.retarget_at(1.0, Duration::from_millis(200), true, turn);
        assert_eq!(fade.value_at(turn), 1.0);
    }

    #[test]
    fn loading_waits_before_showing_and_lingers_before_hiding() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut loading = Delayed::default();
        // Fast work never shows the indicator.
        assert!(!loading.update_at(true, t0, LOADING_DELAY, LOADING_MIN, Duration::ZERO));
        assert!(loading.pending());
        assert!(!loading.update_at(
            false,
            t0 + ms(100),
            LOADING_DELAY,
            LOADING_MIN,
            Duration::ZERO
        ));
        assert!(!loading.pending());
        // Slow work shows it after the delay...
        assert!(!loading.update_at(
            true,
            t0 + ms(200),
            LOADING_DELAY,
            LOADING_MIN,
            Duration::ZERO
        ));
        assert!(loading.update_at(
            true,
            t0 + ms(460),
            LOADING_DELAY,
            LOADING_MIN,
            Duration::ZERO
        ));
        // ...and keeps it for the minimum even if the work ends right away.
        assert!(loading.update_at(
            false,
            t0 + ms(500),
            LOADING_DELAY,
            LOADING_MIN,
            Duration::ZERO
        ));
        assert!(loading.pending());
        assert!(!loading.update_at(
            false,
            t0 + ms(870),
            LOADING_DELAY,
            LOADING_MIN,
            Duration::ZERO
        ));
        assert!(!loading.visible());
    }

    #[test]
    fn opening_waits_longer_than_other_loading() {
        assert_eq!(OPEN_DELAY, Duration::from_millis(300));
        assert!(OPEN_DELAY > LOADING_DELAY);
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut opening = Delayed::default();
        let mut feed = |busy: bool, at: u64| {
            opening.update_at(busy, t0 + ms(at), OPEN_DELAY, LOADING_MIN, ms(0))
        };
        // A local video opening in 280 ms shows nothing, where a 250 ms
        // loading delay would have flashed the card.
        assert!(!feed(true, 0));
        assert!(!feed(true, 280));
        assert!(!feed(false, 290));
        // A slow open shows it at 300 ms and keeps it the usual minimum.
        assert!(!feed(true, 1000));
        assert!(!feed(true, 1299));
        assert!(feed(true, 1300));
        assert!(feed(false, 1310));
        assert!(!feed(false, 1300 + 400));
    }

    #[test]
    fn controls_leave_faster_than_they_arrive() {
        assert!(HUD_OUT < HUD_IN);
        assert!(HUD_IN <= Duration::from_millis(120));
    }

    #[test]
    fn buffering_ignores_flicker_on_both_edges() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut buffering = Delayed::default();
        let mut feed = |busy: bool, at: u64| {
            buffering.update_at(
                busy,
                t0 + ms(at),
                BUFFERING_SHOW,
                Duration::ZERO,
                BUFFERING_HIDE,
            )
        };
        // paused-for-cache blinking on and off never shows the pill.
        for at in (0..2000).step_by(100) {
            assert!(!feed(at % 200 == 0, at), "shown at {at}");
        }
        // A real stall shows it once it has lasted BUFFERING_SHOW...
        assert!(!feed(true, 3000));
        assert!(!feed(true, 3250));
        assert!(feed(true, 3300));
        // ...and a long stall keeps it up.
        assert!(feed(true, 6000));
        // A blink of data in the middle of it doesn't drop the pill, even
        // though it has been up far longer than BUFFERING_HIDE.
        assert!(feed(false, 6050));
        assert!(feed(false, 6200));
        assert!(feed(true, 6250));
        assert!(feed(false, 6300));
        assert!(feed(false, 6500));
        // It goes once playback has been flowing for BUFFERING_HIDE.
        assert!(!feed(false, 6550));
        assert!(!buffering.pending());
    }

    #[test]
    fn a_fade_is_visible_until_it_settles_at_zero() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let mut fade = Fade::at(0.0);
        assert!(!fade.visible_at(start));
        fade.retarget_at(1.0, HUD_IN, false, start);
        // Heading up counts as visible from the first frame.
        assert!(fade.visible_at(start));
        fade.retarget_at(0.0, HUD_OUT, false, start + ms(200));
        assert!(fade.visible_at(start + ms(250)));
        assert!(fade.running_at(start + ms(250)));
        // Fully faded out: not drawn, not hit tested.
        let after = start + ms(200) + HUD_OUT + ms(1);
        assert!(!fade.visible_at(after));
        assert_eq!(fade.value_at(after), 0.0);
        // Reduce motion jumps both ways.
        fade.retarget_at(1.0, HUD_IN, true, after);
        assert!(fade.visible_at(after));
        assert_eq!(fade.value_at(after), 1.0);
        fade.retarget_at(0.0, HUD_OUT, true, after);
        assert!(!fade.visible_at(after));
    }
}
