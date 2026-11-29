<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="packages/brand/flick-horizontal-reversed.svg">
    <img alt="Flick" src="packages/brand/flick-horizontal-color.svg" width="300">
  </picture>
</p>

<p align="center">
  A desktop video player that keeps your library in order, plays torrents while they download, and saves videos from links.
</p>

<p align="center">
  <a href="https://github.com/MohtashamMurshid/flick/actions/workflows/ci.yml"><img alt="Native builds" src="https://github.com/MohtashamMurshid/flick/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
  <img alt="Rust 1.99" src="https://img.shields.io/badge/rust-1.99-orange.svg">
  <img alt="macOS, Windows, Linux" src="https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey.svg">
</p>

<p align="center">
  <img alt="Flick's library in the macOS style" src="docs/screenshots/release/mac-home.png" width="820">
</p>

Flick is built in Rust with [GPUI](https://crates.io/crates/gpui) for the interface and [libmpv](https://mpv.io) for playback. It looks at home on macOS, Windows 11, and GNOME, and plays nearly anything mpv can.

> [!NOTE]
> Flick is an early release. Macs with Apple silicon can [download it](#install-on-macos); on Intel Macs, Windows, and Linux, build it from source with the steps below. [Validation](docs/VALIDATION.md) records exactly what has been tested on each platform.

## Features

- **A library that remembers.** Continue Watching, All Videos, History, and Downloads. Shows groups episodes named like `Show S01E02` and starts the next one after a short countdown.
- **Watch Now.** Start a torrent and watch it while it downloads. Flick plays only verified pieces and fetches the ones near the playhead first.
- **Torrents built in.** Pick the files you want, pause and resume, set bandwidth limits, export `.torrent` files, and share a file or folder as a magnet link.
- **Downloads from links.** Paste a YouTube, X, or other video page and Flick saves it with [yt-dlp](https://github.com/yt-dlp/yt-dlp). Direct HTTPS video links and Internet Archive items download without it, and Archive files are checked against their published SHA-1.
- **A full player, on a par with IINA.** Hardware decoding; a queue of the show or folder with shuffle and repeat; chapters; speed from 0.25× to 16×; an A–B loop; subtitles that load on their own, OpenSubtitles search, a second subtitle track, and subtitle styling; audio and subtitle delays, output devices, an equalizer, and volume up to 200%; a Video panel for aspect ratio, crop, rotation, flip, deinterlacing, and color; screenshots, copying the frame or its text; media information; streaming web links; picture in picture and float on top; media keys and Now Playing; and resume positions. The display stays awake while a video plays, and phone videos play upright. [IINA parity](docs/IINA_PARITY.md) compares the two feature by feature.
- **Watch from another machine.** `flick-serve`, or Flick's "Share my library on Tailscale" switch, serves a Mac mini's library over Tailscale. Flick on another Mac finds it on the tailnet and pairs with a six-digit code, lists its videos in the library, and plays them at full quality or a lighter tier, dropping a tier on its own when playback keeps buffering. Continue Watching follows you between machines, Keep on this Mac copies a video for travel, and Wake wakes a sleeping server from the same network. Those additions are tested on loopback and with `curl` over Tailscale, not yet from a second machine. See the [user guide](docs/USER_GUIDE.md#remote-libraries) and [Serving a Flick library](docs/REMOTE.md).
- **Download to another machine.** Choose Mac mini under Save to, and the torrent or link download runs there, on its disk and connection, once the Mac mini's owner allows it. Downloads shows each machine's transfers, and Watch Now streams one before it finishes. Tested on loopback and with `curl` over Tailscale, not yet from a second machine. See the [user guide](docs/USER_GUIDE.md#downloading-to-another-machine).
- **Guided setup.** A first launch asks where your videos are, whether to share this library, and where downloads go.
- **Command center.** Press ⌘K or Ctrl+K to find a video, search online, paste a link, or run any command.
- **Native look on every platform.** macOS, Windows 11, and GNOME styles, each with its own chrome and player controls. Light and dark schemes, accent colors, and WCAG AA contrast in every combination.
- **Company design systems.** Cloudflare (Kumo), Vercel (Geist), Linear, and PostHog (Lemon UI) styles, each with that product's app shell, controls, player bar, type, icons, and light and dark colors.
- **Keyboard first.** Tab and the arrow keys move through the library and controls, and player shortcuts can be rebound or switched to mpv's or VLC's keys. On macOS the menu bar has the player's commands too.

<table>
  <tr>
    <td><img alt="Sintel playing in the Windows 11 style" src="docs/screenshots/release/windows-player.png"></td>
    <td><img alt="The library in the GNOME style" src="docs/screenshots/release/gnome-home.png"></td>
  </tr>
  <tr>
    <td align="center">Windows 11 style</td>
    <td align="center">GNOME style</td>
  </tr>
</table>

<sub>Screenshots taken on macOS, which is why every style shows macOS window buttons. Films are Blender open movies © Blender Foundation, <a href="https://www.blender.org">blender.org</a>: Big Buck Bunny, Sintel, and Tears of Steel (<a href="https://creativecommons.org/licenses/by/3.0/">CC BY 3.0</a>), Elephants Dream (<a href="https://creativecommons.org/licenses/by/2.5/">CC BY 2.5</a>), and Cosmos Laundromat and Spring (<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>).</sub>

## Install on macOS

Each [release](https://github.com/MohtashamMurshid/flick/releases) has `Flick-macOS-arm64.dmg` for Macs with Apple silicon. It carries its own libmpv, so nothing else needs installing. The [changelog](CHANGELOG.md) lists what changed in each version.

Flick is not notarized by Apple, so macOS blocks it the first time it opens. Choose one way in:

- **Download the [DMG](https://github.com/MohtashamMurshid/flick/releases/latest/download/Flick-macOS-arm64.dmg)** and drag Flick to Applications. Open it, and click **Done** when macOS warns you. Then open **System Settings → Privacy & Security**, click **Open Anyway** next to the message about Flick, and confirm. You do this once per version.
- **Or install from Terminal.** The script checks the download against its published SHA-256 checksum and installs Flick without the warning:

  ```sh
  curl -fsSL https://flick.mohtasham.dev/install.sh | bash
  ```

  That address forwards to [`scripts/install-macos.sh`](scripts/install-macos.sh); read it before you run it. Set `FLICK_VERSION=0.1.0` to install a particular release.

[Distributing without a Developer ID](docs/PACKAGING.md#distributing-without-a-developer-id) explains why the warning appears and what each route does.

## Getting started

1. Install [Rust through rustup](https://rust-lang.org/tools/install/). It picks up the repository's pinned toolchain (1.99.0) automatically.
2. Install your platform's desktop build prerequisites, listed in [Validation](docs/VALIDATION.md#native-build-prerequisites).
3. Install libmpv:
   - **Ubuntu 24.04:** `sudo apt-get install libmpv2`
   - **macOS:** `brew install mpv`. Building also needs full Xcode for GPUI's Metal shaders.
   - **Windows:** an mpv shared-library build that matches your architecture. Put its DLL and dependencies beside `flick.exe`, or set `FLICK_MPV_LIBRARY` to the DLL's full path.
4. Clone and run:

   ```sh
   git clone https://github.com/MohtashamMurshid/flick.git
   cd flick
   cargo run --locked --package flick
   ```

   To open a file directly: `cargo run --locked --package flick -- "/path/to/video.mp4"`.

If `cargo` isn't found right after installing Rust, open a new terminal or run `. "$HOME/.cargo/env"` first.

Optional extras:

- **[yt-dlp](https://github.com/yt-dlp/yt-dlp#installation)** to download from video pages. Keep it up to date; distribution packages are often too old.
- **FFmpeg** so yt-dlp can merge the best video and audio streams.
- **A free [OpenSubtitles](https://www.opensubtitles.com) API key** to search for subtitles, entered in Settings.

The [user guide](docs/USER_GUIDE.md) covers every screen, the full keyboard shortcut list, and the environment variables Flick reads.

## Keyboard shortcuts

<details>
<summary>Player and library shortcuts</summary>

| Key | Action |
| --- | --- |
| Space | Play or pause |
| Left / Right | Seek backward or forward 10 seconds |
| Up / Down | Raise or lower volume |
| M | Mute or unmute |
| F | Toggle fullscreen |
| P | Picture in picture |
| , / . | Previous or next frame |
| J / K / L | Slower or back 10 seconds / pause at normal speed / play, then faster |
| 0–9 | Jump to 0–90% of the video |
| Page Up / Page Down | Previous or next chapter |
| B | Set the A–B loop start, then its end, then clear it |
| [ / ] | Move audio 50 ms earlier or later |
| Z / X | Move subtitles 100 ms earlier or later |
| - / = / Backspace | Slower, faster, normal speed |
| Shift+L | Repeat this video, or stop repeating |
| S / Shift+S / Shift+T | Save a screenshot, copy the frame, copy its text |
| I | Media information |
| Shift+N / Shift+P | Next or previous episode |
| Ctrl+K / Cmd+K | Open the command center |
| Ctrl+O / Cmd+O | Add videos in the library or open a video in the player |
| Ctrl+, / Cmd+, | Open Settings |
| ? | Show all shortcuts |

Player keys can be changed on the Keyboard Shortcuts page. The [user guide](docs/USER_GUIDE.md#keyboard-and-mouse) has the complete list.

</details>

## Platform status

CI lints and tests Flick on Linux, Windows, and macOS for each pull request and merge that changes the code; documentation and website changes skip it. Every release, and every change to the packaging, also builds the ad-hoc signed app and DMG and plays a test video with the bundled libmpv. Releases carry that DMG for Apple silicon; Intel Mac builds and Windows and Linux installers are still to come. [Releasing](docs/RELEASING.md) explains versions, changesets, and how a release is made. [Validation](docs/VALIDATION.md) separates passing tests, desktop builds, and real interactive playback for each platform.

To build a standalone macOS app that carries its own libmpv:

```sh
brew install mpv
scripts/package-macos.sh            # ad-hoc signed, in target/macos/
scripts/package-macos.sh --dry-run  # print the plan; works on any OS
```

See [Packaging for macOS](docs/PACKAGING.md) for signing, notarization, and licensing.

## Documentation

| Document | What's in it |
| --- | --- |
| [User guide](docs/USER_GUIDE.md) | Every screen, shortcut, and setting |
| [Transfers](docs/TRANSFERS.md) | How torrent transfers work, and the command-line transfer diagnostic |
| [Changelog](CHANGELOG.md) | What changed in each release |
| [Releasing](docs/RELEASING.md) | Versions, changesets, and how the release workflows publish a release |
| [Packaging for macOS](docs/PACKAGING.md) | Building, signing, and notarizing `Flick.app`, what it bundles, and distributing without a Developer ID |
| [Plan](docs/PLAN.md) | What's built and what's next |
| [IINA parity](docs/IINA_PARITY.md) | How Flick's player compares with IINA, and which gaps to close next |
| [Playback and sharing design](docs/SHARING_PLAN.md) | Design and acceptance criteria for playback and sharing |
| [Remote library polish](docs/REMOTE_POLISH_PLAN.md) | Discovery and pairing codes, automatic quality, Continue Watching across machines, kept copies, wake, audio tracks, queueing |
| [Download to another machine](docs/REMOTE_DOWNLOADS_PLAN.md) | Design for starting downloads and shares on a paired machine, and first-launch onboarding, and its delivery state |
| [Remote library over Tailscale](docs/REMOTE_PLAN.md) | Design for watching one Flick's library from another machine on a tailnet, and its delivery state |
| [Serving a Flick library](docs/REMOTE.md) | Running `flick-serve` on a Mac mini: build, pairing, accepting downloads, launchd, and the HTTP interface |
| [Headless proposal](docs/HEADLESS_PLAN.md) | A deferred proposal for a headless agent interface |
| [Validation](docs/VALIDATION.md) | Every check that has been run, by date and platform |
| [Website](apps/website/README.md) | The site at [flick.mohtasham.dev](https://flick.mohtasham.dev), and how to build and deploy it |

## Contributing

Issues and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains how to run the checks, the rules for transfer and download tests, and how the code is laid out.

## Responsible use

Like any BitTorrent client, Flick uploads pieces to other peers while a torrent downloads, and peers can see your IP address. Once a download completes, it keeps sharing only if you allowed that during setup; change it in Settings → Transfers. Download and share only content you have the right to.

## License

Flick is released under the [MIT License](LICENSE). Third-party code and assets are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [apps/desktop/assets/README.md](apps/desktop/assets/README.md).

The packaged macOS app bundles Homebrew's libmpv and FFmpeg, which are GPL-licensed. Distributing that app means meeting the GPL's terms; [Packaging for macOS](docs/PACKAGING.md#licenses-and-what-the-bundle-ships) explains what's resolved and what isn't.
