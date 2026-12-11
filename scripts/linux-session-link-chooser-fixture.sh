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
    for log in requests order-focus.log ocr.log paint.log browser.log wm.log; do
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
draft() { slot "$1" 80 "$2" 1 && key "$1" ctrl+a && fill "$1" "$3"; }
add() { draft "$1" "$2" "$3" && slot "$1" 280 "$2" 1; }
status() { seen "$1" 8 "$(($2 + 62))" 304 "$3" all; }
undo_focus() { seen "$1" 4 "$(($2 + 56))" 312 undoremove status-focus; }
switch_link_scope() {
  slot "$1" 208 "$2" 0 && wait_for 8 edge "$1" "$(($2 + 118))" &&
    slot "$1" "$3" "$2" 3 && wait_for 8 edge "$1" "$(($2 + 146))"
}
held_return() {
  at "$1" && xdo keydown Return || return 1
  # Wait across the normal X autorepeat delay, then always release the key.
  sleep 1
  xdo keyup Return && at "$1"
}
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
height = 300 - top if mode == "canvas" else {"arrow": 28, "arrow-focus": 36, "status-focus": 34}.get(mode, 22)
zoom = 4
if mode == "status-focus":
    if (left, width, wanted) != (4, 312, "undoremove") or not 45 <= top <= 276:
        raise SystemExit("invalid bounded Undo focus frame")
elif mode == "canvas":
    if (left, width, wanted) != (4, 312, "") or not 239 <= top <= 291:
        raise SystemExit("minimum chooser requires a bounded crop through row 299")
elif mode == "route-inset":
    if (left, width) != (8, 304) or not 45 <= top <= 300-height:
        raise SystemExit("minimum chooser requires a complete owned row crop")
elif not (8 <= left < left+width <= 312 and 45 <= top and top+height <= 310):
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
    raise SystemExit("capture: no isolated display")
if mode in ("canvas", "route-inset"):
    x.XGetGeometry.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(ii), c.POINTER(ii),
                               c.POINTER(uu), c.POINTER(uu), c.POINTER(uu), c.POINTER(uu)]
    x.XGetGeometry.restype = ii
    root, ox, oy = wid(), ii(), ii()
    actual_w, actual_h, border, depth = uu(), uu(), uu(), uu()
    if not x.XGetGeometry(d, xid, c.byref(root), c.byref(ox), c.byref(oy),
                          c.byref(actual_w), c.byref(actual_h), c.byref(border), c.byref(depth)):
        raise SystemExit("minimum chooser geometry is unavailable before capture")
    if (actual_w.value, actual_h.value, depth.value) != (320, 300, 24):
        raise SystemExit("minimum chooser geometry is not 320x300 at 24-bit depth before capture")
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
    x.XCloseDisplay(d)
def native_pixels():
    return [[tuple(pixels[3 * zoom * (y * width * zoom + a):
                          3 * zoom * (y * width * zoom + a) + 3])
             for a in range(width)] for y in range(height)]

def arrow_bounds(image, direction):
    # Use the original 33x28 crop and dark head/stem distinction, not OCR.
    width, height = 33, 28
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
    return x0, x1, y0, y1


