#!/usr/bin/env bash
# Run only under an isolated D-Bus session and a private headless compositor.
set -euo pipefail
export XDG_RUNTIME_DIR="$RUNNER_TEMP/mikra-wayland"
export XDG_CONFIG_HOME="$XDG_RUNTIME_DIR/config" XDG_DATA_HOME="$XDG_RUNTIME_DIR/data"
export XDG_CACHE_HOME="$XDG_RUNTIME_DIR/cache"
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
export GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_A11Y=none G_DEBUG=fatal-criticals
mkdir -m 700 -p "$XDG_RUNTIME_DIR"
cd "$XDG_RUNTIME_DIR"
printf "xwayland disable\noutput * resolution 1024x768\n" > sway.conf
sway -c "$PWD/sway.conf" >sway.log 2>&1 &
compositor=$!
cleanup() {
  result=$?
  if ((result)); then cat sway.log; grep -E "wl_keyboard|keyboard_interactivity|critical|CRITICAL|ERROR" panel.log | tail -80; fi
  if [[ -n ${app:-} ]]; then kill "$app" 2>/dev/null || true; fi
  kill "$compositor" 2>/dev/null || true
}
trap cleanup EXIT
for _ in {1..100}; do
  for socket in "$PWD"/wayland-*; do
    if [[ -S $socket ]]; then export WAYLAND_DISPLAY=${socket##*/}; break 2; fi
  done
  sleep .1
done
: "${WAYLAND_DISPLAY:?No Wayland socket}"
binary="$GITHUB_WORKSPACE/target/release/mikra"
capture() { sleep .4; grim -t ppm "$1.ppm"; }
capture empty
WAYLAND_DEBUG=client "$binary" 2>panel.log &
app=$!
for _ in {1..40}; do
  kill -0 "$app"
  capture panel
  if ! cmp -s empty.ppm panel.ppm; then break; fi
done
if cmp -s empty.ppm panel.ppm; then echo 'Panel did not open'; exit 1; fi
wtype -s 300 'при'
capture prefix
wtype -s 300 -k Down -s 100 -k Tab
capture accepted
if cmp -s prefix.ppm accepted.ppm; then echo 'Completion did not change panel'; exit 1; fi
wtype -s 300 -k Escape -s 200
capture hidden
cmp empty.ppm hidden.ppm
"$binary" toggle
capture reopened
if cmp -s hidden.ppm reopened.ppm; then echo 'Could not reopen panel'; exit 1; fi
wtype -s 300 -M ctrl -s 100 -k q -m ctrl -s 200
wait "$app"
unset app
