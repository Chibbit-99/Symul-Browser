#!/usr/bin/env bash
# Physical New tab picker action, ordinary product in private Xvfb.
set -euo pipefail
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -f "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} && "$UID" != 0 ]] ||
  fail 'Use an authenticated private Xvfb display as a non-root user.'
for tool in python3 xdotool timeout openbox; do command -v "$tool" >/dev/null; done
dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-picker-new.XXXXXX")
export TMPDIR="$scratch"
browser='' server='' wm=''
cleanup() {
  local status=$? pid
  trap - EXIT
  if (( status )); then
    for wid in "${a:-}" "${b:-}"; do
      [[ -n "$wid" ]] || continue
      printf 'Client %s: %s\n' "$wid" "$(xdo getwindowname "$wid" 2>/dev/null || true)" \
        >>"$scratch/windows.log"
      xdo getwindowgeometry "$wid" >>"$scratch/windows.log" 2>&1 || true
    done
  fi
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
    printf 'Picker New tab fixture failed: %s\n' "$phase" >&2
    printf 'Picker edge closed/open=%s/%s; painted + at %s %s\n' \
      "${closed:-unknown}" "${opened:-unknown}" "${plus_x:-unknown}" "${plus_y:-unknown}" >&2
    for log in windows.log edge-probe.log plus-probe.log requests browser.log wm.log wm-check.log; do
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
: >"$scratch/requests"
python3 -u - "$scratch" <<'SERVER' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

scratch = Path(sys.argv[1])
pages = {
    "/before": ("before", "Prior Page Ready"),
    "/original": ("original", "Original Ready"),
    "/second": ("second", "Second Window Ready"),
    "/keyboard": ("keyboard", "Keyboard Tab Ready"),
    "/pointer": ("pointer", "Pointer Tab Ready"),
    "/full": ("full", "Sixth Tab Ready"),
}

class Page(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        page = pages.get(self.path)
        with (scratch / "requests").open("a", encoding="ascii") as record:
            print(page[0] if page else "unexpected", file=record)
        if not page:
            self.send_error(404)
            return
        document = '''<!doctype html><meta charset=utf-8><title>TITLE_TOKEN</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>
html{background:#1d7358;color:white}
/* Keep the fixture controls out of the exact left and right paint strips. */
label{position:absolute;left:40px;right:40px;top:36px;overflow:hidden}
input{max-width:100%;box-sizing:border-box}
</style>
<label>Synthetic draft <input id="draft"></label>
<script>
const field = document.getElementById("draft");
field.addEventListener("input", () => {
  if (field.value === "keep the original") document.title = "Original Draft Ready";
});
let checked = 0;
addEventListener("keydown", event => {
  if (!event.isTrusted || event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
  if (event.target !== field && event.key === "j") {
    event.preventDefault();
    field.focus();
  }
  if (event.target !== field && event.key === "k" && field.value === "keep the original") {
    document.title = "Original Draft Retained " + ++checked;
  }
});
</script>'''.replace("TITLE_TOKEN", page[1]).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(document)))
        self.end_headers()
        self.wfile.write(document)

with ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
    (scratch / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
SERVER
server=$!
wait_for 8 test -s "$scratch/port"
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 ))
origin="http://127.0.0.1:$port"
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light \
  "$dir/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$origin/before" \
  >"$scratch/browser.log" 2>&1 &
browser=$!

