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
    for log in requests order-focus.log ocr.log order-slot.log paint.log browser.log wm.log; do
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
  timeout -k 1s 4s python3 - "$@" 2>"${ocr_error_log:-$scratch/ocr.log}" <<'OCR'
from collections import Counter
import ctypes as c
import hashlib
import re
import subprocess
import sys

xid, left, top, width = map(int, sys.argv[1:5])
wanted, mode = sys.argv[5:]
height = 28 if mode in ("arrow", "arrow-focus", "arrow-diagnostic") else 8 if mode == "canvas" else 22
zoom = 4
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

def threshold_ink(image):
    return {(u, v) for v, row in enumerate(image) for u, color in enumerate(row)
            if max(color) <= 156}


def ink_components(points):
    pending = set(points)
    bounds = []
    while pending:
        start = pending.pop()
        stack = [start]
        part = [start]
        while stack:
            u, v = stack.pop()
            for a in (-1, 0, 1):
                for b in (-1, 0, 1):
                    neighbor = (u+a, v+b)
                    if neighbor in pending:
                        pending.remove(neighbor)
                        stack.append(neighbor)
                        part.append(neighbor)
        xs, ys = zip(*part)
        bounds.append((len(part), min(xs), min(ys), max(xs), max(ys)))
    return sorted(bounds, reverse=True)


