---
name: gpui-states
description: Design or fix loading, empty, error, opening, and closing states in Flick's GPUI interface. Covers opening a video, buffering, imports, searches, downloads, remote libraries, posters, notices, toasts, dialogs, and menus. Gives each wait, failure, and empty result exactly one honest state, shown at the right moment, without layout jumps. Use when adding async work to the UI or when a screen says the wrong thing while waiting, failing, or empty.
---

# States in Flick

The principles come from Emil Kowalski's `emil-design-eng` and `break-ui` skills (MIT, see [../LICENSE-emilkowalski.md](../LICENSE-emilkowalski.md)). The rules below are Flick's own. They were written after a three-model review found that Flick's worst UX problems were states that tell the user the wrong thing, not missing animation.

For how a state *animates* in and out, use the `gpui-motion` skill. This skill decides *what* each state shows and *when*.

## 1. One source of truth per operation

Most of Flick's state bugs come from deriving what to show from flags that belong to other things:
- **Searching while saying nothing matched.** "Searching online…" and "No matches" in the palette come from separate branches, so both can show while a search is still running.
- **Empty while restoring.** Downloads shows its empty state while saved transfers are still being restored, because the empty branch ignores whether transfers are available yet.
- **A failed open looks pending again.** A playback failure depends on the global, dismissible `self.error`. Dismissing the banner makes the failed open look like it's still loading.
- **Two messages that contradict each other.** A first import shows "Adding videos…" above "No videos in your library yet".

The rule: **every async operation the UI shows owns one enum**, and rendering matches on it exhaustively:

```rust
enum Load<T> {
    Idle,
    Loading { since: Instant },
    Ready(T),                         // includes "ready and empty"; the view decides how to show empty
    Failed { reason: String, retry: RetryAction },
}
```

- **Keep it per object.** A download row, an open request, a search query, or a remote server each has its own.
- **Keep it keyed by request.** A response for an older request (a stale `open_generation` or search generation) is dropped, never shown.
- **Dismissing an error banner doesn't change what happened.** The failed object stays `Failed` and keeps a way out: Try Again, Choose Another, or Back.
- **Unit-test the transitions** as plain functions, without a window. Flick's tests already work this way, for example `playback::tests` and `library_ui` helpers.

## 2. Timing

| Moment | Rule |
| --- | --- |
| A click or key press | Visible feedback **within 100 ms**: a pressed style (`.active()`), the row or button changing state, or a toast. Never nothing. |
| A wait starts | Show a loading indicator only after **150–300 ms**. Fast local operations finish first and show nothing, so there's no flash. Opening a local video and showing "Opening video…" for 40 ms is a flash. |
| A loading indicator is showing | Keep it at least **300 ms** so it doesn't flicker. |
| Unstable signals | Add **hysteresis**: show buffering only after it has lasted 250–350 ms, and hide it only after it has been clear for about 250 ms. mpv's `paused-for-cache` flickers on network streams. |
| Long waits | Show real progress or a phase label ("Connecting to Mac mini…", "Preparing 720p…") and a **Cancel** after a few seconds. "…" with nothing moving looks frozen. A spinner that turns makes the wait feel shorter (Emil). |

## 3. Loading

- **Reserve the final size.** A poster placeholder is the poster's size and fill; a row placeholder is the row's height. Nothing shifts when content arrives.
- **Images:** GPUI's `img()` draws nothing for its first 200 ms. Pass the placeholder to both `.with_loading()` and `.with_fallback()`, and give the container the placeholder's fill (`gpui-motion` §2).
- **Spinners:** use one shared spinner in `chrome_ui.rs`, an SVG rotation, linear, about one turn per 900 ms. Under `reduce_motion` it's a static icon. Never leave a spinner repeating in the root view when nothing is loading, because each frame re-renders the whole window.
- **Skeletons:** keep them static and in the placeholder fill, matching the final layout, for a few items. No shimmer across the whole grid.
- **Put the wait where the action was.** If a card started it, the card shows it; if the player did, the player does. Don't send it to a global banner the user isn't looking at.

## 4. Empty

Tell these apart; each needs different words and a different action:

| Case | Shows |
| --- | --- |
| Not loaded yet | The loading state, never an empty state |
| Unavailable | Why, and **Retry** (for example "Downloads are unavailable: …") |
| Truly empty, first time | What goes here and the one primary action ("Add videos or a folder, or drop them here") |
| Nothing matches a filter or search | The query, "No videos match *x*", and a way to clear it |
| A scan finished with nothing found | "No supported videos in *folder*", with **Choose Another Folder** |

Use `empty_state()` in `library_ui.rs` for full-page empties. If the copy invites dropping files ("drop them here"), the window must react to a drag: `.drag_over::<ExternalPaths>(…)` with a visible ring and a label.

## 5. Errors

- **Show it at its object.** A failed download keeps its row, in place, with the reason and **Try Again**. A retry keeps the row where it is and swaps the reason for "Retrying…". A global banner is for failures with no object.
- **Readable, then technical.** Say what failed and what to do next in plain words. Put `format!("{error:#}")` chains, yt-dlp output, and HTTP details in a disclosure or the log (`Settings → Advanced → Show Log`), not as the headline.
- **Always offer a way out:** Try Again, Choose Another, Back, or Open Log. A dead end is a bug.
- **Errors never wait for an animation**, and an error that arrives during a closing animation still shows.

## 6. Opening and closing

- **Input and focus move at once.** Opening a panel, menu, or dialog moves focus into it on the same frame. Closing returns focus to the trigger on the same frame, even if the panel is still fading.
- **Something on its way out is inert:** no clicks, keys, or hover effects.
- **Escape closes** the topmost overlay, and only that one.
- **No motion on keyboard toggles or menu item clicks.** A menu closes instantly when an item is chosen; the action is the feedback.
- **Opening a video:** the library shows feedback on the card right away when there is a preflight, such as a remote quality check. The player shows nothing for the first 300 ms, then "Opening *title*…" with the spinner and a Back. The first frame replaces it immediately. A failure stays on screen with the reason and a way out, whatever the banner does.

## 7. Notices and toasts

- **Inline notices** (`notice()` in `chrome_ui.rs`) are for lasting conditions: update available, transfers unavailable, an error with no object. They push content down, so only insert one when it's worth the jump. Never insert one under the pointer mid-interaction: wait until the page is at rest, or put it where it doesn't move what the user is about to click.
- **Toasts** are for confirmations and short-lived progress ("Added to queue", "Moved to Trash", "Added 214 videos"). Today `show_status` (`ui.rs`, 1.5 s) is **only drawn in the player**, so library actions that call it show nothing. A toast must be visible on the view where its action happened.
- **Updating a toast's text** while it's showing must not restart its entrance. Key the animation on the toast appearing, not on each update.

## 8. Check it

- **Each state renders on purpose.** Use the `flick-break-ui` skill's fixtures for empty, one, huge, and worst-case data, and the `flick-ui-check` skill to capture them.
- **Force each state** through its enum in a test or the temporary driver: loading past the delay, failed with a long reason, ready and empty, and a retry in progress.
- **Record in `docs/VALIDATION.md`** which states were captured and which were only reasoned from code.