def arrow_focus_bounds(image, direction):
    # Four extra rows and three extra columns on each side of the unchanged
    # directional crop. Chromium can paint the halo beyond the header button.
    ax, bx, ay, by = arrow_bounds([row[3:36] for row in image[4:32]], direction)
    x0, x1, y0, y1 = ax + 3, bx + 3, ay + 4, by + 4

    def saturated(pixel):
        return pixel[2] >= pixel[0] + 45 and pixel[2] >= pixel[1] + 22

    def solid(line):
        color = line[0]
        return color if saturated(color) and all(p == color for p in line) else None

    # The 27px control occupies x=6..32 of this crop. Its adjacent controls
    # are at least 6px away. Only bound, opposing side cells can witness a
    # halo, not a neighboring button or a wide row's line.
    sides = (
        {solid([image[y][x] for y in range(y0, y1+1)]) for x in range(1, 10)},
        {solid([image[y][x] for y in range(y0, y1+1)]) for x in range(29, 38)},
        {solid(image[y][x0:x1+1]) for y in range(1, min(10, y0-1))},
        {solid(image[y][x0:x1+1]) for y in range(max(26, y1+2), 35)},
    )
    if len(set.intersection(*sides) - {None}) != 1:
        raise SystemExit("focus: no unique native outline around the recognized arrow")

    # No corresponding paint may run through the glyph or the exterior
    # guard. A blue fill, a wide adjoining row or a partial ring crossing the
    # crop edge is not evidence of focus on this button.
    if (any(saturated(image[y][x]) for y in range(y0, y1+1) for x in range(x0, x1+1))
            or any(saturated(image[y][x]) for y in range(1, 35) for x in (0, 38))
            or any(saturated(image[y][x]) for y in (0, 35) for x in range(39))):
        raise SystemExit("focus: ambiguous outline paint crosses the slot guard")
    return x0, x1, y0, y1


