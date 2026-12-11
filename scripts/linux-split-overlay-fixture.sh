#!/usr/bin/env bash
# Detached CEF test binary only, with the pinned resource directory already configured.
set -euo pipefail
[[ ( $# == 2 || ( $# == 3 && ( "$3" == boundary || "$3" == boundary-b || "$3" == root-chrome ) ) ) &&
   -x "$1" && "$2" == /*/libcef.so && -f "$2" && -n "${DISPLAY:-}" ]]
fixtures="$(dirname "$0")"
lane="${3:-}"
native_args=()
case "$lane" in
  boundary)   native_args=(SYMUL_TEST_SPLIT_OVERLAY_BOUNDARY=1) ;;
  boundary-b) native_args=(SYMUL_TEST_SPLIT_OVERLAY_BOUNDARY=2) ;;
  root-chrome) native_args=(SYMUL_TEST_SPLIT_OVERLAY_ROOT_CHROME=1) ;;
esac
mirror_fresh_key=0
scratch="$(mktemp -d)"
browser_pid=''
fixture_pid=''
wm_pid=''
cleanup() {
  local result=$?
  trap - EXIT
  for pid in "$browser_pid" "$fixture_pid" "$wm_pid"; do
    if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
  done
  if (( result != 0 )); then
    for log in browser fixture paint marker; do
      if [[ -f "$scratch/$log.log" ]]; then tail -n 30 "$scratch/$log.log" >&2; fi
    done
  fi
  rm -rf -- "$scratch"
  exit "$result"
}
trap cleanup EXIT
export TMPDIR="$scratch"
openbox --sm-disable >"$scratch/wm.log" 2>&1 &
wm_pid=$!
python3 -u - "$scratch/fixture.port" "$fixtures/linux-split-renderer-trace.js" "$lane" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

trace = Path(sys.argv[2]).read_text(encoding="ascii")
boundary = {"boundary": 1, "boundary-b": 2}.get(sys.argv[3], 0)
chrome = int(sys.argv[3] == "root-chrome")
assert "</script" not in trace.lower()
pages = {
    "/symul-split-fixture-a": ("A", "#1d7358"),
    "/symul-split-fixture-b": ("B", "#29689d"),
}

class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path not in pages:
            self.send_error(404)
            return
        pane, color = pages[self.path]
        data = (
            f'<!doctype html><meta charset="utf-8"><title>Overlay {pane}</title>'
            f'<style>html{{background:{color}}}</style><body>'
            f'<script data-pane="{pane}" data-overlay-boundary="{boundary}" data-overlay-chrome="{chrome}">'
            f'{trace}</script>'
        ).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    Path(sys.argv[1]).write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture_pid=$!
for _ in {1..80}; do
  [[ -s "$scratch/fixture.port" ]] && break
  sleep 0.15
done
port="$(cat "$scratch/fixture.port")"
[[ "$port" =~ ^[0-9]+$ ]]
env "${native_args[@]}" SYMUL_TEST_SPLIT_OVERLAY_PORT="$port" LD_PRELOAD="$2" "$1" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul Overlay Ownership Fixture$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  kill -0 "$browser_pid"
  sleep 0.20
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"

wait_log() {
  for _ in {1..60}; do
    if grep -xFq -- "$1" "$scratch/browser.log"; then return 0; fi
    kill -0 "$browser_pid"
    sleep 0.15
  done
  printf 'Native overlay witness missing: %s\n' "$1" >&2
  return 1
}

paint() {
  for _ in {1..50}; do
    if python3 "$fixtures/linux-split-geometry-paint.py" "$window" "$@" >"$scratch/paint.log" 2>&1; then
      return 0
    fi
    kill -0 "$browser_pid"
    sleep 0.15
  done
  printf 'Owned overlay paint checkpoint failed before input: deck=%s left=%s right=%s\n' "$1" "$2" "$3" >&2
  if [[ "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]; then
    {
      printf 'active-window=%s tracked-window=%s\n' "$(xdotool getactivewindow)" "$window"
      xwininfo -id "$window" -stats -tree
    } >"$scratch/window-geometry.log" 2>&1 || true
    cat "$scratch/window-geometry.log" >&2
  fi
  return 1
}

receipt() {
  local signature="$1" view="$2" client="$3" x="$4" want="${5:-0}" edge="${6:-64}"
  local dimension=width mask_label=widths-mask
  if [[ "$lane" == root-chrome ]]; then dimension=height; mask_label=heights-mask; fi
  local words role viewport mask bad events frames keys
  for _ in {1..50}; do
    if words="$(python3 "$fixtures/linux-split-focus-marker.py" "$window" "$edge" renderer "$client" "$x" 2>"$scratch/marker.log")"; then
      read -r role viewport mask bad events frames keys <<< "$words"
      if [[ "$role" == "$signature" && "$viewport" == "$view" ]] &&
         (( frames > 0 && (keys & want) == want )); then
        echo "Overlay renderer receipt role=$role $dimension=$viewport $mask_label=$mask first-unexpected-plus-one=$bad resize-events=$events animation-frames=$frames keys-mask=$keys"
        received_mask="$mask"
        received_resizes="$events"
        received_keys="$keys"
        (( bad == 0 )) || return 1
        if (( client == 489 && role <= 12 )); then
          (( events > 0 )) || return 1
          if (( role == 11 )); then
            (( (mask & 3) == 3 )) || return 1
          else
            (( (mask & 5) == 5 )) || return 1
          fi
        fi
        return 0
      fi
    fi
    kill -0 "$browser_pid" || return 1
    sleep 0.15
  done
  return 1
}

ledger() {
  for suffix in a b; do
    [[ "$(grep -cF "\"GET /symul-split-fixture-$suffix HTTP/" "$scratch/fixture.log")" == 1 ]]
  done
}
xdotool windowsize "$window" 1252 650
wait_log 'Overlay owner: committed client 1252, pane widths [496, 496].'
paint 1000 496 496
if [[ "$lane" == root-chrome ]]; then
  expected_view=586
else
  expected_view=496
fi
for side in 0 1; do
  origin=$((252 + 504 * side))
  xdotool mousemove --window "$window" "$((origin + 180))" 200 click 1
  xdotool key --clearmodifiers m
  receipt "$((11 + side))" "$expected_view" 1252 "$origin"
done
ledger
if [[ "$lane" == root-chrome ]]; then
  [[ "$(xdotool getactivewindow)" == "$window" ]]
  # Before the shift, precisely this former overlay band belongs to B.
  xdotool mousemove --window "$window" 1000 80 click 1
  receipt 12 586 1252 756 16
  (( received_mask == 1 && received_keys == 16 ))
  xdotool mousemove --window "$window" 430 200 click 1
  xdotool key --clearmodifiers v
  receipt 21 586 1252 252
  (( received_mask == 1 && received_resizes == 0 && received_keys == 0 ))
  xdotool mousemove --window "$window" 1000 200 click 1
  xdotool key --clearmodifiers v
  receipt 22 586 1252 756
  (( received_mask == 1 && received_resizes == 0 && received_keys == 0 ))

  # Route real input from B to the root CEF editor without requesting focus.
  xdotool mousemove --window "$window" 1000 28 click 1
  xdotool key --clearmodifiers q z x
  wait_log 'Overlay chrome: native root editor received qzx.'
  receipt 21 586 1252 252
  (( received_keys == 0 ))
  receipt 22 586 1252 756
  (( received_keys == 0 ))
  xdotool key --clearmodifiers F8
  wait_log 'Overlay owner: same 1252x650 client, root field retained, deck top 64 -> 96.'
  paint 1000 496 496
  [[ "$(cat "$scratch/paint.log")" == 96 ]]
  receipt 21 554 1252 252 0 96
  (( received_mask == 3 && received_resizes == 1 && received_keys == 0 ))
  receipt 22 554 1252 756 0 96
  (( received_mask == 3 && received_resizes == 1 && received_keys == 0 ))

  # The exact same physical coordinates must now click only the root row.
  [[ "$(xdotool getactivewindow)" == "$window" ]]
  xdotool mousemove --window "$window" 1000 80 click 1
  if ! wait_log 'Overlay chrome: actual root button received the formerly covered click.'; then
    echo 'The formerly covered physical click did not reach the exact root button.' >&2
    exit 1
  fi
  receipt 21 554 1252 252 0 96
  (( received_keys == 0 ))
  receipt 22 554 1252 756 0 96
  (( received_keys == 0 ))
  xdotool mousemove --window "$window" 430 200 click 1
  xdotool key --clearmodifiers u
  receipt 21 554 1252 252 4 96
  (( received_mask == 3 && received_resizes == 1 && received_keys == 4 ))
  receipt 22 554 1252 756 0 96
  (( received_keys == 0 ))
  xdotool mousemove --window "$window" 1000 200 click 1
  xdotool key --clearmodifiers i
  receipt 22 554 1252 756 8 96
  (( received_mask == 3 && received_resizes == 1 && received_keys == 8 ))
  receipt 21 554 1252 252 0 96
  (( received_mask == 3 && received_resizes == 1 && received_keys == 4 ))
  ledger
  echo 'Detached root editor and same-size chrome projection: exact height, covered click moved to root, same panes retained.'
else
xdotool windowsize "$window" 489 650
wait_log 'Overlay owner: preserved initial deck and both pane bounds until explicit 489px projection.'
wait_log 'Overlay owner: committed client 489, pane widths [241, 240].'
paint 489 241 240
receipt 11 241 489 0
receipt 12 240 489 249
ledger
if [[ "$lane" == boundary ]]; then
  [[ "$(xdotool getactivewindow)" == "$window" ]]
  xdotool mousemove --window "$window" 150 200 click 1
  xdotool key --clearmodifiers v
  receipt 21 241 489 0
  (( received_mask == 2 && received_keys == 0 ))
  xdotool mousemove --window "$window" 400 200 click 1
  xdotool key --clearmodifiers v
  receipt 22 240 489 249
  (( received_mask == 4 && received_keys == 0 ))

  # A is the logical survivor. B was the last renderer to accept a real key.
  xdotool windowsize "$window" 487 650
  wait_log 'Overlay owner: committed client 487; A only, B hidden and input disabled.'
  paint 487 487 0
  receipt 21 487 487 0
  (( received_mask == 10 && received_resizes > 0 && received_keys == 0 ))
  ledger
  [[ "$(xdotool getactivewindow)" == "$window" ]]
  xdotool key --clearmodifiers x
  # Record any A delivery before clicking, but x is not the positive control.
  receipt 21 487 487 0
  echo "Overlay A fresh pre-click x observed=$((received_keys & 1)); asynchronous delivery may still follow."
  xdotool mousemove --window "$window" 400 200 click 1
  xdotool key --clearmodifiers y
  receipt 21 487 487 0 2
  (( received_mask == 10 && (received_keys & 2) == 2 ))
  echo "Overlay A settled key receipt: fresh-x=$((received_keys & 1)), deliberate-y=1."
  xdotool key --clearmodifiers w
  receipt 31 487 487 0
  (( received_mask == 8 && received_keys == 0 ))

  xdotool windowsize "$window" 488 650
  wait_log 'Overlay owner: committed client 488, pane widths [240, 240].'
  paint 488 240 240
  receipt 31 240 488 0
  (( received_mask == 12 && received_resizes > 0 && received_keys == 0 ))
  receipt 22 240 488 248
  (( received_mask == 4 && received_keys == 0 ))
  echo 'Overlay B retained neither x nor y while suspended.'
  [[ "$(xdotool getactivewindow)" == "$window" ]]

  xdotool mousemove --window "$window" 150 200 click 1
  xdotool key --clearmodifiers u
  receipt 31 240 488 0 4
  (( received_mask == 12 && received_keys == 4 ))
  receipt 22 240 488 248
  (( received_mask == 4 && received_keys == 0 ))

  xdotool mousemove --window "$window" 400 200 click 1
  xdotool key --clearmodifiers i
  receipt 22 240 488 248 8
  (( received_mask == 4 && received_keys == 8 ))
  receipt 31 240 488 0
  (( received_mask == 12 && received_keys == 4 ))
  ledger
  echo 'Detached overlay boundary: exact phased widths, suspended B took no keys, and each resumed pane accepted only its own deliberate key.'
elif [[ "$lane" == boundary-b ]]; then
  [[ "$(xdotool getactivewindow)" == "$window" ]]
  xdotool mousemove --window "$window" 400 200 click 1
  xdotool key --clearmodifiers v
  receipt 22 240 489 249
  (( received_mask == 4 && received_keys == 0 ))
  xdotool mousemove --window "$window" 150 200 click 1
  xdotool key --clearmodifiers v
  receipt 21 241 489 0
  (( received_mask == 2 && received_keys == 0 ))

  # B is the logical survivor. A last accepted a trusted key with a real click.
  xdotool windowsize "$window" 487 650
  wait_log 'Overlay owner: committed client 487; B only, A hidden and input disabled.'
  paint 487 487 0 B
  receipt 22 487 487 0
  (( received_mask == 12 && received_resizes == 1 && received_keys == 0 ))
  ledger
  [[ "$(xdotool getactivewindow)" == "$window" ]]
  xdotool key --clearmodifiers x
  if receipt 22 487 487 0 1; then
    (( received_mask == 12 && received_resizes == 1 && received_keys == 1 ))
    mirror_fresh_key=1
  else
    # Still test deliberate input and the resumed A ledger before concluding.
    echo 'Overlay B did not receive fresh x before pointer reacquisition.' >&2
  fi
  xdotool mousemove --window "$window" 150 200 click 1
  xdotool key --clearmodifiers y
  receipt 22 487 487 0 2
  (( received_mask == 12 && received_resizes == 1 ))
  echo "Overlay B settled key receipt: fresh-x=$((received_keys & 1)), deliberate-y=1."
  xdotool key --clearmodifiers w
  receipt 32 487 487 0
  (( received_mask == 8 && received_keys == 0 ))

  xdotool windowsize "$window" 488 650
  wait_log 'Overlay owner: committed client 488, pane widths [240, 240].'
  paint 488 240 240
  receipt 32 240 488 248
  (( received_mask == 12 && received_resizes == 1 && received_keys == 0 ))
  # Hidden A held 241 native pixels during suspension. At 488, A must
  # observe the one legitimate 241 -> 240 transition but no x or y.
  receipt 21 240 488 0
  (( received_mask == 6 && received_resizes == 1 && received_keys == 0 ))
  echo 'Overlay A retained neither x nor y while suspended.'
  [[ "$(xdotool getactivewindow)" == "$window" ]]

  xdotool mousemove --window "$window" 150 200 click 1
  xdotool key --clearmodifiers u
  receipt 21 240 488 0 4
  (( received_mask == 6 && received_resizes == 1 && received_keys == 4 ))
  receipt 32 240 488 248
  (( received_mask == 12 && received_resizes == 1 && received_keys == 0 ))

  xdotool mousemove --window "$window" 400 200 click 1
  xdotool key --clearmodifiers i
  receipt 32 240 488 248 8
  (( received_mask == 12 && received_resizes == 1 && received_keys == 8 ))
  receipt 21 240 488 0
  (( received_mask == 6 && received_resizes == 1 && received_keys == 4 ))
  ledger
  echo 'Detached mirrored overlay boundary: exact phased widths, suspended A took no keys, and both resumed panes accepted only their own deliberate key.'
fi
fi
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
for _ in {1..80}; do
  if ! kill -0 "$browser_pid" 2>/dev/null; then break; fi
  sleep 0.15
done
if kill -0 "$browser_pid" 2>/dev/null; then
  echo 'Owned overlay did not close normally.' >&2
  exit 1
fi
wait "$browser_pid"
browser_pid=''
grep -xF 'Overlay owner: both same browsers closed, CEF shutdown returned.' "$scratch/browser.log"
ledger
if [[ "$lane" == boundary-b ]] && (( mirror_fresh_key != 1 )); then
  echo 'Detached mirrored overlay did not prove fresh native focus transfer to B.' >&2
  exit 1
fi
if [[ "$lane" == root-chrome ]]; then
  echo 'Detached CEF overlay: exact root and pane identity, trusted focus, no sampled wrong dimensions and no remounts.'
else
  echo 'Detached CEF overlay: exact window/pane identity, trusted focus, no sampled stale rail widths and no remounts.'
fi
