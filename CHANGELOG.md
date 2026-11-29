# Changelog

Every release of Flick, newest first. Each section is written from the changesets merged since the release before it; [Releasing](docs/RELEASING.md) explains how.

## 0.1.0 (2026-11-29)

### Features

#### Prebuilt macOS download

Each release now has `Flick-macOS-arm64.dmg`, a self-contained app for Macs with Apple silicon that carries its own libmpv, and its SHA-256 checksum. The app is signed ad hoc and not notarized, so macOS blocks its first launch. Either allow it once in **System Settings → Privacy & Security → Open Anyway**, or install with `curl -fsSL https://flick.mohtasham.dev/install.sh | bash`, which checks the checksum and installs without the quarantine prompt. Intel Macs, Windows, and Linux still build from source.

#### `--version` for every program

`flick`, `flick-serve`, `flick-transfer`, and `flick-fetch` print their version with `--version` or `-V`.