def capture_order_diagnostic(local):
    # Read only the known synthetic header. Nothing is saved, and no raw
    # pixels, titles, addresses or XIDs are printed in diagnostic output.
    class Attr(c.Structure):
        _fields_ = (
            [(k, ii) for k in ("x", "y", "width", "height", "border_width", "depth")] +
            [("visual", ptr), ("root", wid), ("window_class", ii), ("bit_gravity", ii),
             ("win_gravity", ii), ("backing_store", ii), ("backing_planes", wid),
             ("backing_pixel", wid), ("save_under", ii), ("colormap", wid),
             ("map_installed", ii), ("map_state", ii), ("all_event_masks", c.c_long),
             ("your_event_mask", c.c_long), ("do_not_propagate_mask", c.c_long),
             ("override_redirect", ii), ("screen", ptr)]
        )

    x.XGetWindowAttributes.argtypes = [ptr, wid, c.POINTER(Attr)]
    x.XGetWindowAttributes.restype = ii
    x.XTranslateCoordinates.argtypes = [ptr, wid, wid, ii, ii, c.POINTER(ii),
                                        c.POINTER(ii), c.POINTER(wid)]
    x.XTranslateCoordinates.restype = ii
    x.XQueryTree.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(wid),
                             c.POINTER(c.POINTER(wid)), c.POINTER(uu)]
    x.XQueryTree.restype = ii
    x.XFree.argtypes = [ptr]
    x.XFree.restype = ii

    def attributes(w):
        a = Attr()
        return a if x.XGetWindowAttributes(d, w, c.byref(a)) else None

    def origin(w, target):
        u, v, child = ii(), ii(), wid()
        if x.XTranslateCoordinates(d, w, target, 0, 0, c.byref(u), c.byref(v),
                                   c.byref(child)):
            return u.value, v.value
        return None

    def tree(w):
        root, parent, kids, count = wid(), wid(), c.POINTER(wid)(), uu()
        if not x.XQueryTree(d, w, c.byref(root), c.byref(parent), c.byref(kids),
                            c.byref(count)):
            raise ValueError("tree")
        try:
            return root.value, parent.value, [kids[i] for i in range(count.value)]
        finally:
            if kids: x.XFree(kids)

    def capture(w, a, b, cols, rows):
        image = x.XGetImage(d, w, a, b, cols, rows, wid(-1), 2)
        if not image:
            return None
        try:
            return [[((p>>16)&255, (p>>8)&255, p&255)
                     for u in range(cols) for p in (x.XGetPixel(image, u, v),)]
                    for v in range(rows)]
        finally:
            x.XDestroyImage(image)

    def intersections(children, dx, dy, band):
        hits = []
        for child in children:
            a = attributes(child)
            if not a or a.window_class != 1 or a.map_state != 2:
                continue
            xy = origin(child, root)
            if not xy:
                continue
            l, t = xy[0]-dx, xy[1]-dy
            if l < band[0]+band[2] and l+a.width > band[0] and \
               t < band[1]+band[3] and t+a.height > band[1]:
                hits.append(("override" if a.override_redirect else "managed",
                             l, t, a.width, a.height))
        return hits

    interior = {(u, v) for u, v in threshold_ink(local)
                if 5 <= u < width-5 and 4 <= v < height-4}
    bounds = (min(u for u,v in interior), min(v for u,v in interior),
              max(u for u,v in interior), max(v for u,v in interior)) if interior else None
    margin_ok = span_ok = None
    if bounds is not None:
        x0, y0, x1, y1 = bounds
        margin_ok = 5 < x0 < x1 < width-6 and 4 < y0 < y1 < height-5
        span_ok = 4 <= x1-x0 <= 13 and 6 <= y1-y0 <= 16
    print(f"order diagnostic: {wanted} fresh sample at {(left,top,width,height)}, "
          f"local interior dark={len(interior)}, bbox={bounds}, "
          f"strict margins={margin_ok}, strict span={span_ok}", file=sys.stderr)
    client = attributes(xid)
    if not client or client.width != 320 or client.map_state != 2:
        print("order diagnostic: client is not a viewable 320px window", file=sys.stderr)
        return
    band = (96, top-3, 76, 34)  # envelope of both slots and immediate guard
    stripe = capture(xid, *band)
    if stripe is None:
        print("order diagnostic: synthetic header-band capture unavailable", file=sys.stderr)
        return
    same = all(local[v] == stripe[v+3][left-96:left-96+width] for v in range(height))
    comps = ink_components(threshold_ink(stripe))
    print(f"order diagnostic: band={band}, same narrow sample={same}, "
          f"dark components={len(comps)}, largest(count,x0,y0,x1,y1)={comps[:8]}",
          file=sys.stderr)
    root = client.root
    xy = origin(xid, root)
    if not xy:
        print("order diagnostic: client-to-root translation unavailable", file=sys.stderr)
        return
    dx, dy = xy
    frame = xid
    for _ in range(16):
        _, parent, _ = tree(frame)
        if parent == root:
            break
        if not parent:
            raise ValueError("parent")
        frame = parent
    else:
        raise ValueError("parent depth")
    _, _, stacking = tree(root)
    if frame not in stacking:
        raise ValueError("stacking")
    above = intersections(stacking[stacking.index(frame)+1:], dx, dy, band)
    _, _, client_kids = tree(xid)
    nested = intersections(client_kids, dx, dy, band)
    root_attr = attributes(root)
    a, b, w, h = band
    visible = None
    if root_attr and 0 <= dx+a <= root_attr.width-w and 0 <= dy+b <= root_attr.height-h:
        composited = capture(root, dx+a, dy+b, w, h)
        if composited is not None:
            visible = sum(p != q for row, shown in zip(stripe, composited)
                          for p, q in zip(row, shown))
    print(f"order diagnostic: client={client.width}x{client.height}, "
          f"mapped root-child overlaps above client frame={len(above)} {above[:4]}, "
          f"mapped direct client-child overlaps={len(nested)} {nested[:4]}, "
          f"root-vs-client band differing pixels={visible}", file=sys.stderr)

d = x.XOpenDisplay(None)
if not d:
    raise SystemExit("capture: no isolated display")
img = x.XGetImage(d, xid, left, top, width, height, wid(-1), 2)
if not img:
    raise SystemExit("capture: no owned chooser pixels")
try:
    pixels = bytearray()
    for v in range(height):
        row = [x.XGetPixel(img, u, v) for u in range(width)]
        scan = bytes(y for p in row for y in (((p >> 16)&255, (p >> 8)&255, p&255)*zoom))
        pixels.extend(scan*zoom)
finally:
    x.XDestroyImage(img)
    if mode != "arrow-diagnostic":
        x.XCloseDisplay(d)

def native_pixels():
    return [[tuple(pixels[3 * zoom * (y * width * zoom + a):
                          3 * zoom * (y * width * zoom + a) + 3])
             for a in range(width)] for y in range(height)]

