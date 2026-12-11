#!/usr/bin/env bash
# Run with: xvfb-run -a -s '-screen 0 1200x800x24 -nolisten tcp' bash "$0" /absolute/symul /absolute/cef/libcef.so
# Ordinary Linux browser path. No test hooks, real profiles, or non-loopback URLs.
set -euo pipefail
phase=startup
fail() { printf 'Home settings (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul binary and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -s ${XAUTHORITY:-/dev/null} ]] ||
  fail 'Run in an authenticated private Xvfb as an ordinary user.'
for tool in python3 xdotool openbox timeout; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-home.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local status=$? pid
  trap - EXIT
  if (( status )); then printf 'Home settings failed at %s.\n' "$phase" >&2; fi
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
    "/source": "Home Source", "/other": "Home Other", "/launch": "Launch Home",
    "/selected?fixture=chosen": "Selected Home", "/other-home": "Other Home",
    "/not-applied": "Should Not Load",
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
<body tabindex="0">
<script>
if (location.pathname === "/launch" && location.hash === "#reviewed") document.title += " reviewed";
if (location.pathname === "/selected" && location.hash === "#exact") document.title += " exact";
if (location.pathname === "/selected" && location.hash === "#exactly") document.title += " revised";
document.addEventListener("click", event => {
  if (location.pathname === "/selected" && event.isTrusted && event.shiftKey) {
    location.hash = "navigated";
    document.title = "Selected Home navigated";
  }
});
document.addEventListener("keydown", event => {
  if (event.isTrusted && event.repeat && event.key === "Enter" &&
      event.target === document.body && document.title === "Selected Home navigated") {
    document.title = "Selected Home genuine repeat";
  }
});
document.addEventListener("keyup", event => {
  if (event.isTrusted && event.key === "Enter" && document.title === "Selected Home genuine repeat") {
    document.title = "Selected Home navigated";
  }
});
</script>""".replace("TITLE", routes[route]).encode("ascii")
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
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light   "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$root/source"   "--home-url=$root/launch" >"$scratch/browser.log" 2>&1 &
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
form() {
  wide_menu "$1" &&
    # The wide stock action bounds place Home settings after 552px of controls.
    point "$1" 607 "$((base + 18))" &&
    wait_for 8 raised "$1" 1000 "$menu_edge" 86 101
}
restore_probe() {
  local raw
  at "$1" && raised "$1" 1000 "$menu_edge" 86 101 &&
    raw=$(timeout -k 1s 5s python3 - "$here/linux-omnibox-surface-fixture.py" "$1" "$top" "$2" \
      2>"$scratch/restore-paint.log" <<'RESTORE'
import re
import runpy
import subprocess
import sys

helper, xid, edge, mode = sys.argv[1:]
xid, edge = int(xid), int(edge)
frame = runpy.run_path(helper)["NativeFrame"]()
try:
    assert frame.bounds(xid) == (1000, 650, 24) and 239 < edge < 310
    # Four 26-DIP action slots; existing first three are 104px with
    # 6px gaps and 8px insets. Last slot is 112px, 4px above deck edge.
    rects = {"button": (338, edge-28, 112, 22, "restoresaved"),
             "url": (8, edge-90, 400, 22, "restoredsavedhomethiswindowonly"),
             "start": (8, edge-90, 400, 22, "restoredofflinestartthiswindowonly")}
    x, y, w, h, expected = rects[mode]
    image = frame.capture(xid, 1000, x, y, w, h)
    scale = 4
    rows = []
    for row in image:
        rgb = bytes(c for p in row for c in
                    ((p >> 16)&255, (p >> 8)&255, p&255)*scale)
        rows.extend([rgb]*scale)
    ppm = f"P6\n{w*scale} {h*scale}\n255\n".encode("ascii") + b"".join(rows)
    out = subprocess.run(["tesseract", "stdin", "stdout", "--psm", "7", "tsv"],
                         input=ppm, capture_output=True, check=True, timeout=3)
    words = [p for line in out.stdout.decode("utf-8").splitlines()
             if len(p := line.split("\t")) == 12 and p[0] == "5" and p[11].strip()]
    observed = re.sub("[^a-z]", "", "".join(p[11] for p in words).casefold())
    boxes = [tuple(map(int, fields[6:10])) for fields in words]
    assert observed == expected and boxes, (mode, expected, observed[:70])
    assert all(0 < a < a+c < w*scale and 0 < b < b+d < h*scale for a,b,c,d in boxes)
    left, right = min(v[0] for v in boxes), max(a+c for a, _, c, _ in boxes)
    top, bottom = min(v[1] for v in boxes), max(b+d for _, b, _, d in boxes)
    print(x+(left+right)//(2*scale), y+(top+bottom)//(2*scale))
finally:
    frame.close()
RESTORE
  ) && at "$1" && [[ "$raw" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r restore_x restore_y <<<"$raw"
}
restore_failure() {
  [[ ! -r "$scratch/restore-paint.log" ]] || cat "$scratch/restore-paint.log" >&2
  fail "$*"
}
open_home() {
  point "$1" "$2" 420 && key "$1" alt+Home
}
compact_closed() { deck "$1" 320 && (( top < 116 )); }
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='launch seed is not an implicit navigation'
wait_for 25 find_title 'Home Source' || fail 'Missing the original ordinary client.'
first=$found
front "$first" && xdo windowsize "$first" 1000 650 &&
  wait_for 8 deck "$first" 1000 && requests_are /source ||
  fail 'Launch unexpectedly navigated Home.'
open_home "$first" 500 && wait_for 10 title "$first" 'Launch Home' &&
  requests_are $'/source\n/launch' || fail 'Explicit initial Home was not the launch override.'
baseline=$'/source\n/launch'

phase='reopen the launch-supplied Home and edit its existing value'
form "$first" && key "$first" End && fill "$first" '#reviewed' &&
  key "$first" Tab && key "$first" space && wait_for 8 edge "$first" 1000 "$menu_edge" &&
  key "$first" Escape && wait_for 8 edge "$first" 1000 "$base" &&
  title "$first" 'Launch Home' && requests_are "$baseline" ||
  fail 'Editing the prefilled launch URL did not Apply without navigation.'
key "$first" ctrl+l && key "$first" ctrl+a && fill "$first" "$root/source" &&
  key "$first" Return && wait_for 8 title "$first" 'Home Source' &&
  open_home "$first" 500 && wait_for 8 title "$first" 'Launch Home reviewed' ||
  fail 'Home did not retain the configured launch URL with only the appended fragment.'
baseline+=$'\n/source\n/launch'
requests_are "$baseline" || fail 'Applying the launch URL edit caused an unexpected request.'

phase='two ordinary window owners with different defaults'
key "$first" ctrl+n && wait_for 12 find_title Start ||
  fail 'Could not create a second ordinary owner.'
other=$found
[[ "$other" != "$first" ]]
front "$other" && xdo windowsize "$other" 1000 650 &&
  key "$other" ctrl+l && key "$other" ctrl+a && fill "$other" "$root/other" && key "$other" Return &&
  wait_for 10 title "$other" 'Home Other' || fail 'Could not navigate the independent client.'
baseline+=$'\n/other'
phase='real editor and explicit Apply do not navigate'
front "$first" && form "$first" &&
  fill "$first" "$root/selected?fixture=chosen#exact" && key "$first" Return &&
  wait_for 8 raised "$first" 1000 "$menu_edge" 86 101 && requests_are "$baseline" ||
  fail 'Typing or editor Enter changed Home or dismissed the sheet.'
key "$first" Tab && key "$first" space && wait_for 8 edge "$first" 1000 "$menu_edge" &&
  title "$first" 'Launch Home reviewed' && requests_are "$baseline" ||
  fail 'Explicit Apply changed the document or network.'
key "$first" Escape && wait_for 8 edge "$first" 1000 "$base" ||
  fail 'Escape did not restore the real Menu trigger.'
open_home "$first" 500 && wait_for 10 title "$first" 'Selected Home exact' ||
  fail 'Explicit Home did not navigate the validated address and exact fragment.'
baseline+=$'\n/selected?fixture=chosen'
requests_are "$baseline" && title "$other" 'Home Other' ||
  fail 'The applied Home requested the wrong destination or changed the other owner.'

phase='the other ordinary Home remains independent after Apply'
front "$other" && form "$other" && key "$other" End && fill "$other" '#must-not-append' &&
  key "$other" Tab && key "$other" space &&
  wait_for 8 raised "$other" 1000 "$menu_edge" 86 101 &&
  title "$other" 'Home Other' && requests_are "$baseline" &&
  key "$other" Escape && wait_for 8 edge "$other" 1000 "$base" ||
  fail 'An offline Start editor should not inherit a web address or accept only a fragment.'
open_home "$other" 500 && wait_for 8 title "$other" Start &&
  title "$first" 'Selected Home exact' && requests_are "$baseline" ||
  fail 'Second window inherited the current primary override.'

phase='cancel, invalid Apply, and compact resize retire drafts'
front "$first" && form "$first" && key "$first" End && fill "$first" 'unapplied' &&
  key "$first" Tab && key "$first" Tab && key "$first" Tab && key "$first" space &&
  wait_for 8 edge "$first" 1000 "$menu_edge" &&
  key "$first" Escape && wait_for 8 edge "$first" 1000 "$base" ||
  fail 'Explicit Cancel did not leave the owned Menu unchanged.'
form "$first" && fill "$first" "http://blocked@127.0.0.1:$port/not-applied" &&
  key "$first" Tab && key "$first" space &&
  wait_for 8 raised "$first" 1000 "$menu_edge" 86 101 &&
  key "$first" ctrl+a && fill "$first" "$root/not-applied" &&
  at "$first" && xdo windowsize "$first" 320 650 &&
  wait_for 8 compact_closed "$first" &&
  requests_are "$baseline" ||
  fail 'Invalid Apply or compact resize changed the setting, or left stale chrome.'
key "$first" ctrl+l && key "$first" ctrl+a && fill "$first" "$root/source" &&
  key "$first" Return && wait_for 8 title "$first" 'Home Source' ||
  fail 'Could not prepare the compact test source.'
baseline+=$'\n/source'
open_home "$first" 180 && wait_for 8 title "$first" 'Selected Home exact' ||
  fail 'Compact Home did not preserve the applied value.'
baseline+=$'\n/selected?fixture=chosen'
requests_are "$baseline" || fail 'Compact Home made an unexpected request.'

phase='same-document navigation scrubs an open draft'
front "$first" && xdo windowsize "$first" 1000 650 &&
  wait_for 8 deck "$first" 1000 && form "$first" && fill "$first" "$root/not-applied" &&
  wait_for 8 restore_probe "$first" button ||
  restore_failure 'Could not enter or locate Restore saved in the disposable navigation-cancel draft.'
stale_x=$restore_x stale_y=$restore_y
at "$first" && xdo keydown Shift || fail 'Could not prepare the ordinary page gesture.'
gesture_status=0
point "$first" 500 420 || gesture_status=$?
xdo keyup Shift || fail 'Could not release the fixture modifier.'
(( gesture_status == 0 )) && wait_for 8 title "$first" 'Selected Home navigated' &&
  wait_for 8 edge "$first" 1000 "$base" && point "$first" "$stale_x" "$stale_y" &&
  wait_for 8 edge "$first" 1000 "$base" && requests_are "$baseline" ||
  fail 'Same-document navigation did not retire the painted Restore control or caused a request.'

phase='calibrate real Enter autorepeat on the same synthetic document'
point "$first" 500 420 && xdo keydown Return || fail 'Could not begin a physical Enter.'
observed_repeat=0
wait_for 8 title "$first" 'Selected Home genuine repeat' || observed_repeat=$?
xdo keyup Return || fail 'Could not release Enter after calibration.'
(( observed_repeat == 0 )) && wait_for 8 title "$first" 'Selected Home navigated' &&
  requests_are "$baseline" || fail 'Real owned Enter repeat was not witnessed.'

phase='held Restore saved recovers the exact Home draft without applying or navigating'
form "$first" && fill "$first" "$root/not-applied" &&
  wait_for 8 restore_probe "$first" button ||
  restore_failure 'The Restore saved native button did not paint for the current draft.'
for _ in {1..4}; do key "$first" Tab || fail 'Lost the owned editor during focus traversal.'; done
at "$first" && xdo keydown Return || fail 'Could not begin held Return from the action row.'
sleep 1.15
xdo keyup Return && at "$first" &&
  wait_for 8 restore_probe "$first" url &&
  title "$first" 'Selected Home navigated' && title "$other" Start && requests_are "$baseline" ||
  restore_failure 'Held Restore did not reset only the owned draft without saving or navigating.'

phase='edit the restored exact value without copying the current document'
key "$first" End && fill "$first" 'ly' &&
  key "$first" Tab && key "$first" space && wait_for 8 edge "$first" 1000 "$menu_edge" &&
  key "$first" Escape && wait_for 8 edge "$first" 1000 "$base" &&
  title "$first" 'Selected Home navigated' && requests_are "$baseline" ||
  fail 'Editing the existing override unexpectedly navigated or could not Apply.'
key "$first" ctrl+l && key "$first" ctrl+a && fill "$first" "$root/source" &&
  key "$first" Return && wait_for 8 title "$first" 'Home Source' &&
  open_home "$first" 500 && wait_for 8 title "$first" 'Selected Home revised' ||
  fail 'Home did not preserve the saved path/query/fragment while editing only the fragment.'
baseline+=$'\n/source\n/selected?fixture=chosen'
requests_are "$baseline" || fail 'Applying an existing Home edit caused an unexpected request.'

phase='Use Start is explicit and does not navigate'
form "$first" &&
  key "$first" Tab && key "$first" Tab && key "$first" space &&
  wait_for 8 edge "$first" 1000 "$menu_edge" && key "$first" Escape &&
  wait_for 8 edge "$first" 1000 "$base" && requests_are "$baseline" ||
  fail 'Use Start changed the document or requested a page.'
phase='pointer Restore saved returns to empty offline Start rather than the drafted URL'
form "$first" && fill "$first" "$root/not-applied" &&
  wait_for 8 restore_probe "$first" button && point "$first" "$restore_x" "$restore_y" &&
  wait_for 8 restore_probe "$first" start &&
  key "$first" End && fill "$first" '#must-not-append' &&
  key "$first" Tab && key "$first" space &&
  wait_for 8 raised "$first" 1000 "$menu_edge" 86 101 &&
  title "$first" 'Selected Home revised' && requests_are "$baseline" &&
  key "$first" Escape && wait_for 8 edge "$first" 1000 "$base" ||
  restore_failure 'Restore saved did not leave offline Start as the blank current draft.'
open_home "$first" 500 && wait_for 8 title "$first" Start && requests_are "$baseline" &&
  title "$other" Start || fail 'Use Start did not restore offline Home in only its owner.'

phase='normal close'
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 15 browser_gone ||
  fail 'The two ordinary owners did not close normally.'
wait "$browser"
browser=''
requests_are "$baseline"
printf 'Home settings: two independent ordinary windows, exact URL or Start restored to the draft via held key and pointer, retired target inert, explicit Apply/Cancel/Use Start and unchanged loopback ledger.\n'
