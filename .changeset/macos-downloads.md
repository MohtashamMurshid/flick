---
default: minor
---

# Prebuilt macOS download

Each release now has `Flick-macOS-arm64.dmg`, a self-contained app for Macs with Apple silicon that carries its own libmpv, and its SHA-256 checksum. The app is signed ad hoc and not notarized, so macOS blocks its first launch. Either allow it once in **System Settings → Privacy & Security → Open Anyway**, or install with `curl -fsSL https://flick.mohtasham.dev/install.sh | bash`, which checks the checksum and installs without the quarantine prompt. Intel Macs, Windows, and Linux still build from source.
