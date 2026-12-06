#!/usr/bin/env bash
# Read only same-title, two-origin picker rows in an ordinary isolated native browser.
set -euo pipefail
phase='startup'
fail() { printf 'Same-title picker hosts (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-picker-same-title-host.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Same-title picker hosts failed at %s.\n' "$phase" >&2
    for log in requests paint.log ocr.log browser.log wm.log; do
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
routes = {
    ("127.0.0.1", "/alpha-path?private=orchid"): ("Twin Page", "Picked Alpha"),
    ("localhost", "/beta-path?private=quartz"): ("Twin Page", "Picked Beta"),
    ("127.0.0.1", "/unique"): ("Cedar Page", "Picked Cedar"),
    ("localhost", "/other"): ("Twin Page", "Picked Other"),
}
lock = Lock()

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        host, sep, port = self.headers.get("Host", "").partition(":")
        page = routes.get((host, self.path)) if sep and port == str(self.server.server_port) else None
        with lock, (root / "requests").open("a", encoding="ascii") as record:
            print(f"{host} {self.path}" if page is not None else "unexpected", file=record)
        if page is None:
            self.send_error(409)
            return
        html = """<!doctype html><meta charset=utf-8><title>TITLE</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html { background: #1d7358 }</style>
<script>
document.addEventListener("keydown", event => {
    if (event.key === "u" && event.isTrusted && !event.repeat && !event.ctrlKey &&
        !event.altKey && !event.metaKey && !event.shiftKey) {
        event.preventDefault();
        document.title = "RECEIPT";
    }
});
</script>""".replace("TITLE", page[0]).replace("RECEIPT", page[1]).encode("ascii")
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
wait_for 8 test -s "$scratch/port" || fail 'Missing disposable loopback server.'
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( 10#$port <= 65535 )) || fail 'Invalid loopback port.'
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light \
  "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" \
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
  [[ "$2" == 127.0.0.1 || "$2" == localhost ]] &&
    front "$1" && key "$1" ctrl+l && key "$1" ctrl+a &&
    fill "$1" "http://$2:$port/$3" && key "$1" Return
}
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }

