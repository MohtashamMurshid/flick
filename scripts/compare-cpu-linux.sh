#!/usr/bin/env bash
# Measures how much CPU Flick and VLC use to play the same video on a
# headless Wayland desktop (sway), one player at a time, silently, each
# tiled to fill the same output:
#   - Flick presenting through EGL on a Wayland subsurface
#   - Flick drawing in software
#   - VLC with its OpenGL output on Wayland
# Each player warms up, then its process CPU time and sway's are read from
# /proc over the measured seconds. On a CI runner OpenGL and Vulkan are
# Mesa's llvmpipe and lavapipe and there is no VAAPI device, so both players
# decode on the CPU and "GPU" work runs on the CPU too: the numbers compare
# total work under the same conditions, not power on real hardware. Writes a
# table to the console, to the output directory, and to the job summary.
#
# Usage: scripts/compare-cpu-linux.sh FLICK VIDEO OUTPUT_DIR [SECONDS]
set -euo pipefail

flick=$1
video=$(realpath "$2")
out=$3
seconds=${4:-20}
warm_up=6
mkdir -p "$out"
out=$(realpath "$out")
ticks=$(getconf CLK_TCK)

runtime=$(mktemp -d)
chmod 700 "$runtime"
export XDG_RUNTIME_DIR="$runtime"
printf '%s\n' 'default_border none' 'xwayland disable' 'output * bg #ff00ff solid_color' \
  > "$runtime/sway.conf"
WLR_BACKENDS=headless WLR_RENDERER=pixman \
  sway --config "$runtime/sway.conf" > "$out/sway.log" 2>&1 &
sway=$!
cleanup() {
  kill "$sway" 2> /dev/null || true
  rm -rf "$runtime"
}
trap cleanup EXIT
socket=''
for _ in $(seq 100); do
  socket=$(find "$runtime" -maxdepth 1 -type s -name 'wayland-*' -printf '%f\n' -quit)
  [ -n "$socket" ] && break
  sleep 0.1
done
if [ -z "$socket" ]; then
  cat "$out/sway.log"
  echo '::warning::sway did not start; skipped the CPU comparison'
  exit 0
fi
export WAYLAND_DISPLAY="$socket"

# User plus system CPU time of a process, in clock ticks.
cpu_ticks() {
  awk '{ print $14 + $15 }' "/proc/$1/stat" 2> /dev/null || echo 0
}

rows=()
# The display server whose CPU is read beside each player's, and how the
# screen is captured: sway and grim first, then Xvfb and ImageMagick.
server=$sway
capture() { grim "$1" 2> /dev/null || true; }
place() { :; }
# measure NAME READY_FILE READY_TEXT -- COMMAND...
measure() {
  local name=$1 ready_file=$2 ready_text=$3
  shift 4
  "$@" > "$out/${name// /-}.stderr.log" 2>&1 &
  local pid=$!
  if [ -n "$ready_text" ]; then
    for _ in $(seq 80); do
      grep -q "$ready_text" "$ready_file" 2> /dev/null && break
      kill -0 "$pid" 2> /dev/null || break
      sleep 0.5
    done
  fi
  place "$pid"
  sleep "$warm_up"
  if ! kill -0 "$pid" 2> /dev/null; then
    echo "::warning::$name exited before it was measured"
    tail -n 30 "$out/${name// /-}.stderr.log" || true
    rows+=("| $name | exited | | |")
    return
  fi
  local player_before sway_before start player_after sway_after end
  player_before=$(cpu_ticks "$pid")
  sway_before=$(cpu_ticks "$server")
  start=$(date +%s.%N)
  sleep "$seconds"
  player_after=$(cpu_ticks "$pid")
  sway_after=$(cpu_ticks "$server")
  end=$(date +%s.%N)
  local rss
  rss=$(awk '/VmRSS/ { printf "%d", $2 / 1024 }' "/proc/$pid/status" 2> /dev/null || echo '?')
  capture "$out/${name// /-}.png"
  kill "$pid" 2> /dev/null || true
  wait "$pid" 2> /dev/null || true
  sleep 2
  local cpu sway_cpu
  # A player that never opened a video output only decoded: its figures
  # would compare nothing, so say so instead.
  if grep -q 'video output creation failed' "$out/${name// /-}.stderr.log" 2> /dev/null; then
    echo "::warning::$name showed no picture; see its stderr log"
    rows+=("| $name | no picture: it could not open a video output here | | |")
    return
  fi
  cpu=$(awk -v a="$player_before" -v b="$player_after" -v s="$start" -v e="$end" -v t="$ticks" \
    'BEGIN { printf "%.1f", 100 * (b - a) / t / (e - s) }')
  sway_cpu=$(awk -v a="$sway_before" -v b="$sway_after" -v s="$start" -v e="$end" -v t="$ticks" \
    'BEGIN { printf "%.1f", 100 * (b - a) / t / (e - s) }')
  rows+=("| $name | $cpu% | $sway_cpu% | $rss MB |")
}

flick_profile() {
  local dir
  dir=$(mktemp -d)
  printf '%s\n' '{"remote":{"setup_done":true},"transfers":{"seed_completed":true},"appearance":{"language":"en"}}' \
    > "$dir/settings.json"
  echo "$dir"
}

