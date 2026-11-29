---
default: minor
---

# Smoother player controls, and clearer opening, buffering, and failed states

- The player's controls no longer blink when you move the pointer while they fade out. They fade back from where they are, and subtitles stay above them until they have fully gone. While they fade out they ignore clicks, and a click brings them back instead. A key press shows them at once.
- Opening a video shows nothing for a fast open. A slow one shows "Opening *title*…" with a spinner and Back.
- A video that can't be opened says why, with Try Again and Back. It stays that way after you dismiss the error message. Try Again shows "Retrying…" while it works, and a minor playback error no longer counts as a failed open.
- "Buffering…" has a spinner, fades in and out, and no longer flickers on network streams. Picture in picture shows it too.
- Picture in picture's controls fade in and out on hover, and opening it no longer shows a second "Playing in picture in picture" message.
- The timeline preview keeps its size while the first frame loads, stays inside the window at either end, and fades in and out. In the styles that hide the scrub knob until you press, the knob also shows while you hover the timeline.
