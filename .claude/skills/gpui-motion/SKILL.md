---
name: gpui-motion
description: Add or change motion in Flick's GPUI interface. Covers opening and closing menus, panels, dialogs, notices, the player HUD, picture in picture, and poster reveals. Decides whether something should animate, then its purpose, easing, duration, enter, exit, and interruption. Grounded in GPUI 0.2.2's real animation API and Flick's reduce-motion setting. Use before writing any `with_animation`, fade, slide, or transition.
---

# Motion in GPUI

This skill adapts Emil Kowalski's `animate`, `choreograph`, `animation-performance`, and `emil-design-eng` skills (MIT, see [../LICENSE-emilkowalski.md](../LICENSE-emilkowalski.md)) to GPUI 0.2.2.

The decision rules are his. The mechanics come from GPUI's source, not from the web. Every GPUI claim below can be checked in `~/.cargo/registry/src/*/gpui-0.2.2/`:
- `src/elements/animation.rs`
- `src/window.rs` (`request_animation_frame`)
- `src/styled.rs`
- `src/elements/div.rs`

Re-check them if the GPUI version in `Cargo.toml` changes.

Flick's UI code lives in the desktop crate: `src/` today, `apps/desktop/src/` after the workspace move.

## 1. Decide before writing code

Answer these in order. Stop at the first "no".

### Should it animate at all?

| How often the user sees it | Decision | Flick examples |
| --- | --- | --- |
| 100+ times a day, or started from the keyboard | **Never animate** | The command palette (⌘K), keyboard seek, volume, and speed feedback, page switches from shortcuts, focus moves |
| Tens of times a day | Remove it, or keep it tiny (opacity only, ≤120 ms) | The player HUD showing and hiding, hover states, card menus |
| Occasionally | Standard motion | Dialogs, player panels, notices, picture in picture |
| Rarely or once | Room for some delight | Onboarding, the first import, "Flick X is available" |

Anything the keyboard triggers appears and disappears instantly. Raycast has no open or close animation for this reason: motion on something used hundreds of times a day only feels slow.

### What is it for?

Valid reasons:
- spatial continuity, such as a panel arriving from the side its button is on
- showing a state change
- feedback on a press
- avoiding a jarring jump, such as content shifting when a notice appears

"It looks nice" isn't a reason for anything seen often.

### Which easing?

- **Entering or exiting:** strong ease-out, `motion::EASE_OUT` below.
- **Moving or resizing on screen:** strong ease-in-out.
- **Color only:** CSS `ease`, `cubic_bezier(0.25, 0.1, 0.25, 1.0)`.
- **Constant motion, such as spinners and progress:** linear.
- **Never ease-in on UI.** It delays the exact moment the user is watching.
- **Don't rely on GPUI's built-ins.** `Animation::new` defaults to **linear**, which is wrong for UI. `gpui::ease_in_out` is a weak quadratic curve.

### How long?

| What | Duration |
| --- | --- |
| Press feedback | instant (`.active()`), see below |
| Tooltips, small popovers, menus | 100–180 ms |
| Player panels, picture-in-picture chrome | 120–200 ms |
| Dialogs and sheets | 160–260 ms (desktop; stay under 300) |
| Notices that push content | 160 ms in, 120 ms out |
| The player HUD | 180 ms (`FADE` in `ui.rs`) |

**Exit faster than enter**, about two thirds of the time. The system is responding, so it shouldn't linger.

## 2. How GPUI animation really works

The whole API is `Animation::new(duration)`, `.repeat()`, `.with_easing(f)`, plus `element.with_animation(id, animation, |el, t| …)`, and `with_animations` for a chain. The easings GPUI ships are:
- `linear`
- `quadratic`
- `ease_in_out`
- `ease_out_quint()`
- `bounce(f)`
- `pulsating_between(min, max)`

Its behavior follows from `AnimationElement::request_layout`:

- **The start time is stored in element state keyed by the element's global ID.** The first frame an ID is drawn, it starts at `t = 0`. While the same ID keeps being drawn, the animation continues, and then stays finished.
  - **Enter animations are free.** Something that wasn't drawn last frame animates in when it appears.
  - **To replay** on a state change, put a generation in the ID: `("player-panel", self.panel_generation)`. `ElementId` implements `From<(&'static str, u64)>`, and also `usize` and `u32`.
  - **Never** put something in the ID that changes every frame, such as a time, a position, or a counter bumped in `render`. The animation would restart every frame and never finish.
