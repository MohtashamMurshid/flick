#!/usr/bin/env bash
# Launch an AppImage on a headless Wayland output and wait for a video frame.
set -euo pipefail

appimage=$(realpath "$1")
video=$(realpath "$2")
work=$(mktemp -d "${TMPDIR:-/var/tmp}/flick-appimage-wayland.XXXXXXXX")
export TMPDIR=$work XDG_RUNTIME_DIR=$work WAYLAND_DISPLAY=flick-test
export FLICK_SETTINGS_PATH=$work/settings.json FLICK_DATA_DIR=$work/data
export FLICK_DOWNLOAD_DIR=$work/downloads FLICK_LOCAL_TRANSFERS=1
export FLICK_AUDIO=null LIBGL_ALWAYS_SOFTWARE=1 RUST_LOG=flick=info
unset DISPLAY APPIMAGE_EXTRACT_AND_RUN

app=''
compositor=''
trap '
  if [[ -n "$app" ]]; then
    kill "$app" 2>/dev/null || true
    wait "$app" 2>/dev/null || true
  fi
  if [[ -n "$compositor" ]]; then
    kill "$compositor" 2>/dev/null || true
    wait "$compositor" 2>/dev/null || true
  fi
  rm -rf -- "$work"
' EXIT

# Extract-and-run forks Flick. Launch AppRun directly so cleanup can wait for it.
if ! (cd "$work" && "$appimage" --appimage-extract) > "$work/extract.log" 2>&1; then
  cat "$work/extract.log"
  exit 1
fi

printf '%s\n' '{"remote":{"setup_done":true},"transfers":{"seed_completed":false}}' > "$FLICK_SETTINGS_PATH"
weston --backend=headless --fake-seat --renderer=pixman --socket="$WAYLAND_DISPLAY" \
  --idle-time=0 > "$work/desktop.log" 2>&1 &
compositor=$!

for _ in {1..40}; do
  [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] && break
  kill -0 "$compositor" 2>/dev/null || break
  sleep 0.25
done
if [[ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]]; then
  cat "$work/desktop.log"
  exit 1
fi

"$work/squashfs-root/AppRun" "$video" > "$work/flick.log" 2>&1 &
app=$!
for _ in {1..80}; do
  if grep -F 'First video presentation submitted' "$work/flick.log"; then exit 0; fi
  kill -0 "$app" 2>/dev/null || break
  sleep 0.25
done
cat "$work/flick.log"
exit 1
