#!/usr/bin/env bash
# Open-only Recently closed entry on the isolated ordinary Ubuntu menu.
set -euo pipefail
phase='startup'
fail() { printf 'Menu recently closed (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-menu-recent.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Menu recently closed failed at %s.\n' "$phase" >&2
    for log in requests paint.log pointer.log browser.log wm.log; do
      [[ ! -f "$scratch/$log" ]] || tail -n "$([[ "$log" == pointer.log ]] && echo 25 || echo 18)" "$scratch/$log" >&2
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
routes = {"/a": "Active Page", "/seed": "Seed Archive", "/remote": "Other Page"}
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

# Witness the exact owner and distinguish the stock Menu, live picker and Recent.
probe() {
  at "$1" || return 1
  timeout -k 1s 6s python3 - "$@" 2>"$scratch/paint.log" <<'PROBE'
import ctypes as c
import re
import subprocess
import sys

xid, expected_width = map(int, sys.argv[1:3])
if expected_width not in (320, 455, 456) or not 0 < xid < 2**32:
    raise SystemExit("invalid isolated window probe")
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetGeometry.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(ii), c.POINTER(ii)] + [c.POINTER(uu)]*4
x.XGetGeometry.restype = ii
x.XQueryPointer.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(wid)] + [c.POINTER(ii)]*4 + [c.POINTER(uu)]
x.XQueryPointer.restype = ii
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

