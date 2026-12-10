#!/usr/bin/env bash
# Detached CEF test binary only, with the pinned resource directory already configured.
set -euo pipefail
[[ $# == 2 && -x "$1" && "$2" == /*/libcef.so && -f "$2" && -n "${DISPLAY:-}" ]]
fixtures="$(dirname "$0")"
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
python3 -u - "$scratch/fixture.port" "$fixtures/linux-split-renderer-trace.js" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

trace = Path(sys.argv[2]).read_text(encoding="ascii")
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
            f'<script data-pane="{pane}">{trace}</script>'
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
env SYMUL_TEST_SPLIT_OVERLAY_PORT="$port" LD_PRELOAD="$2" "$1" >"$scratch/browser.log" 2>&1 &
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
    if python3 "$fixtures/linux-split-geometry-paint.py" "$window" "$1" "$2" "$3" >"$scratch/paint.log" 2>&1; then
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
  local signature="$1" view="$2" client="$3" x="$4" words role viewport mask bad events frames keys
  for _ in {1..50}; do
    if words="$(python3 "$fixtures/linux-split-focus-marker.py" "$window" 64 renderer "$client" "$x" 2>"$scratch/marker.log")"; then
      read -r role viewport mask bad events frames keys <<< "$words"
      if [[ "$role" == "$signature" && "$viewport" == "$view" ]] && (( frames > 0 )); then
        echo "Overlay renderer receipt role=$role width=$viewport widths-mask=$mask first-unexpected-plus-one=$bad resize-events=$events animation-frames=$frames"
        (( bad == 0 ))
        if (( client == 489 )); then
          (( events > 0 ))
          if (( role == 11 )); then (( (mask & 3) == 3 )); else (( (mask & 5) == 5 )); fi
        fi
        return 0
      fi
    fi
    kill -0 "$browser_pid"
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
for side in 0 1; do
  origin=$((252 + 504 * side))
  xdotool mousemove --window "$window" "$((origin + 180))" 200 click 1
  xdotool key --clearmodifiers m
  receipt "$((11 + side))" 496 1252 "$origin"
done
ledger
xdotool windowsize "$window" 489 650
wait_log 'Overlay owner: preserved initial deck and both pane bounds until explicit 489px projection.'
wait_log 'Overlay owner: committed client 489, pane widths [241, 240].'
paint 489 241 240
receipt 11 241 489 0
receipt 12 240 489 249
ledger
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
echo 'Detached CEF overlay: exact window/pane identity, trusted focus, no sampled stale rail widths and no remounts.'
