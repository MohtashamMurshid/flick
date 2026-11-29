# Changelog

Every release of Flick, newest first. Each section is written from the changesets merged since the release before it; [Releasing](docs/RELEASING.md) explains how.

## 0.1.2 (2026-11-29)

### Features

#### Library and Downloads pages say what's happening, with a way forward

- Adding videos to an empty library keeps the welcome screen up and shows the progress where you dropped them, instead of "No videos in your library yet" under "Adding videos…".
- A folder with no videos in it says "No supported videos in *folder*" and offers Choose Another Folder. A finished import confirms how many videos it added.
- Empty pages offer the next step: Add Folder… and Add Videos… for an empty library, Show All Videos when a filter or search matches nothing, Paste Link and Share Files… on an empty Downloads page. Home no longer shows "See All" over nothing.
- Downloads shows "Checking saved downloads…" while transfers are restored, and the reason with Retry when downloads are unavailable. It no longer says "No transfers yet" before it knows.
- Try Again on a failed link download keeps the row where it is and shows "Retrying…". Waits with no percentage, such as starting or processing, show a dashed bar instead of an empty one that looks stalled, and failed downloads are marked with an alert icon.

#### Smoother player controls, and clearer opening, buffering, and failed states

- The player's controls no longer blink when you move the pointer while they fade out. They fade back from where they are, and subtitles stay above them until they have fully gone. While they fade out they ignore clicks, and a click brings them back instead. A key press shows them at once.
- Opening a video shows nothing for a fast open. A slow one shows "Opening *title*…" with a spinner and Back.
- A video that can't be opened says why, with Try Again and Back. It stays that way after you dismiss the error message. Try Again shows "Retrying…" while it works, and a minor playback error no longer counts as a failed open.
- "Buffering…" has a spinner, fades in and out, and no longer flickers on network streams. Picture in picture shows it too.
- Picture in picture's controls fade in and out on hover, and opening it no longer shows a second "Playing in picture in picture" message.
- The timeline preview keeps its size while the first frame loads, stays inside the window at either end, and fades in and out. In the styles that hide the scrub knob until you press, the knob also shows while you hover the timeline.

#### Messages show in the library, and menus, panels, and dialogs fade in

Messages such as "Moved to Trash", "Plays next", "Preparing 720p…", and a
sleeping remote machine's queued download now show in the library too, at the
bottom of the window, not only over a video. Copy Magnet Link says it copied.
A run of volume steps updates one message instead of replaying it, and
messages over a video, such as volume and seeking, appear at once.

Player panels fade in beside the button that opened them; Queue, Media
Information, and Keyboard Shortcuts now open under the title bar. Right-click
menus fade in where you clicked, and dialogs fade in and out in place. A
closing dialog no longer takes clicks or keys. An error in the library stays
in view above the page however far down it is scrolled, and long details
scroll inside it. Dragging files over the window shows what dropping does,
only where the drop would land. Anything opened or closed from the keyboard,
or with Reduce Motion on, appears or goes at once.

### Fixes

#### The command center no longer says "No matches" while it is still searching online

The online section shows one thing at a time: searching, its results, nothing
found, or what went wrong with Try Again. The menu under the search field
does the same, so it no longer says "No videos found" beside "Still
searching…". A search that can't start ends with the reason instead of
searching forever, and the spinner waits a moment so a fast answer doesn't
flash it. Once it shows, it stays long enough not to flicker.

#### Posters no longer flash black, and switches and buttons respond to the pointer

- A poster that is still loading shows its placeholder instead of a black box.
- Clicking a switch slides its knob across. It stays still under Reduce motion and when toggled from the keyboard.
- Buttons show a pressed state while you hold them, in every interface style.

## 0.1.1 (2026-11-29)

### Features

#### The macOS style follows macOS 27's Liquid Glass

The sidebar now runs edge to edge beside a uniform toolbar, whose buttons and search field sit on glass capsules. Buttons, switches, sliders, segmented controls, grouped lists, and menus take macOS 27's sizes and shapes. The floating player controls are glass. Video posters now have rounded corners in every style.

#### Flick tells you when a new version is out

When a newer release is on GitHub, the library shows "Flick X is available" with **Download**, which opens the new DMG on a Mac with Apple silicon, and **What's New**, which opens the release notes. Closing the notice hides it until the next version. Flick checks when it opens and every 12 hours, with one request to GitHub's API. **Settings → Updates** turns that off and shows which version you have.

### Fixes

#### Pairing by code no longer fails with "Connection reset by peer"

A Flick serving its library sometimes refused a pairing code before reading the whole request, which reset the connection before the answer arrived.

## 0.1.0 (2026-11-29)

### Features

#### Prebuilt macOS download

Each release now has `Flick-macOS-arm64.dmg`, a self-contained app for Macs with Apple silicon that carries its own libmpv, and its SHA-256 checksum. The app is signed ad hoc and not notarized, so macOS blocks its first launch. Either allow it once in **System Settings → Privacy & Security → Open Anyway**, or install with `curl -fsSL https://flick.mohtasham.dev/install.sh | bash`, which checks the checksum and installs without the quarantine prompt. Intel Macs, Windows, and Linux still build from source.

#### `--version` for every program

`flick`, `flick-serve`, `flick-transfer`, and `flick-fetch` print their version with `--version` or `-V`.
