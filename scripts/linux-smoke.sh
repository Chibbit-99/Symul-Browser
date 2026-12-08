#!/usr/bin/env bash
# Run inside a private Xvfb display. Uses no external site or existing profile.
set -euo pipefail
scratch="$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-smoke.XXXXXX")"
wm_pid='' fixture_pid='' browser_pid=''
cleanup() {
  local rc=$?
  if (( rc != 0 )); then
    for log in browser.log fixture.log bulk-fixture.log window-manager.log; do
      if [[ -f "$scratch/$log" ]]; then tail -40 "$scratch/$log" >&2; fi
    done
  fi
  for pid in "$browser_pid" "$fixture_pid" "$wm_pid"; do
    [[ -z "$pid" ]] || kill "$pid" 2>/dev/null || true
  done
  if declare -F bulk_session_cleanup >/dev/null; then bulk_session_cleanup; fi
  rm -rf -- "$scratch"
  return "$rc"
}
trap cleanup EXIT
export TMPDIR="$scratch"
openbox --sm-disable >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!
# Keep the body and the staging-file bound tied to one ASCII-only fixture.
alloy_payload='Symul disposable Alloy attachment fixture.'
python3 -u - "$scratch/fixture.port" "$alloy_payload" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import socket
import sys
import time

release_stop = Path(sys.argv[1]).with_name("release-stop-image")
release_compact = Path(sys.argv[1]).with_name("release-compact-stop-image")

class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path in ("/symul-held-image", "/symul-held-image-compact"):
            compact = self.path == "/symul-held-image-compact"
            gate = release_compact if compact else release_stop
            print("Compact held image entered." if compact else "Held image request entered.",
                  flush=True)
            deadline = time.monotonic() + 60
            while not gate.exists() and time.monotonic() < deadline:
                time.sleep(0.05)
            if not gate.exists():
                self.send_error(503)
                return
            body = b'<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>'
            try:
                self.send_response(200)
                self.send_header("Content-Type", "image/svg+xml")
                self.send_header("Cache-Control", "no-store")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass  # An explicit browser Stop may close this connection.
            return
        if self.path == "/symul-redirect":
            self.send_response(302)
            self.send_header("Location", "/symul-second")
            self.end_headers()
            return
        if self.path == "/symul-alloy-default-attachment":
            body = (sys.argv[2] + "\n").encode("ascii")
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Disposition", 'attachment; filename="symul-alloy-default-proof.txt"')
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(body)))
            try:
                self.end_headers()
                print("Alloy fixture attachment headers sent.", flush=True)
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass  # A canceled download can close the response immediately.
            return
        pages = {
            "/": b"<!doctype html><title>Session Site Root Ready</title><h1>Exact site root</h1>",
            "/?probe=unavailable": b"<!doctype html><title>Session Queried Root Ready</title><h1>Not a site root</h1>",
            "/symul-alloy-default-page": (
                b'<!doctype html><meta charset="utf-8"><title>Alloy Download Fixture Ready</title>'
                b'<style>html,body{margin:0}a,button{position:fixed;left:0;width:100%;height:50%;'
                b'box-sizing:border-box;font:24px sans-serif}a{top:0;display:grid;place-items:center;'
                b'background:#def}button{bottom:0}</style>'
                b'<a href="/symul-alloy-default-attachment">Try test attachment</a>'
                b'<button onclick="document.title=\'Alloy Source Still Active\'">Check source page</button>'
            ),
            "/symul-smoke": b"<!doctype html><title>Local Fixture Ready</title><h1>Symul smoke fixture</h1>",
            "/symul-find": b"<!doctype html><title>Find Fixture Ready</title><style>html{background:#17ac79}body{margin:0;font:32px/56px sans-serif;color:#101010}p{box-sizing:border-box;height:56px;margin:0;padding-left:24px}</style><p>amber</p><p>amber</p><p>amber</p><p>cobalt</p>",
            "/symul-find-case": (
                b"<!doctype html><title>Find Case Fixture Ready</title>"
                b"<style>html{background:#17ac79}body{margin:0;font:32px/56px sans-serif;color:#101010}"
                b"p{box-sizing:border-box;height:56px;margin:0;padding-left:24px}</style>"
                b"<p>amber</p><p>AMBER</p><p>amber</p><p>cobalt</p>"
                b"<script>addEventListener('keydown', event => {"
                b"if (event.isTrusted && event.key === 'j') document.title = 'Find Case Page Focus Restored';"
                b"});</script>"
            ),
            "/symul-narrow-address": b"<!doctype html><title>Narrow Address Ready</title><h1>Typed at 320 pixels</h1>",
            "/symul-mute-same-title": (
                b'<!doctype html><title>Local Navigation Ready</title>'
                b'<button style="position:fixed;left:0;bottom:0;width:100%;height:50%" '
                b'onclick="document.title=\'Same Title Destination Confirmed\'">Confirm same-title page</button>'
            ),
            "/symul-keyboard-editor": (
                b'<!doctype html><title>Shortcut Editor Loading</title><h1>Shortcut editor</h1>'
                b'<style>input{position:fixed;top:12px;left:16px;width:240px;height:36px;box-sizing:border-box}</style>'
                b'<input aria-label="Shortcut test field" autofocus '
                b'onfocus="document.title = \'Shortcut Editor Ready\'" '
                b'onblur="document.title = \'Shortcut Page Focused\'" '
                b'onkeydown="if(event.isTrusted&&event.ctrlKey&&event.key===\'2\')document.title=\'Tab Digit Editor Kept Chord\'" '
                b'oninput="if (this.value === \'safe\') document.title = \'Web Editor Retained\'">'
            ),
            "/symul-session-link": b"<!doctype html><title>Session Link Ready</title><h1>Opened only by explicit choice</h1>",
            "/symul-link-menu-source": (
                b'<!doctype html><meta charset="utf-8"><title>Link Menu Fixture Loading</title>'
                b'<style>html,body{margin:0}a,button{position:fixed;left:0;width:100%;height:50%;'
                b'box-sizing:border-box;font:24px sans-serif}a{top:0;display:grid;place-items:center;'
                b'background:#fff}button{bottom:0}</style>'
                b'<a href="/symul-link-menu-target?native=1" target="_blank">Open using the native menu</a>'
                b'<button type="button" id="script-popup">Try a web-script popup</button>'
                b'<script>'
                b"const attemptPopup=()=>window.open('/symul-script-popup');"
                b"document.getElementById('script-popup').onclick=()=>{"
                b"document.title='Script Popup Clicked';"
                b"try{attemptPopup()}finally{document.title='Script Popup Tried'}};"
                b"let painted=false,automaticAttempted=false;"
                b"const ready=()=>{if(painted&&automaticAttempted)document.title='Link Menu Fixture Ready'};"
                b"addEventListener('load',()=>requestAnimationFrame(()=>requestAnimationFrame(()=>"
                b"{painted=true;ready()})));"
                b"setTimeout(()=>{try{attemptPopup()}finally{automaticAttempted=true;ready()}},100);"
                b'</script>'
            ),
            "/symul-link-menu-target": b"<!doctype html><title>Unexpected opener</title><h1>Synthetic target</h1><script>if(!window.opener)document.title='Independent Link Tab Ready'</script>",
            "/symul-stop": b'<!doctype html><title>Held Resource Ready</title><img src="/symul-held-image" alt="">',
            "/symul-second": b"<!doctype html><title>Local Navigation Ready</title><h1>Symul second fixture</h1>",
            "/symul-third": b"<!doctype html><title>Second Live Tab Ready</title><h1>Symul independent tab fixture</h1>",
            "/symul-tab-digit-native-draft": b"<!doctype html><title>Tab Digit Draft Submitted</title>",
            "/symul-focus-owner-one": (
                b"<!doctype html><title>Focus Owner One Ready</title><h1>First synthetic page</h1>"
                b"<script>addEventListener('keydown', e => {"
                b"if (!e.isTrusted || e.ctrlKey || e.altKey || e.metaKey) return;"
                b"if (e.key === 'j') document.title = 'Focus Owner One Confirmed';"
                b"if (e.key === 'k') document.title = 'Focus Owner One Wrong Key';"
                b"if (e.key === 'm') document.title = 'Focus Owner One After Editor';"
                b"if (e.key === 'p') document.title = 'Focus Owner One After Digit';"
                b"if (e.key === 'n') document.title = 'Focus Owner One Wrong Key';"
                b"});</script>"
            ),
            "/symul-focus-owner-two": (
                b"<!doctype html><title>Focus Owner Two Ready</title><h1>Second synthetic page</h1>"
                b"<script>addEventListener('keydown', e => {"
                b"if (!e.isTrusted || e.ctrlKey || e.altKey || e.metaKey) return;"
                b"if (e.key === 'k') document.title = 'Focus Owner Two Confirmed';"
                b"if (e.key === 'n') document.title = 'Focus Owner Two After Digit';"
                b"});</script>"
            ),
            "/symul-product-history-alpha": (
                b'<!doctype html><title>History Loading</title><style>html{background:#17ac79}</style>'
                b'<script>addEventListener("load",()=>requestAnimationFrame(()=>document.title="History Alpha"));</script>'
            ),
            "/symul-product-history-beta": (
                b'<!doctype html><title>History Loading</title><style>html{background:#17ac79}</style>'
                b'<script>addEventListener("load",()=>requestAnimationFrame(()=>document.title="History Beta"));</script>'
            ),
            "/symul-product-history-gamma": (
                b'<!doctype html><title>History Loading</title><style>html{background:#17ac79}</style>'
                b'<script>addEventListener("load",()=>requestAnimationFrame(()=>document.title="History Gamma"));</script>'
            ),
            "/symul-product-history-current": (
                b'<!doctype html><title>History Loading</title>'
                b'<style>html{background:#17ac79}button{position:fixed;left:16px;top:10px;width:150px;height:36px}</style>'
                b'<button id="arm">Change fixture fragment</button><script>'
                b'addEventListener("load",()=>requestAnimationFrame(()=>document.title="History Current"));'
                b'document.getElementById("arm").onclick=()=>{document.title="History Current Armed";'
                b'setTimeout(()=>{location.hash="same-document";document.title="History Current Changed"},9000);};'
                b'</script>'
            ),
            "/symul-omni-alpha": (
                b"<!doctype html><title>Omni Alpha Ready</title><style>html{background:#17ac79}</style>"
            ),
            "/symul-omni-bravo": (
                b"<!doctype html><title>Omni Bravo Ready</title><style>html{background:#17ac79}</style>"
                b"<script>addEventListener('keydown', e => {"
                b"if (e.isTrusted && e.key === 'j') document.title = 'Omni Bravo Reverted';"
                b"});</script>"
            ),
            "/symul-omni-charlie": (
                b"<!doctype html><title>Omni Charlie Ready</title><style>html{background:#17ac79}</style>"
            ),
            "/symul-omni-": (
                b"<!doctype html><title>Omni Raw Submitted</title><style>html{background:#17ac79}</style>"
            ),
            "/symul-content-deck-one": (
                b"<!doctype html><title>Content Deck One</title><style>html{background:#1d7358}</style>"
            ),
            "/symul-content-deck-two": (
                b"<!doctype html><title>Content Deck Two</title><style>html{background:#29689d}</style>"
            ),
            "/symul-site-path-only-marker": (
                b"<!doctype html><title>Host One Loading</title><style>"
                b"button{position:fixed;top:12px;left:16px;width:130px;height:56px}</style>"
                b'<button onclick="location.hash=\'fragment-only-marker\'">Change fragment</button>'
                b"<script>addEventListener('load', () => requestAnimationFrame(() =>"
                b"document.title = 'Host One Fixture Ready'));"
                b"addEventListener('hashchange', () => document.title = 'Host One Same Document');</script>"
            ),
            "/symul-site-second": (
                b"<!doctype html><title>Host Two Loading</title><h1>Independent web fixture</h1>"
                b"<script>addEventListener('load', () => requestAnimationFrame(() =>"
                b"document.title = 'Host Two Fixture Ready'));</script>"
            ),
        }
        pages["/symul-stop-compact"] = (
            b"<!doctype html><title>Compact Held Resource Ready</title>"
            b'<img src="/symul-held-image-compact" alt="">'
        )
        body = pages.get(self.path)
        if body is None:
            body = pages.get(self.path.split("?", 1)[0])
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
with socket.socket(socket.AF_INET) as refusal, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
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
preview="$(dirname "$0")/run-linux-preview.sh"
preview_binary="$(realpath -- "$1")"
preview_runtime="$(dirname -- "$(realpath -- "$2")")"
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$preview_binary" "$preview_runtime"
env -u LD_LIBRARY_PATH -u LD_PRELOAD SYMUL_CHROME_THEME=light \
  "$preview" "$preview_binary" "$preview_runtime" "--start-url=http://127.0.0.1:$port/symul-smoke" \
  >"$scratch/browser.log" 2>&1 &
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
width_now() { xdotool getwindowgeometry --shell "$window" | awk -F= '$1=="WIDTH"{print $2}'; }
colors="$(dirname "$0")/linux-chrome-colors.py"
native_colors() {
  local live_width
  local -a layout=()
  live_width="$(width_now)"
  [[ "$live_width" =~ ^[0-9]+$ ]] || return 1
  if (( live_width >= 720 )); then layout=(--concept-rail); fi
  python3 "$colors" "$window" "$1" "${layout[@]}"
}
click_native_toolbar() {
  local live_width x y
  live_width="$(width_now)"
  [[ "$live_width" =~ ^[0-9]+$ ]] && [[ "$(xdotool getactivewindow)" == "$window" ]] || return 1
  if (( live_width >= 720 )); then
    y=59
    case "$1" in
      back) x=24 ;; forward) x=60 ;; load) x=96 ;; home) x=132 ;;
      summary) x=190; y=18 ;;
      *) return 1 ;;
    esac
  else
    y=23
    case "$1" in
      back) x=46 ;; forward) x=128 ;; load) x=210 ;; home) x=292 ;;
      summary) x=100; y=65 ;;
      *) return 1 ;;
    esac
  fi
  # Keep physical clicks inside the projected native controls. All call
  # sites retain their exact title, focus, or request acknowledgement.
  xdotool mousemove --window "$window" "$x" "$y" click 1
}
wait_palette() {
  local theme="$1" sample
  for _ in {1..50}; do
    if sample="$(native_colors "$theme" 2>&1)"; then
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
menu_metrics() { native_colors menu-metrics; }
menu_baseline() {
  local measured previous="" stable=0 ignored_light ignored_dark
  for _ in {1..50}; do
    if measured="$(menu_metrics 2>"$scratch/menu-metrics.log")"; then
      if [[ "$measured" == "$previous" ]]; then
        stable=$((stable + 1))
      else
        stable=1
        previous="$measured"
      fi
      if (( stable >= 4 )); then
        read -r menu_origin ignored_light ignored_dark <<< "$measured"
        return 0
      fi
    else
      stable=0
    fi
    sleep 0.15
  done
  printf 'The closed fixture did not settle before measuring the Menu: %s\n' "$previous" >&2
  cat "$scratch/menu-metrics.log" >&2
  return 1
}
wait_menu() {
  local mode="$1" last="not yet painted" current light dark
  for _ in {1..50}; do
    if last="$(menu_metrics 2>"$scratch/menu-metrics.log")"; then
      read -r current light dark <<< "$last"
      case "$mode" in
        menu-light) (( current >= menu_origin + 24 && light >= 60 )) && return 0 ;;
        menu-dark) (( current >= menu_origin + 24 && dark >= 60 )) && return 0 ;;
        # Treat a small fixture-edge shift as closed, never the full menu row.
        menu-hidden) (( current >= menu_origin - 7 && current <= menu_origin + 7 )) && return 0 ;;
      esac
    fi
    sleep 0.15
  done
  printf 'The menu did not reach %s: origin/light/dark=%s, baseline=%s\n' "$mode" "$last" "$menu_origin" >&2
  return 1
}
# Capture a bounded strip of the owned Xvfb fixture. The rightmost probe
# follows the blank web edge even when the six-row live picker is tall.
recent_paint() {
  python3 - "$window" "$(width_now)" "$menu_origin" <<'PY'
import collections
import ctypes
import os
import sys

window, width, origin = map(int, sys.argv[1:])
if not os.environ.get("DISPLAY") or not 300 <= width <= 332 or not 44 <= origin < 160:
    raise SystemExit("recent picker probe needs the narrow Xvfb window")

x = ctypes.CDLL("libX11.so.6")
pointer, xid, integer, unsigned = ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [ctypes.c_char_p], pointer
x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [pointer], integer
x.XGetImage.argtypes = [pointer, xid, integer, integer, unsigned, unsigned, xid, integer]
x.XGetImage.restype = pointer
x.XGetPixel.argtypes, x.XGetPixel.restype = [pointer, integer, integer], xid
x.XDestroyImage.argtypes, x.XDestroyImage.restype = [pointer], integer
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("could not open the dedicated display")

def samples(left, top, w, h):
    image = x.XGetImage(display, window, left, top, w, h, xid(-1), 2)
    if not image:
        raise SystemExit("could not read the owned Symul fixture")
    try:
        return [[x.XGetPixel(image, a, b) & 0xffffff for a in range(w)] for b in range(h)]
    finally:
        x.XDestroyImage(image)

try:
    stripe = samples(width - 24, origin, 4, 280)
    viewport = next((n for n in range(len(stripe) - 11)
                     if all(pixel == 0xffffff for row in stripe[n:n+12] for pixel in row)), None)
    if viewport is None:
        raise SystemExit("white fixture edge did not paint")

    # Sample well inside the first candidate, avoiding the panel border.
    # Count high-contrast glyph pixels against the modal row background.
    candidate = samples(52, origin + 45, width - 104, 16)
    colors = collections.Counter(pixel for row in candidate for pixel in row)
    background, _ = colors.most_common(1)[0]

    def distant(color):
        return max(abs(((color >> sh) & 255) - ((background >> sh) & 255))
                   for sh in (0, 8, 16)) >= 40

    ink = sum(count for color, count in colors.items() if distant(color))
    print(viewport, ink)
finally:
    x.XCloseDisplay(display)
PY
}
wait_recent_paint() {
  local mode="$1" checkpoint="${2:-$1}" last="not painted" height ink stable=0
  for _ in {1..40}; do
    if last="$(recent_paint 2>"$scratch/recent-paint.log")"; then
      read -r height ink <<< "$last"
      case "$mode" in
        full-live) (( height >= 185 )) && stable=$((stable + 1)) || stable=0 ;;
        fresh-live) (( height >= 63 && height <= 86 )) && stable=$((stable + 1)) || stable=0 ;;
        two-recent) (( height >= 82 && height <= 116 && ink >= 32 )) &&
          stable=$((stable + 1)) || stable=0 ;;
        empty-recent) (( height >= 33 && height <= 55 )) && stable=$((stable + 1)) || stable=0 ;;
        *) return 1 ;;
      esac
      (( stable >= 2 )) && return 0
    else
      stable=0
    fi
    sleep 0.15
  done
  printf 'Recent fixture did not paint %s (%s): edge/glyph pixels=%s; client title=%s\n' \
    "$mode" "$checkpoint" "$last" "$(xdotool getwindowname "$window" 2>/dev/null || true)" >&2
  cat "$scratch/recent-paint.log" >&2
  return 1
}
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
click_native_toolbar back
wait_title 'Local Fixture Ready'
click_native_toolbar forward
wait_title 'Local Navigation Ready'
before_reload="$(grep -cF '"GET /symul-second HTTP/' "$scratch/fixture.log")"
click_native_toolbar load
for _ in {1..60}; do
  after_reload="$(grep -cF '"GET /symul-second HTTP/' "$scratch/fixture.log")"
  (( after_reload > before_reload )) && break
  sleep 0.25
