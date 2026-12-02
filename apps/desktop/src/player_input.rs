//! What quick presses in the player add up to, as plain state tested
//! without a window: holding play/pause or the video to play at 2×, arrow
//! seeks that build on each other, and the message a volume step shows.
//! `ui.rs` and `player_ui.rs` wire these to keys, the pointer, and libmpv
//! or AVFoundation.

use crate::i18n::{tr, trf};
use crate::model::seek_target;
use std::time::{Duration, Instant};

/// How long the play/pause key or the primary button must stay down before
/// playback speeds up. A deliberate tap is over well within this, so taps
/// still toggle pause; any longer and the hold starts to feel late. It is
/// in the 300–400 ms band YouTube's press and hold uses.
pub const HOLD_DELAY: Duration = Duration::from_millis(350);
/// The speed a hold plays at.
pub const HOLD_SPEED: f64 = 2.;
/// How far the pointer may wander, in pixels, while a press can still
/// become a hold. Further than this it is a drag, which looks around a 360°
/// video or does nothing, as before.
pub const HOLD_SLOP: f32 = 4.;
/// Seeks closer together than this build on each other.
pub const SEEK_RUN_GAP: Duration = Duration::from_secs(1);

/// What a hold is held with.
#[derive(Clone, Debug, PartialEq)]
pub enum HoldInput {
    /// A key, by GPUI's name for it (`space`). Its release is matched by
    /// name alone, so letting go of a modifier first still ends the hold.
    Key(String),
    /// The primary button, pressed at this window point.
    Pointer { x: f32, y: f32 },
}

#[derive(Clone, Debug, Default, PartialEq)]
enum HoldState {
    #[default]
    Idle,
    /// Down, but not yet for [`HOLD_DELAY`].
    Pressed { input: HoldInput, generation: u64 },
    /// Playing at [`HOLD_SPEED`]; `previous` comes back on release.
    Holding { input: HoldInput, previous: f64 },
    /// Still down after another speed was chosen. The new speed stays, and
    /// letting go does nothing.
    Spent { input: HoldInput },
}

/// Holding the play/pause key, or the primary button on the video, plays
/// at [`HOLD_SPEED`] until it is let go, then puts the exact speed from
/// before back. A shorter press of the key is a tap that toggles pause.
#[derive(Debug, Default)]
pub struct SpeedHold {
    state: HoldState,
    generation: u64,
    /// A pointer hold just ended; the click its release makes is not one.
    swallow_click: bool,
}

/// What letting go, or an interruption, asks of the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Release {
    Nothing,
    /// The key was tapped: toggle pause, as the key always has.
    Tap,
    /// Put this speed back.
    Restore(f64),
}