deck() {
  local out
  at "$1" && out=$(timeout -k 1s 3s python3 - "$here/linux-deck-paint.py" "$1" \
    2>"$scratch/paint.log" <<'DECK'
import runpy
import sys
helper, xid = sys.argv[1:]
sys.argv[:] = [helper, xid, "320", "one"]
module = runpy.run_path(helper)
module["main"].__globals__["SCAN_ROWS"] = 335
module["main"]()
DECK
  ) || return 1
  [[ "$out" =~ ^([0-9]{2,3})\ ([0-9]{3})$ ]] || return 1
  top=$((10#${BASH_REMATCH[1]}))
  (( top + 10#${BASH_REMATCH[2]} == 620 ))
}
closed() { deck "$1" && (( top == 86 || top == 87 )); }
edge() { deck "$1" && (( top == $2 )); }
open_picker() {
  wait_for 8 closed "$1" && xdo mousemove --window "$1" 4 20 &&
    key "$1" ctrl+shift+a && at "$1"
}
close_picker() { key "$1" Escape && wait_for 8 closed "$1"; }
open_tab() { key "$1" ctrl+t && wait_for 8 title "$1" Start && go "$1" "$2" "$3"; }
observe() {
  at "$1" || return 1
  timeout -k 1s 8s python3 - "$here/linux-history-text.py" "$@" <<'OBSERVE'
from collections import Counter
import ctypes as c
import os
import re
import runpy
import sys

path, xid, mode, origin, *expectations = sys.argv[1:]
xid, origin = int(xid), int(origin)
if origin not in (86, 87) or not (0 < xid < 2**32):
    raise SystemExit("invalid isolated measure")
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetGeometry.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(ii), c.POINTER(ii)] + [c.POINTER(uu)]*4
x.XGetGeometry.restype = ii
x.XGetImage.argtypes, x.XGetImage.restype = [ptr, wid, ii, ii, uu, uu, wid, ii], ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ii, ii], wid
x.XDestroyImage.argtypes = [ptr]
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("no private display")
env = dict(os.environ, OMP_THREAD_LIMIT="1")

def pixels(left, top, width, height):
    image = x.XGetImage(display, xid, left, top, width, height, wid(-1), 2)
    if not image:
        raise SystemExit("missing owned pixels")
    try:
        return [[x.XGetPixel(image, col, row) & 0xFFFFFF for col in range(width)]
                for row in range(height)]
    finally:
        x.XDestroyImage(image)

def rows_selected():
    read_line = runpy.run_path(path)["optical_line"]
    for index, item in enumerate(expectations):
        chosen, want = item.split(":", 1)
        if chosen not in ("0", "1") or not re.fullmatch(r"[a-z0-9 ]{4,45}", want):
            raise SystemExit("invalid synthetic row expectation")
        # Native picker: 4 px top, 34 px header, 4 px gap, then 28+4 per row.
        pix = pixels(8, origin + 45 + 32*index, 304, 22)
        palette, freq = Counter(color for row in pix for color in row).most_common(1)[0]
        expected = 0xE7DEF4 if chosen == "1" else 0xF3F2F8
        if palette != expected or freq*3 < 2*304*22:
            raise SystemExit(f"Row {index+1} expected color {expected:06x}, got {palette:06x}")
        got = read_line(pix, env)
        if want.startswith("muted 127001 "):
            # The common OCR adapter only normalizes this IPv4 at line start.
            # Handle spacing after the exact existing Mute prefix, not digits.
            got = re.sub(r"^muted 127 *0 *0 *1(?= )", "muted 127001", got)
        if got != want:
            raise SystemExit(f"Row {index+1} expected exact {want!r}, got {got!r}")

try:
    root, px, py, width, height, border, depth = wid(), ii(), ii(), uu(), uu(), uu(), uu()
    if (not x.XGetGeometry(display, xid, *(c.byref(v) for v in (root, px, py, width, height, border, depth)))
            or (width.value, height.value, depth.value) != (320, 620, 24)):
        raise SystemExit("not the exact narrow client")
    if mode != "rows" or not 1 <= len(expectations) <= 4:
        raise SystemExit("invalid probe mode")
    rows_selected()
finally:
    x.XCloseDisplay(display)
OBSERVE
}
witness_rows() {
  local win=$1 count=$2
  shift 2
  deck "$win" && [[ "$count" =~ ^[1-4]$ ]] &&
    (( top - 44 - 32*count == 86 || top - 44 - 32*count == 87 )) &&
    observe "$win" rows "$((top - 44 - 32*count))" "$@" 2>"$scratch/ocr.log"
}

gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='prepare two same-title web tabs and one uniquely titled tab'
wait_for 25 find_title Start || fail 'Missing the unique offline launch client.'
first=$found
# Like the stock verified-host fixture, navigate from an existing Start
# document. A process's first remote URL need not have a prior frame token.
front "$first" && xdo windowsize --sync "$first" 320 620 &&
  go "$first" 127.0.0.1 'alpha-path?private=orchid' &&
  wait_for 8 title "$first" 'Twin Page' && wait_for 8 closed "$first" &&
  point "$first" 160 290 && key "$first" ctrl+shift+m &&
  open_tab "$first" localhost 'beta-path?private=quartz' &&
  wait_for 8 title "$first" 'Twin Page' &&
  open_tab "$first" 127.0.0.1 unique && wait_for 8 title "$first" 'Cedar Page' ||
  fail 'Could not seed the three exact ordinary tabs.'

phase='prepare an unrelated same-title native client and a local hostless Start tab'
wait_for 8 closed "$first" || fail 'Could not qualify the narrow source.'
menu_origin=$top
key "$first" alt+f && wait_for 8 edge "$first" "$((menu_origin+102))" &&
  point "$first" 64 "$((menu_origin+18))" && wait_for 12 find_title Start ||
  fail 'Could not find the independent native window.'
other=$found
[[ "$first" != "$other" ]] && go "$other" localhost other &&
  wait_for 8 title "$other" 'Twin Page' &&
  front "$first" && key "$first" ctrl+t && wait_for 8 title "$first" Start ||
  fail 'Could not qualify isolated same-title and hostless negative controls.'
baseline=$'127.0.0.1 /alpha-path?private=orchid\nlocalhost /beta-path?private=quartz\n127.0.0.1 /unique\nlocalhost /other'
requests_are "$baseline" || fail 'Unexpected fixture visits.'

phase='return to known green Cedar while keeping the hostless Start row'
# Branded Start does not have the fixture's synthetic solid-green paint.
key "$first" ctrl+shift+Tab && wait_for 8 title "$first" 'Cedar Page' &&
  wait_for 8 closed "$first" && requests_are "$baseline" ||
  fail 'Could not reselect the existing green fixture without changing visits.'

phase='exact visible rows show only complete short host names for duplicates'
open_picker "$first" &&
  wait_for 8 witness_rows "$first" 4 '0:muted 127001 twin page' '0:localhost twin page' '1:cedar page' '0:start' &&
  title "$first" 'Cedar Page' && requests_are "$baseline" ||
  fail 'The narrow rows did not keep exact viewport, text, mute or selection boundaries.'

phase='filter and clear retain the hostname label and do not activate'
fill "$first" localhost &&
  wait_for 8 witness_rows "$first" 1 '1:localhost twin page' &&
  key "$first" ctrl+a && key "$first" BackSpace &&
  wait_for 8 witness_rows "$first" 4 '0:muted 127001 twin page' '1:localhost twin page' '0:cedar page' '0:start' &&
  title "$first" 'Cedar Page' && requests_are "$baseline" ||
  fail 'Filtering lost the duplicate identity, leaked another label or switched the page.'

phase='explicitly choose the same-title hostname and verify the original renderer'
fill "$first" localhost &&
  wait_for 8 witness_rows "$first" 1 '1:localhost twin page' &&
  key "$first" Return && wait_for 8 title "$first" 'Twin Page' && wait_for 8 closed "$first" &&
  key "$first" u && wait_for 8 title "$first" 'Picked Beta' &&
  requests_are "$baseline" ||
  fail 'The exact existing localhost renderer, not its same-title sibling, must receive physical u.'

phase='another ordinary window does not inherit duplicate identity'
front "$other" && xdo windowsize "$other" 320 620 && open_picker "$other" &&
  wait_for 8 witness_rows "$other" 1 '1:twin page' && close_picker "$other" &&
  title "$other" 'Twin Page' && title "$first" 'Picked Beta' &&
  requests_are "$baseline" ||
  fail 'The unrelated window received a hostname marker or changed either live page.'

phase='normal close of both owned native windows'
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 12 browser_gone ||
  fail 'The two owned windows did not close normally.'
wait "$browser"
browser=''
requests_are "$baseline" || fail 'Shutdown changed the request ledger.'
echo 'Native picker disambiguated same-title tabs by verified host at 320px, preserved mute/selection, and reached the existing chosen renderer with no new requests.'