done
(( after_reload > before_reload )) || { echo "Reload did not request the current local page again." >&2; exit 1; }
wait_title 'Local Navigation Ready'

# Keyboard dismissal restores the Menu trigger; Space reopens from that focus.
menu_baseline
xdotool key --clearmodifiers alt+f
wait_menu menu-light
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
xdotool key --clearmodifiers space
wait_menu menu-light
xdotool key --clearmodifiers space
wait_title 'Symul | Start'
echo "The native menu restored keyboard focus and opened a real tab."
# Keep both CEF BrowserViews live. Neither switch should reload a page.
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
click_native_toolbar back
wait_title 'Local Fixture Ready'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Second Live Tab Ready'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Fixture Ready'
click_native_toolbar forward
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
click_native_toolbar summary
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
menu_baseline
xdotool key --clearmodifiers alt+f
wait_menu menu-light
xdotool key --clearmodifiers Tab Tab space
xdotool type --clearmodifiers "Local Navigation Ready"
wait_title 'Second Live Tab Ready'
xdotool key --clearmodifiers ctrl+w
wait_title 'Local Navigation Ready'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Navigation Ready'
click_native_toolbar back
wait_title 'Local Fixture Ready'
click_native_toolbar forward
wait_title 'Local Navigation Ready'
echo "Ctrl+W closed only the active tab; the survivor retained its navigation history."
closed_page_before="$(grep -cF '"GET /symul-third HTTP/' "$scratch/fixture.log")"
xdotool key --clearmodifiers ctrl+shift+t
wait_title 'Second Live Tab Ready'
closed_page_after="$(grep -cF '"GET /symul-third HTTP/' "$scratch/fixture.log")"
(( closed_page_after == closed_page_before + 1 )) || {
  echo "Reopen did not fetch the last deliberately closed URL exactly once." >&2
  exit 1
}
xdotool key --clearmodifiers ctrl+w
wait_title 'Local Navigation Ready'
echo "Ctrl+Shift+T reopened the last confirmed individual URL in a fresh tab."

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
xdotool key --clearmodifiers ctrl+shift+t
wait_title 'Symul Extra Tab 6'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Navigation Ready'
for index in 2 3 4 5 6; do
  xdotool key --clearmodifiers ctrl+Tab
  wait_title "Symul Extra Tab $index"
done
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Local Navigation Ready'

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
# Reverse cycling uses stable logical order even when all chips are hidden.
for index in 6 5 4 3 2; do
  xdotool key --clearmodifiers ctrl+shift+Tab
  wait_title "Symul Extra Tab $index"
done
xdotool key --clearmodifiers ctrl+shift+Tab
wait_title 'Local Navigation Ready'
xdotool mousemove --window "$window" 110 64 click 1
xdotool type --clearmodifiers "Symul Extra Tab 6"
xdotool key --clearmodifiers Return
wait_title 'Symul Extra Tab 6'
xdotool key --clearmodifiers ctrl+shift+a
xdotool type --clearmodifiers "Local Navigation Ready"
xdotool key --clearmodifiers Return
wait_title 'Local Navigation Ready'
# Physical keyboard: at six tabs the first enabled Menu command is Find.
# The fourth enabled command changes only this tab bar and preserves focus.
menu_baseline
wait_palette narrow-tab-light
xdotool key --clearmodifiers alt+f
wait_menu menu-light
xdotool key --clearmodifiers Tab Tab Tab space
wait_palette narrow-tab-dark
wait_menu menu-light
wait_title 'Local Navigation Ready'
xdotool key --clearmodifiers space
wait_palette narrow-tab-light
wait_menu menu-light
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
xdotool key --clearmodifiers space
wait_menu menu-light
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
wait_title 'Local Navigation Ready'
echo "Native tab appearance toggled both ways at 320px, retained keyboard focus, and did not recolor the web fixture."

# The Menu trigger fits beside the title/count control at this physical width.
menu_baseline
xdotool mousemove --window "$window" 253 64 click 1
wait_menu menu-light
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
wait_title 'Local Navigation Ready'
# Navigation still owns usable horizontal space beside the compact buttons.
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$cycle_requests" ]] || {
  echo "Native tab cycling, the picker, or the menu reloaded a page." >&2
  exit 1
}
# Native digits use current logical slots, not the strip's fitted chips.
tab_digit() {
  xdotool mousemove --window "$window" 165 280 click 1
  xdotool key --clearmodifiers "ctrl+$1"
  wait_title "$2"
}
tab_digit 5 'Symul Extra Tab 5'
tab_digit 1 'Local Navigation Ready'
tab_digit 6 'Symul Extra Tab 6'
tab_digit 2 'Symul Extra Tab 2'
tab_digit 4 'Symul Extra Tab 4'
tab_digit 3 'Symul Extra Tab 3'
tab_digit 1 'Local Navigation Ready'
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$cycle_requests" ]]
echo 'Native Control plus 1–6 selected the ordered six live tabs at compact width without new requests.'
# Keep six mounted tabs. Moving at an outer edge must not wrap.
xdotool mousemove --window "$window" 160 290 click 1
xdotool key --clearmodifiers ctrl+shift+Prior
wait_title 'Local Navigation Ready'
for index in 2 3 4; do
  xdotool key --clearmodifiers ctrl+Tab
  wait_title "Symul Extra Tab $index"
done
# Holding the actual chord should move Extra 4 by just one position.
xdotool keydown Control_L keydown Shift_L keydown Prior
sleep 1.2
xdotool keyup Prior keyup Shift_L keyup Control_L
wait_title 'Symul Extra Tab 4'
for expected in 'Symul Extra Tab 3' 'Symul Extra Tab 5' 'Symul Extra Tab 6' \
  'Local Navigation Ready' 'Symul Extra Tab 2' 'Symul Extra Tab 4'; do
  if [[ "$expected" == 'Local Navigation Ready' ]]; then
    xdotool key --clearmodifiers ctrl+shift+Next
    wait_title 'Symul Extra Tab 6'
  fi
  xdotool key --clearmodifiers ctrl+Tab
  wait_title "$expected"
done
tab_digit 4 'Symul Extra Tab 3'
tab_digit 3 'Symul Extra Tab 4'
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$cycle_requests" ]]
# The picker at 320px must project the same reordered adjacency.
xdotool key --clearmodifiers --delay 100 ctrl+shift+a Down Return
wait_title 'Symul Extra Tab 3'

