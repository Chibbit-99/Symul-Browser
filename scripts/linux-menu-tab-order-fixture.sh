#!/usr/bin/env bash
# Physical tab order controls on the isolated ordinary Ubuntu menu.
set -euo pipefail
phase='startup'
fail() { printf 'Menu tab order (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-menu-tab-order.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Menu tab order failed at %s.\n' "$phase" >&2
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
routes = {"/a": "Order Alpha", "/b": "Order Beta", "/c": "Order Cedar", "/remote": "Order Remote"}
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
        html = """<!doctype html><meta charset=utf-8><title>ROLE</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html { background: #1d7358 }</style>
""".replace("ROLE", routes[route]).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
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
wait_for 8 test -s "$scratch/port" || fail 'Missing disposable loopback server.'
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( 10#$port <= 65535 )) || fail 'Invalid loopback port.'
root="http://127.0.0.1:$port"
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light \
  "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$root/a" \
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

# The old window row places New window, About and Mute in their established
# slots. Only the two appended slots at x314 and x432 are new.
probe() {
  at "$1" || return 1
  timeout -k 1s 6s python3 - "$@" 2>"$scratch/paint.log" <<'PROBE'
import ctypes as c
import re
import subprocess
import sys

xid, expected_width = map(int, sys.argv[1:3])
if expected_width not in (320, 559, 560) or not 0 < xid < 2**32:
    raise SystemExit("invalid isolated window probe")
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetGeometry.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(ii), c.POINTER(ii)] + [c.POINTER(uu)]*4
x.XGetGeometry.restype = ii
x.XGetImage.argtypes, x.XGetImage.restype = [ptr, wid, ii, ii, uu, uu, wid, ii], ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ii, ii], wid
x.XDestroyImage.argtypes = [ptr]
d = x.XOpenDisplay(None)
if not d:
    raise SystemExit("no dedicated display")

def pixels(left, top, width, height):
    img = x.XGetImage(d, xid, left, top, width, height, wid(-1), 2)
    if not img:
        raise SystemExit("could not read exact synthetic pixels")
    try:
        return [[x.XGetPixel(img, u, v) & 0xFFFFFF for u in range(width)] for v in range(height)]
    finally:
        x.XDestroyImage(img)

def start(stripe):
    for y in range(38, len(stripe)-9):
        if all(pixel == 0x1D7358 for row in stripe[y:y+10] for pixel in row):
            return y
    return None

def word_box(rows, left, top, label):
    width, height, scale = len(rows[0]), len(rows), 4
    data = b"".join(
        bytes(v for p in row for v in (((p >> 16)&255, (p >> 8)&255, p&255)*scale))*scale
        for row in rows
    )
    data = f"P6\n{width*scale} {height*scale}\n255\n".encode("ascii") + data
    response = subprocess.run(["tesseract", "stdin", "stdout", "--psm", "7", "tsv"],
                              input=data, capture_output=True, timeout=2, check=True)
    words = [f for line in response.stdout.decode().splitlines()
             if len(f := line.split("\t")) == 12 and f[0] == "5"]
    text = "".join(re.sub(r"[^a-z]", "", f[11].casefold()) for f in words)
    if text != label or not words:
        raise SystemExit(f"expected synthetic label {label!r}, saw {text!r}")
    boxes = [tuple(int(f[i]) for i in (6, 7, 8, 9)) for f in words]
    lx, ty = min(b[0] for b in boxes), min(b[1] for b in boxes)
    rx, by = max(b[0]+b[2] for b in boxes), max(b[1]+b[3] for b in boxes)
    if not (2*scale <= lx < rx <= (width-2)*scale and scale <= ty < by <= (height-1)*scale):
        raise SystemExit("expected complete native control text")
    return left+(lx+rx)//(2*scale), top+(ty+by)//(2*scale)

try:
    root, dx, dy = wid(), ii(), ii()
    width, height, border, depth = uu(), uu(), uu(), uu()
    if not x.XGetGeometry(d, xid, *(c.byref(v) for v in (root, dx, dy, width, height, border, depth))):
        raise SystemExit("missing exact client geometry")
    if (width.value, height.value, depth.value) != (expected_width, 620, 24):
        raise SystemExit(f"invalid client geometry: {width.value}x{height.value}x{depth.value}")
    edges = [start(pixels(pos, 0, 8, 220)) for pos in (4, expected_width-12)]
    if edges[0] is None or edges[0] != edges[1]:
        raise SystemExit(f"disagreeing solid fixture edges: {edges}")
    edge = edges[0]
    for left in (4, expected_width//2-4, expected_width-12):
        for top in (edge+12, 608):
            if any(p != 0x1D7358 for row in pixels(left, top, 8, 8) for p in row):
                raise SystemExit("fixture paint did not reach the expected full viewport")
    if len(sys.argv) == 3:
        print(edge)
    else:
        base, mode = int(sys.argv[3]), sys.argv[4]
        if base not in (86, 87) or edge != base+102:
            raise SystemExit(f"expected unchanged menu height at base {base}, got {edge}")
        if mode == "covered":
            if expected_width != 559:
                raise SystemExit("wrong cutoff witness width")
            patch = pixels(316, base+6, 225, 24)
            if any(p != 0xF3F2F8 for row in patch for p in row):
                raise SystemExit("tab-order slots still paint below cutoff")
        elif mode in ("earlier", "later"):
            if expected_width != 560 or sys.argv[5] not in ("enabled", "disabled"):
                raise SystemExit("unexpected order witness arguments")
            left = 314 if mode == "earlier" else 432
            patch = pixels(left, base+4, 112, 28)
            foreground = 0x514A61 if sys.argv[5] == "enabled" else 0x6A6374
            if sum(pixel == foreground for row in patch for pixel in row) < 3:
                raise SystemExit(f"did not observe {sys.argv[5]} text in owned {mode} slot")
            print(*word_box(patch, left, base+4, "move"+mode))
        elif mode == "mute":
            if expected_width != 320:
                raise SystemExit("wrong narrow witness width")
            word_box(pixels(244, base+4, 63, 28), 244, base+4, "mute")
        else:
            raise SystemExit("invalid fixture mode")
finally:
    x.XCloseDisplay(d)
PROBE
}
closed() {
  measured=$(probe "$1" "$2") && [[ "$measured" == 86 || "$measured" == 87 ]]
}
menu_edge() {
  local got
  got=$(probe "$1" "$2") && [[ "$got" == "$3" ]]
}
open_menu() {
  wait_for 8 closed "$1" "$2" || return 1
  stock_base=$measured
  key "$1" alt+f && wait_for 8 menu_edge "$1" "$2" "$((stock_base+102))"
}
button_hit() {
  local got
  got=$(probe "$1" 560 "$stock_base" "$2" "$3") &&
    [[ "$got" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r hit_x hit_y <<<"$got"
}
current_page() { title "$1" "$2" && at "$1"; }
open_tab() { key "$1" ctrl+t && wait_for 8 title "$1" Start && go "$1" "$2"; }
step() {
  key "$1" "$2" && wait_for 8 current_page "$1" "$3" && requests_are "$baseline" ||
    fail "Exact tab title or request ledger differed after $2; wanted $3."
}
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='seed three documents and a separate normal window'
wait_for 25 find_title 'Order Alpha' || fail 'Missing the unique source window.'
first=$found
front "$first" && xdo windowsize "$first" 560 620 && wait_for 8 closed "$first" 560 &&
  open_tab "$first" b && wait_for 8 title "$first" 'Order Beta' &&
  open_tab "$first" c && wait_for 8 title "$first" 'Order Cedar' ||
  fail 'Could not seed all three tabs.'
open_menu "$first" 560 && point "$first" 64 "$((stock_base+18))" && wait_for 8 find_title Start ||
  fail 'The established left menu action did not open a normal window.'
other=$found
[[ "$first" != "$other" ]] && go "$other" remote && wait_for 8 title "$other" 'Order Remote' ||
  fail 'Missing the independent native document.'
baseline=$'/a\n/b\n/c\n/remote'
requests_are "$baseline" || fail 'Unexpected setup visits.'

phase='tail edge disables the Move later button before real pointer move'
front "$first" && open_menu "$first" 560 &&
  wait_for 8 button_hit "$first" later disabled &&
  point "$first" "$hit_x" "$hit_y" &&
  wait_for 8 button_hit "$first" later disabled && current_page "$first" 'Order Cedar' &&
  wait_for 8 button_hit "$first" earlier enabled &&
  point "$first" "$hit_x" "$hit_y" && wait_for 8 closed "$first" 560 &&
  current_page "$first" 'Order Cedar' && requests_are "$baseline" ||
  fail 'The disabled edge changed state or the painted earlier action did not close the menu.'
# Order must be A/C/B without switching away from C.
step "$first" ctrl+Tab 'Order Beta'
step "$first" ctrl+shift+Tab 'Order Cedar'

phase='the existing native focus sequence reaches Move later and restores order'
open_menu "$first" 560 && wait_for 8 button_hit "$first" earlier enabled &&
  wait_for 8 button_hit "$first" later enabled &&
  key "$first" shift+Tab && key "$first" Return &&
  wait_for 8 closed "$first" 560 && current_page "$first" 'Order Cedar' ||
  fail 'Physical keyboard did not activate the last enabled wide menu control.'
step "$first" ctrl+Tab 'Order Alpha'

phase='head edge and live width crossing revoke exact former button'
open_menu "$first" 560 && wait_for 8 button_hit "$first" earlier disabled &&
  point "$first" "$hit_x" "$hit_y" && wait_for 8 button_hit "$first" earlier disabled &&
  wait_for 8 button_hit "$first" later enabled ||
  fail 'The first tab left an invalid earlier action.'
stale_x=$hit_x stale_y=$hit_y
xdo windowsize "$first" 559 620 &&
  wait_for 8 probe "$first" 559 "$stock_base" covered &&
  point "$first" "$stale_x" "$stale_y" &&
  wait_for 8 probe "$first" 559 "$stock_base" covered && current_page "$first" 'Order Alpha' &&
  key "$first" Escape && wait_for 8 closed "$first" 559 ||
  fail 'A width-revoked menu button retained paint or click authority.'
step "$first" ctrl+Tab 'Order Beta'

phase='compact stock menu and other window are unchanged'
xdo windowsize "$first" 320 620 && open_menu "$first" 320 &&
  wait_for 8 probe "$first" 320 "$stock_base" mute &&
  key "$first" Escape && wait_for 8 closed "$first" 320 && current_page "$first" 'Order Beta' ||
  fail 'The narrow menu lost its old layout or mute control.'
front "$other" && xdo windowsize "$other" 560 620 && open_menu "$other" 560 &&
  wait_for 8 button_hit "$other" earlier disabled && wait_for 8 button_hit "$other" later disabled &&
  point "$other" "$hit_x" "$hit_y" &&
  wait_for 8 button_hit "$other" later disabled && key "$other" Escape &&
  wait_for 8 closed "$other" 560 && current_page "$other" 'Order Remote' &&
  title "$first" 'Order Beta' && requests_are "$baseline" ||
  fail 'One-window edge controls changed either ordinary document.'

phase='close both exact clients normally'
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 12 browser_gone ||
  fail 'The owned native windows did not close normally.'
wait "$browser"
browser=''
requests_are "$baseline" || fail 'Closing changed the request ledger.'
echo 'Wide native Menu moved a tab earlier and later without activation or reload; exact edge, compact layout, live width revoke and other-window isolation passed.'
