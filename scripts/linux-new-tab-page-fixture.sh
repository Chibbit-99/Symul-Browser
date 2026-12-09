#!/usr/bin/env bash
# Run with: xvfb-run -a -s '-screen 0 1200x800x24 -nolisten tcp' bash "$0" /absolute/symul /absolute/cef/libcef.so
# Ordinary Linux browser path. No test hooks, real profiles, or non-loopback URLs.
set -euo pipefail
phase=startup
fail() { printf 'New-tab mode (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul binary and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -s ${XAUTHORITY:-/dev/null} ]] ||
  fail 'Run in an authenticated private Xvfb as an ordinary user.'
for tool in python3 xdotool openbox timeout; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
# The rail fixture owns and stops a separate native browser and Openbox
# session before this fixture starts its own processes on the same Xvfb.
phase=rail-new-tab
env -u LD_PRELOAD -u LD_LIBRARY_PATH python3 -IB "$here/linux-rail-new-tab-fixture.py" "$@"
phase=startup
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-new-tab-mode.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local status=$? pid
  trap - EXIT
  if (( status )); then printf 'New-tab mode failed at %s.\n' "$phase" >&2; fi
  for pid in "$browser" "$server" "$wm"; do
    [[ -n "$pid" ]] || continue
    kill "$pid" 2>/dev/null || true
    for _ in {1..20}; do
      jobs -pr | grep -Fxq -- "$pid" || break
      sleep 0.1
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
    wait "$pid" 2>/dev/null || true
  done
  rm -rf -- "$scratch"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
wait_for() {
  local end=$((SECONDS + $1)); shift
  while (( SECONDS < end )); do
    if "$@"; then return 0; fi
    sleep 0.15
  done
  return 1
}
xdo() { timeout -k 1s 3s xdotool "$@"; }
env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 3s 240s python3   "$here/linux-offline-x11-ready.py" start "$scratch/wm" "$(type -P openbox)" >"$scratch/wm.log" 2>&1 &
wm=$!
owns_wm() {
  local pid
  [[ -s "$scratch/wm" ]] && kill -0 "$wm" 2>/dev/null || return 1
  pid=$(cat -- "$scratch/wm") || return 1
  [[ "$pid" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  timeout -k 1s 2s python3 "$here/linux-offline-x11-ready.py" verify "$pid" >/dev/null 2>&1
}
wait_for 25 owns_wm || fail 'Missing the owned private display manager.'
: >"$scratch/requests"
python3 -u - "$scratch" <<'SERVER' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock
import sys

root = Path(sys.argv[1])
routes = {
    "/source": "New Tab Source",
    "/other": "Other New Tab Source",
    "/typed": "Typed From New Tab",
}
lock = Lock()


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        route = self.path if (
            self.path in routes and
            self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        ) else "unexpected"
        with lock, (root / "requests").open("a", encoding="ascii") as log:
            print(route, file=log)
        if route == "unexpected":
            self.send_error(409)
            return
        html = """<!doctype html><meta charset=utf-8><title>TITLE</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html{background:#1d7358}</style>
""".replace("TITLE", routes[route]).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(html)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(html)


with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    pending = root / ".port-stage"
    pending.write_text(str(server.server_port), encoding="ascii")
    pending.replace(root / "port")
    server.serve_forever()
SERVER
server=$!
wait_for 8 test -s "$scratch/port"
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( 10#$port <= 65535 )) || fail 'Invalid fixture port.'
root="http://127.0.0.1:$port"
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light   "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$root/source"   >"$scratch/browser.log" 2>&1 &
browser=$!

owned() { [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser" ]]; }
at() { owns_wm && owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus -f) == "$1" ]]; }
front() { owns_wm && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
key() { at "$1" && xdo key --clearmodifiers "$2"; }
fill() { at "$1" && xdo type --clearmodifiers "$2"; }
point() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1" && xdo click 1; }
title() { owned "$1" && [[ $(xdo getwindowname "$1" 2>/dev/null) == "Symul | $2" ]]; }
find_title() {
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" 2>/dev/null || true)
  [[ ${#hits[@]} == 1 && ${hits[0]} =~ ^[1-9][0-9]*$ ]] && owned "${hits[0]}" || return 1
  found=${hits[0]}
}
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
deck() {
  local out; local -a extra=()
  if [[ "$2" == 1000 ]]; then extra=(--concept-rail); fi
  at "$1" && out=$(timeout -k 1s 3s python3 - "$here/linux-deck-paint.py" "$1" "$2" "${extra[@]}" \
    2>"$scratch/paint.log" <<'DECK'
import runpy
import sys
path, window, width, *extra = sys.argv[1:]
sys.argv[:] = [path, window, width, "one", *extra]
module = runpy.run_path(path)
module["main"].__globals__["SCAN_ROWS"] = 420
module["main"]()
DECK
  ) || return 1
  [[ "$out" =~ ^([0-9]{2,3})\ [0-9]{3}$ ]] || return 1
  top=${BASH_REMATCH[1]}
}
edge() { deck "$1" "$2" && (( top == $3 )); }
raised() { deck "$1" "$2" && (( top >= $3 + $4 && top <= $3 + $5 )); }
wide_menu() {
  wait_for 8 deck "$1" 1000 || return 1
  base=$top
  key "$1" alt+f && wait_for 8 raised "$1" 1000 "$base" 95 114 || return 1
  menu_edge=$top
}
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='wide ordinary window starts in Guide'
wait_for 25 find_title 'New Tab Source' || fail 'The original ordinary owner did not start.'
first=$found
front "$first" && xdo windowsize "$first" 1000 650 && wait_for 8 deck "$first" 1000 ||
  fail 'The exact wide fixture viewport did not settle.'
baseline=/source
requests_are "$baseline"

# Ctrl+N is a BrowserView shortcut, not an X-window or address-field shortcut.
# The settled page deck and exact active owner bound this click to web content.
phase='focus the original ordinary page for Ctrl+N'
(( top < 420 )) && point "$first" 500 420 &&
  at "$first" && title "$first" 'New Tab Source' && requests_are "$baseline" ||
  fail 'Could not select the original owned page without navigation.'
phase='open the second ordinary window with Ctrl+N'
key "$first" ctrl+n || fail 'Could not send Ctrl+N to the selected ordinary client.'
wait_for 12 find_title Start || fail 'Ctrl+N did not produce a visible, uniquely owned Guide window.'
other=$found
[[ "$other" != "$first" ]] || fail 'The normal windows did not get distinct identities.'
front "$other" && key "$other" ctrl+l && key "$other" ctrl+a &&
  fill "$other" "$root/other" && key "$other" Return &&
  wait_for 8 title "$other" 'Other New Tab Source' || fail 'Could not prepare the independent window.'
baseline+=$'\n/other'
requests_are "$baseline"

phase='the real wide Menu keyboard path turns Minimal on without navigation'
front "$first" && wide_menu "$first" ||
  fail 'Could not open the owned wide Menu.'
# The exact stock first command is New tab. The mode is the last button in
# the preceding window row, so reverse traversal reaches it without a click.
key "$first" shift+Tab && key "$first" space && wait_for 8 edge "$first" 1000 "$base" &&
  title "$first" 'New Tab Source' && requests_are "$baseline" ||
  fail 'Keyboard mode activation changed the document or did not close the Menu.'
key "$first" ctrl+t && wait_for 8 title "$first" 'New Tab' && requests_are "$baseline" ||
  fail 'Ctrl+T did not open the selected fixed offline Minimal tab.'
# Start typing directly, proving the existing Ctrl+T address-focus path.
fill "$first" "$root/typed" && key "$first" Return &&
  wait_for 10 title "$first" 'Typed From New Tab' ||
  fail 'The new offline tab did not retain address focus.'
baseline+=$'\n/typed'
requests_are "$baseline"

phase='the other ordinary window still opens Guide'
front "$other" && key "$other" ctrl+t && wait_for 8 title "$other" Start &&
  title "$first" 'Typed From New Tab' && requests_are "$baseline" ||
  fail 'The Minimal choice escaped its owning ordinary window.'

phase='compact stock Menu new-tab and live-picker new-tab share the choice'
front "$first" && key "$first" ctrl+w && wait_for 8 title "$first" 'New Tab Source' &&
  xdo windowsize "$first" 320 650 && wait_for 8 deck "$first" 320 ||
  fail 'The owned original tab could not settle in compact chrome.'
compact_base=$top
key "$first" alt+f && wait_for 8 raised "$first" 320 "$compact_base" 95 114 &&
  key "$first" space && wait_for 8 title "$first" 'New Tab' && requests_are "$baseline" ||
  fail 'The unchanged compact Menu did not apply the window’s Minimal choice.'
key "$first" ctrl+w && wait_for 8 title "$first" 'New Tab Source' &&
  wait_for 8 edge "$first" 320 "$compact_base" &&
  key "$first" ctrl+shift+a && wait_for 8 raised "$first" 320 "$compact_base" 30 110 &&
  key "$first" Tab && key "$first" Return &&
  wait_for 8 title "$first" 'New Tab' && requests_are "$baseline" ||
  fail 'The trusted live-picker new-tab command did not use Minimal.'
point "$first" 180 420 && key "$first" alt+Home &&
  wait_for 8 title "$first" Start && requests_are "$baseline" ||
  fail 'The existing Home did not still open the full offline Start document.'

phase='return to wide chrome and restore Guide by pointer'
key "$first" ctrl+w && wait_for 8 title "$first" 'New Tab Source' &&
  xdo windowsize "$first" 1000 650 && wide_menu "$first" ||
  fail 'Could not reopen the wide Menu for the original owner.'
# Window row: stock ≤552px + 126px Home, then 152px for New tabs.
point "$first" 752 "$((base + 18))" &&
  wait_for 8 edge "$first" 1000 "$base" && requests_are "$baseline" &&
  key "$first" ctrl+t && wait_for 8 title "$first" Start &&
  title "$other" Start && requests_are "$baseline" ||
  fail 'The wide mode control did not restore Guide, or affected another window.'

phase='normal close of both ordinary windows'
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 15 browser_gone ||
  fail 'The two ordinary owners did not close normally.'
wait "$browser"
browser=''
requests_are "$baseline"
printf 'New-tab mode: exact wide keyboard/pointer setting, compact Menu and picker, address focus, Home and two ordinary windows.\n'
