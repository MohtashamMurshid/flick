//! Playback view: the video surface with style-specific overlay controls.

use super::{
    chrome_ui::{flat_placeholder, notice, spinner, thumbnail, video_glass},
    *,
};
use crate::i18n::{tr, trf};
use crate::motion;
use crate::playback::{EndReason, Track};
use crate::player_input::{HOLD_DELAY, HOLD_SPEED, HoldInput, Release};
use crate::player_prefs::{
    ControlsChoice, EQ_BANDS, EQ_LIMIT, EQ_PRESETS, EQ_STEP, eq_preset_label,
};
use crate::video_adjust::{
    ASPECTS, CROPS, Color, Deinterlace, Effect, Zoom, aspect_label, crop_label,
};
use gpui::{
    AnyElement, DispatchPhase, FontWeight, MouseMoveEvent, MouseUpEvent, Point, Rgba,
    linear_color_stop, linear_gradient, point,
};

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

/// The open the player shows, from a load libmpv accepted to its first
/// picture. The player draws from this, never from the dismissible error
/// banner, so dismissing the banner can't make a failed open look pending.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum OpenState {
    /// Nothing is opening.
    #[default]
    Idle,
    /// Waiting for the first picture. Nothing shows until
    /// [`motion::OPEN_DELAY`] passes, so fast opens never flash.
    Opening(Opening),
    /// A picture arrived, or the file has no picture to wait for.
    Shown,
    /// The open failed for this reason: libmpv ended the file with an
    /// error, playback stopped, or a Try Again was refused before libmpv
    /// took it. It stays until another open starts.
    Failed(String),
}

/// One wait for a first picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Opening {
    /// Tells waits apart. The card's entrance is keyed on it, so it plays
    /// once per open and never restarts for another request's preflight.
    pub(super) attempt: u64,
    /// Try Again started it: the card says "Retrying", and further presses
    /// of Try Again are ignored until it settles.
    pub(super) retry: bool,
    /// The keyboard started it: the card appears at full opacity, with no
    /// entrance.
    pub(super) instant: bool,
}

/// The card the player shows before its first picture; see
/// [`OpenState::card`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OpenCard {
    None,
    /// "Opening …", once the open has waited [`motion::OPEN_DELAY`].
    Opening,
    /// "Retrying …", in the failure's card, from the moment Try Again is
    /// pressed.
    Retrying,
    /// The failure, with Try Again (when there is a video to retry) and
    /// Back.
    Failed,
    /// Playing with no picture to show.
    AudioOnly,
}

impl OpenCard {
    /// The card's controls, which keep focus while it shows. Retrying
    /// keeps the failure's, so focus stays on Try Again.
    pub(super) fn controls(self, retryable: bool) -> &'static [&'static str] {
        match self {
            Self::Opening => &OPEN_CARD_CONTROLS[..1],
            Self::Retrying => &OPEN_CARD_CONTROLS[1..],
            Self::Failed if retryable => &OPEN_CARD_CONTROLS[1..],
            Self::Failed => &OPEN_CARD_CONTROLS[2..],
            Self::None | Self::AudioOnly => &[],
        }
    }
}

impl Opening {
    /// A wait for a load libmpv accepted, started as `origin` says.
    pub(super) fn new(attempt: u64, origin: Origin) -> Self {
        Self {
            attempt,
            retry: false,
            instant: origin == Origin::Keyboard,
        }
    }
}

impl OpenState {
    /// The card for this state. `delay_passed` says whether the open has
    /// waited out [`motion::OPEN_DELAY`]; a retry shows without it.
    pub(super) fn card(&self, delay_passed: bool) -> OpenCard {
        match self {
            Self::Opening(open) if open.retry => OpenCard::Retrying,
            Self::Opening(_) if delay_passed => OpenCard::Opening,
            Self::Opening(_) | Self::Idle => OpenCard::None,
            Self::Failed(_) => OpenCard::Failed,
            Self::Shown => OpenCard::AudioOnly,
        }
    }

    pub(super) fn opening(&self) -> bool {
        matches!(self, Self::Opening(_))
    }

    /// A Try Again is in flight.
    pub(super) fn retrying(&self) -> bool {
        matches!(self, Self::Opening(open) if open.retry)
    }

    /// libmpv accepted a load: a new wait, `next`. The load a Try Again in
    /// flight was waiting for (the same video) carries that wait on instead,
    /// card and delay included. Returns whether a new wait began.
    pub(super) fn begin(&mut self, next: Opening, same_video: bool) -> bool {
        if same_video && self.retrying() {
            return false;
        }
        *self = Self::Opening(next);
        true
    }

    /// Try Again on a failed open: a wait starts at once, as `attempt`.
    /// Anything but a failure is left alone, a retry in flight included, so
    /// repeated presses do nothing. Returns whether the retry started.
    pub(super) fn retry(&mut self, attempt: u64) -> bool {
        if !matches!(self, Self::Failed(_)) {
            return false;
        }
        *self = Self::Opening(Opening {
            attempt,
            retry: true,
            instant: false,
        });
        true
    }

    /// The request of a Try Again in flight was refused before libmpv took
    /// it (a missing file, a refused load or transcode): the card says why,
    /// as the banner does. Other waits are left alone; their request isn't
    /// the one on screen.
    pub(super) fn refused(&mut self, reason: &str) {
        if self.retrying() {
            *self = Self::Failed(reason.to_owned());
        }
    }

    /// The first picture arrived. A failure reported before it is handed
    /// back for the banner, since the video plays after all.
    pub(super) fn shown(&mut self) -> Option<String> {
        match std::mem::replace(self, Self::Shown) {
            Self::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// The loaded file has no video track, so there's no picture to wait
    /// for: a wait, or a failure that got there first, becomes the
    /// audio-only state. The failure is handed back for the banner.
    pub(super) fn audio_only(&mut self) -> Option<String> {
        match self {
            Self::Shown => None,
            Self::Idle | Self::Opening(_) | Self::Failed(_) => self.shown(),
        }
    }

    /// An error from libmpv about the loaded file. Only a `fatal` one fails
    /// the open (see [`Self::fail`]). Playback survives any other, such as a
    /// refused command or a lost event, so it is handed straight back for
    /// the banner and the open goes on waiting.
    pub(super) fn error(&mut self, reason: String, fatal: bool) -> Option<String> {
        if fatal {
            self.fail(reason)
        } else {
            Some(reason)
        }
    }

    /// A fatal failure of the loaded file. While its open is waiting or has
    /// failed, it becomes that open's failure (the newest reason wins).
    /// Otherwise it is handed back for the banner.
    pub(super) fn fail(&mut self, reason: String) -> Option<String> {
        match self {
            Self::Opening(_) | Self::Failed(_) => {
                *self = Self::Failed(reason);
                None
            }
            Self::Idle | Self::Shown => Some(reason),
        }
    }

    /// libmpv ended the loaded file without an error before its first
    /// picture, which [`ended_early`] explains: the open fails for `reason`.
    /// A shown video, or a failure that got there first, is left alone.
    /// Returns whether the open failed.
    pub(super) fn ended(&mut self, reason: String) -> bool {
        if !self.opening() {
            return false;
        }
        *self = Self::Failed(reason);
        true
    }

    /// Back to the library. With picture in picture playing, the video is
    /// still on screen there, so nothing changes. Otherwise a wait is
    /// abandoned, since the frame is cleared and coming back waits for a new
    /// one, and a failure stays until another open.
    pub(super) fn leave(&mut self, pip: bool) {
        if !pip && !matches!(self, Self::Failed(_)) {
            *self = Self::Idle;
        }
    }
}

/// What started a request: the keyboard (a shortcut, or Enter or Space on
/// a focused control or menu item) or anything else, the pointer or Flick
/// itself. What the keyboard starts appears without an entrance
/// (`gpui-motion` §1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Origin {
    #[default]
    Pointer,
    Keyboard,
}

impl Origin {
    pub(super) fn of(event: &ClickEvent) -> Self {
        if event.is_keyboard() {
            Self::Keyboard
        } else {
            Self::Pointer
        }
    }
}

/// Why an open failed when libmpv ended its file without an error before
/// the first picture. `None` for an error end, which the failure before it
/// explains.
pub(super) fn ended_early(reason: EndReason) -> Option<String> {
    let reason = match reason {
        EndReason::Error => return None,
        EndReason::Eof => tr("The video ended before anything could be shown."),
        EndReason::Redirect => {
            tr("This is a playlist, not a single video. Open one of its videos instead.")
        }
        EndReason::Stop | EndReason::Quit => tr("Playback stopped before the video opened."),
    };
    Some(reason.into())
}

/// Whether a loaded file plays without a picture: it has sound and no
/// selected video track. A listed video track isn't enough, since libmpv
/// leaves one unselected when its decoder is unavailable and plays the
/// sound alone; and before libmpv selects tracks, nothing is selected.
pub(super) fn audio_only(tracks: &[Track]) -> bool {
    let selected = |kind: &str| {
        tracks
            .iter()
            .any(|track| track.selected && track.kind == kind)
    };
    selected("audio") && !selected("video")
}

/// The same render error on this many frames in a row, before the first
/// picture, fails the open. Fewer stay in the banner.
const PERSISTENT_FRAME_ERRORS: u32 = 3;

/// Render errors in a row; see [`PERSISTENT_FRAME_ERRORS`].
#[derive(Debug, Default)]
pub(super) struct FrameErrors {
    last: Option<String>,
    count: u32,
}

impl FrameErrors {
    /// A frame failed to draw with `error`. Returns whether the same error
    /// has now come often enough in a row to be persistent.
    pub(super) fn failed(&mut self, error: &str) -> bool {
        if self.last.as_deref() == Some(error) {
            self.count += 1;
        } else {
            self.last = Some(error.to_owned());
            self.count = 1;
        }
        self.count >= PERSISTENT_FRAME_ERRORS
    }

    /// A frame drew, or another open began.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

/// About a pixel's worth of time on a timeline `width` wide, and at least a
/// quarter second: how far the pointer moves before the preview is asked
/// for again, and how close a preview must be to the time on the card.
pub(super) fn preview_step(duration: f64, width: Pixels) -> f64 {
    (duration / f64::from(f32::from(width)).max(1.)).max(0.25)
}

/// The timeline preview's requests, and which answer the card may show:
/// each image is tied to the request that produced it.
#[derive(Debug)]
pub(super) struct PreviewRequests {
    /// The time of the newest request still wanted. NaN when there is
    /// none, so the next hover asks again wherever it is.
    requested: f64,
    /// The newest request's generation.
    generation: u64,
    /// Answers up to this generation are stale.
    shown: u64,
    /// The time the shown image was decoded for; NaN with none.
    image: f64,
}

impl Default for PreviewRequests {
    fn default() -> Self {
        Self {
            requested: f64::NAN,
            generation: 0,
            shown: 0,
            image: f64::NAN,
        }
    }
}

impl PreviewRequests {
    /// The pointer is over `time`. Returns the generation of a new request
    /// when there is none for this spot, within `step` (see
    /// [`preview_step`]).
    pub(super) fn ask(&mut self, time: f64, step: f64) -> Option<u64> {
        if (time - self.requested).abs() < step {
            return None;
        }
        self.requested = time;
        self.generation += 1;
        Some(self.generation)
    }

    /// The request being decoded was cancelled: the controls hid, the
    /// pointer left, or the timeline moved from under it. Its time is
    /// forgotten, so the same spot decodes again, and an answer still on
    /// its way is dropped.
    pub(super) fn cancel(&mut self) {
        self.requested = f64::NAN;
        self.shown = self.generation;
    }

