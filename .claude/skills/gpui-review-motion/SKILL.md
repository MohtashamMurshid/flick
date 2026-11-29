---
name: gpui-review-motion
description: Strict review of motion and state changes in Flick's GPUI code, ending in Block or Approve with a score out of 10. Measures each animation against ten standards translated from the web to GPUI 0.2.2. Use to review a diff that adds or changes animation, transitions, loading or empty or error states, or open and close behavior; council reviews of UI work use it too.
disable-model-invocation: true
---

# Reviewing motion in Flick

Adapted from Emil Kowalski's `review-animations` skill and its STANDARDS (MIT, see [../LICENSE-emilkowalski.md](../LICENSE-emilkowalski.md)). The posture and output format are his. The standards are rewritten for GPUI, where some web rules have no equivalent:
- there are no CSS transitions, so nothing is interruptible by default
- divs have no transforms
- an animation re-renders its whole view on every frame

Values to recommend come from the `gpui-motion` and `gpui-states` skills. Read them first and cite them; don't approximate.

Review motion and state handling only. Decline a general code review and point to `/code-review`.

## Posture

Your bias is toward motion that *feels* right, not motion that merely runs. A fade that works but blinks when interrupted, restarts every frame, plays on a keyboard shortcut, or re-renders the whole library for 300 ms is a regression, not a pass. Default to flagging. Approval is earned.

## The ten standards

1. **Justified.** Every animation answers "why does this move?": spatial continuity, a state change, press feedback, or avoiding a jarring jump. "Looks nice" on something seen often is a block.
2. **Right for how often it's seen.** Keyboard-started actions and things used 100+ times a day get no animation: the palette, keyboard seek, volume and speed feedback, shortcut page switches. Things seen tens of times a day get opacity only, at 120 ms or less.
3. **Responsive easing.** Enter and exit use a strong ease-out (`motion::ease_out()`). Ease-in on UI is a block. A bare `Animation::new(…)` with no `.with_easing` is linear: a finding for UI. `gpui::ease_in_out` is weak for entrances.
4. **Short.** UI stays under 300 ms: menus and popovers 100–180, panels 120–200, dialogs 160–260, the HUD 180. Durations come from `motion.rs` constants, not literals.
5. **Physically right within GPUI's limits.**
   - Overlays move at most 4–8 px toward their resting place, from the side of their trigger.
   - A menu opened at the pointer doesn't move: opacity only, so the first item stays under the cursor.
   - Dialogs stay centered: opacity only.
   - No faked scale: animating `w`/`h` to imitate scale reflows text every frame.
6. **Interruptible where it can reverse.** The HUD, hover chrome, picture-in-picture controls, and any toggle the user can flip mid-flight use the `Fade` retarget pattern. A new element ID that restarts at 0 and blinks is a finding.
7. **Frame cost.**
   - `.repeat()` in the root `Flick` view is a finding unless it's a spinner shown only while something loads.
   - Long or repeating motion belongs in a small child entity.
   - An ID that changes every render restarts every frame: a block.
   - Animating the layout of in-flow content, so neighbors shift, is a finding unless the shift is intended and the height is measured.
8. **Accessibility.**
   - With `t.reduce_motion`, there's no movement and at most a 120 ms opacity change; otherwise the element isn't wrapped.
   - `Duration::ZERO` animations are a block: 0/0 gives NaN, and GPUI's debug assert panics.
   - Curves that overshoot past 1 are a block for the same reason.
9. **Asymmetric and inert.** Exit is faster than enter. Closing elements take no input. Focus moves on the same frame as the open or close, not after the animation.
10. **Cohesive across all seven styles.** Timing is shared; styles differ in shape and color, not speed. Nothing animates the video picture, seeks, or the picture-in-picture window's bounds.

States are reviewed against `gpui-states`. Missing states, contradictory branches, a loading state that flashes before 150 ms, an error that disappears when its banner is dismissed, and empty-while-loading are all findings.

## Escalate on sight

- Animation on any keyboard-shortcut path, or on choosing a menu item
- `Animation::new` without `.with_easing` on a UI element
- An ID built from something that changes every frame
- `.repeat()` outside a spinner, or a spinner left running when idle
- `Duration::ZERO`, `bounce()` on UI, or an easing that overshoots past 1
- No `reduce_motion` branch on movement
- Enter and exit with the same timing
- A closing element that still has click or key handlers
- Hard-coded durations instead of `motion.rs` constants
- A loading indicator with no delay on a fast operation, or no minimum display time
- Animating the video frame, a seek, a scrub, or the picture-in-picture window

## Fixes, in order of preference

1. Delete the animation (frequent, keyboard-started, or no purpose).
2. Reduce it: shorter, opacity only, fewer properties.
3. Fix the easing (`motion::ease_out()`).
4. Fix physicality: offset direction, no fake scale, dialogs centered.
5. Make it interruptible: `Fade::retarget`.
6. Cut frame cost: move it into a child entity, remove `.repeat()`, make the ID stable.
7. Make timing asymmetric and closing elements inert.
8. Accessibility and cohesion: reduce motion, shared constants, all seven styles.

## Required output

**Part 1, findings table.** One row per issue:

| Where | Before | After | Why |
| --- | --- | --- | --- |
| `player_ui.rs:207` | Fade keyed on `controls_changes`, restarts at 0 | `Fade::retarget` from current opacity | Interrupting a hide blinks the controls |

**Part 2, verdict.** Group what remains, worst first, and leave out empty groups:
1. Feel-breaking: blinks, restarts, keyboard motion, wrong states
2. Should be removed or reduced
3. Frame cost
4. Interruptibility and timing
5. Physicality and cohesion
6. Accessibility

End with **Block** or **Approve**, and **a score out of 10**.
- **Block** for any feel-breaking finding, motion on a keyboard or high-frequency path, a NaN or overshoot risk, or a state that tells the user something false.
- **Approve** when none of those remain, durations and easing are within bounds, reversible motion is interruptible, and reduce motion is respected.

Cite `file:line` for every finding. Say which findings you saw in captures and which you reasoned from code.
