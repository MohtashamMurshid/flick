#!/bin/bash
# Installs the latest Flick release on a Mac with Apple silicon:
#
#   curl -fsSL https://flick.mohtasham.dev/install.sh | bash
#
# Flick's releases are signed ad hoc, not notarized, so macOS blocks the first
# launch of a DMG downloaded in a browser. Files that curl downloads carry no
# quarantine flag, so the copy this script installs opens without that prompt.
# The script checks the DMG against the release's SHA-256 checksum first.
#
# Environment:
#   FLICK_VERSION      Install this release, such as 0.2.0, instead of the latest.
#   FLICK_INSTALL_DIR  Install here instead of /Applications (or ~/Applications
#                      when /Applications is not writable).
#   FLICK_RELEASE_URL  Download from this base URL instead of GitHub (for tests).
set -euo pipefail

repo=MohtashamMurshid/flick
asset=Flick-macOS-arm64.dmg

say() { printf '%s\n' "$*"; }
die() { printf 'flick install: %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = Darwin ] || die "this installer is for macOS; see https://github.com/$repo#getting-started"
# Rosetta reports x86_64 to translated shells, so ask the hardware.
if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" != 1 ]; then
  die "release builds need a Mac with Apple silicon; on an Intel Mac, build from source: https://github.com/$repo#getting-started"
fi

if [ -n "${FLICK_RELEASE_URL:-}" ]; then
  base=$FLICK_RELEASE_URL
elif [ -n "${FLICK_VERSION:-}" ]; then
  base=https://github.com/$repo/releases/download/v${FLICK_VERSION#v}
else
  base=https://github.com/$repo/releases/latest/download
fi

if [ -n "${FLICK_INSTALL_DIR:-}" ]; then
  dest=$FLICK_INSTALL_DIR
elif [ -w /Applications ]; then
  dest=/Applications
else
  dest=$HOME/Applications
fi
mkdir -p "$dest" || die "cannot create $dest"
[ -w "$dest" ] || die "$dest is not writable; set FLICK_INSTALL_DIR to a folder you can write to"

work=$(mktemp -d "${TMPDIR:-/tmp}/flick-install.XXXXXX")
mount=$work/mount
cleanup() {
  if [ -d "$mount" ]; then hdiutil detach -quiet "$mount" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

say "Downloading $asset from $base"
curl -fL --progress-bar -o "$work/$asset" "$base/$asset" \
  || die "download failed; if no release exists yet, build from source: https://github.com/$repo#getting-started"
curl -fsSL -o "$work/$asset.sha256" "$base/$asset.sha256" || die "could not download the checksum file"
(cd "$work" && shasum -a 256 -c "$asset.sha256" >/dev/null) || die "the DMG does not match its published SHA-256 checksum"
say "Checksum OK"

mkdir "$mount"
hdiutil attach -nobrowse -readonly -quiet -mountpoint "$mount" "$work/$asset" || die "could not open the DMG"
[ -d "$mount/Flick.app" ] || die "the DMG holds no Flick.app"
codesign --verify --deep --strict "$mount/Flick.app" || die "Flick.app's signature does not verify"

if pgrep -xq flick; then
  say "Flick is running. Quit it to finish installing."
  while pgrep -xq flick; do sleep 1; done
fi

target=$dest/Flick.app
if [ -e "$target" ]; then
  old=$HOME/.Trash/Flick-$(date +%Y%m%d-%H%M%S).app
  mv "$target" "$old" || die "could not move the old $target aside"
  say "Moved the previous version to the Trash"
fi
ditto "$mount/Flick.app" "$target" || die "could not copy Flick.app to $dest"
hdiutil detach -quiet "$mount" && rmdir "$mount"

version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$target/Contents/Info.plist" 2>/dev/null || echo unknown)
say "Installed Flick $version in $target"
say "Open it from Launchpad or with: open -a \"$target\""
