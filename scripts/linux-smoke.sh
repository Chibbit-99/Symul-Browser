#!/usr/bin/env bash
# Run inside a private Xvfb display. Uses no external site or existing profile.
set -euo pipefail
scratch="$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-smoke.XXXXXX")"
wm_pid='' fixture_pid='' browser_pid=''
cleanup() {
  local rc=$?
  if (( rc != 0 )); then
    for log in browser.log fixture.log window-manager.log; do
      if [[ -f "$scratch/$log" ]]; then tail -40 "$scratch/$log" >&2; fi
    done
  fi
  for pid in "$browser_pid" "$fixture_pid" "$wm_pid"; do
    [[ -z "$pid" ]] || kill "$pid" 2>/dev/null || true
  done
  rm -rf -- "$scratch"
  return "$rc"
}
trap cleanup EXIT
export TMPDIR="$scratch"
openbox --sm-disable >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!
python3 -u - "$scratch/fixture.port" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import sys

class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/symul-redirect":
            self.send_response(302)
            self.send_header("Location", "/symul-second")
            self.end_headers()
            return
        pages = {
            "/symul-smoke": b"<!doctype html><title>Local Fixture Ready</title><h1>Symul smoke fixture</h1>",
            "/symul-second": b"<!doctype html><title>Local Navigation Ready</title><h1>Symul second fixture</h1>",
            "/symul-third": b"<!doctype html><title>Second Live Tab Ready</title><h1>Symul independent tab fixture</h1>",
            "/symul-find": b"<!doctype html><title>Find Fixture Ready</title><style>html{background:#17ac79}body{margin:24px;font:32px sans-serif;color:#101010}p{margin:16px 0}</style><p>amber</p><p>amber</p><p>amber</p><p>cobalt</p>",
        }
        body = pages.get(self.path)
        extra = {f"/symul-extra-{index}": index for index in range(2, 7)}
        if self.path in extra:
            index = extra[self.path]
            body = f"<!doctype html><title>Symul Extra Tab {index}</title><h1>Synthetic tab {index}</h1>".encode("ascii")
        if body is None:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

with HTTPServer(("127.0.0.1", 0), Fixture) as server:
    Path(sys.argv[1]).write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture_pid=$!
for _ in {1..100}; do
  [[ -s "$scratch/fixture.port" ]] && break
  sleep 0.05
