#!/usr/bin/env bash
# Find case and clear controls on an ordinary Symul window; no renderer or profile hooks.
set -euo pipefail
fail() { printf 'Find case control fixture (%s): %s\n' "$phase" "$*" >&2; exit 1; }
phase='startup'
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use a private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-case-control.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Find case control fixture failed: %s\n' "$phase" >&2
    for log in metric.log label.log requests browser.log wm.log; do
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
wait_for 25 owns_wm || fail 'Missing the owned window manager.'
: >"$scratch/requests"
python3 -u - "$scratch" <<'SERVER' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

root = Path(sys.argv[1])
pages = {"/a": "Case Fixture A", "/b": "Case Fixture B", "/c": "Case Window C"}

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        route = self.path if self.path in pages else "unexpected"
        with (root / "requests").open("a", encoding="ascii") as f:
            print(route, file=f)
        if route == "unexpected":
            self.send_error(404)
            return
        document = """<!doctype html><meta charset=utf-8><title>FIXTURE_TITLE</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22/%3E">
<style>html{background:#17ac79}body{margin:0;color:#101010;font:32px/56px sans-serif}
p{height:56px;margin:0;padding-left:24px}label{position:absolute;top:290px;left:40px;right:40px;
overflow:hidden;font:14px sans-serif}input{max-width:100%;box-sizing:border-box}</style>
<p>amber</p><p>AMBER</p><p>amber</p><p>cobalt</p>
<label>Disposable draft <input></label>
<script>
if (location.pathname === "/a") {
  const input = document.querySelector("input");
  input.addEventListener("input", e => {
    if (e.isTrusted && input.value === "case draft") document.title = "Case Fixture A draft ready";
  });
  addEventListener("keydown", e => {
    if (!e.isTrusted || e.ctrlKey || e.altKey || e.shiftKey || e.metaKey) return;
    if (!e.repeat && document.hasFocus() && input.value === "case draft") {
      if (e.key === "F8") document.title = "Case Fixture A keyboard restored";
      if (e.key === "F9") document.title = "Case Fixture A draft ready";
    }
    if (e.target === input) return;
    if (e.key === "j") {
      e.preventDefault();
      input.focus();
      if (document.activeElement === input) document.title = "Case Fixture A draft focused";
    }
    if (e.key === "k" && input.value === "case draft") document.title = "Case Fixture A draft kept";
  });
}
if (location.pathname === "/c") {
  addEventListener("keydown", e => {
    if (!e.isTrusted || e.repeat || e.ctrlKey || e.altKey || e.shiftKey || e.metaKey
        || !document.hasFocus()) return;
    if (e.key === "F8") document.title = "Case Window C keyboard ready";
    if (e.key === "Escape" && document.title === "Case Window C keyboard ready") {
      document.title = "Case Window C observed Escape";
    }
  });
}
</script>""".replace("FIXTURE_TITLE", pages[route]).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(document)))
        self.end_headers()
        self.wfile.write(document)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (root / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
SERVER
server=$!
wait_for 8 test -s "$scratch/port"
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( 10#$port <= 65535 )) || fail 'Invalid loopback port.'
origin="http://127.0.0.1:$port"
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light \
  "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$origin/a" \
  >"$scratch/browser.log" 2>&1 &
browser=$!

owned() { [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser" ]]; }
at() { owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]]; }
front() { owns_wm && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
key() { at "$1" && xdo key --clearmodifiers "$2"; }
point() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1" && xdo click 1; }
fixture_width() {
  local width
  width=$(xdo getwindowgeometry --shell "$1" | awk -F= '$1 == "WIDTH" {print $2}') || return 1
  [[ "$width" == 320 || "$width" == 900 ]] || return 1
  printf '%s\n' "$width"
}
page_key() {
  local width page_x=150
  front "$1" && width=$(fixture_width "$1") || return 1
  # Same document-local click. The native rail is not a page key target.
  if [[ "$width" == 900 ]]; then page_x=$((252 + page_x)); fi
  point "$1" "$page_x" 510 && key "$1" "$2"
}
title() { owned "$1" && [[ $(xdo getwindowname "$1" 2>/dev/null) == "Symul | $2" ]]; }
find_title() {
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" 2>/dev/null || true)
  [[ ${#hits[@]} == 1 && ${hits[0]} =~ ^[1-9][0-9]*$ ]] && owned "${hits[0]}" || return 1
  found=${hits[0]}
}
go() {
  front "$1" && key "$1" ctrl+l && key "$1" ctrl+a &&
    xdo type --clearmodifiers "$origin/$2" && key "$1" Return
}
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
width_ok() {
  local geometry
  geometry=$(xdo getwindowgeometry --shell "$1") || return 1
  grep -Fxq "WIDTH=$2" <<<"$geometry" && grep -Fxq 'HEIGHT=620' <<<"$geometry"
}
resize() { front "$1" && xdo windowsize "$1" "$2" 620 && wait_for 8 width_ok "$1" "$2"; }
metrics() {
  local sample width
  local -a layout=()
  at "$1" && width=$(fixture_width "$1") || return 1
  if [[ "$width" == 900 ]]; then layout=(--concept-rail); fi
  sample=$(python3 "$here/linux-chrome-colors.py" "$1" find-case-metrics "${layout[@]}" \
    2>"$scratch/metric.log") || return 1
  [[ "$sample" =~ ^[0-9]+\ [0-9]+\ [a-f0-9]+$ ]] || return 1
  read -r edge mask status <<<"$sample"
}
closed() { metrics "$1" && [[ "$mask" == 0 ]] && (( edge <= 115 )); }
mask_at() {
  metrics "$1" && [[ "$mask" == "$2" ]] && (( edge == open_edge ))
}
fresh_mask() {
  local previous=''
  for _ in {1..35}; do
    if mask_at "$1" "$2"; then
      if [[ "$status" == "$previous" ]]; then return 0; fi
      previous=$status
    else
      previous=''
    fi
    sleep 0.18
  done
  return 1
}
menu_ready() { metrics "$1" && [[ "$mask" == 0 ]] && (( edge == base + 102 )); }
painted_option() {
  at "$1" || return 1
  timeout -k 1s 4s python3 - "$1" "$base" "$2" <<'PROBE'
import ctypes as c
import re
import subprocess
import sys

xid, base, want = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
left, width = {
    "clearquery": (158, 96),
    "undo": (260, 52),
    "undoabsent": (260, 52),
}.get(want, (8, 144))
top, height, zoom = base, 24, 4
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetImage.argtypes = [ptr, wid, ii, ii, uu, uu, wid, ii]
x.XGetImage.restype = ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ii, ii], wid
x.XDestroyImage.argtypes = [ptr]
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("no private X display")
result = x.XGetImage(display, xid, left, top, width, height, wid(-1), 2)
if not result:
    raise SystemExit("no case option image from owned client")
try:
    pixels = bytearray()
    for v in range(height):
        row = [x.XGetPixel(result, u, v) for u in range(width)]
        scan = bytes(value for p in row for value in (((p >> 16)&255, (p >> 8)&255, p&255) * zoom))
        pixels.extend(scan * zoom)
finally:
    x.XDestroyImage(result)
    x.XCloseDisplay(display)
if want == "undoabsent":
    # The hidden button must leave the stock option canvas, not an
    # unreadable label or clipped hit area. Sample the exact interior.
    def pixel(u, y):
        index = 3 * (y * width * zoom * zoom + u * zoom)
        return tuple(pixels[index:index+3])

    colors = {pixel(u, y) for y in range(4, height-4) for u in range(4, width-4)}
    if len(colors) != 1:
        raise SystemExit("the Undo slot does not contain blank stock option paint")
    raise SystemExit(0)
ppm = f"P6\n{width*zoom} {height*zoom}\n255\n".encode("ascii") + pixels
out = subprocess.run(["tesseract", "stdin", "stdout", "--psm", "7", "tsv"],
                     input=ppm, capture_output=True, timeout=2, check=True)
words = [f for line in out.stdout.decode().splitlines()
         if len(f := line.split("\t")) == 12 and f[0] == "5"]
caption = re.sub(r"[^a-z]", "", "".join(f[11] for f in words).casefold())
if caption != want:
    raise SystemExit(f"expected visible option {want!r}, got OCR {caption[:32]!r}")
boxes = [tuple(int(f[i]) for i in (6, 7, 8, 9)) for f in words]
if not all(0 <= u < u+w <= width*zoom and 0 <= v < v+h <= height*zoom for u,v,w,h in boxes):
    raise SystemExit("case label not completely inside its measured row")
l, t = min(x[0] for x in boxes), min(x[1] for x in boxes)
r, b = max(x[0]+x[2] for x in boxes), max(x[1]+x[3] for x in boxes)
if want in ("clearquery", "undo"):
    # Require distinct high-contrast ink and background in the actual label
    # crop, not just in the surrounding focus ring or the neighboring button.
    def linear(c):
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    lut = [linear(channel / 255) for channel in range(256)]
    luminance = []
    for y in range(t, b, zoom):
        for u in range(l, r, zoom):
            i = 3 * (y * width * zoom + u)
            red, green, blue = (lut[v] for v in pixels[i:i+3])
            luminance.append(0.2126*red + 0.7152*green + 0.0722*blue)
    luminance.sort()
    lower = luminance[len(luminance)//20]
    upper = luminance[(len(luminance)-1)*9//10]
    if (upper + 0.05) / (lower + 0.05) < 4.5:
        raise SystemExit(f"visible {want} label failed the 4.5:1 paint check")
print(left + (l+r)//(2*zoom), top + (t+b)//(2*zoom))
PROBE
}
case_label() {
  local sample
  sample=$(painted_option "$1" "matchcase$2" 2>"$scratch/label.log") || return 1
  [[ "$sample" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r case_x case_y <<<"$sample"
}
# The exact Case slot comes from the positively recognized caption above.
# Require two matching full native blue focus bands, never merely a ring
# elsewhere in the window, a blue glyph, a hover, or a textfield selection.
case_focus() {
  at "$1" || return 1
  local actual
  actual=$(
    timeout -k 1s 4s python3 -IB - "$here" "$1" "$2" "$base" <<'FOCUS_PROBE'
import runpy
from pathlib import Path
import sys

here = Path(sys.argv[1])
window, width, base = map(int, sys.argv[2:])
if width not in (320, 900) or not 70 <= base <= 108:
    raise SystemExit("invalid owned Find focus sample")
frame = runpy.run_path(str(here / "linux-omnibox-surface-fixture.py"))["NativeFrame"]()
try:
    bounds = frame.bounds(window)
    if bounds != (width, 620, 24):
        raise SystemExit(f"wrong owned Find focus geometry: {bounds}")
    # Stock Case occupies x=8..151 and starts at Find's 24px option row.
    # Inspect bounded native focus outset, never the next control.
    pixels = frame.capture(window, width, 7, base-6, 146, 36)
finally:
    frame.close()
blue = 0x0b57d0

def bounded(row, left, right):
    return (all(p == blue for p in row[left:right])
            and row[left-1] != blue and row[right] != blue)

tops = [y for y in range(13)
        if bounded(pixels[y], 4, 142) and bounded(pixels[y+1], 1, 145)]
bottoms = [y for y in range(20, 36)
           if bounded(pixels[y-1], 1, 145) and bounded(pixels[y], 4, 142)]
if len(tops) == len(bottoms) == 1 and 23 <= bottoms[0]-tops[0] <= 33:
    print("focused")
elif not any(p == blue for row in pixels[6:30] for p in row[1:145]):
    # This negative witness is precisely the 144x24 Case control, not
    # the extra outset rows reserved for the positive paired-ring proof.
    # The neighboring editor paints its own blue rails at base+27..29.
    print("unfocused")
else:
    runs = []
    for y, row in enumerate(pixels, start=-6):
        start = None
        for x, pixel in enumerate([*row, -1], start=7):
            if pixel == blue and start is None:
                start = x
            elif pixel != blue and start is not None:
                runs.append((y, start, x-1))
                start = None
    raise SystemExit(f"ambiguous owned Case blue rails: top={tops} bottom={bottoms} x-runs={runs}")
FOCUS_PROBE
  ) || return 1
  at "$1" && [[ "$actual" == "$3" ]]
}
clear_label() {
  local sample
  sample=$(painted_option "$1" clearquery 2>"$scratch/label.log") || return 1
  [[ "$sample" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r clear_x clear_y <<<"$sample"
}
undo_label() {
  local sample
  sample=$(painted_option "$1" undo 2>"$scratch/label.log") || return 1
  [[ "$sample" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r undo_x undo_y <<<"$sample"
}
undo_absent() { painted_option "$1" undoabsent 2>"$scratch/label.log"; }
click_case() {
  local width
  at "$1" && width=$(fixture_width "$1") || return 1
  click_case_x=$case_x click_case_y=$case_y
  if [[ "$width" == 900 ]]; then
    # The open native control is 24px tall from base. Its top interior
    # overlaps only the rail's 8px padding once closed, not a live tab row.
    # The changed painted mask must still positively prove this real hit.
    click_case_y=$((base + 4))
  fi
  point "$1" "$click_case_x" "$click_case_y"
}
opened() { metrics "$1" && [[ "$mask" == 0 ]] && (( edge >= base + 43 && edge <= base + 70 )); }
open_find() {
  front "$1" && wait_for 8 closed "$1" || return 1
  base=$edge
  key "$1" ctrl+f && wait_for 8 opened "$1" && wait_for 8 case_label "$1" off || return 1
  open_edge=$edge
}
reverted() { metrics "$1" && [[ "$mask" == 0 && "$edge" == "$base" ]]; }
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

wait_for 25 find_title 'Case Fixture A' || fail 'Missing the original owned document.'
first=$found
phase='seed two tabs and a second ordinary window'
resize "$first" 320 && wait_for 8 closed "$first" || fail 'The original narrow page did not paint.'
base=$edge
key "$first" alt+f && wait_for 8 menu_ready "$first" && point "$first" 64 "$((base + 18))" &&
  wait_for 10 find_title Start || fail 'The exact native New window control did not open.'
other=$found
[[ "$first" != "$other" ]] || fail 'Missing independent owner.'
go "$other" c && wait_for 8 title "$other" 'Case Window C' ||
  fail 'The second owner did not navigate.'
page_key "$first" ctrl+t && wait_for 8 title "$first" Start &&
  go "$first" b && wait_for 8 title "$first" 'Case Fixture B' ||
  fail 'Could not open the second live tab.'
page_key "$first" ctrl+1 && wait_for 8 title "$first" 'Case Fixture A' ||
  fail 'Could not return to the original tab.'
page_key "$first" j && wait_for 8 title "$first" 'Case Fixture A draft focused' &&
  at "$first" && xdo type --clearmodifiers 'case draft' &&
  wait_for 8 title "$first" 'Case Fixture A draft ready' ||
  fail 'The original physical input was not witnessed.'
baseline=$'/a\n/c\n/b'
requests_are "$baseline" || fail 'Unexpected seed requests.'

for width in 320 900; do
  phase="physical click and keyboard case inverse at ${width}px"
  resize "$first" "$width" && open_find "$first" || fail 'Missing exact open Find case control.'
  key "$first" shift+Tab && key "$first" space && fresh_mask "$first" 0 &&
    wait_for 8 case_label "$first" on ||
    fail 'The disabled empty Clear must not prevent reaching Match case from the editor.'
  blank_case_status=$status
  key "$first" shift+Tab && key "$first" space && fresh_mask "$first" 0 &&
    wait_for 8 case_label "$first" off || fail 'Could not restore the empty default mode.'
  at "$first" && xdo type --clearmodifiers AMBER && fresh_mask "$first" 7 ||
    fail 'Case-insensitive search did not paint exactly three matching rows.'
  click_case "$first" && fresh_mask "$first" 2 &&
    wait_for 8 case_label "$first" on ||
    fail 'The physical case click did not retain the query and paint only the uppercase row.'
  opened_x=$click_case_x opened_y=$click_case_y
  matched_case_status=$status
  phase="clear an exact owned query at ${width}px"
  wait_for 8 clear_label "$first" || fail 'The enabled Clear query caption was not readable.'
  if [[ "$width" == 320 ]]; then
    point "$first" "$clear_x" "$clear_y" || fail 'Could not click the painted Clear query control.'
  else
    key "$first" shift+Tab && key "$first" space ||
      fail 'Could not keyboard-activate the Clear query control from the input.'
  fi
  fresh_mask "$first" 0 && [[ "$status" == "$blank_case_status" ]] &&
    wait_for 8 case_label "$first" on && requests_are "$baseline" ||
    fail 'Clear did not restore the exact empty count, remove highlights and retain mode and layout.'
  phase="single-use physical Undo after Clear at ${width}px"
  wait_for 8 undo_label "$first" || fail 'Missing the distinct readable Undo control.'
  if [[ "$width" == 320 ]]; then
    point "$first" "$clear_x" "$clear_y" && fresh_mask "$first" 0 &&
      [[ "$status" == "$blank_case_status" ]] && wait_for 8 undo_label "$first" ||
      fail 'The retired Clear position acted as Undo or changed the empty search.'
    point "$first" "$undo_x" "$undo_y" || fail 'Could not click the painted Undo control.'
  else
    key "$first" shift+Tab && key "$first" space ||
      fail 'Could not keyboard-activate the distinct Undo control from the input.'
  fi
  fresh_mask "$first" 2 && [[ "$status" == "$matched_case_status" ]] &&
    wait_for 8 case_label "$first" on && wait_for 8 undo_absent "$first" &&
    requests_are "$baseline" ||
    fail 'Undo did not restore the exact original match and mode, or a second Undo remained.'
  key "$first" shift+Tab && key "$first" space && fresh_mask "$first" 0 &&
    wait_for 8 undo_label "$first" ||
    fail 'Undo did not restore focus to the editor or subsequent Clear failed.'
  at "$first" && xdo type --clearmodifiers AMBER && fresh_mask "$first" 2 &&
    wait_for 8 undo_absent "$first" ||
    fail 'New typing did not begin a fresh query in the same focused editor or retire Undo.'
  key "$first" shift+Tab && key "$first" shift+Tab && key "$first" space &&
    fresh_mask "$first" 7 &&
    wait_for 8 case_label "$first" off ||
    fail 'Keyboard could not activate the same focusable case control.'
  phase="editor Escape baseline at ${width}px"
  key "$first" Escape && wait_for 8 reverted "$first" ||
    fail 'Editor Escape did not clear the real highlights and close both Find rows.'
  phase="explicit Escape from exact focused Case button at ${width}px"
  open_find "$first" && at "$first" && xdo type --clearmodifiers AMBER &&
    fresh_mask "$first" 7 || fail 'The exact live three-match Find query was not ready.'
  wait_for 8 case_label "$first" off || fail 'The exact painted Case caption was not ready.'
  wait_for 8 case_focus "$first" "$width" unfocused ||
    fail 'The Case control itself was not positively unfocused before Tab traversal.'
  key "$first" shift+Tab && key "$first" shift+Tab &&
    wait_for 8 case_focus "$first" "$width" focused ||
    fail 'Did not positively witness physical keyboard focus on the Case button.'
  key "$first" shift+Escape && wait_for 8 case_focus "$first" "$width" focused &&
    fresh_mask "$first" 7 && requests_are "$baseline" ||
    fail 'Modified Escape dismissed Find, moved focus, or changed requests.'
  key "$first" Escape && wait_for 8 reverted "$first" &&
    key "$first" F8 && wait_for 8 title "$first" 'Case Fixture A keyboard restored' &&
    key "$first" F9 && wait_for 8 title "$first" 'Case Fixture A draft ready' &&
    requests_are "$baseline" ||
    fail 'Plain Escape from Case did not return actual keyboard focus to its page without a request.'
  point "$first" "$opened_x" "$opened_y" && wait_for 8 reverted "$first" &&
    title "$first" 'Case Fixture A draft ready' ||
    fail 'Stale case coordinates affected the closed view.'
  requests_are "$baseline" || fail 'The case action caused an HTTP document request.'
done

phase='establish the distinct secondary page at an exact supported geometry'
[[ "$first" != "$other" ]] && owned "$first" && resize "$other" 320 &&
  wait_for 8 closed "$other" && title "$other" 'Case Window C' && requests_are "$baseline" ||
  fail 'The independent secondary window did not have its exact 320x620 page and baseline.'
phase='arm the focused Case presentation in the primary window'
resize "$first" 320 && open_find "$first" && at "$first" && xdo type --clearmodifiers AMBER &&
  fresh_mask "$first" 7 && key "$first" shift+Tab && key "$first" shift+Tab &&
  wait_for 8 case_focus "$first" 320 focused ||
  fail 'No exact armed Case control before foreground owner changed.'
phase='authenticate independent page keyboard delivery before Escape'
page_key "$other" F8 && wait_for 8 title "$other" 'Case Window C keyboard ready' &&
  at "$other" && requests_are "$baseline" ||
  fail 'The exact other renderer did not receive the trusted ready key.'
phase='physical Escape reaches the independent renderer'
key "$other" Escape || fail 'The second owner was not foreground for physical Escape.'
wait_for 8 title "$other" 'Case Window C observed Escape' &&
  at "$other" && requests_are "$baseline" ||
  fail 'Escape did not reach the verified secondary renderer with unchanged requests.'
phase='the returned primary still owns its live Find presentation'
front "$first" && fresh_mask "$first" 7 || fail 'Escape in the other window changed the first Find.'
wait_for 8 case_focus "$first" 320 focused ||
  fail 'The original exact Case focus did not return with the first window.'
key "$first" Escape && wait_for 8 reverted "$first" &&
  key "$first" F8 && wait_for 8 title "$first" 'Case Fixture A keyboard restored' &&
  key "$first" F9 && wait_for 8 title "$first" 'Case Fixture A draft ready' &&
  requests_are "$baseline" || fail 'Returning Escape did not close only the exact owned Find.'

phase='hidden tab-handoff target and independent window'
open_find "$first" && at "$first" && xdo type --clearmodifiers AMBER &&
  fresh_mask "$first" 7 && click_case "$first" &&
  fresh_mask "$first" 2 && wait_for 8 case_label "$first" on ||
  fail 'Could not arm the original case session for the handoff.'
old_x=$click_case_x old_y=$click_case_y
key "$first" shift+Tab && key "$first" space && fresh_mask "$first" 0 &&
  wait_for 8 undo_label "$first" || fail 'Could not prove Undo was armed before the tab handoff.'
page_key "$first" ctrl+2 && wait_for 8 title "$first" 'Case Fixture B' &&
  wait_for 8 reverted "$first" && point "$first" "$old_x" "$old_y" &&
  wait_for 8 reverted "$first" && title "$first" 'Case Fixture B' ||
  fail 'Old case controls acted in the second tab.'
open_find "$first" && wait_for 8 undo_absent "$first" &&
  at "$first" && xdo type --clearmodifiers AMBER &&
  fresh_mask "$first" 7 && key "$first" Escape && wait_for 8 reverted "$first" ||
  fail 'The second tab inherited the original case mode or query.'
resize "$other" 320 && open_find "$other" && wait_for 8 undo_absent "$other" &&
  at "$other" && xdo type --clearmodifiers AMBER &&
  fresh_mask "$other" 7 && key "$other" Escape && wait_for 8 reverted "$other" ||
  fail 'The second window inherited the original case mode or query.'
page_key "$first" ctrl+1 && wait_for 8 title "$first" 'Case Fixture A draft ready' &&
  page_key "$first" k && wait_for 8 title "$first" 'Case Fixture A draft kept' &&
  requests_are "$baseline" || fail 'The original in-document draft or exact requests changed.'

phase='ordinary owned window close'
front "$other" && key "$other" alt+F4 && wait_for 12 gone "$other" ||
  fail 'Could not normally close the second owner.'
front "$first" && key "$first" alt+F4 && wait_for 12 browser_gone ||
  fail 'Could not normally close the last owner.'
wait "$browser"
browser=''
echo 'Find controls: 320px/900px physical pointer and keyboard, exact three/one/zero highlight rows, Escape restores owned page from a focused button, no reload, isolated tab/window.'
