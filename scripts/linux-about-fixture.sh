#!/usr/bin/env bash
# Native About disclosure acceptance, ordinary product in private Xvfb.
set -euo pipefail
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -f "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} && "$UID" != 0 ]] ||
  fail 'Use an authenticated private Xvfb display as a non-root user.'
for tool in python3 xdotool timeout openbox tesseract; do command -v "$tool" >/dev/null; done
dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-about.XXXXXX")
export TMPDIR="$scratch"
browser='' server='' wm=''
cleanup() {
  local status=$? pid
  trap - EXIT
  for pid in "$browser" "$server" "$wm"; do
    [[ -n "$pid" ]] || continue
    if jobs -pr | grep -Fxq -- "$pid"; then kill "$pid" 2>/dev/null || true; fi
    for _ in {1..25}; do
      if ! jobs -pr | grep -Fxq -- "$pid"; then break; fi
      sleep 0.1
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
    wait "$pid" 2>/dev/null || true
  done
  if (( status )); then
    printf 'About fixture failed: %s\n' "$phase" >&2
    for log in requests browser.log wm.log wm-check.log; do
      [[ ! -f "$scratch/$log" ]] || tail -n 30 "$scratch/$log" >&2
    done
  fi
  rm -rf -- "$scratch"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
phase='isolated openbox/startup'
wait_for() {
  local end=$((SECONDS + $1)); shift
  while (( SECONDS < end )); do
    if "$@"; then return 0; fi
    sleep 0.15
  done
  return 1
}
xdo() { timeout -k 1s 3s xdotool "$@"; }
env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 3s 300s python3 \
  "$dir/linux-offline-x11-ready.py" start "$scratch/wm" "$(type -P openbox)" >"$scratch/wm.log" 2>&1 &
wm=$!
owns_wm() {
  local pid
  [[ -s "$scratch/wm" ]] && kill -0 "$wm" 2>/dev/null || return 1
  pid=$(cat -- "$scratch/wm") || return 1
  [[ "$pid" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 1s 2s python3 \
    "$dir/linux-offline-x11-ready.py" verify "$pid" >"$scratch/wm-check.log" 2>&1
}
wait_for 25 owns_wm
mapfile -t versions < <(sed -n 's/^version = "\([0-9A-Za-z.+-]*\)"$/\1/p' "$dir/../Cargo.toml")
[[ ${#versions[@]} == 1 && ${versions[0]} =~ ^[0-9]+\.[0-9]+\.[0-9]+([.+-][A-Za-z0-9.+-]+)?$ ]] ||
  fail 'Expected one package version in the current trusted fixture source.'
version=${versions[0]}
: >"$scratch/requests"
python3 -u - "$scratch" <<'SERVER' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

scratch = Path(sys.argv[1])

class Page(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        admitted = self.path == "/about-draft"
        with (scratch / "requests").open("a", encoding="ascii") as log:
            print("draft" if admitted else "unexpected", file=log)
        if not admitted:
            self.send_error(404)
            return
        body = b'''<!doctype html><meta charset=utf-8><title>About Fixture Ready</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html{background:#1d7358;color:white}</style>
<label>Synthetic draft <input id="draft"></label>
<script>
const field = document.getElementById("draft");
field.addEventListener("input", () => {
  if (field.value === "keep this draft") document.title = "About Draft Ready";
});
let checked = 0;
addEventListener("keydown", event => {
  if (!event.isTrusted || event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
  if (event.target !== field && event.key === "j") {
    event.preventDefault();
    field.focus();
    if (document.activeElement === field) document.title = "About Draft Input Focused";
  }
  if (event.target !== field && event.key === "k" && field.value === "keep this draft") {
    document.title = "About Draft Retained " + ++checked;
  }
});
</script>'''
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

with ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
    (scratch / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
SERVER
server=$!
wait_for 8 test -s "$scratch/port"
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 ))
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light \
  "$dir/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=http://127.0.0.1:$port/about-draft" \
  >"$scratch/browser.log" 2>&1 &
browser=$!

owned() { [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser" ]]; }
find_title() {
  local -a found
  mapfile -t found < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" 2>/dev/null || true)
  [[ ${#found[@]} == 1 && ${found[0]} =~ ^[1-9][0-9]*$ ]] && owned "${found[0]}" || return 1
  found_window=${found[0]}
}
has_title() { owned "$1" && [[ $(xdo getwindowname "$1" 2>/dev/null) == "Symul | $2" ]]; }
at() { owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]]; }
foreground() { owns_wm && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
key() { at "$1" && xdo key --clearmodifiers "$2"; }
point() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1" && xdo click 1; }
only_browser_window() {
  local -a found
  mapfile -t found < <(xdo search --all --onlyvisible --pid "$browser" --name '^Symul( \| .*)?$' 2>/dev/null || true)
  [[ ${#found[@]} == 1 && ${found[0]} == "$1" ]]
}

probe() {
  owned "$1" || return 1
  timeout -k 1s 5s python3 - "$1" "$2" "${3:-edge}" "$version" "${menu_top:-0}" "$port" <<'PROBE'
import ctypes as ct
import re
import subprocess
import sys

xid, wide = map(int, sys.argv[1:3])
mode, version, menu_edge, port = sys.argv[3:7]
menu_edge = int(menu_edge)
x = ct.CDLL("libX11.so.6")
ptr, wid, num, unsigned = ct.c_void_p, ct.c_ulong, ct.c_int, ct.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [ct.c_char_p], ptr
x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [ptr], num
x.XGetGeometry.argtypes = [
    ptr, wid, ct.POINTER(wid), ct.POINTER(num), ct.POINTER(num),
    ct.POINTER(unsigned), ct.POINTER(unsigned), ct.POINTER(unsigned), ct.POINTER(unsigned),
]
x.XGetGeometry.restype = num
x.XGetImage.argtypes = [ptr, wid, num, num, unsigned, unsigned, wid, num]
x.XGetImage.restype = ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, num, num], wid
x.XDestroyImage.argtypes, x.XDestroyImage.restype = [ptr], num
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit(1)

def pixels(left, top, width, height):
    image = x.XGetImage(display, xid, left, top, width, height, wid(-1), 2)
    if not image:
        raise SystemExit(1)
    try:
        return [[x.XGetPixel(image, col, row) & 0xffffff for col in range(width)]
                for row in range(height)]
    finally:
        x.XDestroyImage(image)

def flat_green(rectangle):
    return all(pixel == 0x1d7358 for row in rectangle for pixel in row)

try:
    root, left, top = wid(), num(), num()
    width, height, border, depth = unsigned(), unsigned(), unsigned(), unsigned()
    geom = [root, left, top, width, height, border, depth]
    if (not x.XGetGeometry(display, xid, *(ct.byref(item) for item in geom))
            or width.value != wide or wide not in (320, 1000)
            or not 500 <= height.value <= 800 or depth.value != 24):
        raise SystemExit(1)
    # The measured concept rail is beside the deck, not above the Menu.
    rail = 168 if wide >= 720 else 0
    edges = []
    for xoff in (rail + 4, wide - 12):
        stripe = pixels(xoff, 0, 8, 315)
        edge = next((y for y in range(42, 301) if flat_green(stripe[y:y+10])), None)
        if edge is None or not flat_green(pixels(xoff, height.value - 12, 8, 8)):
            raise SystemExit(1)
        edges.append(edge)
    if edges[0] != edges[1]:
        raise SystemExit(1)
    edge = edges[0]
    if rail:
        for y in (edge + 12, height.value - 12):
            rail_side = pixels(rail - 1, y, 1, 8)
            deck_side = pixels(rail, y, 1, 8)
            if (any(pixel != 0xdee1e6 for row in rail_side for pixel in row)
                    or not flat_green(deck_side)):
                raise SystemExit(1)
    if mode == "edge":
        print(edge)
        raise SystemExit(0)
    if mode == "page-point":
        # Select only an inert point that the actual synthetic document paints.
        xx = rail + 150
        yy = edge + min(200, (height.value - edge) // 2)
        if not flat_green(pixels(xx - 4, yy - 4, 8, 8)):
            raise SystemExit(1)
        print(xx, yy)
        raise SystemExit(0)
    if mode != "version" or edge < 160:
        raise SystemExit(1)

    # Keep the exact old 28px About crop; a verified site adds one 28px
    # row after it. Neither startup receipt fallback nor an extra row may
    # hide or alter the package-version assertion.
    disclosure = edge - menu_edge
    if not (30 <= disclosure <= 34 or 58 <= disclosure <= 62):
        raise SystemExit(1)
    site_visible = disclosure >= 58
    crop = pixels(8, edge - 31 - 28 * site_visible, 304, 28)
    identity = pixels(8, edge - 31, 304, 28) if site_visible else None
finally:
    x.XCloseDisplay(display)

def caption(crop):
    gray = [[(77*(p >> 16) + 150*((p >> 8) & 255) + 29*(p & 255)) >> 8 for p in row]
            for row in crop]
    values = sorted(value for row in gray for value in row)
    low, high = values[len(values) // 200], values[len(values) * 3 // 4]
    if high - low < 32:
        raise SystemExit(1)
    scale, pad = 4, 16
    out_width = len(gray[0]) * scale + 2 * pad
    raster = [b"\xff" * out_width] * pad
    for row in gray:
        samples = bytes(max(0, min(255, (value-low)*255//(high-low))) for value in row)
        expanded = b"\xff" * pad + b"".join(bytes([value]) * scale for value in samples) + b"\xff" * pad
        raster.extend([expanded] * scale)
    raster.extend([b"\xff" * out_width] * pad)
    header = f"P5\n{out_width} {len(raster)}\n255\n".encode("ascii")
    completed = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7", "--dpi", "300"],
        input=header + b"".join(raster), stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, check=True, timeout=3)
    words = lambda value: re.findall(r"[a-z0-9]+", value.casefold())
    return words(completed.stdout.decode("utf-8"))

expected = re.findall(r"[a-z0-9]+", f"Symul {version} Linux developer preview".casefold())
if caption(crop) != expected:
    raise SystemExit(1)
if identity is not None and caption(identity) != ["http", "address", "127", "0", "0", "1", port]:
    raise SystemExit(1)
print(edge)
PROBE
}
capture_closed() { closed_top=$(probe "$wid" "$width"); }
capture_page_point() { page_point=$(probe "$wid" "$width" page-point); }
point_page() {
  local x y
  wait_for 8 capture_page_point && [[ "$page_point" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r x y <<<"$page_point"
  point "$wid" "$x" "$y"
}
closed_again() { [[ $(probe "$wid" "$width" 2>/dev/null) == "$closed_top" ]]; }
stock_menu() {
  menu_top=$(probe "$wid" "$width" 2>/dev/null) &&
    (( menu_top - closed_top >= 98 && menu_top - closed_top <= 106 ))
}
about_now() {
  about_top=$(probe "$wid" "$width" version 2>/dev/null) &&
    (( (about_top - menu_top >= 30 && about_top - menu_top <= 34) ||
       (about_top - menu_top >= 58 && about_top - menu_top <= 62) ))
}
new_window_gone() { ! xdo getwindowgeometry "$new_window" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }
only_one_fixture_get() { printf 'draft\n' | cmp -s - "$scratch/requests"; }

wait_for 24 find_title 'About Fixture Ready'
wid=$found_window
phase='wide initial painted deck and exact draft input focus'
width=1000
foreground "$wid" && xdo windowsize "$wid" "$width" 620 &&
  point_page && key "$wid" j &&
  wait_for 8 has_title "$wid" 'About Draft Input Focused' ||
  fail 'Could not focus the draft input from the painted owned page.'
at "$wid" && xdo type --clearmodifiers 'keep this draft'
wait_for 10 has_title "$wid" 'About Draft Ready'
retained=0
for width in 320 1000; do
  phase="owned ${width}px menu geometry, native version, focus and draft"
  foreground "$wid" && xdo windowsize "$wid" "$width" 620
  wait_for 8 capture_closed
  key "$wid" alt+f && wait_for 8 stock_menu
  first_y=$((menu_top - 84))
  (( first_y > closed_top && first_y < menu_top ))
  point "$wid" 182 "$first_y"
  wait_for 12 about_now
  only_browser_window "$wid" && only_one_fixture_get
  # Escape closes the stock menu and returns focus to its original trigger.
  key "$wid" Escape && wait_for 8 closed_again
  key "$wid" Return && wait_for 8 stock_menu
  # Reopening the menu must not retain the previously disclosed version row.
  key "$wid" Escape && wait_for 8 closed_again
  point_page && key "$wid" k
  retained=$((retained + 1))
  wait_for 8 has_title "$wid" "About Draft Retained $retained"
  only_one_fixture_get
done

phase='stock narrow New window button still centered at x64 and works'
width=320
foreground "$wid" && xdo windowsize "$wid" "$width" 620 && wait_for 8 capture_closed
key "$wid" alt+f && wait_for 8 stock_menu
point "$wid" 64 "$((menu_top - 84))"
wait_for 12 find_title Start
new_window=$found_window
[[ "$new_window" != "$wid" ]] && has_title "$wid" 'About Draft Retained 2'
foreground "$new_window" && key "$new_window" alt+F4 && wait_for 10 new_window_gone
has_title "$wid" 'About Draft Retained 2' && only_one_fixture_get

phase='normal browser exit'
foreground "$wid" && key "$wid" alt+F4 && wait_for 12 browser_gone
wait "$browser"
browser=''
only_one_fixture_get
echo 'Menu About displayed the exact native package version, reset with Escape, kept two DOM draft checks and no extra fixture requests; stock New window still works.'
