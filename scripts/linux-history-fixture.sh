#!/usr/bin/env bash
# Disposable CEF test executable only; never a real profile or remote URL.
set -euo pipefail
[[ $# == 2 && -x "$1" && "$2" == /*/libcef.so && -f "$2" && -n "$DISPLAY" ]]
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
    [[ ! -f "$scratch/browser.log" ]] || tail -n 50 "$scratch/browser.log" >&2
    [[ ! -f "$scratch/fixture.log" ]] || tail -n 30 "$scratch/fixture.log" >&2
  fi
  rm -rf -- "$scratch"
  exit "$result"
}
trap cleanup EXIT
export TMPDIR="$scratch"
openbox --sm-disable >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!
python3 -u - "$scratch/fixture.port" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

PAGES = {
    "/symul-history-fixture-alpha?unlisted-history-fixture-marker": "History Fixture Alpha",
    "/symul-history-fixture-beta": "History Fixture Beta",
    "/symul-history-fixture-current": "History Fixture Current",
}

class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        title = PAGES.get(self.path)
        if title is None:
            self.send_error(404)
            return
        html = (
            '<!doctype html><meta charset=utf-8><style>html{background:white}</style>'
            '<title>Synthetic loading</title><p>Disposable local fixture</p>'
            '<script>addEventListener("load",()=>requestAnimationFrame(()=>'
            f'document.title={title!r}));</script>'
        ).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(html)))
        self.end_headers()
        self.wfile.write(html)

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
env SYMUL_TEST_HISTORY_LOOPBACK_PORT="$port" LD_PRELOAD="$2" \
  "$1" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Start$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.20
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]] || {
  echo 'The owned history fixture Start window did not open.' >&2
  exit 1
}
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 1000 650
fixture_navigate() {
  xdotool key --clearmodifiers ctrl+l ctrl+a
  xdotool type --clearmodifiers "$1"
  xdotool key --clearmodifiers Return
  for _ in {1..100}; do
    [[ "$(xdotool getwindowname "$window")" == "Symul | $2" ]] && return 0
    sleep 0.15
  done
  echo 'A synthetic history fixture page did not become ready.' >&2
  return 1
}
fixture_navigate "http://127.0.0.1:$port/symul-history-fixture-alpha?unlisted-history-fixture-marker" 'History Fixture Alpha'
fixture_navigate "http://localhost:$port/symul-history-fixture-beta" 'History Fixture Beta'
fixture_navigate "http://127.0.0.1:$port/symul-history-fixture-current" 'History Fixture Current'
fixture_count() {
  grep -cF '"GET /symul-history-fixture-' "$scratch/fixture.log" || true
}
[[ "$(fixture_count)" == 3 ]]
for path in 'alpha?unlisted-history-fixture-marker' beta current; do
  [[ "$(grep -cF "\"GET /symul-history-fixture-$path HTTP/" "$scratch/fixture.log")" == 1 ]]
done
geometry="$(xdotool getwindowgeometry --shell "$window")"
width="$(awk -F= '$1=="WIDTH"{print $2}' <<< "$geometry")"
height="$(awk -F= '$1=="HEIGHT"{print $2}' <<< "$geometry")"
[[ "$width" =~ ^[0-9]+$ && "$height" =~ ^[0-9]+$ ]] && (( width >= 900 && height >= 550 ))
[[ "$(xdotool getactivewindow)" == "$window" ]]
# This button is mounted last with a fixed 32-pixel preferred row only in
# the dedicated fixture binary. One physical click, with no capture retries.
xdotool mousemove --window "$window" "$((width / 2))" "$((height - 15))" click 1
xdotool key --clearmodifiers --delay 120 alt+F4
for _ in {1..80}; do
  if ! kill -0 "$browser_pid" 2>/dev/null; then break; fi
  sleep 0.15
done
if kill -0 "$browser_pid" 2>/dev/null; then
  echo 'History fixture did not close normally.' >&2
  exit 1
fi
wait "$browser_pid"
browser_pid=''
[[ "$(grep -xcF 'Symul native history fixture verified after normal close.' "$scratch/browser.log")" == 1 ]]
[[ "$(fixture_count)" == 3 ]]
echo 'Dedicated Ubuntu CEF history fixture verified two earlier rows, no requests from capture, and normal shutdown.'