impl SpeedHold {
    /// A press starts. Returns the generation to hand back to
    /// [`Self::engage`] after [`HOLD_DELAY`], or None while another press
    /// or hold is under way, which this one leaves alone.
    pub fn press(&mut self, input: HoldInput) -> Option<u64> {
        if self.state != HoldState::Idle {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.state = HoldState::Pressed {
            input,
            generation: self.generation,
        };
        Some(self.generation)
    }

    /// The press `generation` has lasted [`HOLD_DELAY`]. If it is still down,
    /// it becomes a hold from `speed`, and the caller plays at
    /// [`HOLD_SPEED`]. False for a press already let go, dragged, or
    /// replaced.
    pub fn engage(&mut self, generation: u64, speed: f64) -> bool {
        match &self.state {
            HoldState::Pressed {
                input,
                generation: pressed,
            } if *pressed == generation => {
                self.state = HoldState::Holding {
                    input: input.clone(),
                    previous: speed,
                };
                true
            }
            _ => false,
        }
    }

    /// The key named `key` came up.
    pub fn release_key(&mut self, key: &str) -> Release {
        self.release(|input| matches!(input, HoldInput::Key(held) if held == key))
    }

    /// The primary button came up, anywhere.
    pub fn release_pointer(&mut self) -> Release {
        let release = self.release(|input| matches!(input, HoldInput::Pointer { .. }));
        if matches!(release, Release::Restore(_)) {
            self.swallow_click = true;
        }
        release
    }

    fn release(&mut self, ours: impl Fn(&HoldInput) -> bool) -> Release {
        let input = match &self.state {
            HoldState::Idle => return Release::Nothing,
            HoldState::Pressed { input, .. }
            | HoldState::Holding { input, .. }
            | HoldState::Spent { input } => input,
        };
        if !ours(input) {
            return Release::Nothing;
        }
        match std::mem::take(&mut self.state) {
            // A click on the video keeps doing what it did before.
            HoldState::Pressed {
                input: HoldInput::Key(_),
                ..
            } => Release::Tap,
            HoldState::Holding { previous, .. } => Release::Restore(previous),
            _ => Release::Nothing,
        }
    }

    /// The pointer moved to `(x, y)` with its button down. A press that
    /// hasn't become a hold yet and has moved past [`HOLD_SLOP`] is a drag,
    /// not a hold.
    pub fn pointer_moved(&mut self, x: f32, y: f32) {
        if let HoldState::Pressed {
            input:
                HoldInput::Pointer {
                    x: from_x,
                    y: from_y,
                },
            ..
        } = self.state
            && (x - from_x).hypot(y - from_y) > HOLD_SLOP
        {
            self.state = HoldState::Idle;
        }
    }

    /// Ends whatever is under way, for when its release may never arrive
    /// here: the window lost focus, another file opened, the player was
    /// left, or casting took over. Returns the speed to put back, if any.
    pub fn interrupt(&mut self) -> Release {
        match std::mem::take(&mut self.state) {
            HoldState::Holding { previous, .. } => Release::Restore(previous),
            _ => Release::Nothing,
        }
    }

    /// Another speed was chosen during the hold. It stays, and letting go
    /// changes nothing.
    pub fn forget(&mut self) {
        if let HoldState::Holding { input, .. } = &self.state {
            self.state = HoldState::Spent {
                input: input.clone(),
            };
        }
    }

    /// Whether a click on the video is the end of a hold rather than a
    /// click, once: the video's click handler asks.
    pub fn take_swallowed_click(&mut self) -> bool {
        std::mem::take(&mut self.swallow_click)
    }

    /// A new press on the video: any click left over from an earlier hold
    /// (released elsewhere, so no click came) no longer applies.
    pub fn clear_swallowed_click(&mut self) {
        self.swallow_click = false;
    }

    /// Playing at [`HOLD_SPEED`] because of a hold, so the indicator shows.
    pub fn holding(&self) -> bool {
        matches!(self.state, HoldState::Holding { .. })
    }

    /// Whether `key` is the key down for a press or hold, whose repeats
    /// belong to it.
    pub fn holds_key(&self, key: &str) -> bool {
        match &self.state {
            HoldState::Pressed { input, .. }
            | HoldState::Holding { input, .. }
            | HoldState::Spent { input } => {
                matches!(input, HoldInput::Key(held) if held == key)
            }
            HoldState::Idle => false,
        }
    }

    /// The speed to save in settings, which is never the hold's own:
    /// `speed` is what plays now.
    pub fn remembered(&self, speed: f64) -> f64 {
        match self.state {
            HoldState::Holding { previous, .. } => previous,
            _ => speed,
        }
    }
}

/// Where a seek lands, and how far its run has moved in all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeekStep {
    pub target: f64,
    pub total: f64,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    target: f64,
    total: f64,
    at: Instant,
}

/// Seeks by the arrow keys, the bar's back and forward buttons, and the
/// jump keys. libmpv reports the new position only once a seek lands, so
/// a press soon after another builds on where that one was going rather
/// than on the old position, and no press is lost.
#[derive(Debug, Default)]
pub struct SeekRun {
    run: Option<Run>,
}

impl SeekRun {
    /// A seek by `delta` seconds at `now`. Within [`SEEK_RUN_GAP`] of the
    /// last one it goes from that one's target; otherwise from `position`,
    /// starting a new run.
    pub fn step(&mut self, position: f64, delta: f64, duration: f64, now: Instant) -> SeekStep {
        let (from, total) = self
            .run
            .filter(|run| now.saturating_duration_since(run.at) < SEEK_RUN_GAP)
            .map_or((position, 0.), |run| (run.target, run.total));
        let target = seek_target(from, delta, duration);
        // Clamped at either end, the run counts only what it really moved.
        let total = total + (target - from);
        self.run = Some(Run {
            target,
            total,
            at: now,
        });
        SeekStep { target, total }
    }

    /// Some other seek or a new file: the next step starts afresh.
    pub fn reset(&mut self) {
        self.run = None;
    }
}

