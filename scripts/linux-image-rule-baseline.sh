#!/usr/bin/env bash
# Baseline only: this does not exercise site rules, which Symul does not yet have.
set -euo pipefail
if [[ $# != 2 || ! -x "${1:-}" || "${2:-}" != /*/libcef.so || ! -f "${2:-}" || -z "${DISPLAY:-}" ]]; then
  echo "Requires a built Symul binary, an absolute libcef.so path, and an X11 DISPLAY." >&2
  exit 2
fi
scratch="$(mktemp -d)"
browser_pid='' fixture_pid='' wm_pid=''
cleanup() {
  local result=$?
  trap - EXIT
  for pid in "$browser_pid" "$fixture_pid" "$wm_pid"; do
    if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
  done
  if (( result != 0 )); then
    for log in browser.log fixture.log window-manager.log; do
      [[ ! -f "$scratch/$log" ]] || tail -n 50 "$scratch/$log" >&2
    done
  fi
  rm -rf -- "$scratch"
  exit "$result"
}
trap cleanup EXIT
export TMPDIR="$scratch"
openbox --sm-disable >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!
python3 -u "$(dirname "$0")/../tests/fixtures/image_rule_server.py" "$scratch/port" >"$scratch/fixture.log" 2>&1 &
fixture_pid=$!
for _ in {1..80}; do
  [[ -s "$scratch/port" ]] && break
  kill -0 "$fixture_pid"
  sleep 0.15
done
port="$(cat "$scratch/port")"
[[ "$port" =~ ^[0-9]+$ ]]
env LD_PRELOAD="$2" "$1" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Start$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.20
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"
wait_title() {
  local expected="$1" actual
  for _ in {1..100}; do
    actual="$(xdotool getwindowname "$window")"
    [[ "$actual" == "Symul | $expected" ]] && return 0
    [[ "$actual" != 'Symul | Cross Origin Image Failed' ]] || break
    sleep 0.15
  done
  echo "Expected $expected; last window title: $actual" >&2
  return 1
}
image_count() { grep -cF '"GET /image.svg HTTP/' "$scratch/fixture.log" || true; }
navigate() {
  xdotool key --clearmodifiers ctrl+l ctrl+a
  xdotool type --clearmodifiers "http://127.0.0.1:$port/$1"
  xdotool key --clearmodifiers Return
  wait_title "$2"
}
navigate image-rule 'Cross Origin Image Loaded'
[[ "$(image_count)" == 1 ]]
# Navigate away first to ensure the second success is not a stale window title.
navigate reset 'Image Fixture Reset'
navigate image-rule 'Cross Origin Image Loaded'
[[ "$(image_count)" == 2 ]]
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
for _ in {1..80}; do
  if ! kill -0 "$browser_pid" 2>/dev/null; then break; fi
  sleep 0.15
done
if kill -0 "$browser_pid" 2>/dev/null; then echo 'Browser did not close normally.' >&2; exit 1; fi
wait "$browser_pid"
browser_pid=''
[[ "$(image_count)" == 2 ]]
echo 'Cross-origin image loaded twice with two no-store requests; no image-rule behavior was tested.'