    /// An answer for request `generation`, decoded at `time`. Returns
    /// whether to show it: an answer to a request since replaced or
    /// cancelled is not.
    pub(super) fn answer(&mut self, generation: u64, time: f64) -> bool {
        if generation <= self.shown {
            return false;
        }
        self.shown = generation;
        self.image = time;
        true
    }

    /// Whether the shown image was decoded for `time`, the card's time,
    /// within `step`. An image for another spot is never shown with it.
    pub(super) fn shows(&self, time: f64, step: f64) -> bool {
        (time - self.image).abs() < step
    }

    /// Another video, Back, or a deleted file: nothing asked for or shown.
    pub(super) fn reset(&mut self) {
        self.cancel();
        self.image = f64::NAN;
    }
}

/// The fraction and time under `mouse` on a timeline at `bounds`, while the
/// pointer is over it.
pub(super) fn timeline_point(
    bounds: Bounds<Pixels>,
    mouse: Point<Pixels>,
    duration: f64,
) -> Option<(f32, f64)> {
    if !bounds.contains(&mouse) || duration <= 0. || bounds.size.width <= px(0.) {
        return None;
    }
    let fraction =
        (f32::from(mouse.x - bounds.origin.x) / f32::from(bounds.size.width)).clamp(0., 1.);
    Some((fraction, f64::from(fraction) * duration))
}

/// What [`TimelineHover::follow`] found this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum HoverChange {
    Steady,
    /// The timeline moved under a still pointer, which now points at this
    /// time: ask for its preview.
    Moved(f64),
    /// The hover ended: its timeline is gone, or moved from under the
    /// pointer. Cancel its preview.
    Dropped,
}

/// The pointer over the timeline and the preview card it brings up. The
/// card stays where the pointer was while it fades out.
#[derive(Clone, Debug)]
pub(super) struct TimelineHover {
    /// The fraction and time under the pointer, against `measured`.
    pointer: Option<(f32, f64)>,
    /// Where the card is drawn.
    card: Option<(f32, f64)>,
    /// The timeline's bounds that `pointer` and `card` were measured
    /// against.
    measured: Bounds<Pixels>,
    fade: motion::Fade,
}

impl Default for TimelineHover {
    fn default() -> Self {
        Self {
            pointer: None,
            card: None,
            measured: Bounds::default(),
            fade: motion::Fade::at(0.),
        }
    }
}

impl TimelineHover {
    /// The pointer is over the timeline at `fraction` and `time`, measured
    /// against the timeline's bounds `timeline`.
    pub(super) fn point(&mut self, fraction: f32, time: f64, timeline: Bounds<Pixels>) {
        self.pointer = Some((fraction, time));
        self.measured = timeline;
    }

    #[cfg(test)]
    pub(super) fn pointer(&self) -> Option<(f32, f64)> {
        self.pointer
    }

    /// The pointer left the timeline, or the controls are hiding under it:
    /// the card fades out where it was. GPUI doesn't report the pointer
    /// leaving an element that unmounts, so hiding the controls says so.
    pub(super) fn leave(&mut self) {
        self.pointer = None;
    }

    /// Gone at once, card included: a new video, Back, or a deleted file.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Moves the card along for one frame. `timeline` is the timeline's
    /// current bounds, or `None` when the controls aren't drawn; `mouse` is
    /// the pointer's window position.
    ///
    /// When the timeline moves under a still pointer, as when its time
    /// labels change width every second on a long video, the pointer's spot
    /// is measured again against the new bounds; only a pointer no longer
    /// over the timeline ends the hover.
    pub(super) fn follow(
        &mut self,
        timeline: Option<Bounds<Pixels>>,
        mouse: Point<Pixels>,
        duration: f64,
        reduce_motion: bool,
    ) -> HoverChange {
        let Some(timeline) = timeline else {
            let had_pointer = self.pointer.is_some();
            self.clear();
            return if had_pointer {
                HoverChange::Dropped
            } else {
                HoverChange::Steady
            };
        };
        let mut change = HoverChange::Steady;
        if self.measured != timeline {
            if self.pointer.is_some() {
                match timeline_point(timeline, mouse, duration) {
                    Some((fraction, time)) => {
                        self.pointer = Some((fraction, time));
                        change = HoverChange::Moved(time);
                    }
                    None => {
                        self.pointer = None;
                        change = HoverChange::Dropped;
                    }
                }
            }
            if self.pointer.is_none() {
                // A card fading out was placed against bounds that are gone.
                self.card = None;
                self.fade = motion::Fade::at(0.);
            }
            self.measured = timeline;
        }
        match self.pointer {
            Some(at) => {
                self.card = Some(at);
                self.fade.retarget(1., motion::PREVIEW_IN, reduce_motion);
            }
            None => self.fade.retarget(0., motion::PREVIEW_OUT, reduce_motion),
        }
        if !self.fade.visible() {
            self.card = None;
        }
        change
    }

    /// The card's fraction, time, and opacity, while it is drawn.
    pub(super) fn card(&self) -> Option<(f32, f64, f32)> {
        self.card
            .map(|(fraction, time)| (fraction, time, self.fade.value()))
    }

    /// Asks for frames while the card fades.
    pub(super) fn frame(&self, window: &mut Window) {
        self.fade.frame(window);
    }