- **There are no exit animations.** An element you stop drawing is gone that same frame. Exits need a closing phase, described in §4.
- **Nothing is interruptible.** A new ID starts at 0, so a fade-out interrupted by a fade-in blinks to transparent first. This is why the player HUD flickers when the pointer moves mid-fade. Anything that can reverse before it finishes, such as the HUD, hover chrome, or a toggled panel, needs the reversible fade in §4.
- **Every running frame re-renders a whole view.** `request_animation_frame()` calls `cx.notify()` on the *current view*. Most of Flick renders inside the root `Flick` view in `ui.rs`, so an animation there re-runs the entire library or player render on every frame until it ends. So:
  - keep animations short and one-shot
  - no `.repeat()` in the root view, except a spinner while nothing else is happening
  - move anything long or repeating into a small child entity, as `VideoFrameView` and `PosterCache` already are, so only that entity re-renders. A child view drawn through `AnyView::cached(style)` is skipped until it notifies.
  - never animate the video picture itself

  To measure the cost, run with `RUST_LOG=flick::ui=trace` and count the `Root view rendered` lines (`ui.rs`) while the animation plays.

  The picture-in-picture view observes the root view (`cx.observe(&flick, …)` in `pip_ui.rs`), so every frame of a root-view animation also redraws the picture-in-picture window. Another reason to keep animations short or move them into child entities.
- **In debug builds the eased value must stay in `0..=1`**: `debug_assert!` in `request_layout`. Overshooting curves (back-out, elastic, springs past 1) panic. `bounce()` stays in range.
- **`Duration::ZERO` produces NaN** on the first frame (0/0), which fails that assert. To skip an animation, don't wrap the element at all.

What can move:

| Want | GPUI way |
| --- | --- |
| Fade | `.opacity(v)` on any element (`Styled::opacity`) |
| Color change | Interpolate `Rgba` yourself and set `.bg()` / `.text_color()` |
| Slide a few pixels | Best: a paint-only offset. A small custom `Element` that calls `window.with_element_offset(point(…), |window| child.prepaint(window, cx))` in `prepaint` moves the child and its hit areas without touching layout. GPUI has the method (`window.rs`, prepaint only); Flick has no such wrapper yet, so add it to `motion.rs`. Simple alternative: `.top(px(…))` / `.left(px(…))` on an **absolutely positioned** overlay, which re-runs layout every frame. Never move in-flow content, which shifts its neighbors. |
| Grow or collapse | `.h(px(measured * v))` with `.overflow_hidden()`, only where the height is measured and the shift is intended, such as a notice arriving |
| Rotate or scale an icon | `svg().with_transformation(Transformation::rotate(…))` or `::scale(…)`. **SVG only.** |
| Scale a panel or button | **Not possible.** Divs have no transforms. Emil's "scale 0.95 → 1 with opacity" becomes "opacity with a 4–8 px offset" on an overlay, or opacity alone. |
| Blur | Not available. Don't fake it. |
| An image that is still loading | `img()` draws **nothing** for its first 200 ms (`LOADING_DELAY` in `img.rs`), then whatever `.with_loading(…)` returns; `.with_fallback(…)` covers failures. Give the container the placeholder's own fill and pass the same placeholder to both, so a poster never flashes the container's background. |

Opacity multiplies into an element's shadow, so a fading panel's shadow fades with it. It is applied to each primitive, not to the group as one layer (`with_element_opacity` multiplies down the tree). Translucent children inside a translucent panel therefore show their overlaps mid-fade. Keep a fading overlay structurally flat, with one translucent layer.

**Hover, press, and focus** (`.hover()`, `.active()`, `.focus()`) apply instantly; there are no transitions. That's correct for things used tens of times a day. Give pressables an `.active(|s| s.bg(…))` state, since instant feedback is what makes a button feel heard.

**Tooltips** (`.tooltip()`) always wait a fixed 500 ms (`TOOLTIP_SHOW_DELAY` in `div.rs`). They can't skip the delay for a neighboring tooltip, and that isn't worth a custom tooltip system.

## 3. Strong curves

Put these in the desktop crate's `motion.rs`. Create it in the first change that needs it, and check whether it exists first. The function matches CSS `cubic-bezier()`; it was checked against CSS reference values (`ease` at 0.5 is 0.8024).

```rust
/// CSS-style `cubic-bezier(x1, y1, x2, y2)` as a GPUI easing function.
/// Clamped, because GPUI asserts eased values stay within 0..=1.
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> impl Fn(f32) -> f32 + Clone {
    let (cx, cy) = (3.0 * x1, 3.0 * y1);
    let (bx, by) = (3.0 * (x2 - x1) - cx, 3.0 * (y2 - y1) - cy);
    let (ax, ay) = (1.0 - cx - bx, 1.0 - cy - by);
    move |x: f32| {
        if x <= 0.0 {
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
                if value < x { lo = t } else { hi = t }
                t = (lo + hi) / 2.0;
            }
        }
        (((ay * t + by) * t + cy) * t).clamp(0.0, 1.0)
    }
}

/// Entering and exiting UI: starts fast, settles gently.
pub fn ease_out() -> impl Fn(f32) -> f32 + Clone { cubic_bezier(0.23, 1.0, 0.32, 1.0) }
/// Moving or resizing something already on screen.
pub fn ease_in_out() -> impl Fn(f32) -> f32 + Clone { cubic_bezier(0.77, 0.0, 0.175, 1.0) }
```

