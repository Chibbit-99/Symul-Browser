#!/usr/bin/env bash
# Ordinary Xvfb acceptance for selecting (never opening) a Session Links row.
set -euo pipefail
phase='startup'
fail() { printf 'Session Links chooser (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-link-choice.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Session Links chooser failed at %s.\n' "$phase" >&2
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
routes = {"/source": "Choice Source", "/second": "Choice Second", "/a?mark=first": "Choice First Link"}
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
if (location.pathname === "/a" && location.hash === "#section") document.title += " exact fragment";
</script>""".replace("TITLE", routes[route]).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(html)))
        self.end_headers()
        self.wfile.write(html)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (root / "port").write_text(str(server.server_port), encoding="ascii")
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
choose_edge() { edge "$1" "$(($2 + 34 + 28 * $3))"; }

# Read only known synthetic glyphs in the exact focused client. Nothing is saved.
ocr() {
  at "$1" || return 1
  timeout -k 1s 4s python3 - "$@" 2>"$scratch/ocr.log" <<'OCR'
from collections import Counter
import ctypes as c
import hashlib
import re
import subprocess
import sys

xid, left, top, width = map(int, sys.argv[1:5])
height, zoom = 22, 4
if not (8 <= left < left+width <= 312 and 45 <= top and top+height <= 310):
    raise SystemExit("unexpected chooser clip")
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetImage.argtypes = [ptr, wid, ii, ii, uu, uu, wid, ii]
x.XGetImage.restype = ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ii, ii], wid
x.XDestroyImage.argtypes = [ptr]
d = x.XOpenDisplay(None)
if not d:
    raise SystemExit("no isolated display")
img = x.XGetImage(d, xid, left, top, width, height, wid(-1), 2)
if not img:
    raise SystemExit("no owned chooser pixels")
try:
    pixels = bytearray()
    for v in range(height):
        row = [x.XGetPixel(img, u, v) for u in range(width)]
        scan = bytes(y for p in row for y in (((p >> 16)&255, (p >> 8)&255, p&255)*zoom))
        pixels.extend(scan*zoom)
finally:
    x.XDestroyImage(img)
    x.XCloseDisplay(d)
wanted, mode = sys.argv[5:]
def heading_shape(pixels, width, height, zoom):
    # Disabled heading ink keeps its shape when the flexible header shifts
    # sideways. Compare the same complete native raster, not OCR spelling.
    rows = [[tuple(pixels[i:i+3]) for x in range(width)
             for i in (3 * zoom * (y * width * zoom + x),)]
            for y in range(height)]
    palette = Counter(color for row in rows for color in row)
    background, _ = palette.most_common(1)[0]
    ink = {(x, y) for y, row in enumerate(rows) for x, color in enumerate(row)
           if max(abs(a-b) for a,b in zip(color, background)) >= 36}
    if not ink:
        raise SystemExit("native heading ink missing")
    left, right = min(x for x, _ in ink), max(x for x, _ in ink)
    top, bottom = min(y for _, y in ink), max(y for _, y in ink)
    w, h = right-left+1, bottom-top+1
    if not (left >= 2 and top >= 1 and right <= width-3 and bottom <= height-2
            and 38 <= w <= 103 and 7 <= h <= 19):
        raise SystemExit(f"heading paint is incomplete or outside its clip ({w}x{h})")
    shape = bytes((x, y) in ink for y in range(top, bottom+1) for x in range(left, right+1))
    return f"{w}:{h}:{hashlib.sha256(shape).hexdigest()}"


if mode == "heading":
    print(heading_shape(pixels, width, height, zoom))
    raise SystemExit(0)
if mode == "paint":
    colors = {bytes(pixels[i:i+3]) for i in range(0, len(pixels), 3)}
    if len(colors) < 3:
        raise SystemExit("selected preview text did not paint")
    print(hashlib.sha256(pixels).hexdigest())
    raise SystemExit(0)
ppm = f"P6\n{width*zoom} {height*zoom}\n255\n".encode("ascii") + pixels
out = subprocess.run(["tesseract", "stdin", "stdout", "--psm", "7", "tsv"],
                     input=ppm, capture_output=True, timeout=2, check=True)
words = [f for line in out.stdout.decode().splitlines()
         if len(f := line.split("\t")) == 12 and f[0] == "5"]
caption = re.sub(r"[^0-9a-z]", "", "".join(f[11] for f in words).casefold())
if mode == "route":
    # OCR can split the two strokes of the small 'tt' in http. Accept
    # only that substitution, not any extra suffix after the exact path.
    caption = re.sub(r"^([1-6])h(?:it|ti)p", r"\1http", caption)
if mode not in ("all", "route", "label") or caption != wanted:
    raise SystemExit(f"wanted {wanted!r}, received {caption[:70]!r}")
boxes = [tuple(int(f[i]) for i in (6, 7, 8, 9)) for f in words]
if not boxes or not all(0 <= u < u+w <= width*zoom and 0 <= v < v+h <= height*zoom
                        for u,v,w,h in boxes):
    raise SystemExit("missing or clipped chooser label")
l, t = min(x[0] for x in boxes), min(x[1] for x in boxes)
r, b = max(x[0]+x[2] for x in boxes), max(x[1]+x[3] for x in boxes)
if mode == "label" and not (2*zoom <= l < r <= (width-2)*zoom
                            and zoom <= t < b <= (height-1)*zoom):
    raise SystemExit("chooser header control touches crop edge")
print(left+(l+r)//(2*zoom), top+(t+b)//(2*zoom))
OCR
}
seen() {
  local p
  p=$(ocr "$@") || return 1
  [[ "$p" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r found_x found_y <<<"$p"
}
trigger() { seen "$1" 119 "$(($2 + 6))" 47 list all; }
chooser() {
  wait_for 8 trigger "$1" "$2" && point "$1" "$found_x" "$found_y" &&
    wait_for 8 choose_edge "$1" "$2" "$3" &&
    # At 320px the hidden List leaves a 158px heading and 72px Back
    # after the 6px row gap. Read these separate painted controls.
    wait_for 8 seen "$1" 8 "$(($2 + 6))" 158 chooselink label &&
    wait_for 8 seen "$1" 172 "$(($2 + 6))" 72 back label
}
heading_paint() { ocr "$1" 8 "$(($2 + 6))" "$3" '' heading; }
stable_heading() {
  local shape
  shape=$(heading_paint "$1" "$2" "$3") || return 1
  [[ "$shape" =~ ^[0-9]+:[0-9]+:[a-f0-9]{64}$ && "$shape" != "$4" ]] || return 1
  [[ "$shape" == "$previous_heading" ]] || { previous_heading=$shape; return 1; }
  current_heading=$shape
}
read_heading() {
  local previous_heading=''
  wait_for 8 stable_heading "$1" "$2" "$3" "$4"
}
same_heading() {
  local actual
  actual=$(heading_paint "$1" "$2" "$3") || return 1
  if [[ "$actual" != "$4" ]]; then
    printf 'Heading glyph shape differs: expected %s, actual %s\n' "$4" "$actual"       >"$scratch/ocr.log"
    return 1
  fi
}
selection_paint() { ocr "$1" 65 "$(($2 + 90))" 190 '' paint; }
stable_selection() {
  local digest
  digest=$(selection_paint "$1" "$2") || return 1
  [[ "$digest" =~ ^[a-f0-9]{64}$ && "$digest" != "$3" ]] || return 1
  [[ "$digest" == "$previous_paint" ]] || { previous_paint=$digest; return 1; }
  current_paint=$digest
}
read_selection() {
  local previous_paint=''
  wait_for 8 stable_selection "$1" "$2" "$3"
}
same_selection() { [[ $(selection_paint "$1" "$2") == "$3" ]]; }
shown_row() {
  local ordinal=$3 path=$4
  seen "$1" 8 "$(($2 + 6 + 28 * ordinal))" 304 "${ordinal}http127001${port}${path}" route
}
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

wait_for 25 find_title 'Choice Source' || fail 'Missing the original owned document.'
first=$found
front "$first" && xdo windowsize "$first" 320 620 && wait_for 8 closed "$first" ||
  fail 'Missing the exact narrow viewport.'
base=$top
phase='open an independent normal window before seeding links'
menu "$first" "$base" && point "$first" 64 "$((base + 18))" && wait_for 12 find_title Start ||
  fail 'New window action did not produce a distinct client.'
other=$found
[[ "$first" != "$other" ]] || fail 'The ordinary window was not distinct.'
go "$other" second && wait_for 8 title "$other" 'Choice Second' ||
  fail 'Missing the independent source.'
baseline=$'/source\n/second'
phase='seed one Unfiled link and three same-folder links'
front "$first" && wait_for 8 edge "$first" "$base" && links "$first" "$base" &&
  read_heading "$first" "$base" 155 '' ||
  fail 'Session Links did not open at the established narrow height with a complete heading.'
unfiled_heading=$current_heading
add "$first" "$base" "$root/u?mark=unfiled" &&
  slot "$first" 208 "$base" 0 && wait_for 8 edge "$first" "$((base + 146))" &&
  fill "$first" 'Field notes' && slot "$first" 266 "$base" 2 &&
  wait_for 8 edge "$first" "$((base + 118))" && slot "$first" 138 "$base" 3 &&
  wait_for 8 edge "$first" "$((base + 146))" &&
  wait_for 8 seen "$first" 65 "$((base + 90))" 190 nosessionlinks all &&
  read_heading "$first" "$base" 155 "$unfiled_heading" ||
  fail 'Could not prove the empty folder and its distinct complete native heading.'
folder_heading=$current_heading
add "$first" "$base" "$root/a?mark=first#section" &&
  add "$first" "$base" "$root/b?mark=mid" &&
  add "$first" "$base" "$root/c?mark=last" &&
  read_selection "$first" "$base" '' &&
  wait_for 8 same_heading "$first" "$base" 105 "$folder_heading" &&
  requests_are "$baseline" ||
  fail 'The narrow folder heading or three in-folder records did not paint without a fetch.'
third_paint=$current_paint
slot "$first" 80 "$base" 1 && fill "$first" "$root/d" ||
  fail 'Could not prepare a distinct unsent shelf draft.'

phase='exact same-scope labels and Escape preserve existing selection'
chooser "$first" "$base" 3 &&
  wait_for 8 shown_row "$first" "$base" 1 a &&
  wait_for 8 shown_row "$first" "$base" 2 b &&
  wait_for 8 shown_row "$first" "$base" 3 c &&
  key "$first" Escape && wait_for 8 edge "$first" "$((base + 146))" &&
  wait_for 8 same_selection "$first" "$base" "$third_paint" &&
  chooser "$first" "$base" 3 && point "$first" "$found_x" "$found_y" &&
  wait_for 8 edge "$first" "$((base + 146))" &&
  wait_for 8 same_selection "$first" "$base" "$third_paint" && requests_are "$baseline" ||
  fail 'Chooser did not show only three redacted rows or preserve selection on Escape/Back.'

phase='nonadjacent physical selection and keyboard Enter must not open'
chooser "$first" "$base" 3 && wait_for 8 shown_row "$first" "$base" 1 a ||
  fail 'Missing freshly rendered first row.'
stale_x=$found_x stale_y=$found_y
point "$first" "$stale_x" "$stale_y" && wait_for 8 edge "$first" "$((base + 146))" &&
  read_selection "$first" "$base" "$third_paint" && requests_are "$baseline" ||
  fail 'Physical row did not select the first record without loading it.'
# The chooser returns focus to List. Enter here must reopen it, not Open;
# Tab twice from selected row 1 then Enter must select row 3, not load.
key "$first" Return && wait_for 8 choose_edge "$first" "$base" 3 &&
  key "$first" Tab && key "$first" Tab && key "$first" Return &&
  wait_for 8 edge "$first" "$((base + 146))" &&
  wait_for 8 same_selection "$first" "$base" "$third_paint" && requests_are "$baseline" ||
  fail 'Native keyboard chooser routed to the wrong record or loaded it.'

phase='original draft, chooser revocation on navigation, and independent owner'
slot "$first" 280 "$base" 1 &&
  read_selection "$first" "$base" "$third_paint" &&
  chooser "$first" "$base" 4 && wait_for 8 shown_row "$first" "$base" 4 d ||
  fail 'The original draft was not retained through cancel and selection.'
fourth_paint=$current_paint
key "$first" ctrl+t && wait_for 8 title "$first" Start &&
  key "$first" ctrl+shift+Tab && wait_for 8 title "$first" 'Choice Source' &&
  wait_for 8 edge "$first" "$base" && point "$first" "$stale_x" "$stale_y" &&
  wait_for 8 edge "$first" "$base" && requests_are "$baseline" ||
  fail 'Navigation did not revoke the old chooser or its physical location was still active.'
front "$other" && xdo windowsize "$other" 320 620 && wait_for 8 closed "$other" ||
  fail 'Missing the independent narrow owner.'
second_base=$top
links "$other" "$second_base" && wait_for 8 seen "$other" 65 "$((second_base + 90))" 190 nosessionlinks all &&
  point "$other" "$stale_x" "$((second_base + stale_y - base))" &&
  wait_for 8 seen "$other" 65 "$((second_base + 90))" 190 nosessionlinks all &&
  title "$other" 'Choice Second' && requests_are "$baseline" ||
  fail 'The other ordinary window inherited or acted on the first window’s selection.'

phase='sole exact explicit Open retains query and fragment'
front "$first" && links "$first" "$base" &&
  wait_for 8 same_selection "$first" "$base" "$fourth_paint" &&
  chooser "$first" "$base" 4 && wait_for 8 shown_row "$first" "$base" 1 a &&
  point "$first" "$found_x" "$found_y" && read_selection "$first" "$base" "$fourth_paint" ||
  fail 'The original owner did not explicitly select the exact first link.'
first_paint=$current_paint
# The ordinary selected-record controls must redraw Open for the new selection
# without fetching. Return to the first record before deliberately opening it.
slot "$first" 285 "$base" 3 && read_selection "$first" "$base" "$first_paint" &&
  requests_are "$baseline" &&
  slot "$first" 32 "$base" 3 && wait_for 8 same_selection "$first" "$base" "$first_paint" &&
  requests_are "$baseline" && title "$other" 'Choice Second' &&
  slot "$first" 75 "$base" 4 && wait_for 12 title "$first" 'Choice First Link exact fragment' &&
  requests_are "$baseline"$'\n/a?mark=first' && title "$other" 'Choice Second' ||
  fail 'Only the existing explicit Open action may fetch the exact selected address.'

phase='normal close of owned ordinary windows'
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 12 browser_gone ||
  fail 'The owned ordinary windows did not close normally.'
wait "$browser"
browser=''
echo 'Session Links chooser: 320px same-folder rows, no query/fragment in labels, independent pointer/keyboard selection, cancellation/draft, stale and window isolation; only Open made the exact GET.'
