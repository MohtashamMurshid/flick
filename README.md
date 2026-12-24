<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="packages/brand/flick-horizontal-reversed.svg">
    <img alt="Flick" src="packages/brand/flick-horizontal-color.svg" width="260">
  </picture>
</p>

<p align="center">A video player for your library, torrents, and links.</p>

<p align="center">
  <a href="https://flick.mohtasham.dev">Website</a> ·
  <a href="https://github.com/MohtashamMurshid/flick/releases/latest">Download for Mac</a> ·
  <a href="docs/USER_GUIDE.md">User guide</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <img alt="Flick's library in the macOS style, dark mode, with the desktop showing through the translucent sidebar" src="docs/screenshots/release/mac-dark-home.png" width="900">
</p>

## What it does

- **Library.** Continue Watching, shows grouped by episode, history, and your place in every video.
- **Torrents.** Watch while it downloads, pick files, limit bandwidth, share a folder as a magnet link.
- **Links.** Save videos from YouTube, X, and other sites with [yt-dlp](https://github.com/yt-dlp/yt-dlp), or any direct link.
- **Player.** Everything [mpv](https://mpv.io) plays, drawn on the GPU: subtitles, chapters, speed, A–B loops, video and audio effects, 360° video, network streams, recording, bookmarks, Convert / Save, discs, and picture in picture. [How it compares with VLC](docs/VLC_PARITY.md) and [with IINA](docs/IINA_PARITY.md).
- **Network.** Media servers, shared folders, internet radio, podcasts, Chromecast and DLNA TVs, and a phone remote that VLC remote apps can use too.
- **Other machines.** Share a library over Tailscale, then watch it or start downloads on it from another Mac.
- **Looks native.** macOS, Windows 11, and GNOME styles, plus Cloudflare, Vercel, Linear, and PostHog themes, in light and dark.

Built in Rust with [GPUI](https://crates.io/crates/gpui) and libmpv. Flick is early: [Validation](docs/VALIDATION.md) records what has been tested where.

## Install

On a Mac:

```sh
curl -fsSL https://flick.mohtasham.dev/install.sh | bash
```

Or download the DMG for [Apple silicon](https://github.com/MohtashamMurshid/flick/releases/latest/download/Flick-macOS-arm64.dmg) or [Intel](https://github.com/MohtashamMurshid/flick/releases/latest/download/Flick-macOS-x86_64.dmg). Flick isn't notarized, so the first launch needs **System Settings → Privacy & Security → Open Anyway**. The script skips that and checks the download's checksum; [read it](scripts/install-macos.sh) first. [Why it isn't notarized](docs/PACKAGING.md#distributing-without-a-developer-id).

On Windows, extract the [zip](https://github.com/MohtashamMurshid/flick/releases/latest/download/Flick-Windows-x86_64.zip) and run `flick.exe`. The zip includes libmpv. On Debian or Ubuntu, install the [.deb](https://github.com/MohtashamMurshid/flick/releases/latest/download/Flick-Linux-amd64.deb) (`sudo apt install ./Flick-Linux-amd64.deb`). Other Linux distributions can use the [tarball](https://github.com/MohtashamMurshid/flick/releases/latest/download/Flick-Linux-x86_64.tar.gz) with their system's libmpv.

On Fedora Workstation 44 or newer (x86_64), download `Flick-Linux-x86_64.rpm` from the [latest release](https://github.com/MohtashamMurshid/flick/releases/latest) when available and install it with DNF.

```sh
sudo dnf install ./Flick-Linux-x86_64.rpm
```

DNF installs the required libraries from Fedora's repositories. Open Flick from the application menu or run `flick`.

See [Validation](docs/VALIDATION.md) for playback checks on Windows, X11, and Wayland.

On Linux x86_64, download `Flick-x86_64.AppImage` from the [latest release](https://github.com/MohtashamMurshid/flick/releases/latest) when available. It is built on Ubuntu 24.04 and includes libmpv and FFmpeg.

```sh
chmod +x Flick-x86_64.AppImage
./Flick-x86_64.AppImage
```

If FUSE is unavailable, run `./Flick-x86_64.AppImage --appimage-extract-and-run`.

## Build from source

1. Install [Rust](https://rust-lang.org/tools/install/) and libmpv. Use `brew install mpv` (and full Xcode) on macOS, `sudo apt-get install libmpv2` on Ubuntu, `sudo dnf install mpv-libs` on Fedora, or an mpv DLL beside `flick.exe` on Windows. [Other prerequisites](docs/VALIDATION.md#native-build-prerequisites).
2. Run it:

   ```sh
   git clone https://github.com/MohtashamMurshid/flick.git
   cd flick
   cargo run --locked --package flick
   ```

Optional: yt-dlp and FFmpeg for downloads from video pages (Flick can install yt-dlp, and FFmpeg on Windows and Linux; the macOS app carries FFmpeg), and a free [OpenSubtitles](https://www.opensubtitles.com) key for subtitle search.

## Docs

[User guide and shortcuts](docs/USER_GUIDE.md) · [Serving a library](docs/REMOTE.md) · [Transfers](docs/TRANSFERS.md) · [Packaging for macOS](docs/PACKAGING.md) · [Releasing](docs/RELEASING.md) · [Contributing](CONTRIBUTING.md) · [Plan](docs/PLAN.md) · [Website](apps/website/README.md)

## License

[MIT](LICENSE). The packaged Mac app bundles libmpv and FFmpeg, which are GPL-licensed; [Packaging](docs/PACKAGING.md#licenses-and-what-the-bundle-ships) explains what that means. Other third-party code is listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Like any BitTorrent client, Flick uploads to other peers while it downloads, and they can see your IP address. Share only what you have the right to.

<sub>Screenshot films are Blender open movies © Blender Foundation, <a href="https://www.blender.org">blender.org</a>: Big Buck Bunny, Sintel, and Tears of Steel (<a href="https://creativecommons.org/licenses/by/3.0/">CC BY 3.0</a>), and Elephants Dream (<a href="https://creativecommons.org/licenses/by/2.5/">CC BY 2.5</a>).</sub>