Keep durations as named constants in `motion.rs` next to the curves, not as literals at call sites, so the seven styles share one timing language.

## 4. Patterns

### Enter

```rust
let panel = panel_contents(); // the finished element
if t.reduce_motion {
    panel.into_any_element()
} else {
    panel
        .with_animation(
            ("player-panel", self.panel_generation),
            Animation::new(motion::PANEL_IN).with_easing(motion::ease_out()),
            |el, v| el.opacity(v).top(px(4.0 * (1.0 - v))), // absolute overlay only
        )
        .into_any_element()
}
```

Bump `panel_generation` where the panel opens, not in `render`.

### Exit: a closing phase

```rust
enum Presence { Closed, Open(u64), Closing(u64) }

fn close_panel(&mut self, cx: &mut Context<Self>) {
    let Presence::Open(generation) = self.panel else { return };
    if cx.theme().reduce_motion {
        self.panel = Presence::Closed;
        cx.notify();
        return;
    }
    self.panel = Presence::Closing(generation);
    cx.notify();
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(motion::PANEL_OUT).await;
        let _ = this.update(cx, |this, cx| {
            // Only finish the close this timer started; a reopen bumped the generation.
            if matches!(this.panel, Presence::Closing(g) if g == generation) {
                this.panel = Presence::Closed;
                cx.notify();
            }
        });
    })
    .detach();
}
```

While `Closing`, draw the element with `("player-panel-out", generation)` and `|el, v| el.opacity(1.0 - v)`. Make it **inert**: no click or key handlers and no focus, so the user can't act on something that is leaving. Move focus back to the trigger **immediately**, not when the fade ends. Reopening during `Closing` starts a new generation.

### Interruptible fade

GPUI's IDs restart from 0, so for anything that can reverse mid-flight (the HUD, hover chrome, picture-in-picture controls), keep the value yourself:

```rust
struct Fade { from: f32, to: f32, start: Instant, duration: Duration }

impl Fade {
    fn value(&self, ease: impl Fn(f32) -> f32) -> f32 {
        let t = (self.start.elapsed().as_secs_f32() / self.duration.as_secs_f32()).min(1.0);
        self.from + (self.to - self.from) * ease(t)
    }
    fn running(&self) -> bool { self.start.elapsed() < self.duration }
    /// Retarget from wherever the fade is now, so reversing never blinks.
    fn retarget(&mut self, to: f32, duration: Duration, ease: impl Fn(f32) -> f32) {
        self.from = self.value(ease);
        self.to = to;
        self.start = Instant::now();
        self.duration = duration;
    }
}
```

In `render`, apply `.opacity(fade.value(…))`, and call `window.request_animation_frame()` only while `fade.running()`. This is the shared building block; put it in `motion.rs` with tests for `value` and `retarget`.

### Groups

Emil's stagger rule is 30–80 ms between items, uneven, one entrance per container, and never blocking input. In Flick, **don't stagger the poster grids.** They are virtualized, rows remount while scrolling and would replay, and each frame re-renders the root view. Stagger only small, fixed groups that appear once, like onboarding steps.

## 5. Reduce motion

`t.reduce_motion` (`theme.rs`) is true when Settings → Accessibility → Motion is set to reduce, or when the system asks for it. When it's on, Emil's rule is "gentler, not zero":
- drop all movement and size changes
- keep opacity changes only where they carry meaning, at 120 ms or less
- otherwise skip the animation by not wrapping the element; never use `Duration::ZERO`

Spinners and progress may keep running, because they carry information. Every motion change has to work with `reduce_motion` on, and the review checks it.

## 6. A video player's limits

- Never animate the video picture, seeking, or the picture-in-picture window's bounds, and never delay the first frame. When a video opens, it appears as soon as it's ready.
- Feedback for keyboard seek, volume, or speed appears **instantly**. It may fade out.
- Focus, input, Escape, and errors never wait for an animation to finish.
- Nothing repeats over a playing video unless the user is looking at a loading state.

## 7. Verify

- **Unit-test the logic:** the curves (0 → 0, 1 → 1, increasing), `Fade::retarget` mid-flight, and the closing phase dropping to `Closed` only for its own generation.
- **Look at it** with the `flick-ui-check` skill.
  - **Slow motion:** temporarily multiply the durations in `motion.rs` by 5, capture frames about 100 ms apart, then restore them.
  - **Interruption:** reverse halfway through through the driver, and capture before and after.
- Check `reduce_motion` on and off, and at least the macOS, Windows, and one web-company style.
- Record in `docs/VALIDATION.md` what was seen in captures and what was only reasoned from code. Nobody judging motion from still captures should claim they *felt* it.