gpu=$(flick_profile)
measure 'Flick, Wayland subsurface' "$gpu/data/logs/flick.log" 'First video presentation submitted' -- \
  env -u DISPLAY LIBGL_ALWAYS_SOFTWARE=1 FLICK_SETTINGS_PATH="$gpu/settings.json" FLICK_DATA_DIR="$gpu/data" \
  FLICK_DOWNLOAD_DIR="$gpu/downloads" FLICK_LOCAL_TRANSFERS=1 FLICK_AUDIO=null \
  "$flick" --new-instance --repeat "$video"
if ! grep -q 'Presenting video on the GPU, on a Wayland subsurface' "$gpu/data/logs/flick.log" 2> /dev/null; then
  echo '::warning::Flick did not present on a Wayland subsurface in the CPU comparison'
fi
cp "$gpu/data/logs/flick.log" "$out/flick-gpu.log" 2> /dev/null || true

software=$(flick_profile)
measure 'Flick, software' "$software/data/logs/flick.log" 'First video presentation submitted' -- \
  env -u DISPLAY FLICK_PRESENTATION=software FLICK_SETTINGS_PATH="$software/settings.json" \
  FLICK_DATA_DIR="$software/data" FLICK_DOWNLOAD_DIR="$software/downloads" FLICK_LOCAL_TRANSFERS=1 \
  FLICK_AUDIO=null "$flick" --new-instance --repeat "$video"

# VLC 3.0 opens Wayland windows only through the old xdg-shell v6 protocol,
# which current sway no longer offers, and Xwayland is off here, so it may
# show no picture; the row says so when it does.
vlc_version=$(cvlc --version 2> /dev/null | head -n 1 | awk '{ print $3 }')
measure "VLC ${vlc_version:-?}, OpenGL on Wayland" '' '' -- \
  env -u DISPLAY LIBGL_ALWAYS_SOFTWARE=1 cvlc --aout=adummy --loop --no-video-title-show \
  --no-snapshot-preview "$video"

rm -rf "$gpu" "$software"
wayland_rows=("${rows[@]}")
rows=()

# X11, under Xvfb with no window manager: Flick's textures shared with
# GPUI, and VLC's own X11 output, which VLC 3.0 still opens. Each window is
# placed at 0,0 and sized to the 1280 x 720 screen, so both draw the same.
x11_rows=()
if command -v Xvfb > /dev/null && command -v xdotool > /dev/null; then
  Xvfb :98 -screen 0 1280x720x24 -nolisten tcp > "$out/xvfb.log" 2>&1 &
  xvfb=$!
  for _ in $(seq 50); do
    [ -e /tmp/.X11-unix/X98 ] && break
    sleep 0.1
  done
  server=$xvfb
  capture() { DISPLAY=:98 import -window root "$1" 2> /dev/null || true; }
  place() {
    local window=''
    for _ in $(seq 40); do
      # xdotool exits 1 until the window exists, which pipefail would turn
      # into the end of the script.
      window=$({ DISPLAY=:98 xdotool search --onlyvisible --pid "$1" 2> /dev/null || true; } | head -n 1)
      [ -n "$window" ] && break
      sleep 0.25
    done
    if [ -n "$window" ]; then
      DISPLAY=:98 xdotool windowmove "$window" 0 0 windowsize "$window" 1280 720 || true
    fi
    # The pointer rests in a corner, so Flick's controls hide.
    DISPLAY=:98 xdotool mousemove 1279 719 || true
  }
  x11=$(flick_profile)
  measure 'Flick, X11 shared textures' "$x11/data/logs/flick.log" 'First video presentation submitted' -- \
    env -u WAYLAND_DISPLAY DISPLAY=:98 LIBGL_ALWAYS_SOFTWARE=1 FLICK_SETTINGS_PATH="$x11/settings.json" \
    FLICK_DATA_DIR="$x11/data" FLICK_DOWNLOAD_DIR="$x11/downloads" FLICK_LOCAL_TRANSFERS=1 FLICK_AUDIO=null \
    "$flick" --new-instance --repeat "$video"
  if ! grep -q 'Presenting video through a shared GPU texture on X11' "$x11/data/logs/flick.log" 2> /dev/null; then
    echo '::warning::Flick did not present through shared textures on X11 in the CPU comparison'
  fi
  cp "$x11/data/logs/flick.log" "$out/flick-x11.log" 2> /dev/null || true
  measure "VLC ${vlc_version:-?}, X11" '' '' -- \
    env -u WAYLAND_DISPLAY DISPLAY=:98 LIBGL_ALWAYS_SOFTWARE=1 cvlc --aout=adummy --loop --no-video-title-show \
    --no-snapshot-preview "$video"
  kill "$xvfb" 2> /dev/null || true
  rm -rf "$x11"
  x11_rows=("${rows[@]}")
fi

{
  echo "### CPU while playing $(basename "$video") on Wayland (sway, ${seconds} s after ${warm_up} s warm-up, % of one core, Mesa software rendering)"
  echo
  echo '| Player | Process CPU | sway | Resident memory |'
  echo '| --- | --- | --- | --- |'
  printf '%s\n' "${wayland_rows[@]}"
  if [ "${#x11_rows[@]}" -gt 0 ]; then
    echo
    echo "### CPU while playing $(basename "$video") on X11 (Xvfb, 1280 x 720 windows, ${seconds} s after ${warm_up} s warm-up, % of one core, Mesa software rendering)"
    echo
    echo '| Player | Process CPU | Xvfb | Resident memory |'
    echo '| --- | --- | --- | --- |'
    printf '%s\n' "${x11_rows[@]}"
  fi
} | tee "$out/cpu.md"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  { cat "$out/cpu.md"; echo; } >> "$GITHUB_STEP_SUMMARY"
fi
