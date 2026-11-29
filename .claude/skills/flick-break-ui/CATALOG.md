# Worst-case catalog for Flick

These are realistic values that break video-player UI, grouped by what Flick shows. Mix them across the first rows of a fixture. The structure follows Emil Kowalski's break-ui catalog (MIT); the values are Flick's own.

## Titles and file names

| Value | Breaks |
| --- | --- |
| `The.Grand.Budapest.Hotel.2014.REPACK.2160p.UHD.BluRay.REMUX.HDR.HEVC.Atmos-EPSiLON.mkv` | Card titles, row truncation, show grouping that splits on dots |
| `[SubsPlease] Sousou no Frieren - 28 (1080p) [A1B2C3D4].mkv` | Brackets and hashes in show and episode parsing; long grouped titles |
| `千と千尋の神隠し (2001).mp4` | CJK width and font fallback; line breaks inside CJK |
| `الرجل الذي باع ظهره.mp4` | Right-to-left text in a left-to-right row; ellipsis on the wrong side |
| `Tiếng Việt – Phở & Bánh mì.mov` | Stacked diacritics clipped by tight line height |
| `🎬 Family Trip 2024 🏖️.mov` | Emoji fallback, grapheme-aware truncation |
| `A.mp4` | One-letter titles: badges and buttons wider than the title |
| `Show S01E02.mp4`, `Show S01E10.mp4`, `Show S00E01 Special.mp4`, `Show S12E345.mp4` | Episode sorting (10 after 2), season 0, three-digit episodes |
| Two different files both titled `Trailer` | Lists where the title is the only thing that tells them apart |
| A title of 200+ characters, from a yt-dlp download | Clamps, tooltips, the player title bar |

## Paths

| Value | Breaks |
| --- | --- |
| A file eight folders deep in long folder names | Info panel and tooltips; middle truncation |
| A file on an external or network volume that is unmounted | Missing-file state; "Show in Finder"; resume |
| A path with spaces, `#`, `%`, and `&` | `file://` and `flick://` URLs, mpv paths, escaping |

## Numbers

| Value | Breaks |
| --- | --- |
| Duration `0`, or unknown | "Not started · 0:00"; progress division by zero |
| Duration 10:42:07 (a livestream VOD) | Time formatting past 9:59:59; width of the time labels |
| Resume position exactly at the end, or 1 s before it | "Continue Watching" with a 100% bar; the next-episode countdown |
| Size 0 B, 999.9 GB, 1.2 TB | `format_bytes` rounding; column widths |
| Download speed 0 B/s, 1.2 GB/s; ETA unknown or 3 days | Rate formatting; "∞"; dividing by zero speed |
| Progress 0%, 99.95%, 100% | Rounding that shows 100% before it's done |
| Peers 0, 1, 1,500 | Plurals; widths; "connecting…" versus "no peers" |
| Width 0 and height 0 (unread), or 720×1280 (portrait) | Resolution badge; poster aspect; the rotation handling |

## Collections

| Value | Breaks |
| --- | --- |
| 0 videos after setup (not first run) | Empty states with no action; "See All" over nothing |
| Exactly 1 video, 1 show, 1 episode | "1 videos"; a show page with one episode |
| 10,000 videos | Scrolling, sorting, and search speed; memory; the first frame after Back |
| One show with 300 episodes | The show page; the queue panel |
| A long Continue Watching row | Horizontal overflow on Home |

## Media

| Value | Breaks |
| --- | --- |
| No poster yet | The placeholder and its loading state |
| A poster file that doesn't exist or is corrupt | `with_fallback`; repeated extraction attempts |
| A 21:9 or 9:16 poster image | Cropping (`object_fit`); letterboxing in cards |
| Audio-only file (`.m4a` renamed `.mp4`) | No video frame; poster extraction failing |

## Network-fed text

| Value | Breaks |
| --- | --- |
| Remote server name `mohtashams-mac-mini-living-room.tail1234.ts.net` | Remote sections, the server switcher, notices |
| A server that is asleep or not answering | Waking and queued states; timeouts on the screen |
| A yt-dlp error of 15 lines | Error rows; the headline versus details |
| An HTTP 403 with a body of HTML | Raw error text leaking into the UI |
| An update listing with a 2,000-character changelog | The update notice must not show it; What's New opens the page |

## States

| Value | Breaks |
| --- | --- |
| Loading for 50 ms, 400 ms, and 30 s | Flash, flicker, and frozen-looking waits (see `gpui-states` §2) |
| Failed, then retried | Rows jumping position; the error disappearing |
| Every transfer phase at once (checking, downloading, seeding, paused, failed, completed) | Badge widths; sorting; actions that don't apply to a phase |
| Unavailable (transfer service failed to start) | Empty versus unavailable versus loading |

## Environment

| Condition | Breaks |
| --- | --- |
| 760×500 window | Every overflow above, at once |
| Largest text size (Accessibility) | Fixed heights that clip growing text |
| High contrast, light and dark | Hard-coded colors; invisible borders |
| Each of the seven styles | Different paddings and fonts reveal different overflows |
| Reduce motion on | States that relied on motion to be noticed |
