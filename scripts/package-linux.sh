#!/usr/bin/env bash
# Builds Flick for Linux and packs it two ways:
#   Flick-VERSION-linux-x86_64.tar.gz  flick, its desktop entry, icon, license
#   flick_VERSION_amd64.deb            the same, installed under /usr
# Both use the system's libmpv (Debian and Ubuntu: libmpv2), as mpv does.
#
# Usage: scripts/package-linux.sh [--output-dir DIR] [--smoke-video FILE]
# With --smoke-video, the packed flick plays the video headless.
set -euo pipefail

output_dir=target/package-linux
smoke_video=''
while [ $# -gt 0 ]; do
  case "$1" in
    --output-dir) output_dir=$2; shift ;;
    --smoke-video) smoke_video=$2; shift ;;
    *) printf 'Unknown option: %s\n' "$1" >&2; exit 2 ;;
  esac
  shift
done

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "$version" ] || { echo 'Could not read the version from Cargo.toml' >&2; exit 1; }

mkdir -p "$output_dir"
output_dir=$(cd "$output_dir" && pwd)
work=$output_dir/work
rm -rf "$work"
mkdir -p "$work"

cargo build --locked --release -p flick

# The portable tarball.
stage=$work/Flick
mkdir -p "$stage"
install -m 755 target/release/flick "$stage/flick"
install -m 644 packages/brand/flick-app-icon.svg "$stage/flick.svg"
install -m 644 LICENSE "$stage/LICENSE"
install -m 644 packaging/linux/flick.desktop "$stage/flick.desktop"
install -m 644 packaging/linux/flick.xml "$stage/flick.xml"
cat > "$stage/README" <<EOF
Flick $version for Linux (x86_64)

Flick plays through the system's libmpv. On Debian and Ubuntu:
  sudo apt install libmpv2 libdvdnav4 libbluray3   # or libbluray2 on older releases
For Blu-ray BD-J (Java) menus, also install libbluray-bdj, libbluray's Java
classes, which brings a Java runtime. Then run ./flick. To add it to the
application menu, copy flick.desktop to ~/.local/share/applications and
flick.svg to ~/.local/share/icons/hicolor/scalable/apps. Set Exec= in the
desktop file to the full path to this folder's flick followed by %U. To also
open CAF audio and .trp or .tp recordings from the file manager, run:
  mkdir -p ~/.local/share/mime/packages
  cp flick.xml ~/.local/share/mime/packages/flick.xml
  update-mime-database ~/.local/share/mime
EOF

if [ -n "$smoke_video" ]; then
  echo 'Playing the test video with the system libmpv'
  env -u FLICK_MPV_LIBRARY FLICK_AUDIO=null "$stage/flick" --smoke-test "$smoke_video"
fi

tarball=$output_dir/Flick-$version-linux-x86_64.tar.gz
tar -C "$work" -czf "$tarball" Flick
echo "Packed $tarball"

# The Debian package.
deb=$work/deb
mkdir -p "$deb/DEBIAN" "$deb/usr/bin" "$deb/usr/share/applications" "$deb/usr/share/doc/flick"
install -m 755 target/release/flick "$deb/usr/bin/flick"
install -m 644 packaging/linux/flick.desktop "$deb/usr/share/applications/flick.desktop"
install -Dm644 packaging/linux/flick.xml "$deb/usr/share/mime/packages/flick.xml"
install -Dm644 packages/brand/flick-app-icon.svg "$deb/usr/share/icons/hicolor/scalable/apps/flick.svg"
install -m 644 LICENSE "$deb/usr/share/doc/flick/copyright"
size=$(du -sk "$deb/usr" | cut -f1)
# What the binary links, as Debian packages; libmpv is loaded at run time.
linked=$(ldd target/release/flick | awk '/=> \//{print $3}' | xargs -r dpkg -S 2>/dev/null \
  | cut -d: -f1 | sort -u | paste -sd, - | sed 's/,/, /g')
# libdvdnav and libbluray are loaded at run time too: depend on the packages
# that provide them on this system, since their package names follow the
# library's soname and newer releases changed libbluray's.
provider() { dpkg -S "$1" 2>/dev/null | head -n 1 | cut -d: -f1; }
dvdnav=$(provider 'libdvdnav.so.*')
bluray=$(provider 'libbluray.so.*')
depends="libmpv2 | libmpv1, ${dvdnav:-libdvdnav4}, ${bluray:-libbluray3 | libbluray2}, hicolor-icon-theme${linked:+, $linked}"
# BD-J menus need libbluray's Java classes, which Debian and Ubuntu package
# with a Java runtime as libbluray-bdj.
cat > "$deb/DEBIAN/control" <<EOF
Package: flick
Version: $version
Section: video
Priority: optional
Architecture: amd64
Depends: $depends
Recommends: ffmpeg, libbluray-bdj
Installed-Size: $size
Maintainer: Flick <noreply@github.com>
Homepage: https://github.com/MohtashamMurshid/flick
Description: Media player and library for videos, music, streams, and torrents
 Flick plays local files, network streams, and torrents through libmpv,
 with a library, remote libraries, casting, and a phone remote.
EOF
deb_file=$output_dir/flick_${version}_amd64.deb
dpkg-deb --root-owner-group --build "$deb" "$deb_file" >/dev/null
echo "Packed $deb_file"