/// A run's total to the second, signed: "+30 s" or "−15 s".
pub fn seek_total_label(total: f64) -> String {
    let seconds = total.round();
    let sign = if seconds > 0. {
        "+"
    } else if seconds < 0. {
        "\u{2212}"
    } else {
        ""
    };
    trf("{0} s", &[&format_args!("{sign}{}", seconds.abs())])
}

/// What a volume step or mute shows: "Volume 55%", "Muted", or both when
/// the level changes while muted, so the step is seen and the silence
/// explained.
pub fn volume_message(volume: f64, muted: bool) -> String {
    let level = trf(
        "Volume {0}%",
        &[&format_args!("{:.0}", volume.max(0.).round())],
    );
    if muted {
        format!("{level} · {}", tr("Muted"))
    } else {
        level
    }
}

/// Just "Muted" when sound is turned off, and the level it comes back at
/// when it is turned on.
pub fn mute_message(volume: f64, muted: bool) -> String {
    if muted {
        tr("Muted").to_owned()
    } else {
        volume_message(volume, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space() -> HoldInput {
        HoldInput::Key("space".into())
    }

    fn pointer() -> HoldInput {
        HoldInput::Pointer { x: 100., y: 80. }
    }

    #[test]
    fn a_tap_toggles_pause_and_never_changes_speed() {
        let mut hold = SpeedHold::default();
        let generation = hold.press(space()).unwrap();
        assert!(hold.holds_key("space"));
        assert!(!hold.holding());
        assert_eq!(hold.release_key("space"), Release::Tap);
        // The timer that fires after the release finds nothing to hold.
        assert!(!hold.engage(generation, 1.));
        assert!(!hold.holding());
        assert!(!hold.holds_key("space"));
    }

    #[test]
    fn a_hold_plays_fast_and_restores_the_exact_speed() {
        let mut hold = SpeedHold::default();
        let generation = hold.press(space()).unwrap();
        assert!(hold.engage(generation, 1.25));
        assert!(hold.holding());
        // Settings keep the speed from before the hold, never 2×.
        assert_eq!(hold.remembered(HOLD_SPEED), 1.25);
        // Repeats of the held key belong to it; other keys don't.
        assert!(hold.holds_key("space"));
        assert!(!hold.holds_key("k"));
        assert_eq!(hold.release_key("k"), Release::Nothing);
        assert_eq!(hold.release_key("space"), Release::Restore(1.25));
        assert!(!hold.holding());
        assert_eq!(hold.remembered(1.25), 1.25);
        assert_eq!(hold.release_key("space"), Release::Nothing);
    }

    #[test]
    fn a_stale_timer_cannot_engage_a_newer_press() {
        let mut hold = SpeedHold::default();
        let first = hold.press(space()).unwrap();
        assert_eq!(hold.release_key("space"), Release::Tap);
        let second = hold.press(space()).unwrap();
        assert!(!hold.engage(first, 1.));
        assert!(hold.engage(second, 1.));
    }

    #[test]
    fn a_second_press_leaves_the_running_hold_alone() {
        let mut hold = SpeedHold::default();
        let generation = hold.press(pointer()).unwrap();
        assert!(hold.engage(generation, 0.75));
        assert_eq!(hold.press(space()), None);
        assert_eq!(hold.release_key("space"), Release::Nothing);
        assert_eq!(hold.release_pointer(), Release::Restore(0.75));
    }

    #[test]
    fn losing_focus_ends_the_hold_and_the_late_release_does_nothing() {
        let mut hold = SpeedHold::default();
        let generation = hold.press(space()).unwrap();
        assert!(hold.engage(generation, 1.5));
        assert_eq!(hold.interrupt(), Release::Restore(1.5));
        assert!(!hold.holding());
        assert_eq!(hold.release_key("space"), Release::Nothing);
        // A press interrupted before it became a hold is not a tap either.
        let generation = hold.press(space()).unwrap();
        assert_eq!(hold.interrupt(), Release::Nothing);
        assert!(!hold.engage(generation, 1.));
        assert_eq!(hold.release_key("space"), Release::Nothing);
    }

    #[test]
    fn a_drag_is_not_a_hold() {
        let mut hold = SpeedHold::default();
        let generation = hold.press(pointer()).unwrap();
        // A tremor within the slop still counts as holding still.
        hold.pointer_moved(102., 81.);
        hold.pointer_moved(100. + HOLD_SLOP + 0.5, 80.);
        assert!(!hold.engage(generation, 1.));
        assert_eq!(hold.release_pointer(), Release::Nothing);
        assert!(!hold.take_swallowed_click());
        // Once a hold has started, moving keeps it.
        let generation = hold.press(pointer()).unwrap();
        hold.pointer_moved(101., 80.);
        assert!(hold.engage(generation, 1.));
        hold.pointer_moved(300., 300.);
        assert!(hold.holding());
    }

    #[test]
    fn a_quick_click_stays_a_click_and_a_held_one_is_swallowed() {
        let mut hold = SpeedHold::default();
        hold.press(pointer()).unwrap();
        assert_eq!(hold.release_pointer(), Release::Nothing);
        assert!(!hold.take_swallowed_click());
        let generation = hold.press(pointer()).unwrap();
        assert!(hold.engage(generation, 1.));
        assert_eq!(hold.release_pointer(), Release::Restore(1.));
        assert!(hold.take_swallowed_click());
        assert!(!hold.take_swallowed_click());
        // Released off the video, no click came to take it; the next
        // press clears it.
        let generation = hold.press(pointer()).unwrap();
        assert!(hold.engage(generation, 1.));
        hold.release_pointer();
        hold.clear_swallowed_click();
        assert!(!hold.take_swallowed_click());
    }

    #[test]
    fn choosing_a_speed_during_a_hold_keeps_it() {
        let mut hold = SpeedHold::default();
        let generation = hold.press(space()).unwrap();
        assert!(hold.engage(generation, 1.));
        hold.forget();
        assert!(!hold.holding());
        assert_eq!(hold.remembered(3.), 3.);
        assert!(hold.holds_key("space"));
        assert_eq!(hold.release_key("space"), Release::Nothing);
    }

    fn after(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    #[test]
    fn quick_seeks_build_on_the_pending_target() {
        let start = Instant::now();
        let mut run = SeekRun::default();
        // libmpv still reports 100 s for every press: none of them is lost.
        let step = |run: &mut SeekRun, delta, at| run.step(100., delta, 600., after(start, at));
        assert_eq!(
            step(&mut run, 10., 0),
            SeekStep {
                target: 110.,
                total: 10.
            }
        );
        assert_eq!(step(&mut run, 10., 300).target, 120.);
        assert_eq!(
            step(&mut run, 10., 900),
            SeekStep {
                target: 130.,
                total: 30.
            }
        );
        // Turning around counts down from where the run had got to.
        assert_eq!(
            step(&mut run, -15., 1500),
            SeekStep {
                target: 115.,
                total: 15.
            }
        );
    }

    #[test]
    fn a_pause_between_seeks_starts_a_new_run() {
        let start = Instant::now();
        let mut run = SeekRun::default();
        run.step(100., 10., 600., start);
        let next = run.step(112., 10., 600., after(start, 1000));
        assert_eq!(
            next,
            SeekStep {
                target: 122.,
                total: 10.
            }
        );
        run.reset();
        assert_eq!(run.step(50., -5., 600., after(start, 1100)).total, -5.);
    }

    #[test]
    fn a_run_counts_only_what_it_moved_at_either_end() {
        let start = Instant::now();
        let mut run = SeekRun::default();
        assert_eq!(run.step(595., 10., 600., start).total, 5.);
        assert_eq!(
            run.step(595., 10., 600., after(start, 200)),
            SeekStep {
                target: 600.,
                total: 5.
            }
        );
        run.reset();
        assert_eq!(run.step(4., -10., 600., start).total, -4.);
    }

    #[test]
    fn totals_read_as_signed_seconds() {
        assert_eq!(seek_total_label(30.), "+30 s");
        assert_eq!(seek_total_label(-15.), "\u{2212}15 s");
        assert_eq!(seek_total_label(0.2), "0 s");
        assert_eq!(seek_total_label(-0.2), "0 s");
        assert_eq!(seek_total_label(4.6), "+5 s");
    }

    #[test]
    fn every_volume_step_and_mute_has_a_message() {
        assert_eq!(volume_message(55., false), "Volume 55%");
        assert_eq!(volume_message(0., false), "Volume 0%");
        assert_eq!(volume_message(130.4, false), "Volume 130%");
        assert_eq!(volume_message(-3., false), "Volume 0%");
        assert_eq!(volume_message(55., true), "Volume 55% · Muted");
        assert_eq!(mute_message(55., true), "Muted");
        assert_eq!(mute_message(55., false), "Volume 55%");
    }
}
