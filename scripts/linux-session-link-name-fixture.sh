#!/usr/bin/env bash
# Ordinary Xvfb acceptance for naming window-local Session Links.
set -euo pipefail
phase='startup'
fail() { printf 'Session Link name (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} && -r "$XAUTHORITY" && -s "$XAUTHORITY" ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-link-name.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Session Link name failed at %s.\n' "$phase" >&2
    for log in requests ocr.log paint.log browser.log wm.log; do
      [[ ! -f "$scratch/$log" ]] || tail -n 18 "$scratch/$log" >&2
    done
  fi
  for pid in "$browser" "$server" "$wm"; do
    [[ -n "$pid" ]] || continue
    kill "$pid" 2>/dev/null || true
    for _ in {1..20}; do
      if ! jobs -pr | grep -Fxq -- "$pid"; then break; fi
      sleep 0.1
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
    wait "$pid" 2>/dev/null || true
  done
  rm -rf -- "$scratch"
  exit "$rc"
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
env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 3s 240s python3 \
  "$here/linux-offline-x11-ready.py" start "$scratch/wm" "$(type -P openbox)" >"$scratch/wm.log" 2>&1 &
wm=$!
owns_wm() {
  local pid
  [[ -s "$scratch/wm" ]] && kill -0 "$wm" 2>/dev/null || return 1
  pid=$(cat -- "$scratch/wm") || return 1
  [[ "$pid" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  timeout -k 1s 2s python3 "$here/linux-offline-x11-ready.py" verify "$pid" >/dev/null 2>&1
}
wait_for 25 owns_wm || fail 'Missing the exact owned window manager.'
: >"$scratch/requests"
python3 -u - "$scratch" <<'SERVER' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock
import sys

root = Path(sys.argv[1])
routes = {"/source": "Choice Source", "/second": "Choice Second", "/a?mark=first": "Choice First Link", "/b?mark=second": "Choice Second Link"}
lock = Lock()

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        route = self.path if (self.path in routes and
                             self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}") else "unexpected"
        with lock, (root / "requests").open("a", encoding="ascii") as record:
            print(route, file=record)
        if route == "unexpected":
            self.send_error(409)
            return
        html = """<!doctype html><meta charset=utf-8><title>TITLE</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html{background:#1d7358}</style>
<script>
if (location.pathname === "/b" && location.hash === "#section") document.title += " exact fragment";
</script>""".replace("TITLE", routes[route]).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(html)))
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
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( 10#$port <= 65535 )) || fail 'Invalid loopback port.'
root="http://127.0.0.1:$port"
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light \
  "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$root/source" \
  >"$scratch/browser.log" 2>&1 &
browser=$!

owned() { [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser" ]]; }
at() { owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus -f) == "$1" ]]; }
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
go() {
  front "$1" && key "$1" ctrl+l && key "$1" ctrl+a &&
    fill "$1" "$root/$2" && key "$1" Return
}
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
deck() {
  local out
  at "$1" && out=$(timeout -k 1s 3s python3 - "$here/linux-deck-paint.py" "$1" \
    2>"$scratch/paint.log" <<'DECK'
import runpy
import sys
path, window = sys.argv[1:]
sys.argv[:] = [path, window, "320", "one"]
module = runpy.run_path(path)
module["main"].__globals__["SCAN_ROWS"] = 335
module["main"]()
DECK
  ) || return 1
  [[ "$out" =~ ^([0-9]{2,3})\ [0-9]{3}$ ]] || return 1
  top=${BASH_REMATCH[1]}
}
edge() { deck "$1" && (( top == $2 )); }
closed() { deck "$1" && (( top < 116 )); }
menu() { key "$1" alt+f && wait_for 8 edge "$1" "$(($2 + 102))"; }
slot() { point "$1" "$2" "$(($3 + 17 + 28 * $4))"; }
links() {
  menu "$1" "$2" && point "$1" 265 "$(($2 + 51))" && wait_for 8 edge "$1" "$(($2 + 146))"
}
add() { slot "$1" 80 "$2" 1 && key "$1" ctrl+a && fill "$1" "$3" && slot "$1" 280 "$2" 1; }

words() {
  at "$1" && timeout -k 1s 3s python3 "$here/linux-session-links-text.py" \
    "$1" "$2" "$3" "$4" >"$scratch/ocr.log" 2>&1
}
selection() {
  at "$1" && timeout -k 1s 3s python3 - "$here/linux-session-links-text.py" "$1" "$2" <<'PY'
import os
import runpy
import sys

path, xid, origin = sys.argv[1:]
os.environ["PYTHONDONTWRITEBYTECODE"] = "1"
model = runpy.run_path(path)
label = model["read_line"](int(xid), int(origin), 3, entry_only=True)
if not label:
    raise SystemExit("owned selection label not yet painted")
print(label)
PY
}
same_selection() { [[ "$(selection "$1" "$2")" == "$3" ]]; }
stable_selection() {
  # Do not accept a single frame from before a supposed no-op gesture.
  for _ in 1 2 3; do same_selection "$@" || return 1; sleep 0.12; done
}
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='open two independently owned 320px windows'
wait_for 25 find_title 'Choice Source' || fail 'Missing the original owned document.'
first=$found
front "$first" && xdo windowsize "$first" 320 620 && wait_for 8 closed "$first" ||
  fail 'Missing the exact narrow viewport.'
base=$top
menu "$first" "$base" && point "$first" 64 "$((base + 18))" && wait_for 12 find_title Start ||
  fail 'New window action did not produce a distinct client.'
other=$found
[[ "$first" != "$other" ]] || fail 'The ordinary window was not distinct.'
go "$other" second && wait_for 8 title "$other" 'Choice Second' &&
  xdo windowsize "$other" 320 620 && wait_for 8 closed "$other" ||
  fail 'Missing the independent source at 320px.'
second_base=$top
baseline=$'/source\n/second'
requests_are "$baseline"

phase='add two existing destinations without opening them'
front "$first" && links "$first" "$base" &&
  add "$first" "$base" "$root/a?mark=first" &&
  add "$first" "$base" "$root/b?mark=second#section" &&
  wait_for 8 words "$first" "$base" 3 '2 2' && requests_are "$baseline" ||
  fail 'Could not add and select exactly two saved links without a request.'
original=$(selection "$first" "$base")
[[ -n "$original" ]]
slot "$first" 24 "$base" 3 && wait_for 8 words "$first" "$base" 3 '1 2' ||
  fail 'Could not confirm the first retained row.'
first_original=$(selection "$first" "$base")
slot "$first" 288 "$base" 3 && wait_for 8 same_selection "$first" "$base" "$original" ||
  fail 'Could not return to the second row.'

phase='physical Page Up and Down in the owned Session Links URL draft'
# Use the exact second URL as an unsubmitted draft. Only a later explicit
# Return may check it against the store, proving the full text and actual
# editor focus survived keyboard paging in the native panel.
slot "$first" 80 "$base" 1 && fill "$first" "$root/b?mark=second#section" &&
  key "$first" Next && stable_selection "$first" "$base" "$original" &&
  key "$first" Prior && wait_for 8 same_selection "$first" "$base" "$first_original" &&
  key "$first" shift+Next && stable_selection "$first" "$base" "$first_original" &&
  key "$first" Prior && stable_selection "$first" "$base" "$first_original" &&
  key "$first" Next && wait_for 8 same_selection "$first" "$base" "$original" &&
  wait_for 8 words "$first" "$base" 2 'link added' &&
  requests_are "$baseline" ||
  fail 'Physical paging changed focus, fetched, wrapped, or acted on a modified key.'
key "$first" Return &&
  wait_for 8 words "$first" "$base" 2 'link already added' &&
  wait_for 8 same_selection "$first" "$base" "$original" &&
  requests_are "$baseline" ||
  fail 'Explicit Return did not receive the exact unchanged URL draft.'

phase='draft is uncommitted; Escape and stale Apply click do nothing'
slot "$first" 132 "$base" 4 && fill "$first" 'Draft notes' &&
  wait_for 8 same_selection "$first" "$base" "$original" && key "$first" Escape &&
  slot "$first" 206 "$base" 1 && wait_for 8 same_selection "$first" "$base" "$original" &&
  requests_are "$baseline" || fail 'Typing, Escape, or a stale editor coordinate changed the saved row.'

phase='invalid explicit Apply preserves row and destination'
slot "$first" 132 "$base" 4 && fill "$first" 'bad://name' &&
  slot "$first" 207 "$base" 1 &&
  wait_for 8 words "$first" "$base" 2 'use up to 20 plain characters' &&
  wait_for 8 same_selection "$first" "$base" "$original" &&
  key "$first" Escape && requests_are "$baseline" ||
  fail 'Invalid name changed the row or retired the editor.'

phase='physical Apply publishes only the name, then explicit blank clears it'
slot "$first" 132 "$base" 4 && fill "$first" 'Beta Notes' &&
  slot "$first" 207 "$base" 1 && wait_for 8 words "$first" "$base" 3 'beta notes 127001' &&
  wait_for 8 words "$first" "$base" 2 'link name saved' && requests_are "$baseline" ||
  fail 'Could not read the newly painted saved display name.'
slot "$first" 132 "$base" 4 && key "$first" ctrl+a && key "$first" BackSpace &&
  slot "$first" 207 "$base" 1 && wait_for 8 words "$first" "$base" 2 'link name cleared' &&
  wait_for 8 same_selection "$first" "$base" "$original" && requests_are "$baseline" ||
  fail 'Blank Apply did not restore the exact original address fallback.'
slot "$first" 132 "$base" 4 && fill "$first" 'Beta Notes' &&
  slot "$first" 207 "$base" 1 && wait_for 8 words "$first" "$base" 3 'beta notes 127001' &&
  slot "$first" 24 "$base" 3 &&
  wait_for 8 same_selection "$first" "$base" "$first_original" &&
  slot "$first" 288 "$base" 3 && wait_for 8 words "$first" "$base" 3 'beta notes 127001' ||
  fail 'Saving a name changed earlier row or ordinal selection.'

phase='same-scope chooser displays name while other window stays empty'
slot "$first" 154 "$base" 0 && wait_for 8 words "$first" "$base" 2 'beta notes 127001' &&
  key "$first" Escape && wait_for 8 words "$first" "$base" 3 'beta notes 127001' ||
  fail 'Chooser did not retain and display the selected name.'
front "$other" && links "$other" "$second_base" &&
  wait_for 8 words "$other" "$second_base" 3 'no session links' &&
  slot "$other" 80 "$second_base" 1 && key "$other" Prior && key "$other" Next &&
  wait_for 8 words "$other" "$second_base" 3 'no session links' &&
  key "$other" Escape && wait_for 8 edge "$other" "$second_base" &&
  key "$other" Prior && key "$other" Next &&
  wait_for 8 edge "$other" "$second_base" && title "$other" 'Choice Second' &&
  requests_are "$baseline" ||
  fail 'Name, destination, or keyboard paging leaked into the other window or past Escape.'

phase='only explicit Open visits the same original query and fragment'
front "$first" && wait_for 8 words "$first" "$base" 3 'beta notes 127001' &&
  slot "$first" 73 "$base" 4 && wait_for 10 title "$first" 'Choice Second Link exact fragment' &&
  requests_are "$baseline"$'\n/b?mark=second' &&
  title "$other" 'Choice Second' ||
  fail 'Open did not load precisely the old stored address once.'
front "$other" && key "$other" alt+F4 && wait_for 10 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 15 browser_gone ||
  fail 'Ordinary close did not drain the two owned windows.'
wait "$browser"
browser=''
requests_are "$baseline"$'\n/b?mark=second'
echo 'Session Link name at 320px: cancel, invalid input, scoped name, clear, exact original Open and window isolation.'
echo 'Native Session Links Page keys kept the URL draft, stayed within the active list, and only explicit Open fetched.'
