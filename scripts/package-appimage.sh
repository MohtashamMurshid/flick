#!/usr/bin/env bash
# Build the x86_64 AppImage and its source archive on Ubuntu 24.04.
# Usage: scripts/package-appimage.sh [output-dir]
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
output_dir=${1:-"$root/target/package-appimage"}
mkdir -p "$output_dir"
output_dir=$(cd "$output_dir" && pwd)
work=$(mktemp -d "${TMPDIR:-/var/tmp}/flick-appimage.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
export TMPDIR=$work APPIMAGE_EXTRACT_AND_RUN=1

cd "$root"
version=$(sed -n '/^version = "/{s/^version = "\(.*\)"/\1/p;q;}' Cargo.toml)
[ -n "$version" ] || { echo 'Could not read the version from Cargo.toml' >&2; exit 1; }
target_dir=${CARGO_TARGET_DIR:-target}
cargo build --locked --release --target-dir "$target_dir" -p flick

download() {
  local url=$1 digest=$2 destination=$3
  curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --retry 3 \
    "$url" -o "$destination"
  printf '%s  %s\n' "$digest" "$destination" | sha256sum --check --status
}

download https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage \
  c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d "$work/linuxdeploy"
download https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage \
  ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 "$work/appimagetool"
download https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 \
  2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d "$work/runtime-x86_64"
chmod +x "$work/linuxdeploy" "$work/appimagetool"

appdir=$work/Flick.AppDir
lib_dir=/usr/lib/x86_64-linux-gnu
desktop=packaging/linux/flick.desktop
desktop-file-validate "$desktop"
# libmpv and the disc libraries are opened at runtime. JACK and FriBidi are
# linked by the media stack. Use the host loaders for host graphics drivers.
"$work/linuxdeploy" --appdir "$appdir" --executable "$target_dir/release/flick" \
  --executable /usr/bin/ffmpeg --executable /usr/bin/ffprobe \
  --library "$lib_dir/libmpv.so.2" --library "$lib_dir/libdvdnav.so.4" \
  --library "$lib_dir/libbluray.so.2" --library "$lib_dir/libjack.so.0" \
  --library "$lib_dir/libfribidi.so.0" --desktop-file "$desktop" \
  --exclude-library 'libvulkan.so.*' --exclude-library 'libva*.so.*' \
  --exclude-library 'libvdpau.so.*' \
  --icon-file packages/brand/flick-app-icon.svg --icon-filename flick \
  --custom-apprun packaging/linux/AppRun

doc_dir=$appdir/usr/share/doc/flick
install -Dm644 LICENSE "$doc_dir/LICENSE"
install -m644 THIRD_PARTY_NOTICES.md packages/brand/fonts/*OFL.txt "$doc_dir/"
install -m644 apps/desktop/assets/icons/LICENSE "$doc_dir/Hugeicons-LICENSE"
install -m644 apps/desktop/assets/icons/lucide/LICENSE "$doc_dir/Lucide-LICENSE"
install -m644 apps/desktop/assets/icons/phosphor/LICENSE "$doc_dir/Phosphor-LICENSE"
install -m644 apps/desktop/assets/icons/posthog/LICENSE "$doc_dir/PostHog-Icons-LICENSE"

# Preserve the exact source versions of the bundled Ubuntu binaries.
for file in "$appdir"/usr/lib/* "$appdir"/usr/bin/{ffmpeg,ffprobe}; do
  dpkg-query --search "*/${file##*/}" | sed 's/: .*//'
done | sort -u > "$work/packages"
manifest=$doc_dir/ubuntu-libraries.tsv
while IFS= read -r package; do
  dpkg-query -W -f '${binary:Package}\t${Version}\t${source:Package}\t${source:Version}\n' "$package"
done < "$work/packages" > "$manifest"

sources_dir=$work/sources
mkdir -p "$sources_dir/ubuntu" "$sources_dir/runtime"
install -m644 "$manifest" "$sources_dir/ubuntu-libraries.tsv"
mapfile -t packages < <(awk -F '\t' '{print $3 "=" $4}' "$manifest" | sort -u)
(cd "$sources_dir/ubuntu" && apt-get source --download-only --only-source "${packages[@]}")

download https://codeload.github.com/AppImage/type2-runtime/tar.gz/dd6cebedcbddde9c82f89b011e8e1d40b6e43868 \
  f5fec23be76e50e2445ed2d018bac49b367490fc483c62c4637e99ec705d27ba "$sources_dir/runtime/type2-runtime-20251108.tar.gz"
# Inputs and checksums from the runtime's pinned install-dependencies.sh.
download https://github.com/libfuse/libfuse/releases/download/fuse-3.15.0/fuse-3.15.0.tar.xz \
  70589cfd5e1cff7ccd6ac91c86c01be340b227285c5e200baa284e401eea2ca0 "$sources_dir/runtime/fuse-3.15.0.tar.xz"
download https://github.com/vasi/squashfuse/archive/0.5.2.tar.gz \
  db0238c5981dabbd80ee09ae15387f390091668ca060a7bc38047912491443d3 "$sources_dir/runtime/squashfuse-0.5.2.tar.gz"
tar --wildcards -xOf "$sources_dir/runtime/type2-runtime-20251108.tar.gz" '*/LICENSE' \
  > "$doc_dir/AppImage-runtime-LICENSE"

image=Flick-x86_64.AppImage
ARCH=x86_64 VERSION="$version" "$work/appimagetool" --no-appstream \
  --runtime-file "$work/runtime-x86_64" "$appdir" "$work/$image"
tar -C "$sources_dir" -cf "$work/$image.sources.tar" .
(cd "$work" && sha256sum "$image" "$image.sources.tar" > "$image.sha256")
mv "$work/$image" "$work/$image.sources.tar" "$work/$image.sha256" "$output_dir/"