wait_order_width() {
  local target="$1" measured
  for _ in {1..40}; do
    measured="$(width_now)"
    [[ "$measured" =~ ^[0-9]+$ ]] && (( measured >= target - 8 && measured <= target + 8 )) &&
      return 0
    sleep 0.15
  done
  echo "Native tab reorder test failed to reach width $target (actual $measured)." >&2
  return 1
}
xdotool windowsize "$window" 1000 590
wait_order_width 1000
# The third and fourth real wide rail rows are the original chip slots.
# Qualify each painted ordinal in the owned window before a physical click;
# the title and no-request assertions below still distinguish their targets.
click_order_row() {
  local xy x y
  for _ in {1..40}; do
    if xy="$(native_colors "rail-row-$1" 2>"$scratch/order-paint.log")"; then
      read -r x y <<<"$xy"
      [[ "$x" =~ ^[0-9]+$ && "$y" =~ ^[0-9]+$ ]] &&
        [[ "$(xdotool getactivewindow)" == "$window" ]] &&
        xdotool mousemove --window "$window" "$x" "$y" click 1 && return 0
    fi
    sleep 0.15
  done
  cat "$scratch/order-paint.log" >&2
  echo "The physical $1 tab rail row did not settle." >&2
  return 1
}
click_order_row third
wait_title 'Symul Extra Tab 4'
click_order_row fourth
wait_title 'Symul Extra Tab 3'
click_order_row third
wait_title 'Symul Extra Tab 4'
xdotool key --clearmodifiers ctrl+shift+Next
wait_title 'Symul Extra Tab 4'
click_order_row third
wait_title 'Symul Extra Tab 3'
click_order_row fourth
wait_title 'Symul Extra Tab 4'
[[ "$(xdotool getactivewindow)" == "$window" ]]
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$cycle_requests" ]]
# Only now intentionally navigate, proving the moved tab kept its Back and
# Forward entries. Reset the network baseline after that explicit navigation.
xdotool key --clearmodifiers alt+Left
wait_title 'Symul | Start'
xdotool key --clearmodifiers alt+Right
wait_title 'Symul Extra Tab 4'
cycle_requests="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
xdotool windowsize "$window" 320 590
wait_order_width 320
xdotool key --clearmodifiers ctrl+shift+a
xdotool type --clearmodifiers "Local Navigation Ready"
xdotool key --clearmodifiers Return
wait_title 'Local Navigation Ready'
echo "Native tab reorder matched six-tab cycling, the 320px picker, and wide chip clicks without reloading; history was preserved."

# Close via a physical menu click at six tabs and narrow width, not Ctrl+W.
xdotool key --clearmodifiers ctrl+shift+a
xdotool type --clearmodifiers "Symul Extra Tab 6"
xdotool key --clearmodifiers Return
wait_title 'Symul Extra Tab 6'
close_extra_hits_before="$(grep -cF '"GET /symul-extra-6 HTTP/' "$scratch/fixture.log")"
menu_baseline
xdotool key --clearmodifiers alt+f
wait_menu menu-light
# The last 30px-high button row ends 3px above the measured web edge.
read -r close_menu_edge ignored_light ignored_dark <<< "$(menu_metrics)"
[[ "$close_menu_edge" =~ ^[0-9]+$ ]] &&
  (( close_menu_edge >= menu_origin + 54 )) || {
  echo "The Close tab menu row was not visible at the narrow width." >&2
  exit 1
}
xdotool mousemove --window "$window" 246 "$((close_menu_edge - 18))" click 1
wait_title 'Symul Extra Tab 5'
wait_menu menu-hidden
[[ "$(xdotool getactivewindow)" == "$window" ]]
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$cycle_requests" ]]
xdotool key --clearmodifiers ctrl+shift+t
wait_title 'Symul Extra Tab 6'
close_extra_hits_after="$(grep -cF '"GET /symul-extra-6 HTTP/' "$scratch/fixture.log")"
(( close_extra_hits_after == close_extra_hits_before + 1 )) || {
  echo "Reopen did not fetch the menu-closed URL exactly once." >&2
  exit 1
}
[[ "$(xdotool getactivewindow)" == "$window" ]]
xdotool key --clearmodifiers ctrl+shift+a
xdotool type --clearmodifiers "Local Navigation Ready"
xdotool key --clearmodifiers Return
wait_title 'Local Navigation Ready'
echo "The narrow Menu closed only the active tab and the confirmed page reopened in the same window."
# Put a disposable Start tab in the slot left by a real, confirmed close.
# The cap check then leaves all six original live tabs in their prior order.
xdotool key --clearmodifiers ctrl+shift+a
xdotool type --clearmodifiers "Symul Extra Tab 6"
xdotool key --clearmodifiers Return
wait_title 'Symul Extra Tab 6'
xdotool key --clearmodifiers ctrl+w
wait_title 'Symul Extra Tab 5'
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
xdotool key --clearmodifiers ctrl+shift+Tab
wait_title 'Symul Extra Tab 5'

capped_recent_total="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
capped_recent_exact="$(grep -cF '"GET /symul-extra-6 HTTP/' "$scratch/fixture.log")"
menu_baseline
xdotool key --clearmodifiers ctrl+shift+a
wait_recent_paint full-live
# At cap the disabled New tab is skipped, so one Tab reaches Recently closed.
xdotool key --clearmodifiers --delay 100 Tab space
wait_recent_paint two-recent 'enter at tab limit'
wait_title 'Symul Extra Tab 5'
# The first visible recent row is Extra 6. At cap its native button is
# disabled: clicking it cannot close the panel or navigate any fixture.
xdotool mousemove --window "$window" 150 "$((menu_origin + 54))" click 1
wait_recent_paint two-recent 'click disabled row at tab limit'
wait_title 'Symul Extra Tab 5'
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$capped_recent_total" ]]
xdotool key --clearmodifiers Escape
wait_menu menu-hidden

