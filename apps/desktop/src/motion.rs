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
/// The player's controls hiding.
pub const HUD_OUT: Duration = Duration::from_millis(180);
/// A loading indicator waits this long, so fast operations never flash one.
pub const LOADING_DELAY: Duration = Duration::from_millis(250);
/// Once shown, a loading indicator stays at least this long, so it doesn't flicker.
pub const LOADING_MIN: Duration = Duration::from_millis(400);
/// Buffering must last this long before it's shown.
pub const BUFFERING_SHOW: Duration = Duration::from_millis(300);
/// Buffering must have ended this long before its indicator goes away.
pub const BUFFERING_HIDE: Duration = Duration::from_millis(250);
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
/// doesn't flicker.
#[derive(Clone, Debug, Default)]
pub struct Delayed {
    started: Option<Instant>,
    shown: Option<Instant>,
}

impl Delayed {
    /// Feed the current state every frame; returns whether to show the
    /// indicator.
    pub fn update(&mut self, busy: bool) -> bool {
        self.update_at(busy, Instant::now(), LOADING_DELAY, LOADING_MIN)
    }

    /// The same with explicit thresholds, for hysteresis such as buffering
    /// ([`BUFFERING_SHOW`], [`BUFFERING_HIDE`]).
    pub fn update_with(&mut self, busy: bool, show_after: Duration, keep_for: Duration) -> bool {
        self.update_at(busy, Instant::now(), show_after, keep_for)
    }

    fn update_at(
        &mut self,
        busy: bool,
        now: Instant,
        show_after: Duration,
        keep_for: Duration,
    ) -> bool {
        if busy {
            let started = *self.started.get_or_insert(now);
            if self.shown.is_none() && now.saturating_duration_since(started) >= show_after {
                self.shown = Some(now);
            }
        } else {
            self.started = None;
            if let Some(shown) = self.shown
                && now.saturating_duration_since(shown) >= keep_for
            {
                self.shown = None;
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
        assert!(!loading.update_at(true, t0, LOADING_DELAY, LOADING_MIN));
        assert!(loading.pending());
        assert!(!loading.update_at(false, t0 + ms(100), LOADING_DELAY, LOADING_MIN));
        assert!(!loading.pending());
        // Slow work shows it after the delay...
        assert!(!loading.update_at(true, t0 + ms(200), LOADING_DELAY, LOADING_MIN));
        assert!(loading.update_at(true, t0 + ms(460), LOADING_DELAY, LOADING_MIN));
        // ...and keeps it for the minimum even if the work ends right away.
        assert!(loading.update_at(false, t0 + ms(500), LOADING_DELAY, LOADING_MIN));
        assert!(loading.pending());
        assert!(!loading.update_at(false, t0 + ms(870), LOADING_DELAY, LOADING_MIN));
        assert!(!loading.visible());
    }
}
