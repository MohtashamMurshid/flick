#!/usr/bin/env bash
# Fails unless knope.toml versions every workspace crate in Cargo.lock.
#
# Every member inherits [workspace.package]'s version, and Cargo.lock lists
# each member with it. knope only bumps the Cargo.lock entries named in
# knope.toml, so a crate missing there keeps the old version in Cargo.lock,
# and the release build's `cargo --locked` stops before compiling. That is
# how the first 0.1.3 release run failed.
set -euo pipefail
cd "$(dirname "$0")/.."

missing=0
for manifest in apps/desktop/Cargo.toml apps/serve/Cargo.toml crates/*/Cargo.toml; do
  name=$(awk '/^\[/ { in_package = ($0 == "[package]") } in_package && /^name *=/ { gsub(/^name *= *"|".*$/, ""); print; exit }' "$manifest")
  [ -n "$name" ] || { echo "::error file=$manifest::no package name"; missing=1; continue; }
  if ! grep -Eq "\{ *path *= *\"Cargo.lock\", *dependency *= *\"$name\" *\}" knope.toml; then
    echo "::error file=knope.toml::$name ($manifest) is not in versioned_files, so a release would leave its Cargo.lock entry at the old version"
    missing=1
  fi
done
[ "$missing" -eq 0 ] && echo "knope.toml versions every workspace crate."
exit "$missing"
