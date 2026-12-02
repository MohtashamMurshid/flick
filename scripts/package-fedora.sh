#!/usr/bin/env bash
# Build Flick on Fedora and package it as an RPM.
# Usage: scripts/package-fedora.sh [output-dir]
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
output_dir=${1:-"$root/target/package-fedora"}
mkdir -p "$output_dir"
output_dir=$(cd "$output_dir" && pwd)
work=$(mktemp -d "${TMPDIR:-/var/tmp}/flick-rpm.XXXXXXXX")
trap 'rm -rf "$work"' EXIT

cd "$root"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "$version" ] || { echo 'Could not read the version from Cargo.toml' >&2; exit 1; }
target_dir=${CARGO_TARGET_DIR:-target}
cargo build --locked --release --target-dir "$target_dir" -p flick

rpmbuild -bb \
  --define "_topdir $work" \
  --define "_sourcedir $root" \
  --define "_rpmdir $output_dir" \
  --define '_rpmfilename %{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}.rpm' \
  --define "flick_version $version" \
  --define "flick_binary $(realpath "$target_dir/release/flick")" \
  packaging/linux/flick.spec