    /// Anything to drop if the timeline moves.
    pub(super) fn active(&self) -> bool {
        self.pointer.is_some() || self.card.is_some()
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

/// Player chrome at `opacity`. Seen tens of times a day, it only fades: no
/// slide (`gpui-motion` §1).
fn hud_layer(element: impl IntoElement, opacity: f32) -> Div {
    div().absolute().inset_0().child(element).opacity(opacity)
}

/// The controls of the open card, whose focus must not outlive it.
const OPEN_CARD_CONTROLS: [&str; 3] = ["opening-back", "open-retry", "open-failed-back"];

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
        .child(tr("Buffering…"))
}

/// The "2×" pill's height, which the status toast moves down by while it
/// shows, so the two never overlap.
pub(super) const SPEED_HOLD_PILL_HEIGHT: f32 = 32.;

/// "2× ▶▶" on video while a hold plays faster, in the buffering pill's
/// look.
fn speed_hold_pill(t: &Theme) -> Div {
    let label = format!("{HOLD_SPEED}×");
    let arrow = || icon("play", 11., rgb(ON_VIDEO));
    h_flex()
        .h(px(SPEED_HOLD_PILL_HEIGHT))
        .gap(px(6.))
        .px(px(14.))
        .rounded_full()
        .bg(rgba(0x000000b3))
        .text_color(rgb(ON_VIDEO))
        .text_size(t.font(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .a11y(A11y::new("speed-hold", A11yRole::Text, label.clone()))
        .child(label)
        // Two play arrows overlapping read as fast forward.
        .child(
            h_flex()
                .child(arrow())
                .child(div().ml(px(-4.)).child(arrow())),
        )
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
        let leaving = show && self.controls_fade.target() == 0.;
        self.follow_timeline_preview(
            show && self.file_loaded && !self.cast_holds_player(),
            window,
            t.reduce_motion,
        );
        // Picture in picture draws the pill, and asks for its own frames.
        let buffering = if self.pip.is_none() {
            self.buffering_fade.frame(window)
        } else {
            0.
        };
        self.release_open_card_focus(window);
        let controls_height = controls_height(self.controls_style(cx));
        let menu = self.menu_panel(cx);
        // On their way out the bars are only drawn: no clicks, hovers,
        // tooltips, focus, or window controls (see `hud_inert`), so nothing
        // acts on what is leaving and a tooltip goes with the first such
        // frame. Clicks fall through to what is under them; moving or
        // pressing the pointer brings the bars back (see `wake_controls`).
        self.hud_inert.set(leaving);
        let titlebar = show.then(|| hud_layer(self.player_titlebar(window, cx), hud));
        let controls = (show && self.file_loaded).then(|| {
            A11y::new("player-controls", A11yRole::Group, tr("Player controls"))
                .scope(hud_layer(self.player_controls(window, cx), hud))
        });
        self.hud_inert.set(false);
        // Over a picture on the GPU layer, nothing opaque is painted, so
        // the layer beneath GPUI's view shows through.
        let native = self.native_picture_shown() && self.pip.is_none();
        div()
            .relative()
            .size_full()
            .when(!native, |d| d.bg(rgb(0x000000)))
            .child(self.video_surface(cx))
            .children(if native {
                self.subtitle_overlay(if show { controls_height + 8. } else { 0. })
            } else {
                None
            })
            .children(titlebar)
            .children(controls)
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
                                    tr("Dismiss"),
                                    cx,
                                    |this, w, cx| this.handle(Control::DismissError, w, cx),
                                )),
                        ),
                )
            })
            .when_some(menu, |d, panel| {
                d.child(self.mount_panel(panel, controls_height, window, cx))
            })
            // Picture in picture shows its own; here it would sit on the
            // placeholder.
            .when(buffering > 0., |d| {
                d.child(
                    h_flex()
                        .absolute()
                        .inset_0()
                        .justify_center()
                        .child(buffering_pill(&t, "buffering-spinner", 14.).opacity(buffering)),
                )
            })
            // Where the status toast goes; the toast moves below it.
            .when(self.speed_hold_fade.visible(), |d| {
                let opacity = self.speed_hold_fade.frame(window);
                d.child(
                    h_flex()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(t.titlebar_height.max(44.) + 12.))
                        .justify_center()
                        .child(speed_hold_pill(&t).opacity(opacity)),
                )
            })
            .child(self.speed_hold_watch(cx))
            .when_some(self.up_next_card(cx), |d, card| {
                d.child(
                    div()
                        .absolute()
                        .right(px(16.))
                        .bottom(px(controls_height + 8.))
                        .child(card),
                )
            })
            .into_any_element()
    }

    /// Places an open panel beside the button that opened it, and fades it
    /// in a few pixels from that side when the pointer opened it. The title
    /// bar's panels hang under its buttons; the others sit above the
    /// control bar.
    fn mount_panel(
        &self,
        panel: AnyElement,
        controls_height: f32,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        use crate::motion::SLIDE;
        let t = cx.theme();
        if !self
            .menu
            .is_some_and(super::overlays_ui::panel_from_titlebar)
        {
            let mount = div()
                .absolute()
                .right(px(16.))
                .bottom(px(controls_height + 8.))
                .child(panel);
            return self.panel_entrance(mount, SLIDE);
        }
        // Placed from where the title bar's buttons are laid out in this
        // same frame (the title bar is drawn before the panel), so a resize
        // never shows it at the old place first. While the title bar isn't
        // drawn, its usual place.
        let fallback = point(
            window.viewport_size().width - px(16.),
            px(t.titlebar_height.max(44.) + 8.),
        );
        super::overlays_ui::under_trigger(
            self.overlays.panel_trigger.clone(),
            fallback,
            self.panel_entrance(div().child(panel), -SLIDE),
        )
    }

    /// A panel's entrance, keyed on its opening, or the panel as it is when
    /// the keyboard opened it or motion is reduced.
    fn panel_entrance(
        &self,
        panel: impl IntoElement + Styled + 'static,
        travel: f32,
    ) -> AnyElement {
        match self.overlays.panel.entrance() {
            Some(generation) => crate::motion::enter(
                panel,
                ("player-panel", generation),
                crate::motion::PANEL_IN,
                travel,
                false,
            ),
            None => panel.into_any_element(),
        }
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

    /// The pointer moved or a key was pressed: the controls show, fading in
    /// from wherever they are, or with `instant` (a key press) at once.
    pub(super) fn wake_controls(&mut self, instant: bool, cx: &mut Context<Self>) {
        self.pointer_moved_at = Instant::now();
        if !self.controls_shown {
            self.set_controls_shown(true);
            if instant {
                self.controls_fade.retarget(1., motion::HUD_IN, true);
            }
            cx.notify();
        }
    }

    /// Whether holding can speed playback up now: a video playing here,
    /// not on a TV (which can't change speed), and slower than 2×. Paused,
    /// a press of play/pause plays at once, as it always has; at 2× or
    /// faster there is nothing to speed up, so it pauses at once too.
    pub(super) fn speed_hold_allowed(&self) -> bool {
        self.view == View::Player
            && self.file_loaded
            && self.playing()
            && !self.cast_holds_player()
            && self.snapshot.speed < HOLD_SPEED - 0.01
    }

    /// Whether a press of the primary button at `position` on the video
    /// may become a hold. Not over a disc menu or the puzzle, which take
    /// the click; not while a panel is open, which the click closes; and
    /// not on the title bar or the control bar while they show, where a
    /// press moves the window or is meant for a control.
    fn pointer_hold_allowed(&self, position: Point<Pixels>, window: &Window, cx: &App) -> bool {
        let disc_menu = self.dvd_view().is_some_and(|dvd| dvd.info.buttons > 0)
            || self.bluray_view().is_some_and(|bluray| bluray.info.menu);
        if !self.speed_hold_allowed()
            || self.pip.is_some()
            || self.menu.is_some()
            || self.control_pressed
            || self.scrubbing
            || self.changing_volume
            || self.dragging_slider.is_some()
            || self.video_adjust.puzzle.is_some()
            || disc_menu
        {
            return false;
        }
        if !self.controls_fade.visible() {
            return true;
        }
        let y = f32::from(position.y);
        let height = f32::from(window.viewport_size().height);
        y >= cx.theme().titlebar_height.max(44.)
            && y <= height - controls_height(self.controls_style(cx))
    }

    /// A press that may become a hold. After [`HOLD_DELAY`], if it is still
    /// down, playback goes to 2×. False when another press or hold is
    /// already under way.
    pub(super) fn press_speed_hold(&mut self, input: HoldInput, cx: &mut Context<Self>) -> bool {
        let Some(generation) = self.speed_hold.press(input) else {
            return false;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOLD_DELAY).await;
            let _ = this.update(cx, |this, cx| this.engage_speed_hold(generation, cx));
        })
        .detach();
        true
    }

    fn engage_speed_hold(&mut self, generation: u64, cx: &mut Context<Self>) {
        // Paused, sped up, or cast in the meantime: it stays a press, and
        // a key's release still toggles pause.
        if !self.speed_hold_allowed() {
            return;
        }
        if self.speed_hold.engage(generation, self.snapshot.speed) {
            self.property("speed", &HOLD_SPEED.to_string(), cx);
            // Feedback for something held appears at once (`gpui-motion` §6).
            self.speed_hold_fade = motion::Fade::at(1.);
            cx.notify();
        }
    }

    /// Acts on a release: a tap of the key toggles pause, and the end of a
    /// hold puts the speed back.
    pub(super) fn finish_speed_hold(
        &mut self,
        release: Release,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match release {
            Release::Tap => self.handle(Control::Play, window, cx),
            Release::Restore(speed) => self.restore_hold_speed(speed, cx),
            Release::Nothing => {}
        }
    }

    /// Ends a hold whose release may never come here; see
    /// [`crate::player_input::SpeedHold::interrupt`].
    pub(super) fn interrupt_speed_hold(&mut self, cx: &mut Context<Self>) {
        if let Release::Restore(speed) = self.speed_hold.interrupt() {
            self.restore_hold_speed(speed, cx);
        }
    }

    fn restore_hold_speed(&mut self, speed: f64, cx: &mut Context<Self>) {
        self.property("speed", &speed.to_string(), cx);
        self.hide_speed_hold_pill(cx);
    }

    /// Another speed was chosen: a hold under way keeps it rather than
    /// putting the old one back when let go.
    pub(super) fn speed_chosen(&mut self, cx: &mut Context<Self>) {
        if self.speed_hold.holding() {
            self.speed_hold.forget();
            self.hide_speed_hold_pill(cx);
        }
    }

    /// Fades the "2×" pill out, briefly, or at once with reduced motion.
    fn hide_speed_hold_pill(&mut self, cx: &mut Context<Self>) {
        let reduce_motion = cx.theme().reduce_motion;
        self.speed_hold_fade
            .retarget(0., motion::NOTICE_OUT, reduce_motion);
        cx.notify();
    }

    /// Follows the primary button anywhere in the window for a hold on the
    /// video: moving past the slop makes it a drag, and letting go ends it,
    /// whatever is under the pointer by then. Window-level listeners see
    /// every move and release, even over a control that stops them.
    fn speed_hold_watch(&self, cx: &mut Context<Self>) -> AnyElement {
        let flick = cx.weak_entity();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let moved = flick.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && event.pressed_button == Some(MouseButton::Left)
                    {
                        let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                        let _ = moved.update(cx, |this, _| this.speed_hold.pointer_moved(x, y));
                    }
                });
                let released = flick.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = released.update(cx, |this, cx| {
                            let release = this.speed_hold.release_pointer();
                            this.finish_speed_hold(release, window, cx);
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// Moves the timeline preview along: it fades in over
    /// [`motion::PREVIEW_IN`] where the pointer is, and out over
    /// [`motion::PREVIEW_OUT`] where it last was. Only while the timeline is
    /// `drawn`; otherwise the hover is dropped, so a stale card can't come
    /// back with the controls.
    fn follow_timeline_preview(&mut self, drawn: bool, window: &mut Window, reduce_motion: bool) {
        let timeline = drawn.then(|| self.timeline.get());
        match self.timeline_hover.follow(
            timeline,
            window.mouse_position(),
            self.snapshot.duration,
            reduce_motion,
        ) {
            HoverChange::Steady => {}
            HoverChange::Moved(time) => self.request_preview(time),
            HoverChange::Dropped => self.cancel_preview(),
        }
        self.timeline_hover.frame(window);
    }

    /// Moves focus off a control of the open card that isn't drawn this
    /// frame, because a picture arrived, the open failed, or Try Again was
    /// pressed, back to the player on the same frame, so shortcuts keep
    /// working.
    fn release_open_card_focus(&mut self, window: &mut Window) {
        let Some(focused) = self.focused.clone() else {
            return;
        };
        let drawn = self.open_card_controls();
        let lost = {
            let handles = self.control_focus.borrow();
            OPEN_CARD_CONTROLS
                .iter()
                .filter(|id| !drawn.contains(id))
                .any(|id| handles.get(&ElementId::from(*id)) == Some(&focused))
        };
        if lost {
            // Focusing while drawing takes effect in this frame's focus path.
            self.focus.focus(window);
            self.focused = Some(self.focus.clone());
        }
    }

    /// The open card's controls drawn this frame; see [`Self::open_status`].
    fn open_card_controls(&self) -> &'static [&'static str] {
        if self.picture_shown() || self.pip.is_some() || self.view != View::Player {
            return &[];
        }
        self.open_state
            .card(self.open_delay.visible())
            .controls(self.source().is_some())
    }

    fn video_surface(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = cx.theme().clone();
        let video_bounds = self.video_bounds.clone();
        // The GPU layer follows the video area every frame the player draws,
        // resizes and fullscreen included.
        let native = self.native_video.clone().filter(|_| self.pip.is_none());
        let flick = cx.weak_entity();
        div()
            .id("video")
            .when(
                self.file_loaded && self.pip.is_none() && !audio_only(&self.snapshot.tracks),
                |d| {
                    d.a11y(A11y::new(
                        "video-picture",
                        A11yRole::Image,
                        self.playing_title(),
                    ))
                },
            )
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        video_bounds.set(bounds);
                        if let Some(native) = &native
                            && let Some(flick) = flick.upgrade()
                        {
                            flick.read(cx).place_native_picture(native, bounds, window);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_scroll_wheel(cx.listener(|this, event: &gpui::ScrollWheelEvent, _, cx| {
                this.scroll_video(event, cx)
            }))
            // Dragging a 360° video looks around it, as in VLC. Holding
            // still plays at 2× until let go.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    if this.video_adjust.view360.is_some() {
                        this.look_drag = Some(event.position);
                    }
                    this.speed_hold.clear_swallowed_click();
                    // A double-click's second press toggles fullscreen.
                    if event.click_count == 1
                        && this.pointer_hold_allowed(event.position, window, cx)
                    {
                        let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                        this.press_speed_hold(HoldInput::Pointer { x, y }, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if this.dvd_pointer(event.position, false)
                    || this.bluray_pointer(event.position, false)
                {
                    return;
                }
                let Some(last) = this.look_drag else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) {
                    this.look_drag = None;
                    return;
                }
                // A tenth of a degree a point at 100°, finer when zoomed in.
                let scale = this
                    .video_adjust
                    .view360
                    .map_or(0.25, |view| f32::from(view.fov as i16) / 400.);
                let dx = (f32::from(last.x - event.position.x) * scale).round() as i32;
                let dy = (f32::from(event.position.y - last.y) * scale).round() as i32;
                if dx != 0 || dy != 0 {
                    this.look_drag = Some(event.position);
                    this.adjust_video(|v| v.look(dx, dy), cx);
                }
            }))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                // Letting go of a hold isn't a click: an open panel stays.
                if this.speed_hold.take_swallowed_click() {
                    return;
                }
                this.focus.focus(window);
                if this.dvd_pointer(event.position(), true)
                    || this.bluray_pointer(event.position(), true)
                {
                    return;
                }
                // The puzzle takes single clicks on the picture.
                if event.click_count() == 1
                    && let Some(place) = this.puzzle_place(event.position())
                {
                    this.adjust_video(
                        |v| {
                            if let Some(puzzle) = &mut v.puzzle {
                                puzzle.click(place);
                            }
                        },
                        cx,
                    );
                    if this
                        .video_adjust
                        .puzzle
                        .is_some_and(|puzzle| puzzle.solved())
                    {
                        this.show_status(tr("Puzzle solved"));
                    }
                    return;
                }
                if event.click_count() == 2 {
                    if this.accepts_video_double_click() {
                        window.toggle_fullscreen();
                    }
                } else if this.menu == Some(Menu::Cast) {
                    this.close_cast_panel(window, cx);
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
                                .child(tr("Playing in picture in picture")),
                        )
                        .child(self.button(
                            "pip-return",
                            Some("maximize"),
                            tr("Show Here"),
                            true,
                            cx,
                            |this, _, cx| this.close_pip(true, cx),
                        )),
                )
            })
            .when(self.pip.is_none() && !self.cast_holds_player(), |d| {
                // Keep the retained surface out of the placeholder's flex row.
                d.child(div().absolute().inset_0().child(self.video_frame.clone()))
            })
            .children(self.cast_overlay(cx))
            .when(
                !self.picture_shown() && self.pip.is_none() && !self.cast_holds_player(),
                |d| d.children(self.open_status(cx)),
            )
    }

    /// What the player shows before its first picture: nothing for a fast
    /// open, "Opening …" with a spinner once [`motion::OPEN_DELAY`] has
    /// passed, or the failure with Try Again and Back. Try Again turns the
    /// failure into "Retrying …" at once, in the same card. The first
    /// picture replaces any of them at once, with no animation.
    /// [`Self::open_card_controls`] lists the controls each case draws.
    fn open_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = cx.theme().clone();
        let title = self.playing_title();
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
            self.button(id, None, tr("Back"), primary, cx, |this, window, cx| {
                this.handle(Control::Library, window, cx)
            })
        };
        let reason_line = |reason: String| {
            div()
                .max_w_full()
                .text_center()
                .text_size(t.font(13.))
                .text_color(rgba(0xffffffb3))
                .line_clamp(4)
                .child(reason)
        };
        let try_again = || {
            self.button(
                OPEN_CARD_CONTROLS[1],
                None,
                tr("Try Again"),
                true,
                cx,
                |this, window, cx| this.retry_open(window, cx),
            )
        };
        let card = self.open_state.card(self.open_delay.visible());
        match (&self.open_state, card) {
            (_, OpenCard::None) => None,
            // The failure card, as it was, with a spinner and "Retrying":
            // no delay and no entrance. Try Again stays, dimmed and doing
            // nothing until the retry settles, so focus stays on it.
            (_, OpenCard::Retrying) => Some(
                column()
                    .child(spinner(&t, "retry-spinner", 40., rgba(0xffffffb3)))
                    .child(heading(if title.is_empty() {
                        tr("Retrying…").into()
                    } else {
                        trf("Retrying {0}…", &[&title])
                    }))
                    .when(!self.retry_reason.is_empty(), |d| {
                        d.child(reason_line(self.retry_reason.clone()))
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .child(try_again().opacity(0.6))
                            .child(back(OPEN_CARD_CONTROLS[2], false)),
                    )
                    .into_any_element(),
            ),
            (OpenState::Opening(open), OpenCard::Opening) => {
                let card = column()
                    .child(spinner(&t, "opening-spinner", 28., rgba(0xffffffb3)))
                    .child(heading(if title.is_empty() {
                        tr("Opening…").into()
                    } else {
                        trf("Opening {0}…", &[&title])
                    }))
                    .child(back(OPEN_CARD_CONTROLS[0], false));
                // Keyed on the wait, not on request counters that also move
                // for other requests, so the entrance plays once.
                Some(if open.instant {
                    card.into_any_element()
                } else {
                    motion::enter(
                        card,
                        ("opening", open.attempt),
                        motion::NOTICE_IN,
                        0.,
                        t.reduce_motion,
                    )
                })
            }
            (OpenState::Failed(reason), OpenCard::Failed) => Some(
                column()
                    .child(icon("circle-alert", 40., rgba(0xffffffb3)))
                    .child(heading(if title.is_empty() {
                        tr("Unable to open video").into()
                    } else {
                        trf("Unable to open {0}", &[&title])
                    }))
                    .child(reason_line(reason.clone()))
                    .child(
                        h_flex()
                            .gap_2()
                            .when(self.source().is_some(), |d| d.child(try_again()))
                            .child(back(OPEN_CARD_CONTROLS[2], self.source().is_none())),
                    )
                    .into_any_element(),
            ),
            // Playing, with no picture to show: a file without a video
            // track, or whose video can't be decoded.
            (_, OpenCard::AudioOnly) => Some(
                column()
                    .child(icon("audio-lines", 40., rgba(0xffffffb3)))
                    .child(heading(title.to_string()))
                    .into_any_element(),
            ),
            (_, OpenCard::Opening | OpenCard::Failed) => None,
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
            .when(!self.hud_inert.get(), |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(rgba(ON_VIDEO_HOVER)))
                    .a11y_click(
                        A11y::button(id, label).focus(self.control_handle(&id.into(), cx)),
                        cx.listener(move |this, event: &ClickEvent, window, cx| {
                            this.overlays.clicked(event);
                            cx.stop_propagation();
                            this.handle(control, window, cx);
                        }),
                    )
            })
            .child(icon(name, 16., rgb(ON_VIDEO)))
            .child(label);
        self.focusable(el, &id.into(), None, t.radius, (0., 0.), cx)
    }

    fn player_titlebar(&self, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let title = self.playing_title();
        let cast_available = self.file_loaded && self.source().is_some();
        let labels = self.store.data.appearance.show_labels;
        let back = if labels {
            self.overlay_label_button(
                "player-back",
                "arrow-left",
                tr("Library"),
                Control::Library,
                cx,
            )
        } else {
            self.overlay_button(
                "player-back",
                "arrow-left",
                tr("Back to Library"),
                Control::Library,
                cx,
            )
        };
        let keys = if labels {
            self.overlay_label_button(
                "player-keys",
                "keyboard",
                tr("Shortcuts"),
                Control::Keys,
                cx,
            )
        } else {
            self.overlay_button(
                "player-keys",
                "keyboard",
                tr("Keyboard shortcuts (?)"),
                Control::Keys,
                cx,
            )
        };
        let info = self.overlay_button(
            "player-info",
            "info",
            tr("Media information (I)"),
            Control::Info,
            cx,
        );
        let queue = self.overlay_button(
            "player-queue",
            "list",
            tr("Queue and chapters"),
            Control::Queue,
            cx,
        );
        // Measured so the panels these open can hang beneath them.
        let trigger = self.overlays.panel_trigger.clone();
        let keys = h_flex()
            .relative()
            .gap_1()
            .child(
                canvas(
                    move |bounds, _, _| trigger.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .when(cast_available, |d| {
                d.child(self.overlay_button(
                    "player-cast",
                    "monitor",
                    tr("Play on"),
                    Control::Cast,
                    cx,
                ))
            })
            .child(queue)
            .child(info)
            .child(keys);
        // While the stream records, a red dot says so, as on a camera.
        let keys = h_flex()
            .gap_2()
            .when(self.recording.is_some(), |d| {
                d.child(
                    h_flex()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(rgba(0x00000080))
                        .text_size(t.font(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(div().size(px(8.)).rounded_full().bg(rgb(0xff3b30)))
                        .child(tr("REC")),
                )
            })
            .when(self.sleep.is_some(), |d| {
                d.child(icon("history", 14., rgba(0xffffffcc)))
            })
            .child(keys);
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
            let inset = if cast_available { 164. } else { 120. };
            div()
                .absolute()
                .left(px(inset))
                .right(px(inset))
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
                                    .child(tr("Library")),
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
            ("pause", tr("Pause (Space)"))
        } else {
            ("play", tr("Play (Space)"))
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
            .when(!self.hud_inert.get(), |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .tooltip(move |_, cx| cx.new(|_| Hint(tip.into())).into())
                    // A button named for its action, as its icon shows. As a
                    // check box it was read "Pause (Space), check box,
                    // checked" while playing.
                    .a11y_click(
                        A11y::button("play", tip).focus(self.control_handle(&"play".into(), cx)),
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.handle(Control::Play, window, cx);
                        }),
                    )
            })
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
        let hovering = self.timeline_hover.active();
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
        let live = !self.hud_inert.get();
        let on_hover = |knob: Div| {
            if self.scrubbing {
                knob
            } else {
                knob.opacity(0.)
                    .when(live, |d| d.group_hover(TIMELINE_GROUP, |s| s.opacity(1.)))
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
            .relative()
            .h(px(20.))
            .flex_1()
            .flex()
            .items_center()
            .child(
                canvas(
                    move |bounds, window, _| {
                        // A hover measured against the old bounds is
                        // dropped on the next frame; see TimelineHover.
                        if timeline.replace(bounds) != bounds && hovering {
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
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
            .when(live, |d| {
                d.a11y(
                    A11y::new("timeline", A11yRole::Slider, tr("Position"))
                        .number(
                            self.snapshot.position,
                            (0., duration),
                            Some(format!(
                                "{} / {}",
                                format_time(self.snapshot.position),
                                format_time(duration)
                            )),
                        )
                        .disabled(duration <= 0.)
                        .live_value()
                        .adjust(cx.listener(
                            |this, request: &A11yRequest, window, cx| match *request {
                                // The slider's new value is read out, so the
                                // seek's toast isn't spoken as well.
                                A11yRequest::Increment => {
                                    this.handle(Control::Forward, window, cx);
                                    this.quiet_status = true;
                                }
                                A11yRequest::Decrement => {
                                    this.handle(Control::Back, window, cx);
                                    this.quiet_status = true;
                                }
                                A11yRequest::Number(time) => {
                                    let time = time.clamp(0., this.snapshot.duration);
                                    let flags = this.store.data.player.seek_flags();
                                    this.command(&["seek", &time.to_string(), flags], cx);
                                }
                                _ => {}
                            },
                        )),
                )
                .group(TIMELINE_GROUP)
                .cursor_pointer()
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
                        this.timeline_hover.leave();
                        this.cancel_preview();
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.finish_scrub(cx)),
                )
            })
            .when_some(self.timeline_preview(cx), |d, preview| d.child(preview))
    }

    /// The frame and time under the pointer, above the timeline. The frame's
    /// box is there from the first hover, so the card doesn't jump when the
    /// first preview decodes, and the card stays inside the window.
    fn timeline_preview(&self, cx: &Context<Self>) -> Option<Div> {
        let (fraction, time, opacity) = self.timeline_hover.card()?;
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
        // Only the frame decoded for this spot; another spot's is never
        // shown with this time.
        let step = preview_step(self.snapshot.duration, timeline.size.width);
        let image = self
            .preview_image
            .clone()
            .filter(|_| self.preview_requests.shows(time, step));
        let frame = match image {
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
        let max = self.playback_volume_limit();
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
            .flex()
            .items_center()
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
            .when(!self.hud_inert.get(), |d| {
                d.a11y(
                    A11y::new("volume-slider", A11yRole::Slider, tr("Volume"))
                        .number(
                            self.snapshot.volume,
                            (0., max),
                            Some(if self.snapshot.muted {
                                tr("Muted").to_owned()
                            } else {
                                trf(
                                    "Volume {0}%",
                                    &[&format_args!("{:.0}", self.snapshot.volume)],
                                )
                            }),
                        )
                        .adjust(cx.listener(
                            |this, request: &A11yRequest, window, cx| match *request {
                                A11yRequest::Increment => this.handle(Control::Louder, window, cx),
                                A11yRequest::Decrement => this.handle(Control::Quieter, window, cx),
                                A11yRequest::Number(volume) => {
                                    let volume = volume.clamp(0., this.playback_volume_limit());
                                    this.property("volume", &volume.to_string(), cx);
                                }
                                _ => {}
                            },
                        )),
                )
                .cursor_pointer()
                .tooltip(|_, cx| cx.new(|_| Hint(tr("Volume").into())).into())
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
            })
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
            .text_size(t.font(12.))
            .text_color(fg)
            .when(company, |d| d.font_weight(FontWeight::MEDIUM))
            .when(t.style == Style::Vercel, |d| d.font_family(t.mono.clone()))
            .when(!self.hud_inert.get(), |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .tooltip(|_, cx| cx.new(|_| Hint(tr("Playback speed").into())).into())
                    .a11y_click(
                        A11y::button("speed", tr("Playback speed"))
                            .text(format!("{}×", self.snapshot.speed))
                            .expanded(self.menu == Some(Menu::Speed))
                            .focus(self.control_handle(&"speed".into(), cx)),
                        cx.listener(|this, event: &ClickEvent, window, cx| {
                            this.overlays.clicked(event);
                            this.handle(Control::Speed, window, cx)
                        }),
                    )
            })
            .child(format!("{}×", self.snapshot.speed));
        self.focusable(
            el,
            &"speed".into(),
            Some(tr("Playback speed").into()),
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
                tr("Unmute (M)")
            } else {
                tr("Mute (M)")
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
            trf("Back {0} seconds (←)", &[&step]),
            Control::Back,
            cx,
        );
        let forward = self.bar_button(
            "forward",
            forward_icon,
            trf("Forward {0} seconds (→)", &[&step]),
            Control::Forward,
            cx,
        );
        let tracks = self.bar_button(
            "tracks",
            "captions",
            tr("Audio & subtitles"),
            Control::Tracks,
            cx,
        );
        let video = self.bar_button(
            "video",
            "sliders",
            tr("Video adjustments"),
            Control::Video,
            cx,
        );
        // Saves the frame as the Screenshot shortcut does, unless Settings ›
        // Screenshots hides it.
        let screenshot = self.store.data.player.screenshot_button.then(|| {
            let binding = self.store.data.shortcuts.binding(Shortcut::Screenshot);
            let tip = if binding.is_empty() {
                tr("Save a screenshot").to_owned()
            } else {
                trf(
                    "Save a screenshot ({0})",
                    &[&crate::shortcuts::display(binding)],
                )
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
            tr("Picture in picture (P)"),
            Control::Pip,
            cx,
        );
        let full = self.bar_button(
            "fullscreen",
            if fullscreen { "minimize" } else { "maximize" },
            if fullscreen {
                tr("Exit fullscreen (F)")
            } else {
                tr("Fullscreen (F)")
            },
            Control::Fullscreen,
            cx,
        );
        // A press on a bar's background stays off the video, unless the
        // bar is on its way out; see `hud_inert`.
        let live = !self.hud_inert.get();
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
                        .keep_left_to_right()
                        .w(relative(0.72))
                        .max_w(px(640.))
                        .px_4()
                        .pt_2()
                        .pb_3()
                        .gap_1()
                        .rounded(px(24.))
                        .map(video_glass)
                        .text_color(rgb(ON_VIDEO))
                        .when(live, |d| d.on_mouse_down(MouseButton::Left, swallow))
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
                let title = self.playing_title();
                v_flex()
                    .id("player-bar")
                    .keep_left_to_right()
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
                    .when(live, |d| d.on_mouse_down(MouseButton::Left, swallow))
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
                                                    .child(tr("Now playing")),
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
                .keep_left_to_right()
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
                .when(live, |d| d.on_mouse_down(MouseButton::Left, swallow))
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
                        .keep_left_to_right()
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
                        .when(live, |d| d.on_mouse_down(MouseButton::Left, swallow))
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
                        .keep_left_to_right()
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
                        .when(live, |d| d.on_mouse_down(MouseButton::Left, swallow))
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
                        .keep_left_to_right()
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
                        .when(live, |d| d.on_mouse_down(MouseButton::Left, swallow))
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
                .keep_left_to_right()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .bg(t.surface)
                .border_t_1()
                .border_color(t.border)
                .text_color(t.text)
                .when(live, |d| d.on_mouse_down(MouseButton::Left, swallow))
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
        let (next, started) = self.up_next.as_ref()?;
        if let super::UpNext::Queued { id, .. } = next
            && !self.queue.items().iter().any(|item| item.id == *id)
        {
            return None;
        }
        let t = cx.theme();
        let left = super::UP_NEXT_DELAY
            .saturating_sub(started.elapsed())
            .as_secs_f32()
            .ceil();
        let title = next.title();
        let next = next.clone();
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
                        .child(trf("Up next in {0} s", &[&format_args!("{:.0}", left)])),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(title),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(self.button(
                            "up-next-cancel",
                            None,
                            tr("Cancel"),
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
                            tr("Play Now"),
                            true,
                            cx,
                            move |this, w, cx| {
                                this.persist();
                                this.open_up_next(next.clone(), this.chosen_by, w, cx);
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
                    tr("Search"),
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
            None if search.searching => view = view.child(note(tr("Searching…").into(), t.muted)),
            None => {}
            Some(Err(error)) => {
                view = view.child(note(error.clone(), t.danger));
                if self.store.data.subtitle_key().is_empty() {
                    view = view.child(self.button(
                        "subtitle-settings",
                        Some("palette"),
                        tr("Open Settings"),
                        false,
                        cx,
                        // To the key's row, as a search for it would.
                        |this, w, cx| {
                            let title = tr("OpenSubtitles API key");
                            match super::settings_nav::setting_titled(title, &this.store.data) {
                                Some(key) => this.open_setting(key, w, cx),
                                None => this.show_settings_section(
                                    super::settings_nav::SettingsSection::Subtitles,
                                    w,
                                    cx,
                                ),
                            }
                        },
                    ));
                }
            }
            Some(Ok(results)) if results.is_empty() => {
                view = view.child(note(
                    tr("No subtitles found. Try another title or language.").into(),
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
                        detail.push(tr("Exact match").into());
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
                        .a11y_click(
                            A11y::new(id.clone(), A11yRole::Row, &result.release)
                                .help(detail.join(" · "))
                                .focus(self.control_handle(&id, cx)),
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.download_subtitle(choice.clone(), cx)
                            }),
                        )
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
                                    tr("Downloading…").to_owned()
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
                    tr("Back"),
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
                        .child(tr("From OpenSubtitles.com")),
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
                tr("Subtitle delay"),
                "sub-delay",
                Shortcut::SubtitleDelayDown,
                Shortcut::SubtitleDelayUp,
            )
        } else {
            (
                self.snapshot.audio_delay,
                tr("Audio delay"),
                "audio-delay",
                Shortcut::AudioDelayDown,
                Shortcut::AudioDelayUp,
            )
        };
        h_flex()
            .gap_1()
            .px_2()
            .py_1()
            .child(div().flex_1().child(trf(
                "{0} {1} ms",
                &[&label, &format_args!("{:+.0}", delay * 1000.)],
            )))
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
                    trf("Reset {0}", &[&label.to_lowercase()]),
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
                trf("Less {0}", &[&name.to_lowercase()]),
                cx,
                move |this, _, cx| this.adjust_video(|v| v.step_color(color, -1), cx),
            ))
            .child(self.icon_button(
                ("color-more", index),
                "plus",
                trf("More {0}", &[&name.to_lowercase()]),
                cx,
                move |this, _, cx| this.adjust_video(|v| v.step_color(color, 1), cx),
            ))
            .text_color(t.text)
    }

    fn menu_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu?;
        let t = cx.theme().clone();
        let title = match menu {
            Menu::Tracks => tr("Audio & subtitles"),
            Menu::Speed => tr("Speed"),
            Menu::Info => tr("Media information"),
            Menu::Queue => tr("Queue"),
            Menu::Equalizer => tr("Equalizer"),
            Menu::Video => tr("Video"),
            Menu::Keys => tr("Keyboard shortcuts"),
            Menu::FindSubtitles => tr("Find subtitles"),
            Menu::AudioEffects => tr("Audio effects"),
            Menu::SleepTimer => tr("Sleep timer"),
            Menu::Bookmarks => tr("Bookmarks"),
            Menu::Convert => tr("Convert / Save"),
            Menu::Teletext => tr("Teletext"),
            Menu::Cast => return Some(self.cast_panel(cx)),
        };
        let option = |id: SharedString, label: String, selected: bool| {
            let id = ElementId::from(id);
            let node = A11y::new(id.clone(), A11yRole::MenuItem, &label)
                .selected(selected)
                .focus(self.control_handle(&id, cx));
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
            crate::a11y::ClickTarget::new(
                self.focusable(el, &id, None, t.radius, (-2., -2.), cx),
                node,
            )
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
            Menu::Cast => unreachable!(),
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
                            .child(tr("Quality")),
                    );
                    for quality in self.quality_choices() {
                        panel = panel.child(
                            option(
                                format!("quality-{quality}").into(),
                                crate::remote_quality::quality_label(quality).into(),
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
                for (kind, title) in [("audio", tr("Audio")), ("sub", tr("Subtitles"))] {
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
                                    .child(tr("Output")),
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
                                    trf("{0} · Loading…", &[&label])
                                }
                                Some(remote_library_ui::SubtitleLoad::Failed) => {
                                    trf("{0} · Failed, try again", &[&label])
                                }
                                // Once added it is a track listed above.
                                Some(remote_library_ui::SubtitleLoad::Loaded) => continue,
                                None => trf("{0} · On server", &[&label]),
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
                        panel =
                            panel.child(option("subs-off".into(), tr("Off").into(), off).on_click(
                                cx.listener(|this, _, _, cx| this.property("sid", "no", cx)),
                            ));
                        panel = panel.child(self.delay_row(true, cx));
                        // The subtitle file's own frame rate, for files
                        // timed for another release of the video.
                        let mut rates = div().px_1().pb_1().flex().flex_wrap().gap_1();
                        for (index, (label, fps)) in [
                            (tr("As video"), 0.),
                            ("23.976", 23.976),
                            ("24", 24.),
                            ("25", 25.),
                            ("29.97", 29.97),
                            ("30", 30.),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            rates = rates.child(self.button(
                                ("sub-fps", index),
                                None,
                                label,
                                (self.sub_fps - fps).abs() < 0.001,
                                cx,
                                move |this, _, cx| {
                                    this.sub_fps = fps;
                                    this.property("sub-fps", &fps.to_string(), cx)
                                },
                            ));
                        }
                        panel = panel
                            .child(
                                div()
                                    .px_2()
                                    .pt_2()
                                    .pb_1()
                                    .text_size(t.font(11.))
                                    .text_color(t.muted)
                                    .child(tr("Subtitle frame rate")),
                            )
                            .child(rates);
                        // A second track shown with the first, as IINA does.
                        // libmpv draws it, so not a DVD's subpictures or a
                        // Blu-ray's text subtitles, which Flick draws itself
                        // and numbers from SUBPICTURE_TRACK up.
                        let subs: Vec<_> = self
                            .snapshot
                            .tracks
                            .iter()
                            .filter(|track| {
                                track.kind == "sub"
                                    && track.id < crate::dvd_player::SUBPICTURE_TRACK
                            })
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
                                    .child(tr("Second subtitles")),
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
                                option(
                                    "secondary-off".into(),
                                    tr("Off").into(),
                                    secondary.is_none(),
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| this.property("secondary-sid", "no", cx),
                                )),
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
                            tr("Load Subtitles…"),
                            false,
                            cx,
                            |this, w, cx| this.handle(Control::Subtitle, w, cx),
                        ))
                        .child(self.button(
                            "load-audio",
                            Some("audio-lines"),
                            tr("Load Audio…"),
                            false,
                            cx,
                            |this, w, cx| this.handle(Control::AudioFile, w, cx),
                        ))
                        .child(self.button(
                            "find-subtitles",
                            Some("search"),
                            tr("Find Online…"),
                            false,
                            cx,
                            |this, w, cx| this.find_subtitles(w, cx),
                        ))
                        .child(self.button(
                            "open-equalizer",
                            Some("sliders"),
                            tr("Equalizer…"),
                            false,
                            cx,
                            |this, w, cx| this.handle(Control::Equalizer, w, cx),
                        ))
                        .child(self.button(
                            "open-audio-effects",
                            Some("audio-lines"),
                            tr("Effects…"),
                            self.store.data.player.audio_effects_on(),
                            cx,
                            |this, _, cx| {
                                this.menu = Some(Menu::AudioEffects);
                                cx.notify();
                            },
                        ))
                        .when(self.teletext.is_some(), |d| {
                            d.child(self.button(
                                "open-teletext",
                                Some("list"),
                                tr("Teletext…"),
                                false,
                                cx,
                                |this, _, cx| {
                                    this.menu = Some(Menu::Teletext);
                                    cx.notify();
                                },
                            ))
                        }),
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
                let dvd = self.dvd_view();
                let dvd_parts = dvd
                    .as_ref()
                    .and_then(|dvd| dvd.info.title_info())
                    .map_or(0, |title| title.parts);
                if let Some(dvd) = dvd.filter(|_| dvd_parts > 0) {
                    panel = panel.child(heading(tr("Chapters")));
                    for number in 1..=dvd_parts {
                        let title = trf("Chapter {0}", &[&number]);
                        let label = usize::try_from(number - 1)
                            .ok()
                            .and_then(|index| chapters.get(index))
                            .map_or_else(
                                || title.clone(),
                                |chapter| format!("{title} · {}", format_time(chapter.time)),
                            );
                        panel = panel.child(
                            option(
                                format!("chapter-{number}").into(),
                                label,
                                dvd.info.chapter == number,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.dvd_command(crate::dvd_nav::Command::Chapter(number), cx);
                                },
                            )),
                        );
                    }
                } else if !chapters.is_empty() {
                    let position = self.snapshot.position;
                    let current = chapters
                        .iter()
                        .rposition(|chapter| chapter.time <= position + 0.25);
                    panel = panel.child(heading(tr("Chapters")));
                    for (index, chapter) in chapters.into_iter().enumerate() {
                        let title = if chapter.title.is_empty() {
                            trf("Chapter {0}", &[&(index + 1)])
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
                    panel = panel.child(heading(tr("Queue")));
                }
                let count = items.len();
                for (index, item) in items.into_iter().enumerate().take(200) {
                    let current = playing == Some(index);
                    let mut row = h_flex().child(
                        option(format!("queue-{}", item.id).into(), item.title(), current)
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                if this.queue.current() != Some(index) {
                                    this.open_queue_item(index, Origin::of(event), window, cx);
                                }
                            }))
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden(),
                    );
                    if !current {
                        row = row
                            .when(index > 0, |row| {
                                row.child(self.icon_button(
                                    ("queue-up", index),
                                    "chevron-up",
                                    tr("Move up"),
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
                                    tr("Move down"),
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
                                tr("Remove from the queue"),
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
                                tr("Shuffle").into(),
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
                                tr("Repeat all").into(),
                                self.queue.repeat,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.queue.repeat = !this.queue.repeat;
                                cx.notify();
                            })),
                        );
                }
                if count > 0 {
                    panel = panel.child(
                        option("save-playlist".into(), tr("Save Playlist…").into(), false)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_playlist(window, cx);
                            })),
                    );
                }
                if count == 0 && self.snapshot.chapters.is_empty() && dvd_parts == 0 {
                    panel = panel.child(
                        div()
                            .px_2()
                            .pb_2()
                            .text_color(t.muted)
                            .child(tr("Nothing is queued.")),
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
                            .child(tr("Reading the video…")),
                    );
                }
                for (label, value) in rows {
                    let (label, value) = media_row(label, value);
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
                        eq_preset_label(name),
                        preferences.equalizer == gains,
                        cx,
                        move |this, _, cx| this.set_player(|p| p.equalizer = gains, cx),
                    ));
                }
                // Presets saved by name, and saving the current gains.
                let mut saved = div().px_1().pb_1().flex().flex_wrap().gap_1();
                for (index, (name, gains)) in preferences.eq_presets.clone().into_iter().enumerate()
                {
                    let selected = preferences.equalizer == gains;
                    saved = saved.child(self.button(
                        ("eq-saved", index),
                        None,
                        name.clone(),
                        selected,
                        cx,
                        move |this, _, cx| this.set_player(|p| p.equalizer = gains, cx),
                    ));
                    if selected {
                        saved = saved.child(self.icon_button(
                            ("eq-delete", index),
                            "x",
                            trf("Delete {0}", &[&name]),
                            cx,
                            move |this, _, cx| {
                                let name = name.clone();
                                this.set_player(
                                    move |p| {
                                        p.eq_presets.remove(&name);
                                    },
                                    cx,
                                )
                            },
                        ));
                    }
                }
                if preferences.equalizer_preset().is_none() {
                    saved = saved.child(self.button(
                        "eq-save",
                        Some("plus"),
                        tr("Save as Preset"),
                        false,
                        cx,
                        |this, _, cx| {
                            let taken = &this.store.data.player.eq_presets;
                            let name = (1..)
                                .map(|n| trf("My Preset {0}", &[&n]))
                                .find(|name| !taken.contains_key(name))
                                .unwrap_or_default();
                            let mut error = None;
                            this.set_player(|p| error = p.save_equalizer_preset(&name).err(), cx);
                            match error {
                                Some(error) => this.error = Some(error),
                                None => this.show_status(trf("Saved as {0}", &[&name])),
                            }
                        },
                    ));
                }
                let preamp = preferences.eq_preamp;
                panel = panel.child(presets).child(saved).child(
                    h_flex()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .child(
                            div()
                                .flex_1()
                                .child(trf("Preamp  {0} dB", &[&format_args!("{:+}", preamp)])),
                        )
                        .child(self.icon_button(
                            "eq-preamp-less",
                            "minus",
                            tr("Lower the preamp"),
                            cx,
                            |this, _, cx| {
                                this.set_player(
                                    |p| p.eq_preamp = (p.eq_preamp - EQ_STEP).max(-EQ_LIMIT),
                                    cx,
                                )
                            },
                        ))
                        .child(self.icon_button(
                            "eq-preamp-more",
                            "plus",
                            tr("Raise the preamp"),
                            cx,
                            |this, _, cx| {
                                this.set_player(
                                    |p| p.eq_preamp = (p.eq_preamp + EQ_STEP).min(EQ_LIMIT),
                                    cx,
                                )
                            },
                        )),
                );
                for (band, frequency) in EQ_BANDS.into_iter().enumerate() {
                    let gain = preferences.equalizer[band];
                    let label = if frequency >= 1000 {
                        trf("{0} kHz", &[&(frequency / 1000)])
                    } else {
                        trf("{0} Hz", &[&frequency])
                    };
                    panel = panel.child(
                        h_flex()
                            .gap_1()
                            .px_2()
                            .py_0p5()
                            .child(
                                div().flex_1().child(trf(
                                    "{0}  {1} dB",
                                    &[&label, &format_args!("{:+}", gain)],
                                )),
                            )
                            .child(self.icon_button(
                                ("eq-less", band),
                                "minus",
                                trf("Lower {0}", &[&label]),
                                cx,
                                move |this, _, cx| this.set_player(|p| p.step_band(band, -1), cx),
                            ))
                            .child(self.icon_button(
                                ("eq-more", band),
                                "plus",
                                trf("Raise {0}", &[&label]),
                                cx,
                                move |this, _, cx| this.set_player(|p| p.step_band(band, 1), cx),
                            )),
                    );
                }
                panel = panel.child(h_flex().pt_1().child(self.button(
                    "equalizer-back",
                    Some("arrow-left"),
                    tr("Back"),
                    false,
                    cx,
                    |this, _, cx| {
                        this.menu = Some(Menu::Tracks);
                        cx.notify();
                    },
                )));
            }
            Menu::SleepTimer => panel = self.sleep_timer_panel(panel, cx),
            Menu::Bookmarks => panel = self.bookmarks_panel(panel, cx),
            Menu::Convert => panel = self.convert_panel(panel, cx),
            Menu::Teletext => panel = self.teletext_panel(panel, cx),
            Menu::AudioEffects => {
                let preferences = self.store.data.player.clone();
                let heading = |text: &'static str| {
                    div()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .text_size(t.font(11.))
                        .text_color(t.muted)
                        .child(text)
                };
                type Toggle = fn(&mut crate::player_prefs::PlayerPreferences) -> &mut bool;
                let toggles: [(&'static str, &'static str, bool, Toggle); 5] = [
                    (
                        "fx-compressor",
                        tr("Compressor"),
                        preferences.compressor,
                        |p| &mut p.compressor,
                    ),
                    (
                        "fx-normalize",
                        tr("Volume normalizer"),
                        preferences.normalize,
                        |p| &mut p.normalize,
                    ),
                    (
                        "fx-widen",
                        tr("Stereo widener"),
                        preferences.stereo_widen,
                        |p| &mut p.stereo_widen,
                    ),
                    (
                        "fx-headphones",
                        tr("Headphone crossfeed"),
                        preferences.headphones,
                        |p| &mut p.headphones,
                    ),
                    (
                        "fx-spatializer",
                        tr("Spatializer (room)"),
                        preferences.spatializer,
                        |p| &mut p.spatializer,
                    ),
                ];
                for (id, label, on, field) in toggles {
                    panel = panel.child(option(id.into(), label.into(), on).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.set_player(
                                |p| {
                                    let value = field(p);
                                    *value = !*value;
                                },
                                cx,
                            )
                        },
                    )));
                }
                let mut modes = div().px_1().pb_1().flex().flex_wrap().gap_1();
                for mode in crate::player_prefs::StereoMode::ALL {
                    modes = modes.child(self.button(
                        ("stereo-mode", mode as usize),
                        None,
                        mode.label(),
                        preferences.stereo_mode == mode,
                        cx,
                        move |this, _, cx| this.set_player(|p| p.stereo_mode = mode, cx),
                    ));
                }
                let mut visuals = div().px_1().pb_1().flex().flex_wrap().gap_1();
                for visual in crate::player_prefs::Visualization::ALL {
                    visuals = visuals.child(self.button(
                        ("visualization", visual as usize),
                        None,
                        visual.label(),
                        preferences.visualization == visual,
                        cx,
                        move |this, _, cx| {
                            this.set_player(|p| p.visualization = visual, cx);
                            this.apply_visualization(cx);
                        },
                    ));
                }
                panel = panel
                    .child(heading(tr("Stereo")))
                    .child(modes)
                    .child(heading(tr("Sound without a picture shows")))
                    .child(visuals)
                    .child(h_flex().pt_1().child(self.button(
                        "audio-effects-back",
                        Some("arrow-left"),
                        tr("Back"),
                        false,
                        cx,
                        |this, _, cx| {
                            this.menu = Some(Menu::Tracks);
                            cx.notify();
                        },
                    )));
            }
            Menu::Speed => {
                let pitch = self.store.data.player.pitch;
                let keep = self.store.data.player.pitch_correction;
                panel =
                    panel
                        .child(
                            h_flex()
                                .gap_1()
                                .px_2()
                                .py_1()
                                .child(div().flex_1().child(trf(
                                    "Pitch {0} semitones",
                                    &[&format_args!("{:+}", pitch)],
                                )))
                                .child(self.icon_button(
                                    "pitch-down",
                                    "minus",
                                    Shortcut::PitchDown.label(),
                                    cx,
                                    |this, w, cx| this.shortcut(Shortcut::PitchDown, w, cx),
                                ))
                                .child(self.icon_button(
                                    "pitch-up",
                                    "plus",
                                    Shortcut::PitchUp.label(),
                                    cx,
                                    |this, w, cx| this.shortcut(Shortcut::PitchUp, w, cx),
                                )),
                        )
                        .child(
                            option(
                                "keep-pitch".into(),
                                tr("Keep pitch at other speeds").into(),
                                keep,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_player(|p| p.pitch_correction = !p.pitch_correction, cx)
                            })),
                        );
                let current = self.snapshot.speed;
                for (index, speed) in super::SPEEDS.into_iter().enumerate() {
                    panel = panel.child(
                        option(
                            format!("speed-{index}").into(),
                            if speed == 1. {
                                tr("Normal").to_owned()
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
                for index in 0..ASPECTS.len() {
                    aspects = aspects.child(self.button(
                        ("aspect", index),
                        None,
                        aspect_label(index),
                        adjust.aspect == index,
                        cx,
                        move |this, _, cx| this.adjust_video(|v| v.aspect = index, cx),
                    ));
                }
                let mut crops = div().px_1().pb_1().flex().flex_wrap().gap_1();
                for index in 0..CROPS.len() {
                    crops = crops.child(self.button(
                        ("crop", index),
                        None,
                        crop_label(index),
                        adjust.crop == index,
                        cx,
                        move |this, _, cx| this.adjust_video(|v| v.crop = index, cx),
                    ));
                }
                let gpu = self
                    .player
                    .as_ref()
                    .is_some_and(|player| player.gpu_presentation());
                let mut zooms = div().px_1().pb_1().flex().flex_wrap().gap_1();
                for zoom in Zoom::ALL {
                    zooms = zooms.child(self.button(
                        ("zoom", zoom as usize),
                        None,
                        zoom.label(),
                        adjust.zoom == zoom && adjust.zoom_steps == 0 && adjust.pan == (0, 0),
                        cx,
                        move |this, _, cx| {
                            this.adjust_video(
                                |v| {
                                    v.reset_zoom();
                                    v.zoom = zoom;
                                },
                                cx,
                            )
                        },
                    ));
                }
                zooms = zooms
                    .child(
                        self.button("zoom-out", None, "−", false, cx, |this, _, cx| {
                            this.adjust_video(|v| v.step_zoom(-1), cx)
                        }),
                    )
                    .child(self.button("zoom-in", None, "+", false, cx, |this, _, cx| {
                        this.adjust_video(|v| v.step_zoom(1), cx)
                    }));
                let mut deinterlacing = div().px_1().pb_1().flex().flex_wrap().gap_1();
                // VideoToolbox's deinterlacer needs frames on the GPU.
                for mode in Deinterlace::ALL
                    .into_iter()
                    .filter(|mode| gpu || *mode != Deinterlace::Gpu)
                {
                    deinterlacing = deinterlacing.child(self.button(
                        ("deinterlace", mode as usize),
                        None,
                        mode.label(),
                        adjust.deinterlace == mode,
                        cx,
                        move |this, _, cx| this.adjust_video(|v| v.deinterlace = mode, cx),
                    ));
                }
                let mut effects = div().px_1().pb_1().flex().flex_wrap().gap_1();
                // The software renderer shows only effects FFmpeg has.
                for effect in Effect::ALL
                    .into_iter()
                    .filter(|effect| gpu || effect.in_software())
                {
                    effects = effects.child(self.button(
                        ("effect", effect as usize),
                        None,
                        effect.label(),
                        adjust.effect(effect),
                        cx,
                        move |this, _, cx| this.adjust_video(|v| v.toggle_effect(effect), cx),
                    ));
                }
                // VLC's wall filter: the picture across several windows.
                let walls = self.video_wall_available().then(|| {
                    let current = self.video_wall_grid();
                    let mut walls =
                        div()
                            .px_1()
                            .pb_1()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(self.button(
                                "wall-off",
                                None,
                                tr("Off"),
                                current.is_none(),
                                cx,
                                |this, _, cx| this.set_video_wall(None, cx),
                            ));
                    for (index, grid) in crate::video_wall::Grid::CHOICES.into_iter().enumerate() {
                        walls = walls.child(self.button(
                            ("wall", index),
                            None,
                            grid.label(),
                            current == Some(grid),
                            cx,
                            move |this, _, cx| this.set_video_wall(Some(grid), cx),
                        ));
                    }
                    walls
                });
                panel =
                    panel
                        .child(heading(tr("Aspect ratio")))
                        .child(aspects)
                        .child(heading(tr("Crop")))
                        .child(crops)
                        .child(heading(tr("Orientation")))
                        .child(
                            h_flex()
                                .gap_1()
                                .px_2()
                                .py_1()
                                .child(
                                    div()
                                        .flex_1()
                                        .child(trf("Rotation {0}°", &[&adjust.rotation])),
                                )
                                .child(self.button(
                                    "video-rotate",
                                    None,
                                    tr("Rotate 90°"),
                                    false,
                                    cx,
                                    |this, _, cx| this.adjust_video(|v| v.rotate(), cx),
                                )),
                        )
                        .child(
                            option(
                                "video-flip".into(),
                                tr("Flip upside down").into(),
                                adjust.flip,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.adjust_video(|v| v.flip = !v.flip, cx)
                            })),
                        )
                        .child(
                            option("video-mirror".into(), tr("Mirror").into(), adjust.mirror)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.adjust_video(|v| v.mirror = !v.mirror, cx)
                                })),
                        )
                        .child(heading(tr("Zoom")))
                        .child(zooms)
                        .child(
                            option(
                                "video-360".into(),
                                tr("360° view (drag to look around)").into(),
                                adjust.view360.is_some(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.adjust_video(|v| v.toggle_view360(), cx)
                            })),
                        )
                        .child(
                            option(
                                "video-puzzle".into(),
                                tr("Puzzle (click two tiles to swap them)").into(),
                                adjust.puzzle.is_some(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                let seed = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map_or(1, |elapsed| elapsed.as_nanos() as u64);
                                this.adjust_video(|v| v.toggle_puzzle(seed), cx)
                            })),
                        )
                        .when_some(walls, |panel, walls| {
                            panel.child(heading(tr("Video wall"))).child(walls)
                        })
                        .child(heading(tr("Deinterlace")))
                        .child(deinterlacing)
                        .child(heading(tr("Effects")))
                        .child(effects)
                        .child(heading(tr("Picture")));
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
                                tr("Reset All"),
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
                    .chain([("0 – 9".to_owned(), tr("Jump to 0–90%"))]);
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
                        .child(tr("Change these in Keyboard Shortcuts.")),
                );
            }
        }
        Some(A11y::new(title, A11yRole::Group, title).scope(panel))
    }
}