def arrow_box(image, direction, focused):
    # Use the dark arrow's head/stem distinction, not OCR guesses for ↑/↓.
    ink = [(a, b) for b in range(4, height-4) for a in range(5, width-5)
           if max(image[b][a]) <= 156]
    if not ink:
        raise SystemExit("glyph: native order arrow is missing")
    x0, x1 = min(a for a, _ in ink), max(a for a, _ in ink)
    y0, y1 = min(b for _, b in ink), max(b for _, b in ink)
    if not (5 < x0 < x1 < width - 6 and 4 < y0 < y1 < height - 5 and
            4 <= x1 - x0 <= 13 and 6 <= y1 - y0 <= 16):
        raise SystemExit("glyph: native order arrow is clipped or not uniquely contained")
    widths = [len({a for a, b in ink if b == y}) for y in range(y0, y1 + 1)]
    halves = (max(widths[:len(widths)//2]), max(widths[-(len(widths)//2):]))
    head, stem = halves if direction == "earlier" else halves[::-1]
    if head < stem + 2 or stem < 1:
        raise SystemExit("glyph: paint is not the requested directional arrow")
    if focused:
        # A positive native focus outline must enclose the independently
        # recognized glyph. Hover/background or glyph color alone is not focus.
        def saturated(pixel):
            return pixel[2] >= pixel[0] + 45 and pixel[2] >= pixel[1] + 22

        def outlines(samples):
            matches = set()
            for line in samples:
                if line and saturated(line[0]) and all(pixel == line[0] for pixel in line):
                    matches.add(line[0])
            return matches

        upper = outlines(image[b][x0:x1+1] for b in range(y0 - 1))
        lower = outlines(image[b][x0:x1+1] for b in range(y1 + 2, height))
        left_side = outlines([image[b][a] for b in range(y0, y1+1)] for a in range(x0 - 1))
        right_side = outlines([image[b][a] for b in range(y0, y1+1)] for a in range(x1 + 2, width))
        if len(upper & lower & left_side & right_side) != 1:
            raise SystemExit("focus: no unique native outline around the recognized arrow")
    return left+(x0+x1)//2, top+(y0+y1)//2

if mode in ("arrow", "arrow-focus"):
    if wanted not in ("earlier", "later") or width != 33:
        raise SystemExit("invalid order-arrow selector")
    print(*arrow_box(native_pixels(), wanted, mode == "arrow-focus"))
    raise SystemExit(0)
if mode == "arrow-diagnostic":
    if wanted not in ("earlier", "later") or width != 33 or left not in (103, 136):
        raise SystemExit("invalid order-arrow diagnostic selector")
    try:
        capture_order_diagnostic(native_pixels())
    except (IndexError, ValueError) as error:
        print(f"order diagnostic: unavailable ({type(error).__name__})", file=sys.stderr)
    finally:
        x.XCloseDisplay(d)
    raise SystemExit(0)
if mode == "canvas":
    if width != 8 or top != 292 or any(p != (0x1D, 0x73, 0x58)
                                      for row in native_pixels() for p in row):
        raise SystemExit("the six-row minimum did not leave its green viewport strip")
    print(left, top)
    raise SystemExit(0)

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
open_choice() { wait_for 8 trigger "$1" "$2" && point "$1" "$found_x" "$found_y"; }
choice_header() {
  # Same complete title and Back control; the two contained arrows use the
  # reclaimed portion of the former heading, without shifting Back or Close.
  wait_for 8 seen "$1" 8 "$(($2 + 6))" 92 chooselink label &&
    wait_for 8 seen "$1" 250 "$(($2 + 6))" 62 close label &&
    wait_for 8 seen "$1" 172 "$(($2 + 6))" 72 back label
}
chooser() {
  open_choice "$1" "$2" && wait_for 8 choose_edge "$1" "$2" "$3" && choice_header "$1" "$2"
}
order_arrow() {
  local left
  case "$3" in earlier) left=103 ;; later) left=136 ;; *) return 1 ;; esac
  seen "$1" "$left" "$(($2 + 3))" 33 "$3" "${4:-arrow}"
}
diagnose_order_slot() {
  local ocr_error_log="$scratch/order-slot.log"
  : >"$ocr_error_log"
  local left
  case "$3" in earlier) left=103 ;; later) left=136 ;; *) return 1 ;; esac
  ocr "$1" "$left" "$(($2 + 3))" 33 "$3" arrow-diagnostic >/dev/null ||
    printf '\nOrder diagnostic unavailable after the original strict check failed.\n' >>"$ocr_error_log"
}
observe_order_focus() {
  # The attempt log is separate from normal OCR. Count bounded reasons rather
  # than assuming that a missing four-sided ring was the input failure.
  local ocr_error_log="$scratch/order-focus-attempt.log"
  : >"$ocr_error_log"
  if order_arrow "$1" "$2" "$3" arrow-focus; then return 0; fi
  if grep -q '^focus:' "$ocr_error_log"; then
    focus_missing=$((focus_missing + 1))
  elif grep -q '^glyph:' "$ocr_error_log"; then
    glyph_missing=$((glyph_missing + 1))
  else
    capture_missing=$((capture_missing + 1))
  fi
  return 1
}
seek_order_focus() {
  local attempt end=$((SECONDS + 24))
  local focus_missing=0 glyph_missing=0 capture_missing=0
  : >"$scratch/order-focus.log"
  for attempt in {1..16}; do
    if observe_order_focus "$1" "$2" "$3"; then return 0; fi
    (( SECONDS < end )) && key "$1" Tab || break
    if wait_for 1 observe_order_focus "$1" "$2" "$3"; then return 0; fi
  done
  printf 'Order focus %s failed: glyph seen but ring unproven=%d; glyph ambiguous after capture=%d; no usable owned capture=%d.\n' \
    "$3" "$focus_missing" "$glyph_missing" "$capture_missing" >"$scratch/order-focus.log"
  return 1
}
client_height() {
  local measured
  at "$1" && measured=$(xdo getwindowgeometry --shell "$1") &&
    grep -Fxq -- "WINDOW=$1" <<<"$measured" &&
    grep -Fxq -- 'WIDTH=320' <<<"$measured" &&
    grep -Fxq -- "HEIGHT=$2" <<<"$measured" && at "$1"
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
  choice_header "$first" "$base" ||
  fail 'The first selected record did not reopen the exact chooser before arrow paint.'
if ! wait_for 8 order_arrow "$first" "$base" later; then
  diagnose_order_slot "$first" "$base" later
  fail 'Could not positively locate enabled Move later with the first record selected.'
fi
later_x=$found_x later_y=$found_y
key "$first" Tab && key "$first" Tab && key "$first" Return &&
  wait_for 8 edge "$first" "$((base + 146))" &&
  wait_for 8 same_selection "$first" "$base" "$third_paint" && requests_are "$baseline" ||
  fail 'Native keyboard chooser routed to the wrong record or loaded it.'

phase='physical chooser order change respects the last edge and keeps the same selection'
# Match the same owned, 320px fixed header and the positively visible sibling
# before clicking the previously measured Later slot. The disabled glyph is
# allowed to use CEF's lighter color; a guessed pixel never locates the action.
chooser "$first" "$base" 3 &&
  wait_for 8 order_arrow "$first" "$base" earlier &&
  (( later_x - found_x >= 28 && later_x - found_x <= 38 &&
     later_y - found_y >= -2 && later_y - found_y <= 2 )) &&
  point "$first" "$later_x" "$later_y" &&
  wait_for 8 choose_edge "$first" "$base" 3 && choice_header "$first" "$base" &&
  wait_for 8 shown_row "$first" "$base" 1 a &&
  wait_for 8 shown_row "$first" "$base" 2 b &&
  wait_for 8 shown_row "$first" "$base" 3 c && requests_are "$baseline" ||
  fail 'The last-edge slot was not owned and stable, or its deliberate click changed the list.'
wait_for 8 order_arrow "$first" "$base" earlier &&
  point "$first" "$found_x" "$found_y" && wait_for 8 edge "$first" "$((base + 146))" &&
  wait_for 8 seen "$first" 8 "$((base + 62))" 304 linkorderupdated all &&
  read_selection "$first" "$base" "$third_paint" ||
  fail 'Move earlier did not repaint the same selected record.'
reordered_paint=$current_paint

phase='keyboard Move later reverses only the exact adjoining records'
chooser "$first" "$base" 3 &&
  wait_for 8 shown_row "$first" "$base" 1 a &&
  wait_for 8 shown_row "$first" "$base" 2 c &&
  wait_for 8 shown_row "$first" "$base" 3 b &&
  wait_for 8 order_arrow "$first" "$base" later &&
  seek_order_focus "$first" "$base" later && key "$first" Return &&
  wait_for 8 edge "$first" "$((base + 146))" &&
  wait_for 8 same_selection "$first" "$base" "$third_paint" &&
  [[ "$reordered_paint" != "$third_paint" ]] && requests_are "$baseline" ||
  fail 'Keyboard Move later did not restore the same record at the last position.'
chooser "$first" "$base" 3 &&
  wait_for 8 shown_row "$first" "$base" 1 a &&
  wait_for 8 shown_row "$first" "$base" 2 b &&
  wait_for 8 shown_row "$first" "$base" 3 c &&
  key "$first" Escape && wait_for 8 edge "$first" "$((base + 146))" &&
  requests_are "$baseline" ||
  fail 'The chooser no longer has the exact original order before the unchanged draft check.'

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

phase='six records at the exact 320x300 minimum and a live chooser resize'
# The independent window is still empty. Build six in one disposable folder;
# never fetch their destinations, and keep the original window for exact Open.
slot "$other" 208 "$second_base" 0 && wait_for 8 edge "$other" "$((second_base + 146))" &&
  fill "$other" 'Minimum' && slot "$other" 266 "$second_base" 2 &&
  wait_for 8 edge "$other" "$((second_base + 118))" && slot "$other" 138 "$second_base" 3 &&
  wait_for 8 edge "$other" "$((second_base + 146))" ||
  fail 'Could not open the independent minimum-geometry folder.'
for suffix in a b c d e f; do
  add "$other" "$second_base" "$root/$suffix" || fail 'Could not seed six independent links.'
done
at "$other" && xdo windowsize "$other" 320 300 && wait_for 8 client_height "$other" 300 &&
  open_choice "$other" "$second_base" && choice_header "$other" "$second_base" &&
  wait_for 8 seen "$other" 156 292 8 '' canvas ||
  fail 'The minimum chooser did not retain its complete header or remaining native page strip.'
ordinal=0
for suffix in a b c d e f; do
  ordinal=$((ordinal + 1))
  wait_for 8 shown_row "$other" "$second_base" "$ordinal" "$suffix" ||
    fail 'A record was obscured at the exact minimum size.'
done
wait_for 8 order_arrow "$other" "$second_base" earlier &&
  point "$other" "$found_x" "$found_y" &&
  wait_for 8 seen "$other" 8 "$((second_base + 62))" 304 linkorderupdated all &&
  open_choice "$other" "$second_base" && choice_header "$other" "$second_base" &&
  wait_for 8 shown_row "$other" "$second_base" 5 f &&
  wait_for 8 shown_row "$other" "$second_base" 6 e &&
  client_height "$other" 300 && requests_are "$baseline" ||
  fail 'The minimum chooser did not move its exact fifth/sixth neighbors without a fetch.'
xdo windowsize "$other" 320 620 && wait_for 8 client_height "$other" 620 &&
  wait_for 8 choose_edge "$other" "$second_base" 6 && choice_header "$other" "$second_base" &&
  wait_for 8 shown_row "$other" "$second_base" 5 f &&
  seek_order_focus "$other" "$second_base" later && key "$other" Return &&
  wait_for 8 edge "$other" "$((second_base + 146))" &&
  chooser "$other" "$second_base" 6 &&
  wait_for 8 shown_row "$other" "$second_base" 5 e &&
  wait_for 8 shown_row "$other" "$second_base" 6 f &&
  key "$other" Escape && wait_for 8 edge "$other" "$((second_base + 146))" &&
  title "$other" 'Choice Second' && requests_are "$baseline" ||
  fail 'The resized chooser did not reverse through the positively focused native action.'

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
echo 'Session Links chooser: 320px same-folder rows, no query/fragment in labels, independent pointer/keyboard selection, six-row minimum and live-resize ordering, cancellation/draft, stale and window isolation; only Open made the exact GET.'