if mode in ("arrow", "arrow-focus"):
    slots = (39, (100, 133)) if mode == "arrow-focus" else (33, (103, 136))
    if wanted not in ("earlier", "later") or width != slots[0] or left not in slots[1]:
        raise SystemExit("invalid order-arrow selector")
    sample = native_pixels()
    x0, x1, y0, y1 = (arrow_focus_bounds(sample, wanted) if mode == "arrow-focus"
                      else arrow_bounds(sample, wanted))
    print(left + (x0+x1)//2, top + (y0+y1)//2)
    raise SystemExit(0)
if mode == "canvas":
    # Match the transition below all six rows, with at least eight
    # remaining page rows at both edges and the center in one native frame.
    page = (0x1D, 0x73, 0x58)
    rows = native_pixels()
    for column in (4, 156, 308):
        offset = column - left
        stripe = [row[offset:offset + 8] for row in rows]
        if all(p == page for p in stripe[0]):
            raise SystemExit(f"minimum viewport starts before row {top+1} at x={column}")
        for y, row in enumerate(stripe[1:], top + 1):
            if any(p != page for p in row):
                raise SystemExit(f"minimum viewport green strip missing at x={column}, y={y}")
    print(left, top + 1)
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
def undo_halo(image):
    # As with the calibrated timer, keep four pixels outside each edge of
    # the native button. Only opposed rails plus both sides of one color
    # can identify focus on the full-width status slot.
    full_width, full_height = 312, 34
    if len(image) != full_height or any(len(row) != full_width for row in image):
        raise SystemExit("focus: wrong Undo frame dimensions")

    def caps(row):
        start = 0
        for end in range(1, len(row)+1):
            if end != len(row) and row[end] == row[start]:
                continue
            red, green, blue = color = row[start]
            if (end-start >= 294 and abs(start+end-full_width) <= 4
                    and blue >= red+45 and blue >= green+22):
                yield color, start, end
            start = end

    def side(color, column, first, last):
        longest = current = 0
        for y in range(first, last):
            current = current+1 if image[y][column] == color else 0
            longest = max(longest, current)
        return longest >= 18

    upper_rails = [(y, *edge) for y in range(8) for edge in caps(image[y])]
    lower_rails = [(y, *edge) for y in range(26, 34) for edge in caps(image[y])]
    pairs = 0
    for upper, color, left, right in upper_rails:
        for lower, other, low_left, low_right in lower_rails:
            if (other != color or lower-upper < 27 or abs(left-low_left) > 3
                    or abs(right-low_right) > 3):
                continue
            pairs += 1
            left_side = [x for x in range(9) if x <= left+1
                         and side(color, x, upper+5, lower-4)]
            right_side = [x for x in range(303, 312) if x >= right-2
                          and side(color, x, upper+5, lower-4)]
            if any(abs(a+b-(full_width-1)) <= 4 for a in left_side for b in right_side):
                return
    raise SystemExit("focus: Undo label exact, halo incomplete "
                     f"(top rails={len(upper_rails)}, bottom rails={len(lower_rails)}, "
                     f"paired rails={pairs})")


focus_frame = None
if mode == "status-focus":
    focus_frame = native_pixels()
    # Crop the SAME captured frame to the existing exact status caption
    # band (x=8..311, y=base+62..83). Do not send halo pixels to Tesseract.
    pitch = width*zoom*3
    inset = 4*zoom*3
    body_width = 304*zoom*3
    pixels = b"".join(pixels[y*pitch+inset:y*pitch+inset+body_width]
                      for y in range(6*zoom, 28*zoom))
    left, top, width, height = left+4, top+6, 304, 22

def recognize(raster, pad=0):
    out = subprocess.run(["tesseract", "stdin", "stdout", "--psm", "7", "tsv"],
                         input=raster, capture_output=True, timeout=2, check=True)
    words = [f for line in out.stdout.decode().splitlines()
             if len(f := line.split("\t")) == 12 and f[0] == "5"]
    caption = re.sub(r"[^0-9a-z]", "", "".join(f[11] for f in words).casefold())
    if mode in ("route", "route-inset"):
        # Preserve the existing literal http spelling repair; don't permit
        # any numeric, ordinal, or path substitutions.
        caption = re.sub(r"^([1-6])h(?:it|ti)p", r"\1http", caption)
    boxes = [(int(f[6])-pad, int(f[7])-pad, int(f[8]), int(f[9])) for f in words]
    return caption, boxes


def minimum_contained(boxes):
    return bool(boxes) and all(
        zoom <= x < x+w <= (width-1)*zoom and zoom <= y < y+h <= (height-1)*zoom
        for x, y, w, h in boxes
    )


def single_port_digit_diff(expected, observed):
    format_route = r"([1-6]http127001)([0-9]{1,5})([a-z]+)"
    a, b = re.fullmatch(format_route, expected), re.fullmatch(format_route, observed)
    if not a or not b:
        return False
    prefix, port, path = a.groups()
    read_prefix, read_port, read_path = b.groups()
    return (
        prefix == read_prefix and path == read_path and len(port) == len(read_port)
        and sum(x != y for x, y in zip(port, read_port)) == 1
    )


def normalized_same_capture():
    gray = [[(77*r + 150*g + 29*b) >> 8 for r, g, b in row] for row in native_pixels()]
    sorted_gray = sorted(v for row in gray for v in row)
    low, high = sorted_gray[len(sorted_gray)//200], sorted_gray[len(sorted_gray)*3//4]
    if high-low < 24:
        return None
    pad = 3*zoom
    body_width = width*zoom + 2*pad
    edge_row = b"\xff" * (body_width * pad)
    border = b"\xff" * pad
    rows = []
    for row in gray:
        scaled = b"".join(bytes([max(0, min(255, (v-low)*255//(high-low)))])*zoom for v in row)
        rows.extend([border + scaled + border] * zoom)
    header = f"P5\n{body_width} {height*zoom+2*pad}\n255\n".encode("ascii")
    return header + edge_row + b"".join(rows) + edge_row, pad


ppm = f"P6\n{width*zoom} {height*zoom}\n255\n".encode("ascii") + pixels
caption, boxes = recognize(ppm)
if (mode == "route-inset" and single_port_digit_diff(wanted, caption)
        and minimum_contained(boxes)):
    # The geometry remains the same owned X image; this is a different
    # luminance/padding representation, not another input or a recapture.
    transformed = normalized_same_capture()
    if transformed is not None:
        alternate, mapped = recognize(*transformed)
        if alternate == wanted and minimum_contained(mapped):
            print("minimum chooser: exact same-frame gray/padded OCR, mapped inside crop",
                  file=sys.stderr)
            caption, boxes = alternate, mapped
        else:
            print(f"minimum chooser same-frame gray/padded read {alternate[:70]!r}, "
                  f"mapped word bounds={mapped!r}", file=sys.stderr)
if mode not in ("all", "route", "route-inset", "label", "status-focus") or caption != wanted:
    if mode == "status-focus":
        raise SystemExit(f"focus: Undo inset caption not exact (words={len(boxes)})")
    detail = f"; word bounds={boxes!r}; crop={width*zoom}x{height*zoom}" if mode == "route-inset" else ""
    raise SystemExit(f"wanted {wanted!r}, received {caption[:70]!r}{detail}")
if not boxes or not all(0 <= u < u+w <= width*zoom and 0 <= v < v+h <= height*zoom
                        for u,v,w,h in boxes):
    if mode == "status-focus":
        raise SystemExit(f"focus: invalid Undo inset word bounds (words={len(boxes)})")
    raise SystemExit("missing or clipped chooser label")
l, t = min(x[0] for x in boxes), min(x[1] for x in boxes)
r, b = max(x[0]+x[2] for x in boxes), max(x[1]+x[3] for x in boxes)
if mode == "label" and not (2*zoom <= l < r <= (width-2)*zoom
                            and zoom <= t < b <= (height-1)*zoom):
    raise SystemExit("chooser header control touches crop edge")
if mode == "route-inset" and not (zoom <= l < r <= (width-1)*zoom
                                  and zoom <= t < b <= (height-1)*zoom):
    raise SystemExit(f"minimum chooser caption touches crop edge ({l},{t},{r},{b})")
if focus_frame is not None:
    if not (2*zoom <= l < r <= (width-2)*zoom and zoom <= t < b <= (height-1)*zoom):
        raise SystemExit(f"focus: Undo inset caption touches guard (bounds={l},{t},{r},{b})")
    undo_halo(focus_frame)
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
  local mode=${4:-arrow} y=$(($2 + 3)) width=33
  if [[ "$mode" == arrow-focus ]]; then
    left=$((left - 3)) y=$((y - 4)) width=39
  fi
  seen "$1" "$left" "$y" "$width" "$3" "$mode"
}
owned_order_focus() {
  at "$1" && order_arrow "$1" "$2" "$3" arrow-focus && at "$1"
}
observe_order_focus() {
  # The attempt log is separate from normal OCR. Count bounded reasons rather
  # than assuming that a missing four-sided ring was the input failure.
  local ocr_error_log="$scratch/order-focus-attempt.log"
  : >"$ocr_error_log"
  if owned_order_focus "$1" "$2" "$3"; then return 0; fi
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
minimum_edge() {
  local expected=$(($2 + 34 + 28 * 6))
  (( expected >= 240 && expected <= 292 )) && client_height "$1" 300 &&
    seen "$1" 4 "$((expected - 1))" 312 '' canvas && client_height "$1" 300
}
minimum_chooser() {
  open_choice "$1" "$2" && choice_header "$1" "$2" && wait_for 8 minimum_edge "$1" "$2"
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
  local ordinal=$3 path=$4 mode=${5:-route}
  seen "$1" 8 "$(($2 + 6 + 28 * ordinal))" 304 "${ordinal}http127001${port}${path}" "$mode"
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
phase='plain Return adds an exact in-folder link without opening it'
draft "$first" "$base" 'not a URL' && key "$first" Return &&
  wait_for 8 status "$first" "$base" enterafullhttporhttpsurl &&
  wait_for 8 seen "$first" 65 "$((base + 90))" 190 nosessionlinks all &&
  draft "$first" "$base" "$root/a?mark=first#section" &&
  key "$first" shift+Return && key "$first" KP_Enter &&
  wait_for 8 seen "$first" 65 "$((base + 90))" 190 nosessionlinks all &&
  held_return "$first" && wait_for 8 status "$first" "$base" linkadded &&
  title "$first" 'Choice Source' && title "$other" 'Choice Second' &&
  requests_are "$baseline" ||
  fail 'The key filter failed, Return did not add once, or the shelf navigated.'
# Without moving focus, retype the exact link. It must take the same duplicate
# path as clicking Add, not create a second record or retain the draft.
fill "$first" "$root/a?mark=first#section" && key "$first" Return &&
  wait_for 8 status "$first" "$base" linkalreadyadded && requests_are "$baseline" ||
  fail 'Return lost URL-field focus, failed exact deduplication, or fetched.'
phase='finish the original pointer and chooser coverage'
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
  choice_header "$first" "$base" &&
  wait_for 8 order_arrow "$first" "$base" later ||
  fail 'Could not positively locate enabled Move later with the first record selected.'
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

phase='keyboard Move later: before Return'
chooser "$first" "$base" 3 &&
  wait_for 8 shown_row "$first" "$base" 1 a &&
  wait_for 8 shown_row "$first" "$base" 2 c &&
  wait_for 8 shown_row "$first" "$base" 3 b &&
  wait_for 8 order_arrow "$first" "$base" later ||
  fail 'The exact reordered chooser and unpressed Move later glyph did not paint.'
seek_order_focus "$first" "$base" later ||
  fail 'Could not prove keyboard focus on Move later; no Return was attempted.'
phase='keyboard Move later: activate and verify'
key "$first" Return ||
  fail 'Could not deliver Return to the owned window after the focus check.'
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
# Two distinct glyphs per edge-pair path: a five-digit port and two
# ASCII path glyphs fit the product's 25-character URL caption.
minimum_paths=(a b c d ma ko)
for suffix in "${minimum_paths[@]}"; do
  add "$other" "$second_base" "$root/$suffix" || fail 'Could not seed six independent links.'
done
at "$other" && xdo windowsize "$other" 320 300 && wait_for 8 client_height "$other" 300 &&
  minimum_chooser "$other" "$second_base" ||
  fail 'The minimum chooser did not retain its complete header or remaining native page strip.'
ordinal=0
for suffix in "${minimum_paths[@]}"; do
  ordinal=$((ordinal + 1))
  wait_for 8 shown_row "$other" "$second_base" "$ordinal" "$suffix" route-inset ||
    fail "Could not verify the complete painted row $ordinal at 320x300."
done
wait_for 8 order_arrow "$other" "$second_base" earlier &&
  point "$other" "$found_x" "$found_y" &&
  wait_for 8 seen "$other" 8 "$((second_base + 62))" 304 linkorderupdated all &&
  minimum_chooser "$other" "$second_base" &&
  wait_for 8 shown_row "$other" "$second_base" 5 ko route-inset &&
  wait_for 8 shown_row "$other" "$second_base" 6 ma route-inset &&
  wait_for 8 minimum_edge "$other" "$second_base" &&
  client_height "$other" 300 && requests_are "$baseline" ||
  fail 'The minimum chooser did not move its exact fifth/sixth neighbors without a fetch.'
phase='resized keyboard Move later: before Return'
xdo windowsize "$other" 320 620 && wait_for 8 client_height "$other" 620 &&
  wait_for 8 choose_edge "$other" "$second_base" 6 && choice_header "$other" "$second_base" &&
  wait_for 8 shown_row "$other" "$second_base" 5 ko ||
  fail 'The exact resized chooser and its fifth row did not paint.'
seek_order_focus "$other" "$second_base" later ||
  fail 'Could not prove keyboard focus on resized Move later; no Return was attempted.'
phase='resized keyboard Move later: activate and verify'
key "$other" Return ||
  fail 'Could not deliver Return to the resized owned window after the focus check.'
wait_for 8 edge "$other" "$((second_base + 146))" &&
  chooser "$other" "$second_base" 6 &&
  wait_for 8 shown_row "$other" "$second_base" 5 ma &&
  wait_for 8 shown_row "$other" "$second_base" 6 ko &&
  key "$other" Escape && wait_for 8 edge "$other" "$((second_base + 146))" &&
  title "$other" 'Choice Second' && requests_are "$baseline" ||
  fail 'The resized chooser did not reverse through the positively focused native action.'

phase='Remove and a deliberately focused keyboard Undo restore the middle record'
front "$first" && links "$first" "$base" &&
  chooser "$first" "$base" 4 && wait_for 8 shown_row "$first" "$base" 2 b &&
  point "$first" "$found_x" "$found_y" && wait_for 8 edge "$first" "$((base + 146))" &&
  read_selection "$first" "$base" "$fourth_paint" ||
  fail 'The exact middle record did not become selected.'
undo_middle_paint=$current_paint
slot "$first" 195 "$base" 4 && wait_for 8 status "$first" "$base" undoremove &&
  read_selection "$first" "$base" "$undo_middle_paint" && requests_are "$baseline" ||
  fail 'Remove did not omit the selected middle record without fetching.'
# Enter is sent only after native focus paint independently proves Undo, not Open.
slot "$first" 80 "$base" 1 && key "$first" Tab && key "$first" Tab &&
  wait_for 8 undo_focus "$first" "$base" && held_return "$first" &&
  wait_for 8 status "$first" "$base" linkrestored &&
  wait_for 8 same_selection "$first" "$base" "$undo_middle_paint" &&
  requests_are "$baseline" ||
  fail 'A deliberate focused Undo did not restore the original second link exactly once.'

phase='physical Undo restores the first record and the status click is one-shot'
chooser "$first" "$base" 4 && wait_for 8 shown_row "$first" "$base" 1 a &&
  point "$first" "$found_x" "$found_y" &&
  read_selection "$first" "$base" "$undo_middle_paint" ||
  fail 'The exact first record did not become selected.'
undo_first_paint=$current_paint
slot "$first" 195 "$base" 4 && wait_for 8 status "$first" "$base" undoremove &&
  point "$first" "$found_x" "$found_y" &&
  wait_for 8 status "$first" "$base" linkrestored &&
  slot "$first" 160 "$base" 2 && wait_for 8 status "$first" "$base" linkrestored &&
  wait_for 8 same_selection "$first" "$base" "$undo_first_paint" &&
  requests_are "$baseline" ||
  fail 'The exact pointer undo was stale, repeated, or fetched.'

phase='dismissal and scope switches revoke Undo; keep the independent owner unchanged'
add "$first" "$base" "$root/temporary-close" && slot "$first" 195 "$base" 4 &&
  wait_for 8 status "$first" "$base" undoremove &&
  key "$first" Escape && wait_for 8 edge "$first" "$base" && links "$first" "$base" &&
  wait_for 8 status "$first" "$base" clearedwhenthiswindowcloses &&
  add "$first" "$base" "$root/temporary-scope" && slot "$first" 195 "$base" 4 &&
  wait_for 8 status "$first" "$base" undoremove && switch_link_scope "$first" "$base" 46 &&
  wait_for 8 status "$first" "$base" clearedwhenthiswindowcloses &&
  switch_link_scope "$first" "$base" 138 &&
  wait_for 8 status "$first" "$base" clearedwhenthiswindowcloses &&
  chooser "$first" "$base" 4 && wait_for 8 shown_row "$first" "$base" 4 d &&
  point "$first" "$found_x" "$found_y" && wait_for 8 same_selection "$first" "$base" "$fourth_paint" &&
  key "$first" Escape && wait_for 8 edge "$first" "$base" &&
  front "$other" && title "$other" 'Choice Second' &&
  wait_for 8 status "$other" "$second_base" linkorderupdated && requests_are "$baseline" ||
  fail 'An Undo offer crossed a dismissed shelf, scope, or independent window.'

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