/// Localize the media rows above the player backends, which use stable names.
fn media_row(label: &'static str, value: String) -> (&'static str, String) {
    let localized = match label {
        "Container" => tr("Container"),
        "Video" => tr("Video"),
        "Color" => tr("Color"),
        "Decoder" => tr("Decoder"),
        "Audio" => tr("Audio"),
        "Dropped frames" => tr("Dropped frames"),
        "Buffered" => tr("Buffered"),
        "A/V sync" => tr("A/V sync"),
        _ => label,
    };
    let value = match (label, value.as_str()) {
        ("Decoder", "Software") => tr("Software").to_owned(),
        ("Decoder", value) => value
            .strip_prefix("Hardware (")
            .and_then(|value| value.strip_suffix(')'))
            .map_or_else(
                || value.to_owned(),
                |decoder| trf("Hardware ({0})", &[&decoder]),
            ),
        ("Dropped frames", value) => value
            .strip_suffix(" in decoding")
            .and_then(|value| value.split_once(" at output, "))
            .map_or_else(
                || value.to_owned(),
                |(output, decoder)| trf("{0} at output, {1} in decoding", &[&output, &decoder]),
            ),
        _ => value,
    };
    (localized, value)
}

/// A track's title, its language, or its number.
pub(super) fn track_label(track: &crate::playback::Track) -> String {
    if !track.title.is_empty() {
        track.title.clone()
    } else if !track.language.is_empty() {
        track.language.clone()
    } else {
        trf("Track {0}", &[&track.id])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wait for a load libmpv accepted, started by the pointer.
    fn next(attempt: u64) -> Opening {
        Opening {
            attempt,
            retry: false,
            instant: false,
        }
    }

    fn waiting(attempt: u64) -> OpenState {
        OpenState::Opening(next(attempt))
    }

    #[test]
    fn a_failed_open_stays_failed_until_the_next_open() {
        let mut open = waiting(1);
        assert!(open.opening());
        // A fatal error while waiting fails this open, in place.
        assert_eq!(
            open.error("Playback failed: unrecognized file format".into(), true),
            None
        );
        assert_eq!(
            open,
            OpenState::Failed("Playback failed: unrecognized file format".into())
        );
        // Dismissing the banner doesn't touch it, so nothing here can make it
        // look pending again. A later fatal error replaces the reason.
        assert_eq!(open.error("Playback is unavailable.".into(), true), None);
        assert_eq!(open, OpenState::Failed("Playback is unavailable.".into()));
        // Back keeps it, so returning to the player still shows it.
        open.leave(false);
        assert_eq!(open, OpenState::Failed("Playback is unavailable.".into()));
        // The next accepted load starts over.
        assert!(open.begin(next(2), false));
        assert_eq!(open, waiting(2));
        assert_eq!(open.shown(), None);
        assert_eq!(open, OpenState::Shown);
    }

    #[test]
    fn non_fatal_errors_leave_the_open_waiting() {
        let mut open = waiting(1);
        // A refused command, an overflowing event queue: playback goes on,
        // so the banner says so and "Opening …" keeps waiting.
        for error in [
            "Playback event queue overflowed; some updates were lost",
            "Error running command",
        ] {
            assert_eq!(open.error(error.into(), false), Some(error.into()));
            assert_eq!(open, waiting(1));
        }
        // Only a fatal one fails it.
        assert_eq!(open.error("Playback failed: x".into(), true), None);
        assert_eq!(open, OpenState::Failed("Playback failed: x".into()));
    }

    #[test]
    fn errors_after_the_first_picture_go_to_the_banner() {
        let mut open = waiting(1);
        assert_eq!(open.shown(), None);
        assert_eq!(
            open.error("Playback failed: x".into(), true),
            Some("Playback failed: x".into())
        );
        assert_eq!(open, OpenState::Shown);
        // With nothing opening, errors are the banner's too.
        let mut idle = OpenState::Idle;
        assert_eq!(idle.error("x".into(), true), Some("x".into()));
        assert_eq!(idle, OpenState::Idle);
    }

    #[test]
    fn a_picture_after_a_failure_wins_and_hands_the_reason_to_the_banner() {
        let mut open = waiting(1);
        assert_eq!(open.error("Playback failed: x".into(), true), None);
        assert_eq!(open.shown(), Some("Playback failed: x".into()));
        assert_eq!(open, OpenState::Shown);
        assert!(!open.opening());
    }

    #[test]
    fn audio_only_resolves_a_wait_and_a_failed_open() {
        // A file with no video track never sends a picture.
        let mut open = waiting(1);
        assert_eq!(open.audio_only(), None);
        assert_eq!(open, OpenState::Shown);
        // A failure that got there first: the file plays after all, and the
        // banner keeps the reason.
        let mut failed = OpenState::Failed("Playback failed: x".into());
        assert_eq!(failed.audio_only(), Some("Playback failed: x".into()));
        assert_eq!(failed, OpenState::Shown);
        // Already shown, nothing to hand over.
        assert_eq!(failed.audio_only(), None);
        assert_eq!(failed, OpenState::Shown);
    }

    #[test]
    fn a_retry_moves_to_opening_at_once_and_ignores_more_presses() {
        let mut open = OpenState::Failed("Playback failed: x".into());
        assert!(open.retry(5));
        let retrying = OpenState::Opening(Opening {
            attempt: 5,
            retry: true,
            instant: false,
        });
        assert_eq!(open, retrying);
        assert!(open.opening() && open.retrying());
        // Pressing again while it is in flight does nothing.
        assert!(!open.retry(6));
        assert_eq!(open, retrying);
        // The load it was waiting for carries the same wait on: the card and
        // its delay don't restart.
        assert!(!open.begin(next(7), true));
        assert_eq!(open, retrying);
        // Refused before libmpv took it: the card says why.
        open.refused("This file could not be opened: /a.mp4");
        assert_eq!(
            open,
            OpenState::Failed("This file could not be opened: /a.mp4".into())
        );
        assert!(open.retry(8));
        // A load of another video is a new wait.
        assert!(open.begin(next(9), false));
        assert_eq!(open, waiting(9));
        // Refusals of other requests leave an ordinary wait alone, and
        // there's nothing to retry unless the open failed.
        open.refused("x");
        assert_eq!(open, waiting(9));
        assert!(!open.retry(10));
        let mut shown = OpenState::Shown;
        assert!(!shown.retry(10));
        assert_eq!(shown, OpenState::Shown);
    }

    #[test]
    fn back_with_picture_in_picture_keeps_shown() {
        // Picture in picture still shows the video, and its buffering pill
        // needs Shown.
        let mut open = OpenState::Shown;
        open.leave(true);
        assert_eq!(open, OpenState::Shown);
        let mut open = waiting(1);
        open.leave(true);
        assert_eq!(open, waiting(1));
        // Without it, the frame is cleared and a wait is abandoned.
        let mut open = OpenState::Shown;
        open.leave(false);
        assert_eq!(open, OpenState::Idle);
        let mut open = waiting(1);
        open.leave(false);
        assert_eq!(open, OpenState::Idle);
    }

    fn bounds(x: f32, width: f32) -> Bounds<Pixels> {
        Bounds::new(gpui::point(px(x), px(600.)), gpui::size(px(width), px(20.)))
    }

    /// A pointer at window `x`, level with [`bounds`].
    fn mouse(x: f32) -> Point<Pixels> {
        gpui::point(px(x), px(610.))
    }

    #[test]
    fn stale_hover_is_cleared_on_hide() {
        let timeline = bounds(100., 800.);
        let mut hover = TimelineHover::default();
        hover.point(0.5, 30., timeline);
        assert_eq!(
            hover.follow(Some(timeline), mouse(500.), 60., true),
            HoverChange::Steady
        );
        assert_eq!(hover.card(), Some((0.5, 30., 1.)));
        // The controls hide under a resting pointer. GPUI never tells the
        // timeline the pointer left, because it unmounts; hiding says so.
        hover.leave();
        // While they're hidden, nothing is followed and nothing survives.
        assert_eq!(
            hover.follow(None, mouse(500.), 60., true),
            HoverChange::Steady
        );
        // They come back with no stale card.
        assert_eq!(
            hover.follow(Some(timeline), mouse(500.), 60., true),
            HoverChange::Steady
        );
        assert_eq!(hover.card(), None);
        assert_eq!(hover.pointer(), None);
        // Even without the leave, a hover whose timeline stops being drawn
        // is dropped, and the preview it asked for can be cancelled.
        hover.point(0.25, 15., timeline);
        hover.follow(Some(timeline), mouse(300.), 60., true);
        assert_eq!(
            hover.follow(None, mouse(300.), 60., true),
            HoverChange::Dropped
        );
        assert_eq!(hover.pointer(), None);
        hover.follow(Some(timeline), mouse(300.), 60., true);
        assert_eq!(hover.card(), None);
    }

    #[test]
    fn a_timeline_that_moves_under_a_still_pointer_keeps_its_hover() {
        // An hour-long video: the time labels change width every second, so
        // the timeline's bounds move a few pixels under a resting pointer.
        let duration = 3600.;
        let mut hover = TimelineHover::default();
        let before = bounds(100., 800.);
        hover.point(0.5, 1800., before);
        hover.follow(Some(before), mouse(500.), duration, true);
        assert_eq!(hover.card(), Some((0.5, 1800., 1.)));
        // The labels grew: the pointer's window x is the same, so its spot
        // is measured again against the new bounds, and the card stays.
        let after = bounds(104., 792.);
        let change = hover.follow(Some(after), mouse(500.), duration, true);
        let fraction = (500. - 104.) / 792.;
        let time = f64::from(fraction) * duration;
        assert_eq!(change, HoverChange::Moved(time));
        assert_eq!(hover.card(), Some((fraction, time, 1.)));
        assert_eq!(hover.pointer(), Some((fraction, time)));
        // Nothing moved since: nothing more to do.
        assert_eq!(
            hover.follow(Some(after), mouse(500.), duration, true),
            HoverChange::Steady
        );
        // Only a timeline that moves from under the pointer ends the hover.
        let away = bounds(520., 300.);
        assert_eq!(
            hover.follow(Some(away), mouse(500.), duration, true),
            HoverChange::Dropped
        );
        assert_eq!(hover.card(), None);
        assert_eq!(hover.pointer(), None);
        // A card fading out after the pointer left goes when its timeline
        // moves too, since its spot was measured against bounds now gone.
        hover.point(0.5, 1800., before);
        hover.follow(Some(before), mouse(500.), duration, false);
        hover.leave();
        hover.follow(Some(before), mouse(500.), duration, false);
        assert!(hover.card().is_some());
        hover.follow(Some(after), mouse(500.), duration, false);
        assert_eq!(hover.card(), None);
    }

    #[test]
    fn a_cancelled_preview_decodes_again_and_never_pairs_with_another_time() {
        let step = preview_step(600., px(600.));
        assert_eq!(step, 1.);
        let mut previews = PreviewRequests::default();
        // Hover at 10 s: asked once, not again for the same spot.
        assert_eq!(previews.ask(10., step), Some(1));
        assert_eq!(previews.ask(10.4, step), None);
        assert!(previews.answer(1, 10.));
        assert!(previews.shows(10., step));
        // Move to 30 s; the controls hide before it decodes.
        assert_eq!(previews.ask(30., step), Some(2));
        previews.cancel();
        // The cancelled request's answer, already on its way, is dropped.
        assert!(!previews.answer(2, 30.));
        // Back at 30 s, it decodes again instead of keeping the old time.
        assert_eq!(previews.ask(30., step), Some(3));
        // Until it does, the 10 s frame is never shown with 30 s.
        assert!(!previews.shows(30., step));
        assert!(previews.shows(10., step));
        assert!(previews.answer(3, 30.));
        assert!(previews.shows(30., step));
        // An older answer arriving late doesn't replace a newer one.
        assert!(!previews.answer(2, 20.));
        // Another video: nothing asked for or shown.
        previews.reset();
        assert!(!previews.shows(30., step));
        assert_eq!(previews.ask(30., step), Some(4));
    }

    #[test]
    fn an_end_without_an_error_fails_a_waiting_open() {
        use crate::playback::EndReason;
        // The file ended, stopped, or was a playlist before any picture.
        for reason in [
            EndReason::Eof,
            EndReason::Stop,
            EndReason::Quit,
            EndReason::Redirect,
        ] {
            let why = ended_early(reason).expect("a reason");
            let mut open = waiting(1);
            assert!(open.ended(why.clone()));
            assert_eq!(open, OpenState::Failed(why));
            // "Opening …" and its spinner are gone; the failure shows.
            assert_eq!(open.card(true), OpenCard::Failed);
        }
        // An error end is explained by the failure before it.
        assert_eq!(ended_early(EndReason::Error), None);
        let mut failed = OpenState::Failed("Playback failed: x".into());
        assert!(!failed.ended("later".into()));
        assert_eq!(failed, OpenState::Failed("Playback failed: x".into()));
        // A video already showing, or nothing opening, is left alone.
        let mut shown = OpenState::Shown;
        assert!(!shown.ended("x".into()));
        assert_eq!(shown, OpenState::Shown);
        let mut idle = OpenState::Idle;
        assert!(!idle.ended("x".into()));
        assert_eq!(idle, OpenState::Idle);
    }

    #[test]
    fn a_persistent_render_error_fails_the_open_and_one_off_errors_dont() {
        let mut errors = FrameErrors::default();
        // One-off errors, with frames drawing in between, never add up.
        for _ in 0..5 {
            assert!(!errors.failed("Could not display this video. x"));
            errors.clear();
        }
        // Changing errors don't either.
        assert!(!errors.failed("a"));
        assert!(!errors.failed("b"));
        assert!(!errors.failed("a"));
        // The same error on several frames in a row does.
        errors.clear();
        assert!(!errors.failed("a"));
        assert!(!errors.failed("a"));
        assert!(errors.failed("a"));
        // And fails the open, like any fatal error before the first picture.
        let mut open = waiting(1);
        assert_eq!(open.fail("a".into()), None);
        assert_eq!(open.card(true), OpenCard::Failed);
    }

    fn track(kind: &str, selected: bool) -> Track {
        Track {
            kind: kind.into(),
            selected,
            ..Track::default()
        }
    }

    #[test]
    fn audio_only_follows_the_selected_video_track() {
        // A video plays its picture.
        assert!(!audio_only(&[track("video", true), track("audio", true)]));
        // The video decoder is unavailable: libmpv lists the track but
        // leaves it unselected, and plays the sound.
        assert!(audio_only(&[track("video", false), track("audio", true)]));
        // Plain audio, and audio with subtitles.
        assert!(audio_only(&[track("audio", true)]));
        assert!(audio_only(&[track("audio", true), track("sub", true)]));
        // Album art is a video track, with a picture to wait for.
        assert!(!audio_only(&[track("audio", true), track("video", true)]));
        // Before libmpv selects tracks, or with nothing to play, it isn't.
        assert!(!audio_only(&[]));
        assert!(!audio_only(&[track("video", false), track("audio", false)]));
        assert!(!audio_only(&[track("video", false)]));
    }

    #[test]
    fn a_retry_shows_at_once_in_the_same_card() {
        let mut open = OpenState::Failed("Playback failed: x".into());
        assert_eq!(open.card(false), OpenCard::Failed);
        let failed = open.card(false).controls(true);
        assert!(open.retry(2));
        // No delay: "Retrying …" is up on the very next frame, before
        // OPEN_DELAY, with the failure card's controls.
        assert_eq!(open.card(false), OpenCard::Retrying);
        assert_eq!(open.card(false).controls(true), failed);
        // So focus on Try Again stays on it.
        assert!(failed.contains(&OPEN_CARD_CONTROLS[1]));
        // The load it waits for carries the same card on.
        assert!(!open.begin(next(3), true));
        assert_eq!(open.card(false), OpenCard::Retrying);
        // An ordinary open still waits out the delay.
        let waiting = waiting(4);
        assert_eq!(waiting.card(false), OpenCard::None);
        assert_eq!(waiting.card(true), OpenCard::Opening);
    }

    #[test]
    fn keyboard_choices_open_without_an_entrance() {
        use gpui::{ClickEvent, KeyboardClickEvent, MouseClickEvent};
        let keyboard = ClickEvent::Keyboard(KeyboardClickEvent::default());
        let pointer = ClickEvent::Mouse(MouseClickEvent::default());
        // Enter or Space on a remote card, a menu item, or Try Again.
        assert_eq!(Origin::of(&keyboard), Origin::Keyboard);
        assert_eq!(Origin::of(&pointer), Origin::Pointer);
        // What the keyboard opens shows its card at once, with no entrance.
        assert!(Opening::new(1, Origin::Keyboard).instant);
        assert!(!Opening::new(1, Origin::Pointer).instant);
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
