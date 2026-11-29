# Changelog

Every release of Flick, newest first. Each section is written from the changesets merged since the release before it; [Releasing](docs/RELEASING.md) explains how.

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
