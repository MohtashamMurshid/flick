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
  sleep "$warm_up"
  if ! kill -0 "$pid" 2> /dev/null; then
    echo "::warning::$name exited before it was measured"
    tail -n 30 "$out/${name// /-}.stderr.log" || true
    rows+=("| $name | exited | | |")
    return
  fi
  local player_before sway_before start player_after sway_after end
  player_before=$(cpu_ticks "$pid")
  sway_before=$(cpu_ticks "$sway")
  start=$(date +%s.%N)
  sleep "$seconds"
  player_after=$(cpu_ticks "$pid")
  sway_after=$(cpu_ticks "$sway")
  end=$(date +%s.%N)
  local rss
  rss=$(awk '/VmRSS/ { printf "%d", $2 / 1024 }' "/proc/$pid/status" 2> /dev/null || echo '?')
  grim "$out/${name// /-}.png" 2> /dev/null || true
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
{
  echo "### CPU while playing $(basename "$video") on Wayland (sway, ${seconds} s after ${warm_up} s warm-up, % of one core, Mesa software rendering)"
  echo
  echo '| Player | Process CPU | sway | Resident memory |'
  echo '| --- | --- | --- | --- |'
  printf '%s\n' "${rows[@]}"
} | tee "$out/cpu.md"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  { cat "$out/cpu.md"; echo; } >> "$GITHUB_STEP_SUMMARY"
fi
