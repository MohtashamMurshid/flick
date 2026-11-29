# Contributing to Flick

Bug reports, fixes, and features are welcome. Open an issue first for anything large, so we can agree on the approach before you spend time on it.

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).

## Set up

Follow [Getting started](README.md#getting-started) to install Rust, the platform's build prerequisites, and libmpv. The repository pins Rust 1.99.0 in `rust-toolchain.toml`; rustup selects it automatically. Building on macOS needs full Xcode for GPUI's Metal shaders. [Validation](docs/VALIDATION.md#native-build-prerequisites) lists the native build prerequisites for each platform.

## Ground rules

- **Keep playback and torrent transfers separate.** Transfers, link downloads, and the remote-library server live in `crates/`, which never depend on GPUI or libmpv. CI builds and tests them and `flick-serve` without the desktop app (`--workspace --exclude flick`), and checks that no desktop dependency leaks into them.
- **Transfer tests use generated local fixtures and explicit local peers**, never public trackers or DHT.
- **Link-download tests use a generated stand-in for yt-dlp and loopback servers**, never the Internet.
- **Remote-library server tests bind loopback and use generated fixtures** (`crates/flick-remote/tests/remote_hls.rs`, and `apps/serve/tests/remote_server.rs`, `remote_pairing.rs`, and `remote_transfers.rs`, which also start the `flick-serve` binary), never Tailscale. Discovery tests parse a generated `tailscale status --json` and pair against a loopback server, and the Wake-on-LAN test sends its packet to a loopback listener, never the LAN. Downloads started through the server use a loopback seed as an explicit peer, with `--local-transfers` for `flick-serve`. Check the real Tailscale address by hand and record it, as described in [Serving a Flick library](docs/REMOTE.md).
- **Add a changeset** for any change a user would notice: run `knope document-change`, or write `.changeset/<name>.md` by hand. It sets the next version and becomes the changelog entry. Don't edit the version in `Cargo.toml` or `CHANGELOG.md` yourself. [Releasing](docs/RELEASING.md) explains the format.
- **UI motion and states follow the project skills** in `.claude/skills/`:
  - `gpui-motion`: when and how to animate in GPUI
  - `gpui-states`: loading, empty, error, opening, and closing states
  - `flick-break-ui`: worst-case data
  - `flick-ui-check`: running the app and capturing it
  - `gpui-review-motion`: the review bar

  Agents other than Claude Code can read them as plain Markdown.
- **Record what you actually ran** in [docs/VALIDATION.md](docs/VALIDATION.md). Keep three things distinct: a passing backend test, a desktop build, and actual interactive playback. CI configuration on its own is not evidence that something works.

## Checks

Run these before opening a pull request. CI runs them on Linux, Windows, and macOS.

```sh
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
```

On a Mac without full Xcode, the desktop target cannot build its Metal shaders. The dev-only `runtime-shaders` feature compiles them at run time instead, so the desktop code can still be type-checked and unit-tested. It is not a shipping build, and passing it says nothing about playback:

```sh
cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings
cargo test --locked --features runtime-shaders --all-targets
```

Transfers and the remote-library server without the desktop, as CI runs them:

```sh
cargo clippy --locked --workspace --exclude flick --all-targets -- -D warnings
cargo test --locked --workspace --exclude flick --all-targets
```

### Real playback

Generate a synthetic clip with FFmpeg and exercise the real playback boundary:

```sh
bash scripts/make-test-video.sh /tmp/flick-test.mp4 --with-subtitles
FLICK_AUDIO=null cargo run --locked --package flick -- --smoke-test /tmp/flick-test.mp4
FLICK_AUDIO=null FLICK_TEST_VIDEO=/tmp/flick-test.mp4 \
  cargo test --locked --package flick playback::tests::real_playback -- --ignored --nocapture
```

`FLICK_AUDIO=null` is for automated tests without an audio device; omit it for normal audible playback. The CLI smoke test does not open a desktop window. Its first-frame timing describes a software presentation submission, not a measured display scanout time.

### Link downloads

Try link downloads without the desktop. `get` prints one JSON update per line, and Ctrl+C cancels:

```sh
cargo run --locked --bin flick-fetch -- tools
cargo run --locked --bin flick-fetch -- archive Nabisco_2
cargo run --locked --bin flick-fetch -- get "https://archive.org/details/Nabisco_2" --dest /tmp/flick-links
```

An opt-in test drives the installed yt-dlp against a loopback server only:

```sh
cargo test --locked --package flick-fetch --lib installed_ytdlp -- --ignored
```

### Torrent transfers

`flick-transfer` exercises the native transfer backend without GPUI or libmpv. See [the transfer diagnostic](docs/TRANSFERS.md).

### Benchmark

Run a sustained release benchmark with a generated local 4K/30 fps fixture (FFmpeg with libx264 required):

```sh
FLICK_AUDIO=null bash scripts/benchmark.sh                 # 300 seconds at 3840x2160
FLICK_AUDIO=null bash scripts/benchmark.sh 60 --size 1920x1080
FLICK_AUDIO=null FLICK_HWDEC=no cargo run --locked --release --bin flick -- \
  --benchmark /path/to/local-video.mp4 --seconds 300 --size 3840x2160 --interval-ms 16
```

The script removes its temporary 12-second H.264 clip on exit. Stdout is one JSON report; diagnostics go to stderr. The CLI loops the file through the real software renderer without a GPUI window. It reports CPU, RSS, mpv drop counters, source and decoder metadata, and render-call percentiles after the first frame. Frame counts describe software submissions; GPUI upload, display timing, and audible playback are outside this measurement. See the [performance gate](docs/VALIDATION.md#performance-gate) for units, counter limitations, and recorded results.

## Pinned dependencies

GPUI 0.2.2 is pinned. Its transitive `xattr` dependency still uses the `ENOATTR` alias removed in libc 0.2.190, so Flick temporarily pins libc 0.2.189. Revisit this pin when updating GPUI.

## Code layout

```
apps/desktop/       the desktop app (package `flick`): GPUI interface, playback, settings
apps/serve/         flick-serve, the headless library server, and its end-to-end tests
apps/website/       the site at flick.mohtasham.dev
crates/flick-core/  what a video is: video files, show and episode names, display sizes
crates/flick-fetch/ link downloads (yt-dlp, HTTPS, Internet Archive) and OpenSubtitles
crates/flick-tags/  embedded media tags, audio properties, and album grouping
crates/flick-torrent/ torrent transfers and search, and the flick-transfer diagnostic
crates/flick-remote/ the remote-library protocol, server, HLS, transcoding, and pairing
packages/brand/     logos, the app icon, and fonts shared by the app and the website
```

The crates depend downward only: `flick-remote` uses `flick-fetch`, `flick-torrent`, and `flick-core`; `flick-fetch` uses `flick-core`. None of them uses GPUI or libmpv.

The desktop app, `apps/desktop/src/`:

- `ui.rs`: GPUI window, video image lifecycle, controls, menus, and input.
- `playback.rs`: dynamically loaded libmpv boundary and software presentation.
- `motion.rs`: shared easing curves, durations, reversible fades, and paint-only slides (see `.claude/skills/gpui-motion`).
- `library_ui.rs`: library, history, search results, torrent selection, and Downloads views.
- `palette_ui.rs`: the ⌘K / Ctrl+K command center.
- `store.rs`: local preferences, recent files, and resume positions.
- `model.rs`: time and seek helpers.
- `smoke.rs`: real media playback check without a desktop window.
- `services.rs`: desktop background worker and transfer events.
- `fetch_ui.rs`: Link Downloads on the Downloads page and the Internet Archive file chooser.
- `input.rs`: text fields with Unicode/IME and clipboard support, including selectable read-only values.
- `shortcuts.rs`: rebindable player shortcuts.
- `thumbnails.rs`: poster frames, media details, and timeline previews from background players.
- `theme.rs`: interface styles, WCAG contrast adjustment, and appearance settings.
- `updates.rs`: the check for a newer release behind the library's update notice.
- `remote_client.rs`, `source.rs`, `store/remote.rs`: the desktop side of remote libraries: paired servers, listings, Save to destinations, other machines' transfers, and what the player loads.
- `remote_library_ui.rs`: remote library sections, Save to and Seed from, and Downloads sections for other machines.
- `remote_serve.rs`: the in-app server behind "Share my library on Tailscale", its pairing codes and "Keep this Mac awake while sharing", and its answers to other Flicks' download commands through `services.rs`.
- `remote_discovery.rs`, `remote_keep.rs`, `remote_quality.rs`, `notify.rs`: finding Flicks, pairing by code, and Wake; Keep on this Mac; automatic quality; and system notifications. None of them uses GPUI.
- `onboarding_ui.rs`: the four first-launch setup screens.

The shared crates:

- `crates/flick-torrent/src/lib.rs`: native transfer adapter, metadata, sharing, selected-file downloads, verification, and session persistence. `catalog.rs`: independent native discovery providers with progressive results. `bin/flick-transfer.rs`: the transfer diagnostic.
- `crates/flick-fetch/src/lib.rs`: link downloads, separate from the torrent session: yt-dlp processes, HTTPS files, and Internet Archive file lists. `subtitles.rs`: OpenSubtitles search and download. `bin/flick-fetch.rs`: the link-download diagnostic.
- `crates/flick-remote/src/`: the remote-library protocol and server. `transfers.rs` holds the command routes for downloads and shares on the server and the headless backend behind them.
- `crates/flick-core/src/`: `library.rs` (video files, folders, show and episode names), `playlist.rs` (playlist and CUE files), and `presentation.rs` (physical display sizing without fixed resolution limits).
- `crates/flick-tags/src/`: `lib.rs` reads audio properties and embedded tags with Lofty and replaces files after a successful tag edit. `library.rs` groups tagged files into albums.
- `apps/serve/src/main.rs`: the headless server, `flick-serve`.

The [implementation plan](docs/PLAN.md) tracks what is built and what is planned.
