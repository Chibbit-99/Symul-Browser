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
import socket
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

# Reserving an unlistened loopback port makes the fixture refuse connections.
with socket.socket(socket.AF_INET) as refusal, HTTPServer(("127.0.0.1", 0), Fixture) as server:
    refusal.bind(("127.0.0.1", 0))
    Path(sys.argv[1]).with_name("refused.port").write_text(str(refusal.getsockname()[1]), encoding="ascii")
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
wait_palette() {
  local theme="$1" sample
  for _ in {1..50}; do
    if sample="$(python3 "$(dirname "$0")/linux-chrome-colors.py" "$window" "$theme" 2>&1)"; then
      printf '%s\n' "$sample"
      return 0
    fi
    sleep 0.20
  done
  printf 'Native %s paint did not settle: %s\n' "$theme" "$sample" >&2
  return 1
}
wait_palette light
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
wait_palette dark
colors="$(dirname "$0")/linux-chrome-colors.py"
timeout 5 xdotool windowactivate --sync "$window"
[[ "$(xdotool getactivewindow)" == "$window" ]]
python3 "$colors" "$window" neutral
refusal="$(cat "$scratch/refused.port")"
[[ "$refusal" =~ ^[0-9]+$ ]] && (( refusal != port ))
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$refusal/symul-refused"
xdotool key --clearmodifiers Return
found_failure=''
for _ in {1..60}; do
  if python3 "$colors" "$window" failure >"$scratch/status-check.log" 2>&1; then
    found_failure=yes
    break
  fi
  sleep 0.25
done
[[ "$found_failure" == yes ]] || {
  cat "$scratch/status-check.log" >&2
  echo "No visible native page-load failure for the refused main-frame fixture." >&2
  exit 1
}
cat "$scratch/status-check.log"
# Chromium can retry a refused page immediately and after a delay. A confirmed
# current error should not flicker away when the same request is canceled.
for _ in {1..28}; do
  sleep 0.25
  python3 "$colors" "$window" failure >"$scratch/status-check.log" 2>&1 || {
    cat "$scratch/status-check.log" >&2
    echo "The confirmed failure notice vanished during same-page retries." >&2
    exit 1
  }
done
echo "The confirmed native failure notice survived automatic same-page retries."
recover_before="$(grep -cF '"GET /symul-smoke HTTP/' "$scratch/fixture.log")"
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-smoke"
xdotool key --clearmodifiers Return
recovered=''
for _ in {1..60}; do
  requests="$(grep -cF '"GET /symul-smoke HTTP/' "$scratch/fixture.log")"
  if (( requests > recover_before )) && python3 "$colors" "$window" neutral >"$scratch/status-check.log" 2>&1; then
    recovered=yes
    break
  fi
  sleep 0.25
done
[[ "$recovered" == yes ]] || { echo "The next real page did not clear the native failure notice." >&2; exit 1; }
wait_title 'Local Fixture Ready'
cat "$scratch/status-check.log"
echo "Native failure status appeared for a refused loopback page and cleared on real recovery."
timeout 5 xdotool windowactivate --sync "$window" key ctrl+w
wait_browser_exit 'Ctrl+W on the last tab'