owned() { [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser" ]]; }
find_title() {
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" 2>/dev/null || true)
  [[ ${#hits[@]} == 1 && ${hits[0]} =~ ^[1-9][0-9]*$ ]] && owned "${hits[0]}" || return 1
  found_window=${hits[0]}
}
has_title() { owned "$1" && [[ $(xdo getwindowname "$1" 2>/dev/null) == "Symul | $2" ]]; }
at() { owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]]; }
foreground() { owns_wm && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
key() { at "$1" && xdo key --clearmodifiers "$2"; }
point() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1" && xdo click 1; }
page_key() { foreground "$1" && point "$1" 150 470 && key "$1" "$2"; }
go() {
  foreground "$1" && key "$1" ctrl+l && key "$1" ctrl+a &&
    xdo type --clearmodifiers "$origin/$2" && key "$1" Return
}
request_order() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
probe() {
  owned "$1" || return 1
  timeout -k 1s 3s python3 - "$@" <<'PROBE'
import ctypes as ct
import sys

xid, wide = int(sys.argv[1]), 320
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
        raise SystemExit(f"XGetImage unavailable at {left},{top} {width}x{height}")
    try:
        return [[x.XGetPixel(image, col, row) & 0xffffff for col in range(width)]
                for row in range(height)]
    finally:
        x.XDestroyImage(image)

def flat_green(rectangle):
    return all(pixel == 0x1d7358 for row in rectangle for pixel in row)

def plus_center(rows):
    # Require one isolated, crossing pair of dark strokes. Button text can
    # shift with native sizing; neighboring search/mode letters are not +.
    ink = {(u, v) for v, row in enumerate(rows) for u, pixel in enumerate(row)
           if max((pixel >> n) & 255 for n in (0, 8, 16)) < 176}
    painted = ink.copy()
    matches = []
    while ink:
        todo = [ink.pop()]
        glyph = set(todo)
        while todo:
            u, v = todo.pop()
            for p in ((u-1, v), (u+1, v), (u, v-1), (u, v+1)):
                if p in ink:
                    ink.remove(p)
                    glyph.add(p)
                    todo.append(p)
        l, r = min(u for u, _ in glyph), max(u for u, _ in glyph)
        t, b = min(v for _, v in glyph), max(v for _, v in glyph)
        if not (4 <= r-l <= 14 and 4 <= b-t <= 14 and abs((r-l) - (b-t)) <= 3):
            continue
        if l < 3 or t < 2 or r >= len(rows[0])-3 or b >= len(rows)-2:
            continue
        if any((u, v) in painted for u in (l-3, l-2, l-1, r+1, r+2, r+3)
               for v in range(t-1, b+2)):
            continue
        i, j = (l+r)//2, (t+b)//2
        side = abs(sum(u < i-1 for u, _ in glyph) - sum(u > i+1 for u, _ in glyph))
        upright = abs(sum(v < j-1 for _, v in glyph) - sum(v > j+1 for _, v in glyph))
        if side > len(glyph)//3 or upright > len(glyph)//3:
            continue
        for u in range(i-1, i+2):
            for v in range(j-1, j+2):
                if (all((col, v) in glyph for col in range(l+1, r))
                        and all((u, row) in glyph for row in range(t+1, b))
                        and all(abs(col-u) <= 2 or abs(row-v) <= 2 for col, row in glyph)):
                    matches.append((i, j))
                    break
            else:
                continue
            break
    return matches

try:
    root, left, top = wid(), num(), num()
    width, height, border, depth = unsigned(), unsigned(), unsigned(), unsigned()
    geom = [root, left, top, width, height, border, depth]
    if not x.XGetGeometry(display, xid, *(ct.byref(item) for item in geom)):
        raise SystemExit(f"no XGetGeometry for owned client {xid}")
    if width.value != wide or not 500 <= height.value <= 800 or depth.value != 24:
        raise SystemExit(f"wrong client geometry: width={width.value} height={height.value} "
                         f"depth={depth.value}")
    edges, bottom_green, total_green = [], [], []
    for xoff in (4, wide - 12):
        stripe = pixels(xoff, 0, 8, 420)
        edge = next((y for y in range(42, 406) if flat_green(stripe[y:y+10])), None)
        edges.append(edge)
        bottom_green.append(flat_green(pixels(xoff, height.value - 12, 8, 8)))
        total_green.append(sum(pixel == 0x1d7358 for row in stripe for pixel in row))
    if edges[0] is None or edges[0] != edges[1] or not all(bottom_green):
        raise SystemExit(f"green viewport witness failed: left/right edges={edges}, "
                         f"bottom={bottom_green}, stripe green pixel counts={total_green}")
    edge = edges[0]
    if len(sys.argv) == 5 and sys.argv[2] == "plus":
        # The closed edge gives the start of picker chrome. Inspect only its
        # header, between the search field and the right-hand mode label.
        base, expected = map(int, sys.argv[3:])
        if edge != expected:
            raise SystemExit(f"expected open live picker edge {expected}, got {edge}")
        left, top = 111, base+7
        centers = plus_center(pixels(left, top, 99, 30))
        if len(centers) != 1:
            raise SystemExit(f"expected a single painted + in the owned header, found {centers}")
        u, v = centers[0]
        print(left+u, top+v)
    else:
        print(edge)
finally:
    x.XCloseDisplay(display)
PROBE
}

closed_paint() {
  local edge
  edge=$(probe "$a" 2>"$scratch/edge-probe.log") || return 1
  [[ "$edge" =~ ^[0-9]+$ ]] || return 1
  closed=$edge
}
restored_paint() {
  local edge
  edge=$(probe "$a" 2>"$scratch/edge-probe.log") || return 1
  [[ "$edge" == "$closed" ]]
}
picker_edge() {
  local wanted=$1 edge
  edge=$(probe "$a" 2>"$scratch/edge-probe.log") || return 1
  if [[ "$edge" != "$wanted" ]]; then
    printf 'Expected picker chrome/deck edge exactly %s (closed=%s), got %s\n' \
      "$wanted" "$closed" "$edge" >"$scratch/edge-probe.log"
    return 1
  fi
  opened=$edge
}
# The owned narrow layout uses a 34px header, 4px/6px borders, and
# per live result 28px + 4px spacing (see src/linux/tab_switcher.rs).
live_picker_height() {
  [[ "$1" =~ ^[1-6]$ ]] || return 1
  printf '%s\n' "$((4 + 34 + 6 + (28 + 4) * $1))"
}
normal_menu() {
  menu_top=$(probe "$a" 2>/dev/null) && (( menu_top - closed >= 98 && menu_top - closed <= 106 ))
}
start_picker() {
  local header_and_rows
  header_and_rows=$(live_picker_height "$1") || fail 'Invalid expected live picker row count.'
  closed='' opened='' plus_x='' plus_y=''
  : >"$scratch/edge-probe.log"
  : >"$scratch/plus-probe.log"
  foreground "$a" || fail 'Could not foreground the exact owned picker client.'
  xdo windowsize "$a" 320 620 || fail 'Could not set the owned picker client to narrow width.'
  wait_for 8 closed_paint || fail 'The closed-picker browser viewport did not pass its paint witness.'
  key "$a" ctrl+shift+a || fail 'Could not open the picker in the exact owned foreground client.'
  live_edge=$((closed + header_and_rows))
  wait_for 8 picker_edge "$live_edge" || fail 'The live picker did not paint its exact row count.'
}
painted_plus() {
  local point
  at "$a" && point=$(probe "$a" plus "$closed" "$live_edge" 2>"$scratch/plus-probe.log") ||
    return 1
  [[ "$point" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  if [[ "$point" != "$previous_plus" ]]; then previous_plus="$point"; return 1; fi
  read -r plus_x plus_y <<< "$point"
}
locate_plus() {
  local previous_plus=''
  wait_for 8 painted_plus || fail 'No stable unique painted + in the live picker header.'
  [[ "$plus_x" =~ ^[0-9]+$ && "$plus_y" =~ ^[0-9]+$ ]] ||
    fail 'Painted + probe did not return a valid target.'
}
existing_tabs() {
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name '^Symul( \| .*)?$' 2>/dev/null || true)
  [[ ${#hits[@]} == 2 && "$a" != "$b" ]] &&
    printf '%s\n' "${hits[@]}" | grep -Fxq -- "$a" &&
    printf '%s\n' "${hits[@]}" | grep -Fxq -- "$b"
}
window_gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

wait_for 25 find_title 'Prior Page Ready'
a=$found_window
go "$a" original && wait_for 12 has_title "$a" 'Original Ready'

phase='seed a second exact ordinary window and an original-page input'
xdo windowsize "$a" 320 620 && wait_for 8 closed_paint
key "$a" alt+f && wait_for 8 normal_menu && point "$a" 64 "$((menu_top - 84))"
wait_for 12 find_title Start
b=$found_window
[[ "$a" != "$b" ]]
go "$b" second && wait_for 12 has_title "$b" 'Second Window Ready'
page_key "$a" j && at "$a" && xdo type --clearmodifiers 'keep the original'
wait_for 12 has_title "$a" 'Original Draft Ready'
existing_tabs
baseline=$'before\noriginal\nsecond'
request_order "$baseline"

phase='320px keyboard new tab inside the live picker'
start_picker 1
key "$a" Tab && key "$a" Return
wait_for 12 has_title "$a" Start
existing_tabs && has_title "$b" 'Second Window Ready' && request_order "$baseline"
go "$a" keyboard && wait_for 12 has_title "$a" 'Keyboard Tab Ready'
page_key "$a" ctrl+3
has_title "$a" 'Keyboard Tab Ready'
page_key "$a" ctrl+1
wait_for 8 has_title "$a" 'Original Draft Ready'
page_key "$a" k
wait_for 8 has_title "$a" 'Original Draft Retained 1'
baseline+=$'\nkeyboard'

phase='320px live picker paints the exact + target'
start_picker 2
locate_plus
has_title "$a" 'Original Draft Retained 1'
phase='320px physical click on the painted + opens offline Start'
printf 'Owned narrow picker: closed/open edge=%s/%s, painted + at x=%s y=%s\n' \
  "$closed" "$opened" "$plus_x" "$plus_y"
point "$a" "$plus_x" "$plus_y"
wait_for 12 has_title "$a" Start
existing_tabs && has_title "$b" 'Second Window Ready' && request_order "$baseline"
go "$a" pointer && wait_for 12 has_title "$a" 'Pointer Tab Ready'
page_key "$a" ctrl+4
has_title "$a" 'Pointer Tab Ready'
phase='Escape rejects the same formerly painted + coordinates'
start_picker 3
locate_plus
stale_x=$plus_x stale_y=$plus_y
key "$a" Escape && wait_for 10 restored_paint
point "$a" "$stale_x" "$stale_y"
page_key "$a" ctrl+4
has_title "$a" 'Pointer Tab Ready'
baseline+=$'\npointer'
request_order "$baseline"

phase='six-tab cap disables the new control; Recently closed has no New tab action'
for _ in 4 5 6; do
  foreground "$a" && key "$a" ctrl+t
  wait_for 8 has_title "$a" Start
done
go "$a" full && wait_for 12 has_title "$a" 'Sixth Tab Ready'
page_key "$a" ctrl+3 && wait_for 8 has_title "$a" 'Pointer Tab Ready'
page_key "$a" ctrl+6 && wait_for 8 has_title "$a" 'Sixth Tab Ready'
baseline+=$'\nfull'
start_picker 6
point "$a" "$stale_x" "$stale_y"
wait_for 8 picker_edge "$live_edge"
has_title "$a" 'Sixth Tab Ready'
existing_tabs && request_order "$baseline"
key "$a" Escape && wait_for 8 restored_paint
start_picker 6
key "$a" Tab && key "$a" Return
# No tab was closed in this owner; empty Recent has the header but no rows.
recent_edge=$((closed + 4 + 34 + 6))
wait_for 10 picker_edge "$recent_edge"
point "$a" "$stale_x" "$stale_y"
wait_for 8 picker_edge "$recent_edge"
has_title "$a" 'Sixth Tab Ready' && has_title "$b" 'Second Window Ready'
key "$a" Escape && wait_for 8 restored_paint
existing_tabs && request_order "$baseline"

phase='original page draft and existing Back history survived'
page_key "$a" ctrl+1 && wait_for 12 has_title "$a" 'Original Draft Retained 1'
page_key "$a" k && wait_for 12 has_title "$a" 'Original Draft Retained 2'
request_order "$baseline"
page_key "$a" alt+Left && wait_for 12 has_title "$a" 'Prior Page Ready'
has_title "$b" 'Second Window Ready'

phase='normal close of each existing owned window'
foreground "$b" && key "$b" alt+F4 && wait_for 12 window_gone "$b"
has_title "$a" 'Prior Page Ready'
foreground "$a" && key "$a" alt+F4 && wait_for 12 browser_gone
wait "$browser"
browser=''
echo 'Live picker New tab: narrow keyboard and pointer, offline Start, six-tab cap, no recent/stale command, original draft and history, untouched other window.'