def word_box(rows, left, top, label=None):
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
    if label is None:
        return text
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
        if base not in (86, 87):
            raise SystemExit(f"invalid closed-page base {base}")
        if mode == "pointer":
            if expected_width != 456 or edge != base+102 or len(sys.argv) != 7:
                raise SystemExit("pointer must be measured over the exact wide Menu")
            root_x, root_y, local_x, local_y, child, mask = ii(), ii(), ii(), ii(), wid(), uu()
            if not x.XQueryPointer(d, xid, c.byref(root), c.byref(child), c.byref(root_x),
                                   c.byref(root_y), c.byref(local_x), c.byref(local_y),
                                   c.byref(mask)):
                raise SystemExit("pointer is not on the same display as the owned client")
            expected = tuple(map(int, sys.argv[5:7]))
            current = (local_x.value, local_y.value)
            print(f"owned client {xid}: pointer {current}, expected {expected}")
            if current != expected:
                raise SystemExit("pointer motion did not reach the intended local point")
        elif mode == "pointer-diagnostic":
            if expected_width != 456:
                raise SystemExit("diagnostic requires the exact wide client")
            print(f"post-click deck growth: {edge-base}")
            # Distinct regions: stock Menu rows, Recent header/status and two
            # possible result bands. Diagnostics cannot pass any assertion.
            crops = [("menu window", 8, base+4, 112, 28),
                     ("menu recent", 302, base+39, 136, 26),
                     ("menu close", 214, base+73, 72, 24),
                     ("picker status", 8, base+6, 316, 28),
                     ("picker mode", 330, base+6, 116, 28),
                     ("picker first", 8, base+42, 440, 24),
                     ("picker second", 8, base+70, 440, 24)]
            for tag, left, top, width, height in crops:
                if top+height <= edge:
                    print(f"{tag}: {word_box(pixels(left, top, width, height), left, top)!r}")
        elif mode in ("menu-recent", "menu-cutoff", "menu-compact"):
            if edge != base+102:
                raise SystemExit(f"the stock Menu edge moved from {base}+102 to {edge}")
            if mode == "menu-recent" and expected_width == 456:
                patch = pixels(302, edge-63, 136, 26)
                print(*word_box(patch, 302, edge-63, "recentlyclosed"))
            elif mode == "menu-cutoff" and expected_width == 455:
                patch = pixels(304, edge-63, 132, 26)
                if any(p != 0xF3F2F8 for row in patch for p in row):
                    raise SystemExit("Recently closed is still drawn below the cutoff")
            elif mode == "menu-compact" and expected_width == 320:
                word_box(pixels(244, base+4, 63, 28), 244, base+4, "mute")
            else:
                raise SystemExit("invalid Menu witness")
        elif mode in ("recent-row", "recent-empty", "live"):
            added = edge - base
            if mode == "recent-empty" and not 33 <= added <= 55:
                raise SystemExit(f"empty Recent does not have its header-only height: {added}")
            if mode in ("live", "recent-row") and not 62 <= added <= 89:
                raise SystemExit(f"expected one row with a header: {added}")
            # The header uses an 8px panel inset and a 120px trailing mode
            # switch. Read the words in either half without admitting a sibling.
            if mode == "live":
                left = expected_width-126
                word_box(pixels(left, base+6, 116, 28), left, base+6, "recentlyclosed")
            else:
                label = "norecentlyclosedtabs" if mode == "recent-empty" else "recentlyclosed"
                width = expected_width-140
                word_box(pixels(8, base+6, width, 28), 8, base+6, label)
                left = expected_width-126
                word_box(pixels(left, base+6, 116, 28), left, base+6, "opentabs")
            if mode != "recent-empty":
                label = "activepage" if mode == "live" else "seedarchive"
                word_box(pixels(8, edge-36, expected_width-16, 29), 8, edge-36, label)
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
  got=$(probe "$1" 456 "$stock_base" menu-recent) &&
    [[ "$got" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r hit_x hit_y <<<"$got"
}
current_page() { title "$1" "$2" && at "$1"; }
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='seed one actually closed native tab and a separate ordinary window'
wait_for 25 find_title 'Active Page' || fail 'Missing the unique source window.'
first=$found
front "$first" && xdo windowsize "$first" 456 620 && wait_for 8 closed "$first" 456 &&
  key "$first" ctrl+t && wait_for 8 title "$first" Start &&
  go "$first" seed && wait_for 8 title "$first" 'Seed Archive' &&
  wait_for 8 closed "$first" 456 && key "$first" ctrl+w &&
  wait_for 8 title "$first" 'Active Page' ||
  fail 'The real close operation did not return to the source tab.'
open_menu "$first" 456 && point "$first" 64 "$((stock_base+18))" && wait_for 8 find_title Start ||
  fail 'The established first window-row action did not open a normal window.'
other=$found
[[ "$first" != "$other" ]] && go "$other" remote && wait_for 8 title "$other" 'Other Page' ||
  fail 'Missing the exact independent native document.'
baseline=$'/a\n/seed\n/remote'
requests_are "$baseline" || fail 'Unexpected setup requests.'

phase='measured menu label opens only the native Recent projection'
front "$first" && open_menu "$first" 456 && wait_for 8 button_hit "$first" ||
  fail 'Could not identify the exact painted Recent command.'
xdo mousemove --window "$first" "$hit_x" "$hit_y" &&
  probe "$first" 456 "$stock_base" pointer "$hit_x" "$hit_y" >>"$scratch/pointer.log" &&
  at "$first" && xdo click 1 ||
  fail 'The pointer did not reach the correct owned client and label.'
if ! wait_for 8 probe "$first" 456 "$stock_base" recent-row; then
  {
    cat "$scratch/paint.log"
    probe "$first" 456 "$stock_base" pointer-diagnostic || true
    if probe "$first" 456 "$stock_base" menu-recent; then
      # Only with the original specific menu measured, try a distinct physical
      # keyboard route. Even if it works, this run still fails pointer proof.
      if key "$first" Escape && open_menu "$first" 456 &&
        key "$first" Tab && key "$first" Tab && key "$first" Tab && key "$first" Tab &&
        key "$first" Return &&
        wait_for 8 probe "$first" 456 "$stock_base" recent-row; then
        echo 'Keyboard control opened the exact Recent row after pointer rejection.'
        key "$first" Escape || true
      else
        echo 'Keyboard control did not open the exact Recent row after pointer rejection.'
        probe "$first" 456 "$stock_base" pointer-diagnostic || true
      fi
    fi
  } >>"$scratch/pointer.log" 2>&1
  fail 'The real pointer did not open the one-row projection without navigation.'
fi
current_page "$first" 'Active Page' && title "$other" 'Other Page' && requests_are "$baseline" ||
  fail 'Opening Recent changed document ownership or made a request.'
key "$first" Escape && wait_for 8 closed "$first" 456 &&
  key "$first" Return && wait_for 8 probe "$first" 456 "$measured" live &&
  key "$first" Escape && wait_for 8 closed "$first" 456 && requests_are "$baseline" ||
  fail 'Escape did not restore the existing native tab summary focus.'

phase='existing action-row focus reaches the new successor of Links'
open_menu "$first" 456 && wait_for 8 button_hit "$first" &&
  key "$first" Tab && key "$first" Tab && key "$first" Tab && key "$first" Tab &&
  key "$first" Return && wait_for 8 probe "$first" 456 "$stock_base" recent-row &&
  current_page "$first" 'Active Page' && requests_are "$baseline" &&
  key "$first" Escape && wait_for 8 closed "$first" 456 ||
  fail 'Physical keyboard did not reach the open-only Recent command.'

phase='width crossing invalidates the old coordinates and stock paths remain'
open_menu "$first" 456 && wait_for 8 button_hit "$first" ||
  fail 'Could not observe the pre-resize native control.'
stale_x=$hit_x stale_y=$hit_y
xdo windowsize "$first" 455 620 &&
  wait_for 8 probe "$first" 455 "$stock_base" menu-cutoff &&
  point "$first" "$stale_x" "$stale_y" &&
  wait_for 8 probe "$first" 455 "$stock_base" menu-cutoff &&
  current_page "$first" 'Active Page' && requests_are "$baseline" &&
  key "$first" Escape && wait_for 8 closed "$first" 455 ||
  fail 'A hidden control retained click authority after resize.'
xdo windowsize "$first" 320 620 && open_menu "$first" 320 &&
  wait_for 8 probe "$first" 320 "$stock_base" menu-compact &&
  key "$first" Tab && key "$first" Tab && key "$first" Return &&
  wait_for 8 probe "$first" 320 "$stock_base" live &&
  key "$first" Escape && wait_for 8 closed "$first" 320 ||
  fail 'The original compact Menu Tabs route or focus order changed.'

phase='the independent window shows its own genuine empty projection'
front "$other" && xdo windowsize "$other" 456 620 && open_menu "$other" 456 &&
  wait_for 8 button_hit "$other" && point "$other" "$hit_x" "$hit_y" &&
  wait_for 8 probe "$other" 456 "$stock_base" recent-empty &&
  current_page "$other" 'Other Page' && title "$first" 'Active Page' &&
  key "$other" Escape && wait_for 8 closed "$other" 456 && requests_are "$baseline" ||
  fail 'Opening and cancelling an empty window-local Recent view changed scope or requests.'

phase='close both exact clients normally'
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 12 browser_gone ||
  fail 'The owned native windows did not close normally.'
wait "$browser"
browser=''
requests_are "$baseline" || fail 'Closing changed the exact loopback ledger.'
echo 'Native Menu opened window-local Recently closed by click and keyboard without reopening; exact narrow, resize, focus restoration and independent empty cases passed.'