done
port="$(cat "$scratch/fixture.port")"
[[ "$port" =~ ^[0-9]+$ ]]
# Scope the locked CEF library ahead of libc only in the browser process tree.
[[ -f "$2" && "$2" == /*/libcef.so ]]
env SYMUL_CHROME_THEME=light LD_PRELOAD="$2" "$1" "--start-url=http://127.0.0.1:$port/symul-smoke" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..120}; do
  if ! kill -0 "$browser_pid" 2>/dev/null; then
    wait "$browser_pid"
    echo "Symul exited without opening its local fixture." >&2
    exit 1
  fi
  window="$(xdotool search --onlyvisible --name 'Symul.*Local Fixture Ready' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" ]] || { echo "No visible Symul fixture window." >&2; exit 1; }
grep -F '"GET /symul-smoke HTTP/' "$scratch/fixture.log"
xdotool mousemove --window "$window" 350 170
python3 "$(dirname "$0")/linux-chrome-colors.py" "$window" light
timeout 5 xdotool windowactivate --sync "$window"
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-redirect"
xdotool key --clearmodifiers Return
navigated=''
for _ in {1..80}; do
  if ! kill -0 "$browser_pid" 2>/dev/null; then
    wait "$browser_pid"
    echo "Symul exited during toolbar navigation." >&2
    exit 1
  fi
  if xdotool getwindowname "$window" 2>/dev/null | grep -qF 'Local Navigation Ready'; then
    navigated=yes
    break
  fi
  sleep 0.25
done
[[ "$navigated" == yes ]] || { echo "The address field did not navigate to the redirected local fixture." >&2; exit 1; }
grep -F '"GET /symul-redirect HTTP/' "$scratch/fixture.log"
grep -F '"GET /symul-second HTTP/' "$scratch/fixture.log"
wait_title() {
  local title="$1"
  for _ in {1..60}; do
    if xdotool getwindowname "$window" 2>/dev/null | grep -qF "$title"; then
      return 0
    fi
    sleep 0.25
  done
  echo "The native toolbar did not reach window title: $title" >&2
  return 1
}
# These are window-client coordinates at the smoke display's scale of one.
xdotool mousemove --window "$window" 46 23 click 1
wait_title 'Local Fixture Ready'
xdotool mousemove --window "$window" 128 23 click 1
wait_title 'Local Navigation Ready'
before_reload="$(grep -cF '"GET /symul-second HTTP/' "$scratch/fixture.log")"
xdotool mousemove --window "$window" 210 23 click 1
for _ in {1..60}; do
  after_reload="$(grep -cF '"GET /symul-second HTTP/' "$scratch/fixture.log")"
  (( after_reload > before_reload )) && break
  sleep 0.25
done
(( after_reload > before_reload )) || { echo "Reload did not request the current local page again." >&2; exit 1; }
wait_title 'Local Navigation Ready'

# Keep both CEF BrowserViews live. Neither switch should reload a page.
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-third"
xdotool key --clearmodifiers Return
wait_title 'Second Live Tab Ready'
grep -F '"GET /symul-third HTTP/' "$scratch/fixture.log"
before_switch="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Navigation Ready'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Second Live Tab Ready'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Navigation Ready'
after_switch="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
[[ "$after_switch" == "$before_switch" ]] || { echo "Switching live tabs reloaded a fixture." >&2; exit 1; }
xdotool mousemove --window "$window" 46 23 click 1
wait_title 'Local Fixture Ready'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Second Live Tab Ready'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Fixture Ready'
xdotool mousemove --window "$window" 128 23 click 1
wait_title 'Local Navigation Ready'
echo "Two real Symul tabs retained independent page and history state."

# Search live titles in Symul's native in-window switcher. Typing and dismissing
# never navigates a fixture; Enter deliberately activates the selected tab.
switcher_requests="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
xdotool key --clearmodifiers ctrl+shift+a
xdotool type --clearmodifiers "no such fixture title"
xdotool key --clearmodifiers Return
wait_title 'Local Navigation Ready'
xdotool key --clearmodifiers Escape
wait_title 'Local Navigation Ready'

# The visible summary control also opens the search, on the same native XID.
xdotool mousemove --window "$window" 100 65 click 1
xdotool type --clearmodifiers "Second Live Tab Ready"
wait_title 'Local Navigation Ready'
xdotool key --clearmodifiers Return
wait_title 'Second Live Tab Ready'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Navigation Ready'
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$switcher_requests" ]] || {
  echo "Opening the native switcher or moving between tabs reloaded a fixture." >&2
  exit 1
}
echo "Native in-window title search selected an existing tab without touching page data."
# Close the active second tab without closing the native window.
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Second Live Tab Ready'
xdotool key --clearmodifiers ctrl+shift+a
xdotool type --clearmodifiers "Local Navigation Ready"
wait_title 'Second Live Tab Ready'
xdotool key --clearmodifiers ctrl+w
wait_title 'Local Navigation Ready'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Navigation Ready'
xdotool mousemove --window "$window" 46 23 click 1
wait_title 'Local Fixture Ready'
xdotool mousemove --window "$window" 128 23 click 1
wait_title 'Local Navigation Ready'
echo "Ctrl+W closed only the active tab; the survivor retained its navigation history."

# Opening again proves the real browser close callback released the preview slot.
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
open_extra_fixture() {
  local index="$1"
  xdotool key --clearmodifiers ctrl+l ctrl+a
  xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-extra-$index"
  xdotool key --clearmodifiers Return
  wait_title "Symul Extra Tab $index"
}
open_extra_fixture 2
for index in 3 4 5 6; do
  xdotool key --clearmodifiers ctrl+t
  wait_title 'Symul | Start'
  open_extra_fixture "$index"
done
# At the preview limit, another Ctrl+T must not add a seventh page.
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul Extra Tab 6'
cycle_requests="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Navigation Ready'
for index in 2 3 4 5 6; do
  xdotool key --clearmodifiers ctrl+Tab
  wait_title "Symul Extra Tab $index"
done
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Navigation Ready'

width_now() { xdotool getwindowgeometry --shell "$window" | awk -F= '$1=="WIDTH"{print $2}'; }
xdotool windowsize "$window" 320 590
for _ in {1..40}; do
  width="$(width_now)"
  [[ "$width" =~ ^[0-9]+$ ]] && (( width >= 300 && width < 332 )) && break
  sleep 0.15
done
[[ "$width" =~ ^[0-9]+$ ]] && (( width >= 300 && width < 332 )) || {
  echo "The native window did not reach the summary-only test width: $width" >&2
  exit 1
}
xdotool mousemove --window "$window" 110 64 click 1
xdotool type --clearmodifiers "Symul Extra Tab 6"
xdotool key --clearmodifiers Return
wait_title 'Symul Extra Tab 6'
xdotool key --clearmodifiers ctrl+shift+a
xdotool type --clearmodifiers "Local Navigation Ready"
xdotool key --clearmodifiers Return
wait_title 'Local Navigation Ready'
xdotool windowsize "$window" 1000 720
for _ in {1..40}; do
  width="$(width_now)"
  [[ "$width" =~ ^[0-9]+$ ]] && (( width >= 900 )) && break
  sleep 0.15
done
[[ "$width" =~ ^[0-9]+$ ]] && (( width >= 900 )) || {
  echo "The native window did not widen again: $width" >&2
  exit 1
}
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$cycle_requests" ]] || {
  echo "Cycling or finding a hidden live tab reloaded a fixture." >&2
  exit 1
}
echo "Six real Symul tabs cycled in order and remained searchable in the narrow window."
# Return to two live tabs, preserving the original native-window close test.
for index in 6 5 4 3; do
  xdotool key --clearmodifiers ctrl+shift+a
  xdotool type --clearmodifiers "Symul Extra Tab $index"
  xdotool key --clearmodifiers Return
  wait_title "Symul Extra Tab $index"
  xdotool key --clearmodifiers ctrl+w
  wait_title "Symul Extra Tab $((index-1))"
done
wait_browser_exit() {
  local method="$1"
  for _ in {1..80}; do
    if ! kill -0 "$browser_pid" 2>/dev/null; then
      wait "$browser_pid"
      browser_pid=''
      echo "Symul opened a real local CEF page and closed normally under Xvfb ($method)."
      return 0
    fi
    sleep 0.25
  done
  echo "Symul did not close normally: $method" >&2
  return 1
}
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'native window with two tabs'

# Start a second disposable session to test the last-tab policy separately.
env SYMUL_CHROME_THEME=dark LD_PRELOAD="$2" "$1" "--start-url=http://127.0.0.1:$port/symul-smoke" >>"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --onlyvisible --name 'Symul.*Local Fixture Ready' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" ]] || { echo "No fresh Symul window for the last-tab test." >&2; exit 1; }
xdotool mousemove --window "$window" 350 170
python3 "$(dirname "$0")/linux-chrome-colors.py" "$window" dark
colors="$(dirname "$0")/linux-chrome-colors.py"
timeout 5 xdotool windowactivate --sync "$window"
[[ "$(xdotool getactivewindow)" == "$window" ]]
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-find"
xdotool key --clearmodifiers Return
wait_title 'Find Fixture Ready'
metrics=''
for _ in {1..50}; do
  if metrics="$(python3 "$colors" "$window" find-metrics 2>"$scratch/find-metrics.log")"; then break; fi
  sleep 0.20
done
[[ -n "$metrics" ]] || { cat "$scratch/find-metrics.log" >&2; exit 1; }
read -r origin baseline_hits baseline_marker baseline_active baseline_span <<< "$metrics"
(( baseline_hits == 0 ))
xdotool mousemove --window "$window" 360 360 click 1
xdotool key --clearmodifiers ctrl+f
xdotool type --clearmodifiers amber
stable_find_marker() {
  local expected="$1" matches=0 current hits shape active span metrics
  for _ in {1..60}; do
    if metrics="$(python3 "$colors" "$window" find-metrics 2>"$scratch/find-metrics.log")"; then
      read -r current hits shape active span <<< "$metrics"
      if (( current >= origin + 18 && hits >= 12 && active >= expected - 2 && active <= expected + 2 && span >= 48 )); then
        matches=$((matches + 1))
        (( matches >= 4 )) && return 0
      else
        matches=0
      fi
    fi
    sleep 0.20
  done
  echo "The active Find marker never settled on the expected fixture row." >&2
  return 1
}
first=''
for _ in {1..60}; do
  if metrics="$(python3 "$colors" "$window" find-metrics 2>"$scratch/find-metrics.log")"; then
    read -r current hits shape active span <<< "$metrics"
    if (( current >= origin + 18 && hits >= 12 && active >= current && span >= 48 )); then first="$active"; break; fi
  fi
  sleep 0.20
done
[[ -n "$first" ]] || { cat "$scratch/find-metrics.log" >&2; echo "Find did not reveal native controls and real highlights." >&2; exit 1; }
stable_find_marker "$first"
xdotool key --clearmodifiers Return
moved=''
for _ in {1..60}; do
  if metrics="$(python3 "$colors" "$window" find-metrics 2>"$scratch/find-metrics.log")"; then
    read -r current hits shape active span <<< "$metrics"
    if (( current >= origin + 18 && hits >= 12 && active >= first + 24 && span >= 48 )); then moved="$active"; break; fi
  fi
  sleep 0.20
done
[[ -n "$moved" ]] || { echo "Native next did not move the visible match." >&2; exit 1; }
stable_find_marker "$moved"
xdotool key --clearmodifiers shift+Return
back=''
for _ in {1..60}; do
  if metrics="$(python3 "$colors" "$window" find-metrics 2>"$scratch/find-metrics.log")"; then
    read -r current hits shape active span <<< "$metrics"
    if (( current >= origin + 18 && hits >= 12 && active >= first - 4 && active <= first + 4 && span >= 48 )); then back=yes; break; fi
  fi
  sleep 0.20
done
[[ "$back" == yes ]] || { echo "Native previous did not restore the first active marker." >&2; exit 1; }
xdotool key --clearmodifiers Escape
cleared=''
for _ in {1..60}; do
  if metrics="$(python3 "$colors" "$window" find-metrics 2>"$scratch/find-metrics.log")"; then
    read -r current hits shape active span <<< "$metrics"
    if (( current == origin && hits == 0 )); then cleared=yes; break; fi
  fi
  sleep 0.20
done
[[ "$cleared" == yes ]] || { echo "Escape did not dismiss Find and clear the highlights." >&2; exit 1; }
wait_title 'Find Fixture Ready'
echo "Native Find painted real matches, stepped forward/back, and cleared without replacing the page."
timeout 5 xdotool windowactivate --sync "$window" key ctrl+w
wait_browser_exit 'Ctrl+W on the last tab'