xdotool key --clearmodifiers ctrl+shift+a
xdotool type --clearmodifiers "Start"
xdotool key --clearmodifiers Return
wait_title 'Symul | Start'
xdotool key --clearmodifiers ctrl+w
wait_title 'Symul Extra Tab 5'
# Offline Start is not captured. Reopen the retained first recent entry
# using the picker itself, not the newest-only keyboard shortcut.
menu_baseline
# With one free slot, the extra Tab traverses the enabled New tab control.
xdotool key --clearmodifiers --delay 100 ctrl+shift+a Tab Tab space
wait_recent_paint two-recent 'enter with one free slot'
wait_title 'Symul Extra Tab 5'
xdotool key --clearmodifiers --delay 100 Tab space
wait_title 'Symul Extra Tab 6'
(( $(grep -cF '"GET /symul-extra-6 HTTP/' "$scratch/fixture.log") == capped_recent_exact + 1 ))
(( $(grep -cF 'GET /symul-' "$scratch/fixture.log") == capped_recent_total + 1 ))
[[ "$(xdotool getactivewindow)" == "$window" ]]
xdotool key --clearmodifiers ctrl+shift+a
xdotool type --clearmodifiers "Local Navigation Ready"
xdotool key --clearmodifiers Return
wait_title 'Local Navigation Ready'
echo "At narrow width, a painted capped Recently closed list did not open a new tab; freeing a Start slot preserved its exact entry."
other_tab_requests() { grep -Ec 'GET /symul-(extra-[2-6]|third) HTTP/' "$scratch/fixture.log"; }
narrow_other_before="$(other_tab_requests)"
xdotool mousemove --window "$window" 244 23 click 1
xdotool key --clearmodifiers ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-narrow-address"
# Leave the draft in the same focused field across both layout modes.
wait_compact_test_width() {
  local target="$1" measured
  for _ in {1..40}; do
    measured="$(width_now)"
    [[ "$measured" =~ ^[0-9]+$ ]] && (( measured >= target - 8 && measured <= target + 8 )) && return 0
    sleep 0.15
  done
  printf 'The address-draft test never reached width %s (actual %s).\n' "$target" "$measured" >&2
  return 1
}
xdotool windowsize "$window" 600 590
wait_compact_test_width 600
xdotool windowsize "$window" 320 590
wait_compact_test_width 320
xdotool key --clearmodifiers Return
wait_title 'Narrow Address Ready'
[[ "$(grep -cF '"GET /symul-narrow-address HTTP/' "$scratch/fixture.log")" == 1 ]]
xdotool mousemove --window "$window" 27 23 click 1
wait_title 'Local Navigation Ready'
[[ "$(other_tab_requests)" == "$narrow_other_before" ]]
echo "The narrow native address field accepted a new URL and compact Back restored the prior page."

# Page mute exposes the real CEF flag in the closed current-tab summary.
# These two resident tabs share the fixture origin but never the mute state.
mute_counts_before="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
xdotool mousemove --window "$window" 160 290 click 1
wait_palette summary-unmuted
xdotool key --clearmodifiers ctrl+shift+m
wait_palette summary-muted
wait_title 'Local Navigation Ready'
xdotool key --clearmodifiers ctrl+shift+m
wait_palette summary-unmuted
wait_title 'Local Navigation Ready'
xdotool key --clearmodifiers ctrl+shift+m
wait_palette summary-muted
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Symul Extra Tab 2'
wait_palette summary-unmuted
xdotool key --clearmodifiers ctrl+shift+Tab
wait_title 'Local Navigation Ready'
wait_palette summary-muted
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$mute_counts_before" ]]

# App shortcuts apply to a focused page, not to either text editor.
xdotool mousemove --window "$window" 160 290 click 1
xdotool key --clearmodifiers alt+Right
wait_title 'Narrow Address Ready'
# A new primary document can clear CEF's flag, even on the same origin.
wait_palette summary-unmuted
xdotool key --clearmodifiers ctrl+shift+m
wait_palette summary-muted
xdotool keydown Alt_L keydown Home
sleep 1.2
xdotool keyup Home keyup Alt_L
wait_title 'Symul | Start'
xdotool key --clearmodifiers alt+Left
wait_title 'Narrow Address Ready'
# A single Back leaves Start; additional Home history entries would fail this.
xdotool key --clearmodifiers alt+Left
wait_title 'Local Navigation Ready'
wait_palette summary-unmuted
xdotool mousemove --window "$window" 160 290 click 1
xdotool key --clearmodifiers ctrl+shift+m
wait_palette summary-muted

xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "xhttp://127.0.0.1:$port/symul-keyboard-editor"
xdotool key --clearmodifiers ctrl+shift+m alt+Left alt+Right alt+Home
wait_title 'Local Navigation Ready'
wait_palette summary-muted
# Ordinary Home/Right and BackSpace must edit the unsent draft normally.
xdotool key --clearmodifiers Home Right BackSpace Return
wait_title 'Shortcut Editor Ready'
[[ "$(grep -cF '"GET /symul-keyboard-editor HTTP/' "$scratch/fixture.log")" == 1 ]]
wait_palette summary-unmuted
editor_requests="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
menu_baseline
xdotool mousemove --window "$window" 160 290 click 1
wait_title 'Shortcut Page Focused'
xdotool key --clearmodifiers ctrl+shift+m
wait_palette summary-muted
xdotool mousemove --window "$window" 100 "$((menu_origin + 26))" click 1
wait_title 'Shortcut Editor Ready'
wait_palette summary-muted
xdotool key --clearmodifiers ctrl+shift+m alt+Left alt+Right alt+Home
xdotool type --clearmodifiers safe
wait_title 'Web Editor Retained'
xdotool key --clearmodifiers ctrl+2
wait_title 'Tab Digit Editor Kept Chord'
wait_palette summary-muted
xdotool mousemove --window "$window" 160 290 click 1
wait_title 'Shortcut Page Focused'
xdotool key --clearmodifiers ctrl+shift+m
wait_palette summary-unmuted
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$editor_requests" ]]
echo "Native page mute toggled independently across same-origin tabs, reset on navigation, and both editors left it unchanged."
xdotool key --clearmodifiers alt+Left
wait_title 'Local Navigation Ready'
[[ "$(other_tab_requests)" == "$narrow_other_before" ]]
echo "Native page Alt shortcuts navigated at 320px, preserved both text editors, and left other tabs alone."

# A different committed page can keep the same native caption. Require the
# actual reset paint before asking the destination's test button for a title.
wait_palette summary-unmuted
xdotool mousemove --window "$window" 160 290 click 1
xdotool key --clearmodifiers ctrl+shift+m
wait_palette summary-muted
same_title_hits() { awk '/GET \/symul-mute-same-title HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"; }
[[ "$(same_title_hits)" == 0 ]]
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-mute-same-title"
xdotool key --clearmodifiers Return
wait_palette summary-unmuted
[[ "$(same_title_hits)" == 1 ]]
wait_title 'Local Navigation Ready'
xdotool mousemove --window "$window" 160 450 click 1
wait_title 'Same Title Destination Confirmed'
xdotool key --clearmodifiers alt+Left
wait_title 'Local Navigation Ready'
wait_palette summary-unmuted
[[ "$(same_title_hits)" == 1 && "$(other_tab_requests)" == "$narrow_other_before" ]]
echo "The current-page mute marker also refreshed on a same-title navigation."

cycle_requests="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
# At six live tabs and 320px, direct addition stays entirely local.
session_link_hits() { awk '/GET \/symul-session-link\?manual=yes HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"; }
[[ "$(session_link_hits)" == 0 ]]
menu_baseline
xdotool key --clearmodifiers alt+f
wait_menu menu-light
# New is disabled at capacity; focus starts on Find, before Tabs and Links.
xdotool key --clearmodifiers Tab Tab space
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-session-link?manual=yes#reviewed"
xdotool key --clearmodifiers Tab space
xdotool key --clearmodifiers shift+Tab
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-session-link?manual=yes#reviewed"
xdotool key --clearmodifiers Tab space
# An explicit Open still cannot allocate a seventh tab.
xdotool key --clearmodifiers Tab space
wait_title 'Local Navigation Ready'
[[ "$(session_link_hits)" == 0 ]]
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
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
echo "Six real Symul tabs cycled both ways without reloading and remained searchable in the narrow window."
# Home loads the built-in Start document in the current tab, without allocating
# a seventh tab or contacting the fixture server. A second click on Start is a
# no-op so Back should reach the pre-Home page directly.
home_requests="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
click_native_toolbar home
wait_title 'Symul | Start'
click_native_toolbar home
wait_title 'Symul | Start'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Symul Extra Tab 2'
for index in 3 4 5 6; do
  xdotool key --clearmodifiers ctrl+Tab
  wait_title "Symul Extra Tab $index"
done
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Symul | Start'
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$home_requests" ]] || {
  echo "Home reloaded an HTTP fixture or disturbed another live tab." >&2
  exit 1
}
click_native_toolbar back
wait_title 'Local Navigation Ready'
echo "Native Home opened offline Start without adding a tab; Back restored the preceding page."
# Return to two live tabs, preserving the original native-window close test.
for index in 6 5 4 3; do
  xdotool key --clearmodifiers ctrl+shift+a
  xdotool type --clearmodifiers "Symul Extra Tab $index"
  xdotool key --clearmodifiers Return
  wait_title "Symul Extra Tab $index"
  xdotool key --clearmodifiers ctrl+w
  wait_title "Symul Extra Tab $((index-1))"
done
# At 320px, the second recent row is not the Ctrl+Shift+T (newest) entry.
xdotool windowsize "$window" 320 590
wait_compact_test_width 320
recent_four_before="$(grep -cF '"GET /symul-extra-4 HTTP/' "$scratch/fixture.log")"
recent_three_before="$(grep -cF '"GET /symul-extra-3 HTTP/' "$scratch/fixture.log")"
recent_noop_hits="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
menu_baseline
xdotool key --clearmodifiers --delay 100 ctrl+shift+a Tab Tab space
# Neither opening Recent nor Escape is a navigation.
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
wait_title 'Symul Extra Tab 2'
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$recent_noop_hits" ]]
# Escape restored the summary. Space opens live search, then Tab walks past New tab.
xdotool key --clearmodifiers --delay 100 space Tab Tab space
# Focus remains on the mode control; Tab twice chooses the older Extra 4.
xdotool key --clearmodifiers --delay 100 Tab Tab space
wait_title 'Symul Extra Tab 4'
recent_four_after="$(grep -cF '"GET /symul-extra-4 HTTP/' "$scratch/fixture.log")"
(( recent_four_after == recent_four_before + 1 )) || {
  echo "The older selected recent page did not fetch exactly once." >&2
  exit 1
}
[[ "$(grep -cF '"GET /symul-extra-3 HTTP/' "$scratch/fixture.log")" == "$recent_three_before" ]]
[[ "$(xdotool getactivewindow)" == "$window" ]]
xdotool key --clearmodifiers ctrl+w
wait_title 'Symul Extra Tab 2'
xdotool windowsize "$window" 1000 720
wait_compact_test_width 1000
echo "The narrow Recently closed picker reopened the exact older choice, not the newest one."

# Once a slot is available, use the retained manual address in a new tab.
menu_baseline
xdotool key --clearmodifiers alt+f
wait_menu menu-light
xdotool key --clearmodifiers Tab Tab Tab space
# Focus starts on the shelf input; skip Add to the selected link’s Open control.
xdotool key --clearmodifiers Tab Tab space
wait_title 'Session Link Ready'
[[ "$(session_link_hits)" == 1 ]]
grep -qF 'GET /symul-session-link?manual=yes HTTP/' "$scratch/fixture.log"
xdotool key --clearmodifiers ctrl+w
wait_title 'Symul Extra Tab 2'
echo "Session Links added locally at 320px, respected tab capacity, and opened only on explicit selection."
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
reopen_fresh_hits="$(grep -cF 'GET /symul-' "$scratch/fixture.log")"
xdotool key --clearmodifiers ctrl+shift+t
wait_title 'Local Fixture Ready'
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$reopen_fresh_hits" ]]
# A separate new process shows a genuine empty Recent view, not merely an
# inert reopen command: distinguish its compact header from one live row.
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 320 590
wait_compact_test_width 320
menu_baseline
xdotool key --clearmodifiers ctrl+shift+a
wait_recent_paint fresh-live
xdotool key --clearmodifiers --delay 100 Tab Tab space
wait_recent_paint empty-recent 'enter with one live tab'
wait_title 'Local Fixture Ready'
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
wait_title 'Local Fixture Ready'
[[ "$(grep -cF 'GET /symul-' "$scratch/fixture.log")" == "$reopen_fresh_hits" ]]
xdotool windowsize "$window" 1000 720
wait_compact_test_width 1000
echo "A fresh process painted an empty Recently closed picker at narrow width and made no navigation."
timeout 5 xdotool windowactivate --sync "$window"
[[ "$(xdotool getactivewindow)" == "$window" ]]
# X geometry can become wide before the dark native title and toolbar paint.
wait_palette dark
[[ "$(xdotool getactivewindow)" == "$window" ]]
native_colors neutral
refusal="$(cat "$scratch/refused.port")"
[[ "$refusal" =~ ^[0-9]+$ ]] && (( refusal != port ))
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$refusal/symul-refused"
xdotool key --clearmodifiers Return
found_failure=''
for _ in {1..60}; do
  if native_colors failure >"$scratch/status-check.log" 2>&1; then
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
  native_colors failure >"$scratch/status-check.log" 2>&1 || {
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
  if (( requests > recover_before )) && native_colors neutral >"$scratch/status-check.log" 2>&1; then
    recovered=yes
    break
  fi
  sleep 0.25
done
[[ "$recovered" == yes ]] || { echo "The next real page did not clear the native failure notice." >&2; exit 1; }
wait_title 'Local Fixture Ready'
cat "$scratch/status-check.log"
echo "Native failure status appeared for a refused loopback page and cleared on real recovery."
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-find"
xdotool key --clearmodifiers Return
wait_title 'Find Fixture Ready'
last_metrics='no frame sampled'
sample_find() {
  local metrics
  if ! metrics="$(native_colors find-metrics 2>"$scratch/find-metrics.log")"; then
    return 1
  fi
  last_metrics="$metrics"
  read -r current painted marker control row_details <<< "$metrics"
}
fail_find() {
  printf '%s\nLast synthetic sample [top, painted, active row, nonmatch painted, RGB:pixels:span:lines for four rows]: %s\n' "$1" "$last_metrics" >&2
  if [[ -s "$scratch/find-metrics.log" ]]; then tail -c 500 "$scratch/find-metrics.log" >&2; fi
  exit 1
}
ready=''
for _ in {1..50}; do
  if sample_find && (( painted == 0 && marker == 0 && control == 0 )); then
    ready=yes; origin="$current"; baseline_details="$row_details"; break
  fi
  sleep 0.20
done
[[ "$ready" == yes ]] || fail_find "The unhighlighted synthetic fixture did not settle."
xdotool mousemove --window "$window" 360 360 click 1
menu_baseline
xdotool key --clearmodifiers alt+f
wait_menu menu-dark
xdotool key --clearmodifiers Tab space
xdotool type --clearmodifiers amber
stable_find() {
  local expected="$1" matches=0 previous=""
  for _ in {1..60}; do
    if sample_find && (( current >= origin + 18 && painted == 3 && control == 0 )) &&
      [[ "$expected" == any || "$marker" == "$expected" ]]; then
      if [[ "$marker" == "$previous" ]]; then
        matches=$((matches + 1))
      else
        matches=1; previous="$marker"
      fi
      (( matches >= 5 )) && return 0
    else
      matches=0
    fi
    sleep 0.20
  done
  return 1
}
stable_find any || fail_find "Find did not reveal in-window controls and highlight all three matches only."
if (( marker == 0 )); then
  # A native initial Find may paint all occurrences before choosing one.
  # Prime the selection, then prove both directions with separate keypresses.
  xdotool key --clearmodifiers Return
  stable_find 1 || fail_find "Find highlighted all rows but did not select the first match."
fi
first="$marker"
next=$((first % 3 + 1))
xdotool key --clearmodifiers Return
stable_find "$next" || fail_find "Enter did not select the next active match."
xdotool key --clearmodifiers shift+Return
stable_find "$first" || fail_find "Shift+Enter did not restore the original active match."
xdotool key --clearmodifiers Escape
cleared=''
for _ in {1..60}; do
  if sample_find && (( current == origin && painted == 0 && marker == 0 && control == 0 )) &&
    [[ "$row_details" == "$baseline_details" ]]; then
    cleared=yes; break
  fi
  sleep 0.20
done
[[ "$cleared" == yes ]] || fail_find "Escape did not dismiss Find and clear all real highlights."
wait_title 'Find Fixture Ready'
echo "Native Find painted real matches, stepped forward/back, and cleared without replacing the page."
# Verify actual case-sensitive highlights and the compact mode marker on a
# separate mixed-case fixture; the earlier bidirectional test stays unchanged.
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-find-case"
xdotool key --clearmodifiers Return
wait_title 'Find Case Fixture Ready'
xdotool windowsize "$window" 320 590
wait_compact_test_width 320
xdotool mousemove --window "$window" 250 340 click 1
case_requests() {
  awk '/GET \/symul-find-case HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"
}
case_sample() {
  local sample
  sample="$(native_colors find-case-metrics 2>"$scratch/find-case-metrics.log")" || return 1
  read -r case_top case_mask case_chrome <<< "$sample"
}
stable_case() {
  local expected="$1" panel="$2" matches=0
  for _ in {1..60}; do
    if case_sample && (( case_mask == expected )) &&
      { { [[ "$panel" == open ]] && (( case_top >= case_origin + 18 )); } ||
        { [[ "$panel" == closed ]] && (( case_top == case_origin )); }; }; then
      matches=$((matches + 1))
      (( matches >= 4 )) && return 0
    else matches=0; fi
    sleep 0.15
  done
  echo "Find case fixture did not settle in the expected native panel and row mask." >&2
  exit 1
}
case_origin=''
for _ in {1..60}; do
  if case_sample && (( case_mask == 0 )); then case_origin="$case_top"; break; fi
  sleep 0.15
done
[[ -n "$case_origin" && "$(case_requests)" == 1 ]]
xdotool key --clearmodifiers ctrl+f
stable_case 0 open
case_badge_normal="$case_chrome"
xdotool key --clearmodifiers ctrl+shift+f
stable_case 0 open
[[ "$case_chrome" != "$case_badge_normal" ]]
xdotool key --clearmodifiers ctrl+f
stable_case 0 open
[[ "$case_chrome" == "$case_badge_normal" ]]
xdotool type --clearmodifiers amber
stable_case 7 open
xdotool key --clearmodifiers ctrl+shift+f
stable_case 5 open
# Repeated invocations select the same mode, not a toggle. These are discrete
# chords from xdotool, not a claim that Xvfb generated an OS repeat event.
xdotool key --clearmodifiers ctrl+shift+f ctrl+shift+f
stable_case 5 open
xdotool key --clearmodifiers ctrl+a
xdotool type --clearmodifiers AMBER
stable_case 2 open
xdotool key --clearmodifiers ctrl+f
stable_case 7 open
xdotool key --clearmodifiers Escape
stable_case 0 closed
[[ "$(case_requests)" == 1 ]]
xdotool key --clearmodifiers j
wait_title 'Find Case Page Focus Restored'
xdotool windowsize "$window" 1000 720
wait_compact_test_width 1000
echo "Native Find at 320px visibly selected Match case and kept the query across explicit mode changes."
# Observe an actual loading subresource while leaving the main document committed.
button_pixels() { native_colors load-button; }

# X11 can report the requested width before the native Views repaint. Require
# the same exact wide palette/crop as every later Reload/Stop observation.
settled_wide_reload_pixels() {
  local sample previous="" same=0
  for _ in {1..40}; do
    [[ "$(xdotool getactivewindow)" == "$window" ]] || return 1
    if sample="$(python3 "$colors" "$window" load-button --concept-rail 2>"$scratch/reload-baseline.log")"; then
      if [[ "$sample" == "$previous" ]]; then same=$((same + 1));
      else same=1; previous="$sample"; fi
      if (( same >= 3 )); then
        printf '%s\n' "$sample"
        return 0
      fi
    else
      same=0
    fi
    sleep 0.15
  done
  echo "The owned wide Reload baseline never reached three matching native paints." >&2
  if [[ -s "$scratch/reload-baseline.log" ]]; then
    tail -c 500 "$scratch/reload-baseline.log" >&2
  fi
  return 1
}
reload_pixels="$(settled_wide_reload_pixels)"
wait_button_pixels() {
  local relation="$1" previous="" same=0 sample
  for _ in {1..60}; do
    if sample="$(button_pixels)"; then
      if [[ "$relation" == reload && "$sample" == "$reload_pixels" ]] ||
         [[ "$relation" == stop && "$sample" != "$reload_pixels" ]]; then
        if [[ "$sample" == "$previous" ]]; then same=$((same + 1));
        else same=1; previous="$sample"; fi
        (( same >= 3 )) && return 0
      else same=0; fi
    fi
    sleep 0.15
  done
  echo "The active tab never displayed the expected $relation button." >&2
  return 1
}
held_hits() { awk '/Held image request entered\./ {n++} END {print n+0}' "$scratch/fixture.log"; }
page_hits() { awk '/GET \/symul-stop HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"; }
wait_held_hits() {
  local expected="$1"
  for _ in {1..60}; do
    (( $(held_hits) >= expected )) && return 0
    sleep 0.15
  done
  echo "The fixture did not start the expected held request." >&2
  return 1
}
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-stop"
xdotool key --clearmodifiers Return
wait_title 'Held Resource Ready'
wait_held_hits 1
wait_button_pixels stop
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
wait_button_pixels reload
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Held Resource Ready'
wait_button_pixels stop
click_native_toolbar load
xdotool mousemove --window "$window" 350 170
wait_button_pixels reload
[[ ! -e "$scratch/release-stop-image" && "$(page_hits)" == 1 ]]
native_colors neutral
click_native_toolbar load
xdotool mousemove --window "$window" 350 170
wait_held_hits 2
wait_button_pixels stop
[[ "$(page_hits)" == 2 ]]
: >"$scratch/release-stop-image"
wait_button_pixels reload
xdotool key --clearmodifiers ctrl+w
wait_title 'Symul | Start'
echo "Native Stop canceled the active held load and a separate Reload fetched it again."

compact_owner() {
  [[ "$(xdotool getactivewindow)" == "$window" &&
     "$(xdotool getwindowpid "$window")" == "$browser_pid" &&
     "$(readlink -f -- "/proc/$browser_pid/exe")" == "$preview_binary" ]]
}
compact_paint() {
  local expected="$1" phase="$2" sample previous="" same=0 category reason
  local -A seen=()
  for _ in {1..40}; do
    if ! compact_owner; then
      printf 'Compact load witness phase=%s category=owner-lost\n' "$phase" >&2
      return 1
    fi
    if sample="$(python3 "$colors" "$window" compact-load-button 2>"$scratch/compact-load.log")"; then
      if [[ "$sample" == "$expected"* ]]; then
        if [[ "$sample" == "$previous" ]]; then same=$((same + 1));
        else same=1; previous="$sample"; fi
        if (( same >= 3 )); then printf '%s\n' "$sample"; return 0; fi
        category=matching-not-stable
      elif [[ "${sample%% *}" == "${expected%% *}" ]]; then
        same=0
        category=other-matching-class
      else
        same=0
        category=other-glyph-class
      fi
    else
      same=0
      reason="$(<"$scratch/compact-load.log")"
      case "$reason" in
        'expected the exact 320px compact client') category=geometry ;;
        'compact glyph has not painted') category=no-glyph ;;
        'compact glyph ink has unexpected bounds') category=ink-bounds ;;
        'unexpected page-load failure notice during ordinary compact Stop') category=page-failure ;;
        *) category=probe-rejected ;;
      esac
    fi
    seen[$category]=$((${seen[$category]:-0} + 1))
    sleep 0.15
  done
  printf 'No stable expected 320px native load glyph: phase=%s' "$phase" >&2
  for category in geometry no-glyph ink-bounds page-failure probe-rejected \
                  other-glyph-class other-matching-class matching-not-stable; do
    if (( ${seen[$category]:-0} > 0 )); then
      printf ' %s=%s' "$category" "${seen[$category]}" >&2
    fi
  done
  printf '\n' >&2
  return 1
}
compact_requests() {
  awk '/GET \/symul-stop-compact HTTP\// {p++}
       /^Compact held image entered\.$/ {i++}
       END {print p+0, i+0}' "$scratch/fixture.log"
}
wait_compact_requests() {
  local expected="$1"
  for _ in {1..40}; do
    compact_owner || return 1
    [[ "$(compact_requests)" == "$expected" ]] && return 0
    sleep 0.15
  done
  echo "Wrong exact ordinary compact Stop/Reload request count." >&2
  return 1
}
press_compact_load() {
  compact_owner && [[ "$(width_now)" == 320 ]] &&
    xdotool mousemove --window "$window" 115 23 && compact_owner &&
    xdotool click 1 && xdotool mousemove --window "$window" 290 170
}

# Keep the earlier wide Stop flow unchanged; use a separate synthetic held
# image and release gate here. Start with a real painted idle compact control.
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
xdotool windowsize "$window" 320 590
wait_compact_test_width 320
xdotool mousemove --window "$window" 290 170
compact_reload="$(compact_paint 'noncross ' idle-baseline)"
xdotool windowsize "$window" 1000 720
wait_compact_test_width 1000
wait_palette dark
compact_owner
[[ "$(compact_requests)" == '0 0' ]]
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-stop-compact"
xdotool key --clearmodifiers Return
wait_title 'Compact Held Resource Ready'
wait_compact_requests '1 1'
wait_button_pixels stop

# Ordinary width crossing must not reload the same mounted document.
xdotool windowsize "$window" 320 590
wait_compact_test_width 320
xdotool mousemove --window "$window" 290 170
compact_paint 'cross ' held-after-narrowing >/dev/null
wait_title 'Compact Held Resource Ready'
[[ "$(compact_requests)" == '1 1' && ! -e "$scratch/release-compact-stop-image" ]]
press_compact_load
compact_paint "$compact_reload" idle-after-stop >/dev/null
wait_title 'Compact Held Resource Ready'
[[ "$(compact_requests)" == '1 1' && ! -e "$scratch/release-compact-stop-image" ]]
press_compact_load
wait_compact_requests '2 2'
compact_paint 'cross ' held-after-reload >/dev/null
[[ "$(compact_requests)" == '2 2' && ! -e "$scratch/release-compact-stop-image" ]]
: >"$scratch/release-compact-stop-image"
compact_paint "$compact_reload" idle-after-release >/dev/null
wait_title 'Compact Held Resource Ready'
[[ "$(compact_requests)" == '2 2' ]]
compact_owner
xdotool key --clearmodifiers ctrl+w
wait_title 'Symul | Start'
compact_owner
echo "320px Stop after narrowing canceled the owned held load without a request; separate compact Reload fetched exactly once."
timeout 5 xdotool windowactivate --sync "$window" key ctrl+w
wait_browser_exit 'Ctrl+W on the last tab'

# A separate launch checks the currently attached Alloy view's default
# attachment handling without sharing a download directory or changing CEF policy.
# Keep Chromium's Linux singleton socket below the Unix path limit.
download_case="$scratch/d"
download_home="$download_case/home"
download_destination="$download_home/Downloads"
mkdir -p "$download_destination" "$download_case"/{config,data,cache,state,run,tmp,cwd}
chmod 700 "$download_case/run"
printf '%s\n' 'XDG_DOWNLOAD_DIR="$HOME/Downloads"' >"$download_case/config/user-dirs.dirs"

alloy_payload_bytes=$((${#alloy_payload} + 1))
alloy_staging_deadline=0
alloy_observed_staging=''
alloy_staging_lstat_race=''
alloy_staging_present=0

check_alloy_download_artifacts() {
  local phase="$1" artifact basename metadata mode bytes links unexpected
  local LC_ALL=C
  alloy_staging_present=0
  # Use lstat (stat without -L). No directories, links, hardlinks, named
  # results or other artifacts are exempt inside the isolated Downloads.
  for artifact in "$download_destination"/* "$download_destination"/.[!.]* "$download_destination"/..?*; do
    [[ -e "$artifact" || -L "$artifact" ]] || continue
    basename="${artifact##*/}"
    if [[ "$phase" != observing || ! "$basename" =~ ^\.org\.chromium\.Chromium\.[A-Za-z0-9]{6}$ ]] ||
       (( SECONDS >= alloy_staging_deadline )); then
      printf 'Unexpected Alloy download artifact in %s phase: %s\n' "$phase" "$artifact" >&2
      return 1
    fi
    if ! metadata="$(stat --printf='%f %s %h' -- "$artifact" 2>/dev/null)"; then
      # A candidate that races out is not a verified staging sample. It
      # cannot count toward the required stable-empty observations either.
      if [[ ! -e "$artifact" && ! -L "$artifact" ]]; then
        alloy_staging_lstat_race=yes
        alloy_staging_present=1
        continue
      fi
      printf 'Could not inspect an Alloy staging path: %s\n' "$artifact" >&2
      return 1
    fi
    read -r mode bytes links <<< "$metadata"
    if [[ ! "$mode" =~ ^[0-9a-f]+$ || ! "$bytes" =~ ^[0-9]+$ || "$links" != 1 ]] ||
       (( (16#$mode & 0170000) != 0100000 || bytes > alloy_payload_bytes )); then
      printf 'Unexpected type or size for an Alloy staging artifact: %s\n' "$artifact" >&2
      return 1
    fi
    alloy_staging_present=1
    alloy_observed_staging=yes
  done

  # The download file implementation can fall back to an ordinary flat
  # temporary file under TMPDIR. A fallback staging file is not exempt.
  # Chromium can also create unrelated temporary directories there.
  unexpected="$(find "$download_case/tmp" -ignore_readdir_race -mindepth 1 -maxdepth 1 \
    ! -type d -name '.org.chromium.Chromium.*' -print -quit)" || return 1
  if [[ -z "$unexpected" ]]; then
    unexpected="$(find "$download_case" -ignore_readdir_race \
      \( -iname '*symul-alloy-default-proof*' -o -iname '*.crdownload' \
        -o -iname '*.part' -o -iname '*.partial' -o -iname '*.download' \) -print -quit)" || return 1
  fi
  if [[ -n "$unexpected" ]]; then
    printf 'Unexpected Alloy named, partial, or out-of-directory output: %s\n' "$unexpected" >&2
    return 1
  fi
}
default_attachment_hits() {
  awk '/"GET \/symul-alloy-default-attachment HTTP\// { n++ } END { print n+0 }' "$scratch/fixture.log"
}
default_page_hits() {
  awk '/"GET \/symul-alloy-default-page HTTP\// { n++ } END { print n+0 }' "$scratch/fixture.log"
}

download_browser="$(realpath -- "$1")"
(
  cd "$download_case/cwd"
  exec env HOME="$download_home" XDG_CONFIG_HOME="$download_case/config" \
    XDG_DATA_HOME="$download_case/data" XDG_CACHE_HOME="$download_case/cache" \
    XDG_STATE_HOME="$download_case/state" XDG_RUNTIME_DIR="$download_case/run" \
    XDG_DOWNLOAD_DIR="$download_destination" TMPDIR="$download_case/tmp" \
    DBUS_SESSION_BUS_ADDRESS="unix:path=$download_case/run/no-session-bus" \
    SYMUL_CHROME_THEME=light LD_PRELOAD="$2" "$download_browser" \
    "--start-url=http://127.0.0.1:$port/symul-alloy-default-page"
) >>"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..120}; do
  if ! kill -0 "$browser_pid" 2>/dev/null; then
    wait "$browser_pid"
    echo "Symul exited before showing the isolated attachment fixture." >&2
    exit 1
  fi
  window="$(xdotool search --onlyvisible --name 'Symul.*Alloy Download Fixture Ready' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" ]] || { echo "No visible window for the isolated Alloy attachment fixture." >&2; exit 1; }
[[ "$(default_page_hits)" == 1 && "$(default_attachment_hits)" == 0 ]]
native_colors attachment-hidden
check_alloy_download_artifacts strict

timeout 5 xdotool windowactivate --sync "$window"
[[ "$(xdotool getactivewindow)" == "$window" ]]
download_height="$(xdotool getwindowgeometry --shell "$window" | awk -F= '$1 == "HEIGHT" { print $2 }')"
download_width="$(xdotool getwindowgeometry --shell "$window" | awk -F= '$1 == "WIDTH" { print $2 }')"
[[ "$download_width" =~ ^[0-9]+$ ]] && (( download_width >= 320 ))
download_x=200
if (( download_width >= 720 )); then download_x=284; fi
[[ "$download_height" =~ ^[0-9]+$ ]] && (( download_height >= 300 ))
# The upper half of the web content is a single large attachment link.
alloy_staging_deadline=$((SECONDS + 10))
xdotool mousemove --window "$window" "$download_x" "$((download_height / 3))" click 1
confirmed_attachment=''
for _ in {1..60}; do
  check_alloy_download_artifacts observing
  if grep -qF 'Alloy fixture attachment headers sent.' "$scratch/fixture.log"; then
    confirmed_attachment=yes
    break
  fi
  kill -0 "$browser_pid" 2>/dev/null
  sleep 0.15
done
[[ "$confirmed_attachment" == yes && "$(default_attachment_hits)" == 1 ]] || {
  echo "No single loopback attachment response followed the native link click." >&2
  exit 1
}

# Require repeated empty samples *before* teardown, while the same browser
# and source window are alive. Seeing any allowed staging resets the count.
stable_alloy_empty=0
for _ in {1..50}; do
  kill -0 "$browser_pid" 2>/dev/null
  xdotool getwindowname "$window" | grep -qF 'Alloy Download Fixture Ready'
  check_alloy_download_artifacts observing
  if (( alloy_staging_present )); then
    stable_alloy_empty=0
  else
    stable_alloy_empty=$((stable_alloy_empty + 1))
    (( stable_alloy_empty >= 20 )) && break
  fi
  sleep 0.10
done
(( stable_alloy_empty >= 20 )) || {
  echo "The Alloy download destination did not remain empty while the browser was alive." >&2
  exit 1
}
check_alloy_download_artifacts strict
notice=''
for _ in {1..40}; do
  if native_colors attachment-visible 2>"$scratch/attachment-notice.log"; then
    notice=yes
    break
  fi
  sleep 0.15
done
[[ "$notice" == yes ]] || { cat "$scratch/attachment-notice.log" >&2; exit 1; }
# A second real pointer action in the original document proves it still responds.
[[ "$(xdotool getactivewindow)" == "$window" ]]
xdotool mousemove --window "$window" "$download_x" "$((download_height * 3 / 4))" click 1
wait_title 'Alloy Source Still Active'
[[ "$(default_page_hits)" == 1 && "$(default_attachment_hits)" == 1 ]]
check_alloy_download_artifacts strict
# Native context menu offers one explicit link action without accepting web popups.
link_target_hits() { awk '/GET \/symul-link-menu-target\?native=1 HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"; }
script_popup_hits() { awk '/GET \/symul-script-popup HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"; }
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-link-menu-source"
xdotool key --clearmodifiers Return
wait_title 'Link Menu Fixture Ready'
native_colors attachment-hidden
echo 'The active native attachment notice appeared after cancellation and cleared on real navigation.'
timeout 5 xdotool windowactivate --sync "$window"
[[ "$(xdotool getactivewindow)" == "$window" ]]
read -r link_width link_height < <(
  xdotool getwindowgeometry --shell "$window" |
    awk -F= '$1 == "WIDTH" { w=$2 } $1 == "HEIGHT" { h=$2 } END { print w,h }'
)
[[ "$link_width" =~ ^[0-9]+$ && "$link_height" =~ ^[0-9]+$ ]] &&
  (( link_width >= 320 && link_height >= 300 ))
# The fixture paints the whole upper web half white, so reuse the native
# pixel edge probe to find the actual page origin below the browser controls.
menu_baseline
[[ "$menu_origin" =~ ^[0-9]+$ ]] && (( menu_origin >= 44 && menu_origin < 160 && link_height - menu_origin >= 160 ))
link_view_height=$((link_height - menu_origin))
link_left=0
if (( link_width >= 720 )); then link_left=252; fi
link_x=$((link_left + (link_width - link_left) / 4))
link_anchor_y=$((menu_origin + link_view_height / 4))
popup_button_y=$((menu_origin + link_view_height * 3 / 4))
echo 'Native link phase: physical scripted-popup attempt (before context menu).'
xdotool mousemove --window "$window" "$link_x" "$popup_button_y" click 1
wait_title 'Script Popup Tried' || {
  if xdotool getwindowname "$window" | grep -qF 'Script Popup Clicked'; then
    echo 'The physical click reached the script handler, but the popup call did not return.' >&2
  else
    echo 'The physical click did not reach the rendered scripted-popup button.' >&2
  fi
  exit 1
}
for _ in {1..10}; do
  [[ "$(script_popup_hits)" == 0 && "$(link_target_hits)" == 0 ]]
  sleep 0.10
done
echo 'Native link phase: dismiss context menu.'
xdotool mousemove --window "$window" "$link_x" "$link_anchor_y" click 3
sleep 0.30
xdotool key --clearmodifiers Escape
wait_title 'Script Popup Tried'
[[ "$(link_target_hits)" == 0 ]]
echo 'Native link phase: select the explicit context-menu command.'
xdotool mousemove --window "$window" "$link_x" "$link_anchor_y" click 3
sleep 0.30
xdotool key --clearmodifiers Home Return
wait_title 'Independent Link Tab Ready'
[[ "$(link_target_hits)" == 1 && "$(script_popup_hits)" == 0 ]]
echo 'Native link phase: return to the original source tab.'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Script Popup Tried'
[[ "$(link_target_hits)" == 1 && "$(script_popup_hits)" == 0 ]]
echo "The native link menu opened one independent tab; web-script popups and dismissal made no target requests."
check_alloy_download_artifacts strict
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'isolated attached Alloy download fixture'
check_alloy_download_artifacts strict
[[ "$(default_page_hits)" == 1 && "$(default_attachment_hits)" == 1 ]]
if [[ "$alloy_observed_staging" == yes ]]; then
  echo "Observed bounded Chromium staging; it cleared while the source browser was alive."
elif [[ "$alloy_staging_lstat_race" == yes ]]; then
  echo "A staging-shaped path disappeared before verification; no staging file was sampled."
else
  echo "No Chromium staging file was sampled during the bounded attachment check."
fi
echo "One native attachment request reached the attached Alloy fixture; its source responded and no download output remained."

# Test title-only fallback and host matching through two distinct live browsers,
# each starting at the native offline page before a genuine network navigation.
env SYMUL_CHROME_THEME=light LD_PRELOAD="$2" "$1" >>"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Start$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]] || {
  echo "No owned Symul Start window for tab hostname matching." >&2
  exit 1
}
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 320 590
wait_compact_test_width 320
host_navigate() {
  xdotool key --clearmodifiers ctrl+l ctrl+a
  xdotool type --clearmodifiers "$1"
  xdotool key --clearmodifiers Return
}
host_navigate "http://localhost:$port/symul-site-path-only-marker?probe=query-only-marker"
wait_title 'Host One Fixture Ready'
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
host_navigate "http://127.0.0.1:$port/symul-site-second"
wait_title 'Host Two Fixture Ready'
host_one_hits() {
  awk '/GET \/symul-site-path-only-marker\?probe=query-only-marker HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"
}
host_two_hits() {
  awk '/GET \/symul-site-second HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"
}
[[ "$(host_one_hits)" == 1 && "$(host_two_hits)" == 1 ]]
menu_baseline

host_search() {
  xdotool key --clearmodifiers ctrl+shift+a
  xdotool type --clearmodifiers "$1"
}
host_picker_still_open() {
  local sample height ink stable=0
  for _ in {1..30}; do
    if sample="$(recent_paint 2>/dev/null)"; then
      read -r height ink <<< "$sample"
      (( height >= 33 )) && stable=$((stable + 1)) || stable=0
      (( stable >= 4 )) && return 0
    else stable=0; fi
    sleep 0.15
  done
  echo "The native tab picker closed on a hostname/path query that should not match." >&2
  return 1
}
host_no_result() {
  host_search "$1"
  xdotool key --clearmodifiers Return
  host_picker_still_open
  wait_title 'Host Two Fixture Ready'
  xdotool key --clearmodifiers Escape
  wait_menu menu-hidden
}
host_search 'localhost'
wait_title 'Host Two Fixture Ready'
xdotool key --clearmodifiers Return
wait_title 'Host One Fixture Ready'
wait_menu menu-hidden
host_search '127.0.0.1'
wait_title 'Host One Fixture Ready'
xdotool key --clearmodifiers Return
wait_title 'Host Two Fixture Ready'
wait_menu menu-hidden
host_no_result 'path-only-marker'
host_no_result 'query-only-marker'

# A real same-document hash navigation produces no positive fresh-frame
# receipt. Its tab must still be searchable by the updated document title.
host_search 'localhost'
xdotool key --clearmodifiers Return
wait_title 'Host One Fixture Ready'
wait_menu menu-hidden
xdotool mousemove --window "$window" 78 "$((menu_origin + 38))" click 1
wait_title 'Host One Same Document'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Host Two Fixture Ready'
host_no_result 'localhost'
host_no_result 'fragment-only-marker'
host_search 'Host One Same Document'
wait_title 'Host Two Fixture Ready'
xdotool key --clearmodifiers Return
wait_title 'Host One Same Document'
[[ "$(host_one_hits)" == 1 && "$(host_two_hits)" == 1 ]]
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'isolated verified tab hostname fixture'
echo 'Native tab picker matched committed loopback hosts without loading either tab again, and kept title-only same-document fallback.'

# A fresh window verifies explicit root capture without a GET, followed by a
# separate deliberate Open. Other fixture paths remain unavailable to capture.
env SYMUL_CHROME_THEME=light LD_PRELOAD="$2" "$1" >>"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Start$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]] || {
  echo "No owned Symul Start window for site-root capture." >&2
  exit 1
}
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 320 590
wait_compact_test_width 320
root_hits() {
  awk '/"GET \/ HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"
}
queried_root_hits() {
  awk '/"GET \/\?probe=unavailable HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"
}
open_empty_root_shelf() {
  menu_baseline
  xdotool key --clearmodifiers alt+f
  wait_menu menu-light
  xdotool key --clearmodifiers --delay 120 Tab Tab Tab space
  # Input → manual Add → Add site; other actions are disabled when empty.
  xdotool key --clearmodifiers --delay 120 Tab Tab space
}
[[ "$(root_hits)" == 0 && "$(queried_root_hits)" == 0 ]]
# Measure the Menu only over the known white synthetic HTTP fixture, not
# the branded offline Start page, whose independent palette is intentional.
host_navigate "http://localhost:$port/?probe=unavailable"
wait_title 'Session Queried Root Ready'
echo 'Native Add site phase: reject a loaded root with a query.'
open_empty_root_shelf
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
wait_title 'Session Queried Root Ready'
[[ "$(root_hits)" == 0 && "$(queried_root_hits)" == 1 ]]
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
host_navigate "http://127.0.0.1:$port/"
wait_title 'Session Site Root Ready'
[[ "$(root_hits)" == 1 ]]
echo 'Native Add site phase: add the exact root twice without opening.'
open_empty_root_shelf
# Add site remains focused; repeat selects the same record but never opens it.
xdotool key --clearmodifiers space
wait_title 'Session Site Root Ready'
[[ "$(root_hits)" == 1 && "$(queried_root_hits)" == 1 ]]
# From Add site, step past Remove and Name to activate Open explicitly.
xdotool key --clearmodifiers --delay 120 shift+Tab shift+Tab shift+Tab space
for _ in {1..40}; do
  [[ "$(root_hits)" == 2 ]] && break
  sleep 0.15
done
[[ "$(root_hits)" == 2 && "$(queried_root_hits)" == 1 ]] || {
  echo "Only an explicit Open should issue the second exact root request." >&2
  exit 1
}
wait_title 'Session Site Root Ready'
xdotool key --clearmodifiers ctrl+w
wait_title 'Session Site Root Ready'
xdotool key --clearmodifiers ctrl+w
wait_title 'Session Queried Root Ready'
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'isolated Session Links exact site-root fixture'
echo 'Native Add site at 320px made no request; only explicit Open loaded the exact eligible site root in another tab.'

# A fresh native session organizer at real compact width. All text and
# requests here belong solely to the owned loopback test profile.
folder_launch() {
  env SYMUL_CHROME_THEME=light LD_PRELOAD="$2" "$1" >>"$scratch/browser.log" 2>&1 &
  browser_pid=$!
  window=''
  for _ in {1..100}; do
    window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Start$' 2>/dev/null | head -n 1 || true)"
    [[ -n "$window" ]] && break
    sleep 0.25
  done
  [[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
  timeout 5 xdotool windowactivate --sync "$window"
  xdotool windowsize "$window" 320 590
  wait_compact_test_width 320
}
folder_open_shelf() {
  menu_baseline
  xdotool key --clearmodifiers alt+f
  wait_menu menu-light
  xdotool key --clearmodifiers --delay 120 Tab Tab Tab space
}
folder_text() {
  local row="$1" expected="$2"
  for _ in {1..24}; do
    if python3 "$(dirname "$0")/linux-session-links-text.py" "$window" "$menu_origin" "$row" "$expected" 2>"$scratch/folder-text.log"; then
      return 0
    fi
    sleep 0.12
  done
  cat "$scratch/folder-text.log" >&2
  return 1
}
folder_click() {
  [[ "$(xdotool getactivewindow)" == "$window" ]]
  xdotool mousemove --window "$window" "$1" "$((menu_origin + $2))" click 1
}
folder_unfiled_hits() {
  awk '/"GET \/symul-folder-unfiled HTTP\// {n++} END {print n+0}' "$scratch/fixture.log"
}
folder_before="$(root_hits)"
folder_launch "$1" "$2"
host_navigate "http://127.0.0.1:$port/"
wait_title 'Session Site Root Ready'
[[ "$(root_hits)" == "$((folder_before + 1))" && "$(folder_unfiled_hits)" == 0 ]]
folder_open_shelf
folder_text 3 'no session links'
xdotool type --clearmodifiers "http://localhost:$port/symul-folder-unfiled"
folder_click 280 45
folder_text 3 '1 1'
folder_text 3 'localhost'
folder_click 208 17
folder_text 0 'session folders'
folder_text 3 'no session folder'
xdotool type --clearmodifiers 'Field notes'
folder_click 266 73
folder_text 2 'folder field notes'
folder_click 208 17
folder_text 0 'session links'
folder_text 3 '1 1'
folder_text 3 'localhost'
folder_click 208 17
folder_text 2 'folder field notes'
folder_click 140 101
folder_text 0 'foldered links'
folder_text 3 'no session links'
folder_click 279 129
folder_text 3 '1 1'
folder_text 3 '127001'
[[ "$(root_hits)" == "$((folder_before + 1))" && "$(folder_unfiled_hits)" == 0 ]]
folder_click 100 45
xdotool type --clearmodifiers "http://localhost:$port/symul-folder-unfiled"
folder_click 280 45
folder_text 2 'link already in another folder'
folder_text 3 '1 1'
folder_text 3 '127001'
[[ "$(root_hits)" == "$((folder_before + 1))" && "$(folder_unfiled_hits)" == 0 ]]
folder_click 80 129
for _ in {1..40}; do
  [[ "$(root_hits)" == "$((folder_before + 2))" ]] && break
  sleep 0.15
done
[[ "$(root_hits)" == "$((folder_before + 2))" && "$(folder_unfiled_hits)" == 0 ]]
wait_title 'Session Site Root Ready'
wait_menu menu-hidden
folder_open_shelf
folder_text 0 'foldered links'
folder_click 208 17
folder_text 2 'folder field notes'
folder_click 48 101
folder_text 0 'session links'
folder_text 3 '1 1'
folder_text 3 'localhost'
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'isolated Session Links folder fixture'

folder_launch "$1" "$2"
host_navigate "http://127.0.0.1:$port/symul-smoke"
wait_title 'Local Fixture Ready'
folder_open_shelf
folder_text 3 'no session links'
folder_click 208 17
folder_text 3 'no session folder'
[[ "$(root_hits)" == "$((folder_before + 2))" && "$(folder_unfiled_hits)" == 0 ]]
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'fresh window after Session Links folder fixture'
echo 'Native 320px Session Links folders verified explicit selection, duplicate isolation, explicit Open, and a clean fresh window.'

# Optional, offline Start guidance, using a fresh exact browser session.
source "$(dirname "$0")/linux-start-guide-fixture.sh"
linux_start_guide_smoke "$1" "$2"

# Independent real-browser receipt for bulk review, no product fixture bridge.
source "$(dirname "$0")/linux-session-bulk-smoke.sh"
linux_session_bulk_smoke "$1" "$2"

# Verify that one already-mounted browser fills the entire managed deck while
# the native window and existing controls change size.
env SYMUL_CHROME_THEME=light LD_PRELOAD="$2" "$1" "--start-url=http://127.0.0.1:$port/symul-content-deck-one" >>"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Content Deck One$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 1000 720
wait_compact_test_width 1000
xdotool mousemove --window "$window" 350 265

deck_paint() {
  local width="$1" fixture="$2" min_top="$3" max_top="$4" sample top span previous="" stable=0
  local -a layout=()
  if [[ "$width" == 1000 ]]; then layout=(--concept-rail); fi
  for _ in {1..45}; do
    if sample="$(python3 "$(dirname "$0")/linux-deck-paint.py" "$window" "$width" "$fixture" "${layout[@]}" 2>"$scratch/deck-paint.log")"; then
      read -r top span <<< "$sample"
      if (( top < min_top || top > max_top )); then stable=0
      elif [[ "$sample" == "$previous" ]]; then stable=$((stable + 1))
      else stable=1; previous="$sample"; fi
      if (( stable >= 3 )); then printf '%s\n' "$sample"; return 0; fi
    else stable=0; fi
    sleep 0.15
  done
  cat "$scratch/deck-paint.log" >&2
  printf 'The real fixture page did not fill the %spx managed deck.\n' "$width" >&2
  return 1
}
deck_wide="$(deck_paint 1000 one 0 220)"
read -r deck_top deck_height <<< "$deck_wide"
xdotool key --clearmodifiers alt+f
deck_menu="$(deck_paint 1000 one "$((deck_top + 24))" 220)"
read -r menu_top menu_height <<< "$deck_menu"
(( menu_top >= deck_top + 24 && menu_top + menu_height == deck_top + deck_height ))
xdotool key --clearmodifiers Escape
[[ "$(deck_paint 1000 one "$deck_top" "$deck_top")" == "$deck_wide" ]]
xdotool key --clearmodifiers ctrl+f
deck_find="$(deck_paint 1000 one "$((deck_top + 18))" 220)"
read -r find_top find_height <<< "$deck_find"
(( find_top >= deck_top + 18 && find_top + find_height == deck_top + deck_height ))
xdotool key --clearmodifiers Escape
[[ "$(deck_paint 1000 one "$deck_top" "$deck_top")" == "$deck_wide" ]]

xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
host_navigate "http://127.0.0.1:$port/symul-content-deck-two"
wait_title 'Content Deck Two'
[[ "$(deck_paint 1000 two "$deck_top" "$deck_top")" == "$deck_wide" ]]
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Content Deck One'
[[ "$(deck_paint 1000 one "$deck_top" "$deck_top")" == "$deck_wide" ]]

xdotool windowsize "$window" 320 590
wait_compact_test_width 320
deck_narrow="$(deck_paint 320 one 0 220)"
read -r narrow_top _narrow_height <<< "$deck_narrow"
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Content Deck Two'
[[ "$(deck_paint 320 two "$narrow_top" "$narrow_top")" == "$deck_narrow" ]]
xdotool windowsize "$window" 1000 720
wait_compact_test_width 1000
[[ "$(deck_paint 1000 two "$deck_top" "$deck_top")" == "$deck_wide" ]]
xdotool key --clearmodifiers ctrl+w
wait_title 'Content Deck One'
[[ "$(deck_paint 1000 one "$deck_top" "$deck_top")" == "$deck_wide" ]]
[[ "$(grep -cF 'GET /symul-content-deck-one HTTP/' "$scratch/fixture.log")" == 1 ]]
[[ "$(grep -cF 'GET /symul-content-deck-two HTTP/' "$scratch/fixture.log")" == 1 ]]
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'isolated full-size managed web deck'
echo "The active native page filled the whole deck after resize, Menu, Find, switching, and close without reloading."

# Verify keyboard delivery to the actual projected live page after forward
# cycling. Existing native address focus remains a separate control path.
env SYMUL_CHROME_THEME=light LD_PRELOAD="$2" "$1" "--start-url=http://127.0.0.1:$port/symul-focus-owner-one" >>"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Focus Owner One Ready$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 320 590
wait_compact_test_width 320
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
host_navigate "http://127.0.0.1:$port/symul-focus-owner-two"
wait_title 'Focus Owner Two Ready'
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Focus Owner One Ready'
xdotool mousemove --window "$window" 190 236 click 1
xdotool key --clearmodifiers j
wait_title 'Focus Owner One Confirmed'
xdotool key --clearmodifiers --delay 0 ctrl+Tab k
wait_title 'Focus Owner Two Confirmed'
xdotool key --clearmodifiers ctrl+shift+Tab
wait_title 'Focus Owner One Confirmed'

xdotool key --clearmodifiers ctrl+Tab
wait_title 'Focus Owner Two Confirmed'
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-unused-address-draft"
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Focus Owner One Confirmed'
xdotool key --clearmodifiers m
wait_title 'Focus Owner One After Editor'
[[ "$(grep -cF 'GET /symul-focus-owner-one HTTP/' "$scratch/fixture.log")" == 1 ]]
[[ "$(grep -cF 'GET /symul-focus-owner-two HTTP/' "$scratch/fixture.log")" == 1 ]]
! grep -qF 'GET /symul-unused-address-draft' "$scratch/fixture.log" || exit 1
tab_digit 6 'Focus Owner One After Editor'
xdotool key --clearmodifiers j
wait_title 'Focus Owner One Confirmed'
# The title changes only after the target receives the next trusted page key.
xdotool key --clearmodifiers --delay 0 ctrl+2 n
wait_title 'Focus Owner Two After Digit'
xdotool key --clearmodifiers --delay 0 ctrl+1 p
wait_title 'Focus Owner One After Digit'
[[ "$(grep -cF 'GET /symul-focus-owner-one HTTP/' "$scratch/fixture.log")" == 1 ]]
[[ "$(grep -cF 'GET /symul-focus-owner-two HTTP/' "$scratch/fixture.log")" == 1 ]]
echo 'The first physical key after a numeric tab selection reached the exact live target.'
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-tab-digit-native-draft"
xdotool key --clearmodifiers ctrl+2
wait_title 'Focus Owner One After Digit'
! grep -qF 'GET /symul-tab-digit-native-draft' "$scratch/fixture.log" || exit 1
xdotool key --clearmodifiers Return
wait_title 'Tab Digit Draft Submitted'
[[ "$(grep -cF 'GET /symul-tab-digit-native-draft HTTP/' "$scratch/fixture.log")" == 1 ]]
echo 'A missing numeric slot kept page focus, and the native address draft submitted only on Enter.'
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'isolated live keyboard focus ownership'
echo 'Physical forward cycling delivered the next key to the live target; reverse cycling and the discarded address draft remained separate.'

# Product (not fixture executable) history labels and filter, in the real window.
env SYMUL_CHROME_THEME=light LD_PRELOAD="$2" "$1" >>"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Start$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 320 590
for _ in {1..40}; do
  [[ "$(width_now)" == 320 ]] && break
  sleep 0.15
done
[[ "$(width_now)" == 320 ]]
host_navigate "http://127.0.0.1:$port/symul-product-history-alpha?private-marker-history"
wait_title 'History Alpha'
host_navigate "http://localhost:$port/symul-product-history-beta"
wait_title 'History Beta'
host_navigate "http://127.0.0.1:$port/symul-product-history-gamma"
wait_title 'History Gamma'
host_navigate "http://localhost:$port/symul-product-history-current"
wait_title 'History Current'
product_history_counts() {
  local expected="$1" count
  count="$(grep -cF '"GET /symul-product-history-' "$scratch/fixture.log" || true)"
  [[ "$count" == "$expected" ]] || {
    echo 'Product History unexpectedly fetched a fixture page.' >&2
    return 1
  }
}
product_history_counts 4
for path in 'alpha?private-marker-history' beta gamma current; do
  [[ "$(grep -cF "\"GET /symul-product-history-$path HTTP/" "$scratch/fixture.log")" == 1 ]]
done
history_probe="$(dirname "$0")/linux-history-text.py"
history_edge() { python3 "$history_probe" "$window" edge; }
wait_history_text() {
  local phase="$1" edge="" previous="" stable=0
  for _ in {1..36}; do
    if edge="$(history_edge 2>"$scratch/history-probe.log")" &&
      python3 "$history_probe" "$window" "$edge" "$phase" 2>"$scratch/history-probe.log"; then
      if [[ "$edge" == "$previous" ]]; then stable=$((stable + 1))
      else stable=1; previous="$edge"; fi
      if (( stable >= 2 )); then printf '%s\n' "$edge"; return 0; fi
    else stable=0; fi
    sleep 0.15
  done
  cat "$scratch/history-probe.log" >&2
  printf 'Product History did not render the expected %s phase.\n' "$phase" >&2
  return 1
}
click_history_menu_item() {
  wait_menu menu-light
  local menu_edge light dark
  read -r menu_edge light dark <<< "$(menu_metrics)"
  (( menu_edge >= menu_origin + 54 ))
  xdotool mousemove --window "$window" 175 "$((menu_edge - 18))" click 1
  xdotool mousemove --window "$window" 20 410
}
menu_baseline
xdotool key --clearmodifiers alt+f
click_history_menu_item
history_all="$(wait_history_text all)"
echo 'Product History painted the exact three prior labels in order.'
xdotool type --clearmodifiers 'Beta'
history_beta="$(wait_history_text beta)"
(( history_all - history_beta == 52 ))
xdotool key --clearmodifiers Return
[[ "$(wait_history_text beta)" == "$history_beta" ]]
wait_title 'History Current'
product_history_counts 4
xdotool key --clearmodifiers ctrl+a
xdotool type --clearmodifiers 'private-marker-history'
history_none="$(wait_history_text none)"
(( history_beta - history_none == 26 ))
xdotool key --clearmodifiers ctrl+a
xdotool type --clearmodifiers 'History Current'
[[ "$(wait_history_text none)" == "$history_none" ]]
wait_title 'History Current'
product_history_counts 4
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
# Escape restores the exact Menu trigger. A fresh open clears the query.
xdotool key --clearmodifiers space
click_history_menu_item
[[ "$(wait_history_text all)" == "$history_all" ]]
xdotool mousemove --window "$window" 125 "$((history_all - 64))" click 1
wait_title 'History Current'
product_history_counts 4
xdotool key --clearmodifiers ctrl+l
wait_menu menu-hidden
wait_title 'History Current'
product_history_counts 4
# An actual same-document address change must discard a displayed snapshot
# even while focus remains in the browser-owned History filter.
base_edge="$(history_edge)"
xdotool mousemove --window "$window" 85 "$((base_edge + 25))" click 1
wait_title 'History Current Armed'
menu_baseline
xdotool key --clearmodifiers alt+f
click_history_menu_item
wait_history_text all >/dev/null
wait_title 'History Current Changed'
wait_menu menu-hidden
product_history_counts 4
echo 'Product History cleared when the actual current page changed its fragment.'
# A fresh confirmed page in a separate tab has no earlier eligible visits.
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
host_navigate "http://127.0.0.1:$port/symul-product-history-beta"
wait_title 'History Beta'
product_history_counts 5
menu_baseline
xdotool key --clearmodifiers alt+f
click_history_menu_item
wait_history_text empty >/dev/null
xdotool key --clearmodifiers Escape
wait_menu menu-hidden
product_history_counts 5
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'isolated read-only product tab history'
echo 'Product History verified painted ordering, filter counts, no raw query or current result, focus reset, fresh-tab emptiness, and no navigation.'

# Local open-tab address suggestions. Typing, highlighting and dismissal stay
# in the window and fetch nothing; only explicit Enter or a click switches.
env SYMUL_CHROME_THEME=light LD_PRELOAD="$2" "$1" "--start-url=http://127.0.0.1:$port/symul-omni-alpha" \
  >>"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Omni Alpha Ready$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
host_navigate "http://127.0.0.1:$port/symul-omni-bravo"
wait_title 'Omni Bravo Ready'
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
host_navigate "http://127.0.0.1:$port/symul-omni-charlie"
wait_title 'Omni Charlie Ready'
# A fourth tab stays on the address-less Start page; it is never suggested.
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
xdotool key --clearmodifiers ctrl+shift+Tab
wait_title 'Omni Charlie Ready'
# Keep the pointer over the page so no row is hovered while sampling paint.
xdotool mousemove --window "$window" 500 560
omni_requests() { grep -cF 'GET /symul-omni-' "$scratch/fixture.log" || true; }
# Every fixture request, including favicons, once late page requests settle.
settled_requests() {
  local previous='' current
  for _ in {1..20}; do
    current="$(grep -cF '"GET /' "$scratch/fixture.log" || true)"
    [[ "$current" == "$previous" ]] && { printf '%s\n' "$current"; return 0; }
    previous="$current"
    sleep 0.5
  done
  echo 'Fixture requests did not settle before the suggestion checks.' >&2
  return 1
}
expect_no_new_requests() {
  local count
  count="$(grep -cF '"GET /' "$scratch/fixture.log" || true)"
  [[ "$count" == "$1" ]] || {
    printf 'Address suggestions fetched while previewing: expected %s requests, saw %s.\n' "$1" "$count" >&2
    exit 1
  }
}
expect_omni_requests() {
  local count
  count="$(omni_requests)"
  [[ "$count" == "$1" ]] || {
    printf 'Address suggestions changed fixture requests: expected %s, saw %s.\n' "$1" "$count" >&2
    exit 1
  }
}
still_title() {
  local title
  title="$(xdotool getwindowname "$window")"
  [[ "$title" == "Symul | $1" ]] || {
    printf 'Address suggestions changed the active tab: expected %s, saw %s.\n' "$1" "$title" >&2
    exit 1
  }
}
# Sample the owned Xvfb window just below the 46 px toolbar. A row spans the
# full width; the tab strip's selected chip is too narrow to look like one.
# The palette follows the window's seeded chrome theme (light by default).
omni_theme=light
omni_paint() {
  if [[ "$1" == hidden-start ]] &&
     [[ "$(xdotool getactivewindow)" != "$window" ||
        "$(xdotool getwindowfocus -f)" != "$window" ||
        "$(xdotool getwindowpid "$window")" != "$browser_pid" ||
        "$(xdotool getwindowname "$window")" != 'Symul | Start' ]]; then
    echo 'Start suggestion paint requires the focused owned Start window.' >&2
    return 1
  fi
  python3 - "$window" "$(width_now)" "$1" "$omni_theme" <<'PY'
import ctypes
import os
import sys

window, width, mode, theme = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3], sys.argv[4]
if not os.environ.get("DISPLAY") or not 600 <= width <= 1100:
    raise SystemExit("suggestion probe needs a wide Xvfb window")
if mode == "hidden-start" and width != 700:
    raise SystemExit("Start suggestion paint needs the exact compact 700px resize.")

x = ctypes.CDLL("libX11.so.6")
pointer, xid, integer, unsigned = ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [ctypes.c_char_p], pointer
x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [pointer], integer
x.XGetImage.argtypes = [pointer, xid, integer, integer, unsigned, unsigned, xid, integer]
x.XGetImage.restype = pointer
x.XGetPixel.argtypes, x.XGetPixel.restype = [pointer, integer, integer], xid
x.XDestroyImage.argtypes, x.XDestroyImage.restype = [pointer], integer
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("could not open the dedicated display")

# In the measured concept layout, suggestions follow the true y=83
# toolbar boundary. Do not count its white chrome as a suggestion row.
TOP, BAND, LEFT = (83 if width >= 720 else 40), 200, 12
ROW, SELECTED = {"light": (0xFFFFFF, 0xE7DEF4), "dark": (0x24212F, 0x392E50)}[theme]
try:
    span = width - 2 * LEFT
    origin = 0 if mode == "hidden-start" else LEFT
    capture_width = width if mode == "hidden-start" else span
    image = x.XGetImage(display, window, origin, TOP, capture_width, BAND, xid(-1), 2)
    if not image:
        raise SystemExit("could not read the owned Symul window")
    try:
        def pixel_at(xx, yy):
            return x.XGetPixel(image, xx - origin, yy - TOP) & 0xFFFFFF

        start_edge = None
        if mode == "hidden-start":
            # Suggestion rows are above the native tab strip, not inside the
            # browser document. Its white rows and Start's white canvas cannot
            # be distinguished by color alone. Prove the body starts here from
            # the known tab-strip color and the CSS text-free 16px left margin.
            margin = (6, 9, 12)
            anchor = TOP + BAND - 24
            canvas = {pixel_at(xx, yy) for xx in margin for yy in range(anchor, anchor + 8)}
            if len(canvas) != 1 or not canvas <= {0xFFFFFF, 0x202124}:
                raise SystemExit("Start body canvas was not observed.")
            canvas = canvas.pop()
            edge = anchor
            while edge > TOP + 2 and all(pixel_at(xx, edge - 1) == canvas for xx in margin):
                edge -= 1
            preceding = {pixel_at(xx, yy) for xx in margin for yy in (edge - 2, edge - 1)}
            if (not TOP + 6 <= edge <= TOP + BAND - 70
                    or preceding != {0xF3F2F8 if theme == "light" else 0x181620}
                    or any(pixel_at(xx, yy) != canvas for xx in margin
                           for yy in range(edge, TOP + BAND))):
                raise SystemExit(f"Distinct native-strip to Start-canvas edge not observed: {edge}.")
            # Corroborate the Start heading/hint geometry independently of the
            # edge and of the suggestion-row classifier. Reject any third line.
            bands = []
            for yy in range(edge, TOP + BAND):
                ink = [xx for xx in range(LEFT, width - 22) if pixel_at(xx, yy) != canvas]
                if not ink:
                    continue
                row = yy - edge
                if not bands or row > bands[-1][3]:
                    bands.append([ink[0], row, ink[-1] + 1, row + 1])
                else:
                    bounds = bands[-1]
                    bounds[0], bounds[2], bounds[3] = (
                        min(bounds[0], ink[0]), max(bounds[2], ink[-1] + 1), row + 1
                    )
            if len(bands) != 2:
                raise SystemExit(f"Start heading/hint paint not corroborated: {len(bands)} bands.")
            heading, hint = bands
            if (heading[1] > 11 or hint[3] > 54
                    or not 14 <= heading[3] - heading[1] <= 24
                    or not 10 <= hint[3] - hint[1] <= 20
                    or not 0 < hint[1] - heading[3] <= 18
                    or any(abs((left + right) / 2 - width / 2) > 11
                           for left, _, right, _ in bands)):
                raise SystemExit(f"Start heading/hint paint was outside its expected band: {bands}.")
            start_edge = edge

        lines, dominant = [], []
        for row in range(BAND):
            pixels = [pixel_at(LEFT + column, TOP + row) for column in range(0, span, 2)]
            plain = sum(pixel == ROW for pixel in pixels) / len(pixels)
            selected = sum(pixel == SELECTED for pixel in pixels) / len(pixels)
            kind = "W" if plain >= 0.55 else "S" if selected >= 0.55 else "-"
            if start_edge is not None and TOP + row >= start_edge:
                # Do not turn the proven Start body into false plain rows.
                # A selection-color line is never exempted.
                kind = "S" if selected >= 0.55 else "-"
            lines.append(kind)
            common = max(set(pixels), key=pixels.count)
            dominant.append(f"{common:06x}@{100 * pixels.count(common) // len(pixels)}")
    finally:
        x.XDestroyImage(image)
finally:
    x.XCloseDisplay(display)

# The list is the longest unbroken run of full-width row lines.
start, length, run = 0, 0, 0
for index, kind in enumerate(lines + ["-"]):
    if kind != "-":
        run += 1
        continue
    if run > length:
        start, length = index - run, run
    run = 0
block = lines[start:start + length]
highlighted = block.count("S")
first = next((offset for offset, kind in enumerate(block) if kind == "S"), None)
summary = f"top={TOP + start} rows={length} highlighted={highlighted} first={first}"
runs, previous, count = [], None, 0
for color in dominant + [None]:
    if color == previous:
        count += 1
        continue
    if previous is not None:
        runs.append(f"{count}x{previous}")
    previous, count = color, 1
summary += " map=" + ",".join(runs[:24])
if mode in {"hidden", "hidden-start"}:
    ok = length <= 12 and lines.count("S") <= 2
    if start_edge is not None:
        summary += f" start-edge={start_edge}"
else:
    count, selection = mode.split(":")
    count = int(count)
    ok = 30 * count - 4 <= length <= 30 * count + 8
    if selection == "none":
        ok = ok and lines.count("S") <= 2
    else:
        expected = 2 + 30 * int(selection)
        ok = ok and 22 <= highlighted <= 30 and first is not None and abs(first - expected) <= 4
print(summary)
raise SystemExit(0 if ok else 1)
PY
}
wait_omni_paint() {
  local mode="$1" last='not painted' stable=0
  for _ in {1..40}; do
    if last="$(omni_paint "$mode" 2>&1)"; then
      stable=$((stable + 1))
      (( stable >= 2 )) && return 0
    else
      stable=0
    fi
    sleep 0.15
  done
  printf 'Address suggestions did not paint %s: %s\n' "$mode" "$last" >&2
  return 1
}
wait_omni_paint hidden
expect_omni_requests 3

# Typing shows only the other matching tab; arrows highlight without a switch.
quiet_requests="$(settled_requests)"
xdotool key --clearmodifiers ctrl+l
xdotool type --clearmodifiers 'OMNI BRAVO'
wait_omni_paint 1:none
xdotool key --clearmodifiers Down
wait_omni_paint 1:0
xdotool key --clearmodifiers Down
wait_omni_paint 1:none
xdotool key --clearmodifiers Up
wait_omni_paint 1:0
sleep 0.5
still_title 'Omni Charlie Ready'
expect_omni_requests 3
expect_no_new_requests "$quiet_requests"
xdotool key --clearmodifiers Return
wait_title 'Omni Bravo Ready'
wait_omni_paint hidden
expect_omni_requests 3
echo 'Address suggestions highlighted an open tab without switching, then Enter switched to it.'

# The first Escape hides the list and keeps focus plus the typed query.
xdotool key --clearmodifiers ctrl+l
xdotool type --clearmodifiers 'omni'
wait_omni_paint 2:none
xdotool key --clearmodifiers Down Down
wait_omni_paint 2:1
xdotool key --clearmodifiers Escape
wait_omni_paint hidden
still_title 'Omni Bravo Ready'
xdotool type --clearmodifiers ' alpha'
wait_omni_paint 1:none
# With the list hidden, Escape reverts the field and returns focus to the page.
xdotool key --clearmodifiers Escape
wait_omni_paint hidden
xdotool key --clearmodifiers Escape
still_title 'Omni Bravo Ready'
xdotool key --clearmodifiers j
wait_title 'Omni Bravo Reverted'
expect_omni_requests 3
echo 'Escape hid the suggestions first, kept the typed query, then reverted to the page.'

# Enter with no highlighted row submits the typed address, never row zero.
xdotool key --clearmodifiers ctrl+l
xdotool type --clearmodifiers "http://127.0.0.1:$port/symul-omni-"
wait_omni_paint 2:none
xdotool key --clearmodifiers Down Up
wait_omni_paint 2:none
xdotool key --clearmodifiers Return
wait_title 'Omni Raw Submitted'
wait_omni_paint hidden
[[ "$(grep -cF '"GET /symul-omni- HTTP/' "$scratch/fixture.log")" == 1 ]]
expect_omni_requests 4
echo 'Enter without a highlight followed the normal address submit path.'

# A resized window reflows the list; a pointer click on a row switches tabs.
xdotool key --clearmodifiers ctrl+l
xdotool type --clearmodifiers 'charlie'
wait_omni_paint 1:none
xdotool windowsize "$window" 700 590
for _ in {1..40}; do
  [[ "$(width_now)" == 700 ]] && break
  sleep 0.15
done
[[ "$(width_now)" == 700 ]]
wait_omni_paint 1:none
still_title 'Omni Raw Submitted'
xdotool mousemove --window "$window" 300 62 click 1
wait_title 'Omni Charlie Ready'
xdotool mousemove --window "$window" 400 560
wait_omni_paint hidden
expect_omni_requests 4
echo 'A pointer click on a suggestion switched to that open tab without a fetch.'

# Start placeholders never match, and a tab switch dismisses a visible list.
xdotool key --clearmodifiers ctrl+l
xdotool type --clearmodifiers 'start'
wait_omni_paint hidden
xdotool key --clearmodifiers Down Return
sleep 0.5
still_title 'Omni Charlie Ready'
xdotool key --clearmodifiers ctrl+a
xdotool type --clearmodifiers 'omni'
wait_omni_paint 2:none
xdotool key --clearmodifiers ctrl+Tab
wait_title 'Symul | Start'
wait_omni_paint hidden-start
expect_omni_requests 4
for path in alpha bravo charlie; do
  [[ "$(grep -cF "\"GET /symul-omni-$path HTTP/" "$scratch/fixture.log")" == 1 ]]
done
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'isolated local open-tab address suggestions'
echo 'Address suggestions matched only other open tabs and never navigated on preview.'

# The dark window seed paints the same list in the dark chrome palette. Only
# colors change: highlighting, Escape, Enter and requests stay identical.
omni_base="$(omni_requests)"
env SYMUL_CHROME_THEME=dark LD_PRELOAD="$2" "$1" "--start-url=http://127.0.0.1:$port/symul-omni-alpha" \
  >>"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Omni Alpha Ready$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
host_navigate "http://127.0.0.1:$port/symul-omni-bravo"
wait_title 'Omni Bravo Ready'
xdotool key --clearmodifiers ctrl+t
wait_title 'Symul | Start'
host_navigate "http://127.0.0.1:$port/symul-omni-charlie"
wait_title 'Omni Charlie Ready'
xdotool mousemove --window "$window" 500 560
omni_theme=dark
wait_omni_paint hidden
expect_omni_requests "$((omni_base + 3))"
quiet_requests="$(settled_requests)"
xdotool key --clearmodifiers ctrl+l
xdotool type --clearmodifiers 'omni'
wait_omni_paint 2:none
# The visible list is not painted with the light row colors.
omni_theme=light
omni_paint hidden >/dev/null || {
  echo 'Dark address suggestions still used the light row palette.' >&2
  exit 1
}
omni_theme=dark
xdotool key --clearmodifiers Down
wait_omni_paint 2:0
xdotool key --clearmodifiers Down
wait_omni_paint 2:1
xdotool key --clearmodifiers Down
wait_omni_paint 2:none
xdotool key --clearmodifiers Up
wait_omni_paint 2:1
sleep 0.5
still_title 'Omni Charlie Ready'
expect_no_new_requests "$quiet_requests"
xdotool key --clearmodifiers Escape
wait_omni_paint hidden
still_title 'Omni Charlie Ready'
xdotool type --clearmodifiers ' alpha'
wait_omni_paint 1:none
xdotool key --clearmodifiers Down
wait_omni_paint 1:0
sleep 0.5
still_title 'Omni Charlie Ready'
expect_no_new_requests "$quiet_requests"
xdotool key --clearmodifiers Return
wait_title 'Omni Alpha Ready'
wait_omni_paint hidden
expect_omni_requests "$((omni_base + 3))"
omni_theme=light
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
wait_browser_exit 'isolated dark open-tab address suggestions'
echo 'Dark address suggestions painted the dark palette; highlighting made no request and Enter switched to the highlighted tab.'
