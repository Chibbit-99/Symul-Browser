#!/usr/bin/env bash
# Native Session Links folder rename and link move on a private Xvfb display.
set -euo pipefail

fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -f "$2" ]] ||
  fail 'Pass the absolute ordinary browser executable and pinned libcef.so paths.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ &&
  -n ${XAUTHORITY:-} && "$UID" != 0 ]] || fail 'Use a private authenticated non-root Xvfb display.'
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
wm_helper="$script_dir/linux-offline-x11-ready.py"
deck_helper="$script_dir/linux-deck-paint.py"
preview="$script_dir/run-linux-preview.sh"
[[ -r "$wm_helper" && -r "$deck_helper" && -x "$preview" ]] ||
  fail 'The product fixture needs the existing private Xvfb, paint, and preview helpers.'
for tool in python3 xdotool timeout openbox tesseract; do
  command -v "$tool" >/dev/null || fail "Missing fixture dependency: $tool."
done
openbox_bin=$(type -P openbox)
browser_bin=$1
runtime=$(dirname -- "$2")
[[ -f "$runtime/resources.pak" && -d "$runtime/locales" ]] ||
  fail 'The pinned CEF runtime is incomplete.'
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-folder-rename.XXXXXX")
export TMPDIR="$scratch"
browser_pid='' fixture_pid='' wm_pid=''
phase='startup'

stop_child() {
  local pid=$1
  [[ -n "$pid" ]] || return 0
  if jobs -pr | grep -Fxq -- "$pid"; then
    kill "$pid" 2>/dev/null || true
    for _ in {1..30}; do
      if ! jobs -pr | grep -Fxq -- "$pid"; then break; fi
      sleep 0.10
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
  fi
  wait "$pid" 2>/dev/null || true
}

cleanup() {
  local status=$?
  trap - EXIT
  stop_child "$browser_pid"
  stop_child "$fixture_pid"
  stop_child "$wm_pid"
  if (( status != 0 )); then
    printf 'Folder rename fixture stopped: stage=%s\n' "$phase" >&2
    [[ ! -r "$scratch/requests" ]] || cat "$scratch/requests" >&2
    [[ ! -r "$scratch/move-paint.log" ]] || cat "$scratch/move-paint.log" >&2
    [[ ! -r "$scratch/move-diagnostic.log" ]] || cat "$scratch/move-diagnostic.log" >&2
  fi
  rm -rf -- "$scratch"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

wait_until() {
  local timeout_secs=$1
  shift
  local deadline=$((SECONDS + timeout_secs))
  while (( SECONDS < deadline )); do
    if "$@"; then return 0; fi
    sleep 0.15
  done
  return 1
}

xdo() { timeout -k 1s 3s xdotool "$@"; }
exists() { xdo getwindowgeometry "$1" >/dev/null 2>&1; }
visible_owned() {
  local window=$1 name=$2
  local -a matches
  mapfile -t matches < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name "^Symul \\| $name$" 2>/dev/null || true
  )
  [[ ${#matches[@]} == 1 && ${matches[0]} == "$window" &&
    $(xdo getwindowpid "$window" 2>/dev/null) == "$browser_pid" ]]
}
discover() {
  local -a matches
  mapfile -t matches < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name "^Symul \\| $1$" 2>/dev/null || true
  )
  [[ ${#matches[@]} == 1 && ${matches[0]} =~ ^[1-9][0-9]*$ ]] || return 1
  visible_owned "${matches[0]}" "$1" || return 1
  printf '%s\n' "${matches[0]}"
}
foreground() {
  [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser_pid" ]] &&
    xdo windowactivate --sync "$1" &&
    [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]]
}
owned_visible_count() {
  kill -0 "$browser_pid" 2>/dev/null || return 1
  local -a matches
  mapfile -t matches < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name '^Symul( \| .*)?$' 2>/dev/null || true
  )
  [[ ${#matches[@]} == "$1" ]]
}
requests_are() {
  local expected=$1
  printf '%s\n' "$expected" | cmp -s - "$case_dir/requests"
}

wm_ready="$scratch/window-manager.ready"
env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout -k 3s 360s \
  python3 "$wm_helper" start "$wm_ready" "$openbox_bin" >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!
verify_window_manager() {
  local owner
  kill -0 "$wm_pid" 2>/dev/null && [[ -s "$wm_ready" ]] || return 1
  owner=$(cat -- "$wm_ready")
  [[ "$owner" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout -k 1s 2s \
    python3 "$wm_helper" verify "$owner" >"$scratch/window-manager-verify.log" 2>&1
}
wait_until 27 verify_window_manager ||
  fail 'The owned Openbox did not establish its X11 selection and EWMH activation.'


python3 -u - "$scratch" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
from threading import Lock

directory = Path(sys.argv[1])
pages = {"/source": "Source", "/saved": "Saved", "/second": "Second",
         "/move-target?proof=exact": "Moved Wrong Fragment", "/kp": "Page URL"}
lock = Lock()
seen = []


def record(tag):
    with lock:
        if len(seen) >= 8:
            return
        seen.append(tag)
        staged = directory / "requests.next"
        staged.write_text("\n".join(seen) + "\n", encoding="ascii")
        staged.replace(directory / "requests")


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        role = pages.get(self.path)
        if not role or self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}":
            record("unexpected")
            self.send_error(409)
            return
        record(self.path[1:])
        html = """<!doctype html><meta charset=utf-8>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html{background:#1d7358}</style>
<title>Rename fixture TITLE</title>
<script>
if (location.pathname === "/move-target" && location.hash === "#chosen") {
  document.title = "Rename fixture Moved Exact";
}
if (location.pathname === "/kp" && performance.getEntriesByType("navigation")[0].type === "reload") {
  document.title = "Rename fixture Page URL Fresh";
}
</script>
""".replace("TITLE", role)
        content = html.encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)


with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (directory / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture_pid=$!
case_dir="$scratch"
: >"$scratch/requests"
wait_until 8 test -s "$scratch/port" || fail 'The synthetic loopback listener did not start.'
port="$(cat -- "$scratch/port")"
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) ||
  fail 'The synthetic loopback port is invalid.'


phase='open owned source and make one folder'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$browser_bin" "$runtime" >/dev/null ||
  fail 'The pinned CEF runtime failed the preview check.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD SYMUL_CHROME_THEME=light "$preview" "$browser_bin" "$runtime" \
  "--start-url=http://127.0.0.1:$port/source" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
find_first() { first=$(discover 'Rename fixture Source'); }
wait_until 25 find_first && owned_visible_count 1 && requests_are source ||
  fail 'Missing the single expected ordinary source window.'

is_focused() {
  [[ $(xdo getwindowpid "$1") == "$browser_pid" &&
    $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus -f) == "$1" ]]
}
press() { is_focused "$1" && xdo key --clearmodifiers "$2"; }
fill() { is_focused "$1" && xdo type --clearmodifiers "$2"; }
click() {
  local id=$1 x=$2 y=$3
  (( x >= 8 && x < 312 && y >= 45 && y < 355 )) &&
    is_focused "$id" && xdo mousemove --window "$id" "$x" "$y" &&
    is_focused "$id" && xdo click 1
}
# The normal whole-deck X11 guard samples 220 rows. Allow a larger
# bounded early stripe here because the open shelf occupies several rows.
top() {
  local raw
  raw=$(timeout -k 1s 3s python3 - "$deck_helper" "$1" <<'PY'
import runpy
import sys

path, window = sys.argv[1:]
sys.argv[:] = [path, window, "320", "one"]
module = runpy.run_path(path)
module["main"].__globals__["SCAN_ROWS"] = 310
module["main"]()
PY
  ) || return 1
  [[ "$raw" =~ ^([0-9]{2,3})\ [0-9]{3}$ ]] || return 1
  printf '%s\n' "${BASH_REMATCH[1]}"
}
edge() { [[ $(top "$1") == "$2" ]]; }
menu_shown() {
  local verified
  verified=$(top "$1") || return 1
  (( verified - $2 >= 98 && verified - $2 <= 106 )) || return 1
  menu_edge=$verified
}
open_links() {
  press "$1" alt+f && wait_until 7 menu_shown "$1" "$2" &&
    click "$1" 265 "$((menu_edge - 51))" &&
    wait_until 7 edge "$1" "$(($2 + 146))"
}
slot() { click "$1" "$2" "$(($3 + 17 + 28 * $4))"; }

# Fingerprint only the known, currently focused synthetic text crop.
# Native paint proves a change and retention, not character recognition.
row_digest() {
  is_focused "$1" && timeout -k 1s 3s python3 - "$1" "$2" "$3" <<'PY'
import ctypes as c
import hashlib
import sys

window, origin, slot = map(int, sys.argv[1:])
y = origin + 6 + 28 * slot
if not 45 <= y <= 280 or not 0 <= slot <= 3:
    raise SystemExit("invalid synthetic row clip")
x = c.CDLL("libX11.so.6")
p, xid, i = c.c_void_p, c.c_ulong, c.c_int
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], p
x.XCloseDisplay.argtypes = [p]
x.XGetInputFocus.argtypes = [p, c.POINTER(xid), c.POINTER(i)]
x.XGetImage.argtypes, x.XGetImage.restype = [p, xid, i, i, c.c_uint, c.c_uint, xid, i], p
x.XGetPixel.argtypes, x.XGetPixel.restype = [p, i, i], xid
x.XDestroyImage.argtypes = [p]
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("isolated display unavailable")
try:
    focused, revert = xid(), i()
    if not x.XGetInputFocus(display, c.byref(focused), c.byref(revert)) or focused.value != window:
        raise SystemExit("owned fixture focus changed")
    image = x.XGetImage(display, window, 12, y, 208, 22, xid(-1), 2)
    if not image:
        raise SystemExit("owned row paint unavailable")
    try:
        colors = [
            x.XGetPixel(image, col, row) & 0xFFFFFF
            for row in range(22) for col in range(208)
        ]
        if len(set(colors)) < 3:
            raise SystemExit("row has no visible text paint")
        content = b"".join(color.to_bytes(3, "big") for color in colors)
        print(hashlib.sha256(content).hexdigest())
    finally:
        x.XDestroyImage(image)
finally:
    x.XCloseDisplay(display)
PY
}
stable_paint() {
  local seen
  seen=$(row_digest "$1" "$2" "$3") || return 1
  [[ "$seen" =~ ^[a-f0-9]{64}$ && "$seen" != "$4" ]] || return 1
  if [[ "$seen" != "$paint_candidate" ]]; then
    paint_candidate=$seen
    return 1
  fi
  paint=$seen
}
read_paint() {
  paint_candidate=''
  wait_until 8 stable_paint "$1" "$2" "$3" "$4"
}
same_paint() { [[ $(row_digest "$1" "$2" "$3") == "$4" ]]; }
first_origin() { origin=$(top "$first" 2>/dev/null); }

foreground "$first" && xdo windowsize "$first" 320 620 &&
  wait_until 8 first_origin && open_links "$first" "$origin" ||
  fail 'The native Links panel did not paint at 320 pixels.'
slot "$first" 208 "$origin" 0 &&
  fill "$first" 'Draft notes' && slot "$first" 266 "$origin" 2 &&
  wait_until 8 edge "$first" "$((origin + 118))" &&
  read_paint "$first" "$origin" 2 '' || fail 'The native create-folder row did not clear.'
old_label=$paint
slot "$first" 140 "$origin" 3 &&
  wait_until 8 edge "$first" "$((origin + 146))" &&
  fill "$first" "http://127.0.0.1:$port/saved" && slot "$first" 280 "$origin" 1 &&
  slot "$first" 208 "$origin" 0 &&
  wait_until 8 edge "$first" "$((origin + 118))" &&
  wait_until 8 same_paint "$first" "$origin" 2 "$old_label" &&
  requests_are source || fail 'Adding a foldered address changed the title or fetched.'

phase='reject a reserved name and discard an edited draft with physical Escape'
slot "$first" 270 "$origin" 2 && read_paint "$first" "$origin" 2 "$old_label" &&
  press "$first" ctrl+a && fill "$first" 'Unfiled' &&
  read_paint "$first" "$origin" 1 '' || fail 'The native rename editor did not open.'
ready_status=$paint
slot "$first" 194 "$origin" 2 && read_paint "$first" "$origin" 1 "$ready_status" &&
  press "$first" ctrl+a && fill "$first" 'Discard this' &&
  press "$first" Escape && wait_until 8 same_paint "$first" "$origin" 2 "$old_label" &&
  requests_are source || fail 'Invalid save or Escape kept a draft, closed Links, or fetched.'

phase='commit a new folder caption and open only the retained original link'
slot "$first" 270 "$origin" 2 && read_paint "$first" "$origin" 2 "$old_label" &&
  press "$first" ctrl+a && fill "$first" 'Review archive' &&
  read_paint "$first" "$origin" 1 '' &&
  save_ready_status=$paint &&
  slot "$first" 194 "$origin" 2 &&
  read_paint "$first" "$origin" 1 "$save_ready_status" &&
  read_paint "$first" "$origin" 2 "$old_label" &&
  requests_are source || fail 'Rename failed to repaint without fetching.'
new_label=$paint
slot "$first" 140 "$origin" 3 &&
  wait_until 8 edge "$first" "$((origin + 146))" &&
  slot "$first" 73 "$origin" 4 &&
  wait_until 8 visible_owned "$first" 'Rename fixture Saved' &&
  requests_are $'source\nsaved' || fail 'Only explicit Open should fetch the original foldered URL.'

phase='verify the second normal owned window still has its empty create form'
wait_until 8 edge "$first" "$origin" && press "$first" alt+f &&
  wait_until 8 menu_shown "$first" "$origin" &&
  click "$first" 64 "$((menu_edge - 84))" || fail 'Could not request an ordinary second window.'
find_second() { second=$(discover Start); }
wait_until 12 find_second && [[ "$second" != "$first" ]] && owned_visible_count 2 &&
  foreground "$second" && xdo windowsize "$second" 320 620 &&
  press "$second" ctrl+l && press "$second" ctrl+a &&
  fill "$second" "http://127.0.0.1:$port/second" && press "$second" Return &&
  wait_until 8 visible_owned "$second" 'Rename fixture Second' &&
  requests_are $'source\nsaved\nsecond' || fail 'Missing the independently owned second page.'
second_origin() { independent_origin=$(top "$second" 2>/dev/null); }
wait_until 8 second_origin && open_links "$second" "$independent_origin" &&
  slot "$second" 208 "$independent_origin" 0 &&
  read_paint "$second" "$independent_origin" 3 '' &&
  wait_until 8 edge "$second" "$((independent_origin + 146))" ||
  fail 'Second window did not retain the empty native folder form.'
foreground "$first" && open_links "$first" "$origin" &&
  slot "$first" 208 "$origin" 0 &&
  wait_until 8 edge "$first" "$((origin + 118))" &&
  wait_until 8 same_paint "$first" "$origin" 2 "$new_label" &&
  requests_are $'source\nsaved\nsecond' || fail 'The first window did not keep its renamed caption.'

baseline=$'source\nsaved\nsecond'
phase='prepare exact named link and an existing destination sibling using 320px controls'
slot "$first" 44 "$origin" 3 && wait_until 8 edge "$first" "$((origin+146))" &&
  fill "$first" "http://127.0.0.1:$port/peer-unused" && slot "$first" 280 "$origin" 1 &&
  slot "$first" 132 "$origin" 4 && fill "$first" 'Inbox note' && slot "$first" 207 "$origin" 1 &&
  slot "$first" 208 "$origin" 0 && wait_until 8 edge "$first" "$((origin+118))" &&
  slot "$first" 140 "$origin" 3 && wait_until 8 edge "$first" "$((origin+146))" &&
  slot "$first" 132 "$origin" 4 && fill "$first" 'Reference' &&
  read_paint "$first" "$origin" 2 '' && reference_ready=$paint &&
  slot "$first" 207 "$origin" 1 && read_paint "$first" "$origin" 2 "$reference_ready" &&
  slot "$first" 80 "$origin" 1 && fill "$first" "http://127.0.0.1:$port/move-target?proof=exact#chosen" && slot "$first" 280 "$origin" 1 &&
  slot "$first" 132 "$origin" 4 && fill "$first" 'Transfer note' && slot "$first" 207 "$origin" 1 &&
  requests_are "$baseline" || fail 'Could not prepare the exact compact link records.'

wide_probe() {
  local wid=$1 width=$2 mode=$3
  shift 3
  local base=$origin
  if [[ "$mode" == page-url-* ]]; then base=${page_url_base:-0}; fi
  is_focused "$wid" && timeout -k 1s 6s python3 - "$script_dir" "$wid" "$width" "$base" "$mode" "$@" \
    2>"$scratch/move-paint.log" <<'WIDE'
import ctypes as c
from pathlib import Path
import re
import runpy
import subprocess
import sys

here = Path(sys.argv[1])
win, width, base = map(int, sys.argv[2:5])
mode = sys.argv[5]
page_url = mode.startswith("page-url-")
if page_url:
    assert width in (599, 600) and (mode == "page-url-base" or 70 <= base <= 96)
else:
    assert width in (455, 456) and base in (86, 87)
h = runpy.run_path(str(here / "linux-omnibox-surface-fixture.py"))
edge = runpy.run_path(str(here / "linux-deck-paint.py"))["viewport_top"]
frame = h["NativeFrame"]()

def words(rect, normalized=False, scale=4, diagnostics=None):
    x, y, w, height = rect
    rows = frame.capture(win, width, x, y, w, height)
    pad = 0
    args = ["tesseract", "stdin", "stdout", "--psm", "7"]
    if normalized:
        # Same light-theme native pixels, preserving antialiasing as in the
        # Session Links text witness. White padding helps isolate the row.
        gray = [[(77*(p >> 16) + 150*((p >> 8)&255) + 29*(p&255)) >> 8 for p in row]
                for row in rows]
        ranked = sorted(v for row in gray for v in row)
        dark, light = ranked[len(ranked)//200], ranked[len(ranked)*3//4]
        if light-dark < 24:
            if diagnostics is not None:
                diagnostics.append((rect, scale, normalized, "low contrast", light-dark))
            return "", None
        pad = 16
        gray_width = w*scale + 2*pad
        border = b"\xff"*pad
        top_bottom = b"\xff"*(gray_width*pad)
        pixels = []
        for row in gray:
            enlarged = bytes(v for p in row for v in (
                max(0, min(255, (p-dark)*255//(light-dark))),
            )*scale)
            pixels.extend([border+enlarged+border]*scale)
        data = (f"P5\n{gray_width} {height*scale+2*pad}\n255\n".encode("ascii")
                + top_bottom + b"".join(pixels) + top_bottom)
        args += ["-l", "eng", "--dpi", "300"]
    else:
        rgb = b"".join(
            bytes(v for p in row for v in (((p >> 16)&255, (p >> 8)&255, p&255)*scale))*scale
            for row in rows
        )
        data = f"P6\n{w*scale} {height*scale}\n255\n".encode("ascii") + rgb
    out = subprocess.run(args+["tsv"], input=data, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                         check=True, timeout=2)
    parsed = [parts for line in out.stdout.decode().splitlines()
              if len(parts := line.split("\t")) == 12 and parts[0] == "5" and parts[11].strip()]
    observed = re.sub("[^a-z0-9]", "", "".join(part[11] for part in parsed).casefold())
    boxes = [tuple(int(part[i]) for i in range(6, 10)) for part in parsed]
    if not boxes:
        if diagnostics is not None:
            diagnostics.append((rect, scale, normalized, observed, "no word boxes"))
        return observed, None
    l, t = min(v[0] for v in boxes)-pad, min(v[1] for v in boxes)-pad
    r, b = max(u+v for u, _, v, _ in boxes)-pad, max(v+h for _, v, _, h in boxes)-pad
    if diagnostics is not None:
        diagnostics.append((rect, scale, normalized, observed, (l, t, r, b),
                            (w*scale, height*scale)))
    if not (0 < l < r < w*scale and 0 < t < b < height*scale):
        return observed, None
    return observed, (x+(l+r)//(2*scale), y+(t+b)//(2*scale))

try:
    assert frame.bounds(win) == (width, 620, 24), "wrong owned move fixture geometry"
    green = 0x1d7358
    actual_edge = edge(frame.capture(win, width, 4, 0, 8, 270),
                       frame.capture(win, width, width-12, 0, 8, 270), green)
    if mode == "diagnose":
        print(f"owned 456px move diagnostic: expected page start {base+146}, actual {actual_edge}")
        for label, rect in (
                ("entire action row", (8, base+6+4*28, width-16, 23)),
                ("move action crop", (318, base+6+4*28, 126, 23)),
                ("status", (8, base+6+2*28, 250, 23)),
                ("heading", (8, base+6, 200, 23)),
                ("selected link between pagers", (64, base+6+3*28, width-128, 23))):
            observed, point = words(rect)
            print(f"{label}: {observed[:96]!r}, complete box center {point}", flush=True)
            if label in ("heading", "selected link between pagers"):
                observed, point = words(rect, normalized=True)
                print(f"{label}, normalized: {observed[:96]!r}, complete box center {point}", flush=True)
        # Bounded contrast counts in the native action region distinguish
        # an empty house slot from a control whose caption was missed.
        row = frame.capture(win, width, 312, base+118, 132, 23)
        for start in range(0, 132, 22):
            ink = sum((p & 255) < 128 for scan in row for p in scan[start:start+22])
            print(f"action band x={312+start}..{334+start}: dark samples={ink}")
        raise SystemExit(0)
    folder_mode = mode in ("folders", "use-folder", "unfiled")
    if mode == "page-url-base":
        assert 70 <= actual_edge <= 96, ("closed source page", actual_edge)
    else:
        assert actual_edge == base+(118 if folder_mode else 146), (mode, actual_edge)
    for x in (4, width//2-4, width-12):
        for top in (actual_edge+12, 608):
            assert all(value == green for row in frame.capture(win, width, x, top, 8, 8)
                       for value in row)
    if mode == "page-url-base":
        print(actual_edge)
    elif mode in ("pointer", "page-url-pointer"):
        ptr, wid, i, u = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
        pointer = frame.x.XQueryPointer
        pointer.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(wid), *([c.POINTER(i)]*4), c.POINTER(u)]
        pointer.restype = i
        root, child, rx, ry, x, y, mask = wid(), wid(), i(), i(), i(), i(), u()
        assert pointer(frame.display, win, *(c.byref(v) for v in (root, child, rx, ry, x, y, mask)))
        assert (x.value, y.value, mask.value) == tuple(map(int, sys.argv[6:]))
    elif mode == "cutoff":
        assert width == 455
        paint = frame.capture(win, width, 325, base+120, 109, 20)
        assert len({v for row in paint for v in row}) == 1, "Move action is still painted at 455px"
    elif mode == "page-url-cutoff":
        assert width == 599
        # The fixture has an exact saved row and both folder scopes: Move
        # remains in its old slot, while the following action does not paint.
        for raster in ({}, {"normalized": True}, {"scale": 3}):
            actual, point = words((318, base+118, 128, 23), **raster)
            if actual == "movelink" and point is not None:
                break
        else:
            raise SystemExit(f"599px stock Move not witnessed: {actual!r}")
        paint = frame.capture(win, width, 452, base+120, 120, 20)
        background = frame.pixel(win, width, 583, base+130)
        assert all(v == background for row in paint for v in row), "Use URL still painted at 599px"
    else:
        expected = sys.argv[6]
        y = base+6
        if mode == "action":
            rect = (318, y+4*28, 126, 23)
        elif mode == "remove":
            rect = (164, y+4*28, 76, 23)
        elif mode == "status":
            rect = (8, y+2*28, 250, 23)
        elif mode in ("heading", "folders"):
            rect = (8, y, 200, 23)
        elif mode == "use-folder":
            rect = (94, y+3*28, 96, 23)
        elif mode == "unfiled":
            rect = (8, y+3*28, 80, 23)
        elif mode in ("entry", "page-url-entry"):
            rect = (64, y+3*28, width-128, 23)
        elif mode == "page-url-action":
            assert width == 600
            rect = (452, y+4*28, 120, 23)
        elif mode == "page-url-reload":
            assert width == 600
            # Same 76px legacy Reload slot used by the stock full browser fixture.
            rect = (172, 7, 76, 32)
        elif mode == "page-url-add":
            rect = (width-70, y+28, 62, 23)
        elif mode == "page-url-draft":
            rect = (12, y+28, width-92, 23)
        elif mode == "page-url-status":
            rect = (8, y+2*28, width-16, 23)
        elif mode == "page-url-scope":
            rect = (8, y, 200, 23)
        else:
            raise SystemExit("unknown move witness")
        if mode == "page-url-draft":
            readings = []
            # The first run recognized the exact draft at 3x but did not
            # produce a strictly interior word box. Keep the proven sampling
            # first, then recapture the same editor from its full 26px row
            # with 3px more at left. Neither crop reaches the Add button or
            # touches a different row. Font aliases/border boxes still fail.
            editor_row = (9, y+26, width-87, 26)
            for crop, raster in (
                    (rect, {}), (rect, {"normalized": True}), (rect, {"scale": 3}),
                    (editor_row, {"scale": 3})):
                actual, point = words(crop, diagnostics=readings, **raster)
                if actual == expected and point is not None:
                    break
            else:
                raise SystemExit(f"expected complete {mode} {expected!r}, saw {readings!r}")
        else:
            actual, point = words(rect)
        if (actual != expected or point is None) and (
                page_url or mode in ("heading", "entry", "folders", "use-folder", "unfiled")):
            reads = [actual]
            for raster in ({"normalized": True}, {"scale": 3}):
                actual, point = words(rect, **raster)
                reads.append(actual)
                if actual == expected and point is not None:
                    break
            else:
                raise SystemExit(f"expected complete {mode} {expected!r}, saw {reads!r}")
        if actual != expected or point is None:
            raise SystemExit(f"expected complete {mode} {expected!r}, saw {actual!r}")
        if mode in ("action", "remove", "unfiled", "page-url-action",
                    "page-url-add", "page-url-reload"):
            print(*point)
finally:
    frame.close()
WIDE
}
move_hit() {
  local result
  result=$(wide_probe "$first" 456 action "$1") &&
    [[ "$result" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r move_x move_y <<<"$result"
}
wide_click() {
  is_focused "$first" && xdo mousemove --window "$first" "$1" "$2" &&
    is_focused "$first" && xdo click 1
}
show_folders() {
  visible_owned "$first" 'Rename fixture Saved' && wide_click 344 "$((origin+17))" &&
    wait_until 8 wide_probe "$first" 456 folders sessionfolders
}
choose_named_by_focus() {
  # Folders explicitly focuses Use folder. First prove its exact caption in
  # the owned folder pane, then only a real key may activate that destination.
  # A prior Foldered links view cannot satisfy both heading witnesses.
  show_folders && wait_until 8 wide_probe "$first" 456 use-folder usefolder &&
    visible_owned "$first" 'Rename fixture Saved' && press "$first" Return &&
    wait_until 8 wide_probe "$first" 456 heading folderedlinks
}
choose_unfiled_by_pointer() {
  local result x y
  show_folders && ( result=$(wide_probe "$first" 456 unfiled unfiled) &&
    [[ "$result" =~ ^[0-9]+\ [0-9]+$ ]] &&
    read -r x y <<<"$result" && wide_click "$x" "$y" ) &&
    wait_until 8 wide_probe "$first" 456 heading sessionlinks
}
remove_named_probe() {
  local result x y
  result=$(wide_probe "$first" 456 remove remove) &&
    [[ "$result" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r x y <<<"$result"
  wide_click "$x" "$y"
}
review_move() {
  wait_until 8 move_hit movelink && wide_click "$move_x" "$move_y" &&
    wait_until 8 move_hit applymove && wait_until 8 wide_probe "$first" 456 status movetounfiled &&
    wait_until 8 wide_probe "$first" 456 heading folderedlinks && requests_are "$baseline"
}
hold_move() {
  held_x=$move_x held_y=$move_y
  is_focused "$first" && xdo mousemove --window "$first" "$held_x" "$held_y" &&
    wide_probe "$first" 456 pointer "$held_x" "$held_y" 0 && xdo mousedown 1 &&
    wide_probe "$first" 456 pointer "$held_x" "$held_y" 256
}
release_move() {
  is_focused "$first" && xdo mouseup 1 &&
    wide_probe "$first" 456 pointer "$held_x" "$held_y" 0
}
move_failure() {
  local report
  if [[ -r "$scratch/move-paint.log" ]]; then
    cat "$scratch/move-paint.log" >>"$scratch/move-diagnostic.log"
  fi
  if report=$(wide_probe "$first" 456 diagnose); then
    printf '%s\n' "$report" >>"$scratch/move-diagnostic.log"
  else
    printf '%s\n' 'Could not capture additional paint for the owned 456px primary.' \
      >>"$scratch/move-diagnostic.log"
  fi
  fail "$*"
}
phase='wide setup: exact 456px owned named-folder heading'
xdo windowsize "$first" 456 620 && wait_until 8 wide_probe "$first" 456 heading folderedlinks ||
  move_failure 'The complete Foldered links heading did not settle.'
phase='wide setup: saved-name status in the exact 456px source'
wait_until 8 wide_probe "$first" 456 status linknamesaved ||
  move_failure 'The native saved-name status did not settle.'
phase='wide setup: exact second named link and synthetic host before any Move'
wait_until 8 wide_probe "$first" 456 entry 22transfernote127001 && requests_are "$baseline" ||
  move_failure 'The exact selected ordinal, name or host was not witnessed, or traffic changed.'
phase='choose Unfiled by its exact pointer target and see the independent saved row'
choose_unfiled_by_pointer && wait_until 8 wide_probe "$first" 456 entry 11inboxnote127001 &&
  requests_are "$baseline" || move_failure 'The Unfiled pointer did not reveal the exact Inbox note.'
phase='restore the exact named-folder selection across physical scope switches'
choose_named_by_focus && wait_until 8 wide_probe "$first" 456 entry 22transfernote127001 &&
  requests_are "$baseline" || move_failure 'The Use folder key did not restore the exact Transfer note.'
phase='choosing the same named scope again keeps the exact selected record'
choose_named_by_focus && wait_until 8 wide_probe "$first" 456 entry 22transfernote127001 &&
  requests_are "$baseline" || move_failure 'Same-scope keyboard selection lost the exact row or fetched.'

phase='wide setup: locate the ordinary Move link before any preview or Escape input'
wait_until 8 move_hit movelink || move_failure 'The initial Move link control was not witnessed.'
phase='pointer arms exact move without changing source folder or ledger'
wide_click "$move_x" "$move_y" && wait_until 8 move_hit applymove &&
  wait_until 8 wide_probe "$first" 456 status movetounfiled &&
  wait_until 8 wide_probe "$first" 456 heading folderedlinks && requests_are "$baseline" ||
  move_failure 'The explicit pointer did not produce the complete review.'
phase='press Escape in the exact owned armed review'
press "$first" Escape || move_failure 'The exact owned Escape could not be sent.'
phase='after Escape: locate the fresh ordinary Move link while keeping both rows'
wait_until 8 move_hit movelink && wait_until 8 wide_probe "$first" 456 heading folderedlinks &&
  wait_until 8 wide_probe "$first" 456 entry 22transfernote127001 &&
  requests_are "$baseline" || move_failure 'Escape did not retire just the move review.'

phase='held Apply is stale below 456px, after return, and after release'
review_move && hold_move && xdo windowsize "$first" 455 620 &&
  wait_until 8 wide_probe "$first" 455 cutoff &&
  wide_probe "$first" 455 pointer "$held_x" "$held_y" 256 &&
  xdo windowsize "$first" 456 620 && wait_until 8 move_hit movelink &&
  wide_probe "$first" 456 pointer "$held_x" "$held_y" 256 && release_move &&
  wait_until 8 move_hit movelink && wait_until 8 wide_probe "$first" 456 heading folderedlinks &&
  requests_are "$baseline" || fail 'The stale resize gesture moved a link or left the control armed.'

phase='deactivation through the other owned window retires held Apply without mutation'
review_move && hold_move && foreground "$second" && ! is_focused "$first" &&
  visible_owned "$second" 'Rename fixture Second' &&
  wait_until 8 edge "$second" "$((independent_origin+146))" &&
  foreground "$first" && wait_until 8 move_hit movelink &&
  wide_probe "$first" 456 pointer "$held_x" "$held_y" 256 && release_move &&
  wait_until 8 move_hit movelink && wait_until 8 wide_probe "$first" 456 heading folderedlinks &&
  requests_are "$baseline" || fail 'The stale cross-window gesture moved or discarded a record.'

phase='fresh Apply transfers the same named record after the previous destination sibling'
review_move && wide_click "$move_x" "$move_y" &&
  wait_until 8 wide_probe "$first" 456 heading sessionlinks &&
  wait_until 8 wide_probe "$first" 456 entry 22transfernote127001 &&
  requests_are "$baseline" &&
  wide_click 31 "$((origin+17+3*28))" &&
  wait_until 8 wide_probe "$first" 456 entry 12inboxnote127001 &&
  wide_click 428 "$((origin+17+3*28))" &&
  wait_until 8 wide_probe "$first" 456 entry 22transfernote127001 &&
  requests_are "$baseline" || fail 'Move changed the exact record, sibling order or network.'

phase='discard the moved ID from its old scope and revisit the exact unfiled selection'
choose_named_by_focus && wait_until 8 wide_probe "$first" 456 entry 11reference127001 &&
  choose_unfiled_by_pointer && wait_until 8 wide_probe "$first" 456 entry 22transfernote127001 &&
  wide_click 31 "$((origin+17+3*28))" &&
  wait_until 8 wide_probe "$first" 456 entry 12inboxnote127001 &&
  wide_click 428 "$((origin+17+3*28))" &&
  wait_until 8 wide_probe "$first" 456 entry 22transfernote127001 &&
  requests_are "$baseline" || fail 'Scope memory lost the current identity or an unaffected sibling.'

phase='create and name a synthetic removal probe with the established compact editor'
# These Add/Apply coordinates are 320px only: both controls are positioned
# after stretchable inputs, so clicking them at 456px would hit the editor.
xdo windowsize "$first" 320 620 && wait_until 8 edge "$first" "$((origin+146))" &&
  slot "$first" 80 "$origin" 1 && fill "$first" "http://127.0.0.1:$port/selection-memory-unused" &&
  slot "$first" 280 "$origin" 1 && slot "$first" 132 "$origin" 4 &&
  fill "$first" 'Selection probe' && read_paint "$first" "$origin" 2 '' &&
  slot "$first" 207 "$origin" 1 && requests_are "$baseline" ||
  fail 'Could not prepare the synthetic removal probe using the exact compact controls.'
phase='retire a selected temporary link without resurrecting it, navigating or switching owners'
xdo windowsize "$first" 456 620 && wait_until 8 wide_probe "$first" 456 status linknamesaved &&
  wait_until 8 wide_probe "$first" 456 entry 33selectionprobe127001 &&
  choose_named_by_focus && wait_until 8 wide_probe "$first" 456 entry 11reference127001 &&
  choose_unfiled_by_pointer && wait_until 8 wide_probe "$first" 456 entry 33selectionprobe127001 &&
  wait_until 8 wide_probe "$first" 456 remove remove && remove_named_probe &&
  wait_until 8 wide_probe "$first" 456 entry 22transfernote127001 &&
  choose_named_by_focus && wait_until 8 wide_probe "$first" 456 entry 11reference127001 &&
  choose_unfiled_by_pointer && wait_until 8 wide_probe "$first" 456 entry 22transfernote127001 &&
  visible_owned "$second" 'Rename fixture Second' && requests_are "$baseline" ||
  move_failure 'The removed selection leaked across scopes or owners, or changed the exact ledger.'

phase='only the original explicit Open fetches the exact moved query and fragment'
wide_click 65 "$((origin+17+4*28))" &&
  wait_until 8 visible_owned "$first" 'Rename fixture Moved Exact' &&
  visible_owned "$second" 'Rename fixture Second' ||
  fail 'The moved record no longer opened its exact URL.'
baseline+=$'\nmove-target?proof=exact'
requests_are "$baseline" || fail 'The stock Open route did not make exactly one target GET.'

page_url_target() {
  local point
  point=$(wide_probe "$first" 600 "$1" "$2") &&
    [[ "$point" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r url_x url_y <<<"$point"
}
page_url_layout() {
  xdo windowsize "$first" 600 620 &&
    page_url_base=$(wide_probe "$first" 600 page-url-base) &&
    [[ "$page_url_base" =~ ^[0-9]{2}$ ]]
}
page_url_resize_from_closed() {
  wait_until 8 page_url_layout &&
    xdo windowsize "$first" 320 620 && wait_until 8 edge "$first" "$origin" &&
    open_links "$first" "$origin"
}

phase='page URL is absent at 599px and cannot stage the exact query/fragment page at 600px'
visible_owned "$first" 'Rename fixture Moved Exact' && page_url_resize_from_closed &&
  xdo windowsize "$first" 599 620 &&
  wait_until 8 wide_probe "$first" 599 page-url-cutoff &&
  xdo windowsize "$first" 600 620 &&
  wait_until 8 page_url_target page-url-action usepageurl &&
  wide_click "$url_x" "$url_y" &&
  wait_until 8 wide_probe "$first" 600 page-url-status noplainloadedpageurlavailable &&
  wait_until 8 wide_probe "$first" 600 page-url-draft httpsexamplecom &&
  wait_until 8 wide_probe "$first" 600 page-url-entry 22transfernote127001 &&
  visible_owned "$first" 'Rename fixture Moved Exact' && requests_are "$baseline" ||
  fail 'Query/fragment staging changed the exact draft, selection or request ledger.'

phase='load exactly the new synthetic plain page, then prove the original shelf is still owned'
press "$first" Escape && xdo windowsize "$first" 320 620 &&
  wait_until 8 edge "$first" "$origin" &&
  press "$first" ctrl+l && press "$first" ctrl+a &&
  fill "$first" "http://127.0.0.1:$port/kp" && press "$first" Return &&
  wait_until 8 visible_owned "$first" 'Rename fixture Page URL' ||
  fail 'The exact plain page was not loaded with the native address field.'
baseline+=$'\nkp'
requests_are "$baseline" && page_url_resize_from_closed &&
  xdo windowsize "$first" 600 620 &&
  wait_until 8 page_url_target page-url-action usepageurl &&
  wait_until 8 wide_probe "$first" 600 page-url-entry 22transfernote127001 ||
  fail 'Existing owned selection or the full-width form did not settle on the plain page.'

phase='held page-URL action loses its old view across 599/600; release stages nothing'
held_x=$url_x held_y=$url_y
is_focused "$first" && xdo mousemove --window "$first" "$held_x" "$held_y" &&
  wide_probe "$first" 600 page-url-pointer "$held_x" "$held_y" 0 &&
  xdo mousedown 1 && wide_probe "$first" 600 page-url-pointer "$held_x" "$held_y" 256 &&
  xdo windowsize "$first" 599 620 &&
  wait_until 8 wide_probe "$first" 599 page-url-cutoff &&
  xdo windowsize "$first" 600 620 &&
  wait_until 8 page_url_target page-url-action usepageurl &&
  wide_probe "$first" 600 page-url-pointer "$held_x" "$held_y" 256 &&
  xdo mouseup 1 && wide_probe "$first" 600 page-url-pointer "$held_x" "$held_y" 0 &&
  wait_until 8 wide_probe "$first" 600 page-url-status clearedwhenthiswindowcloses &&
  wait_until 8 wide_probe "$first" 600 page-url-draft httpsexamplecom &&
  wait_until 8 wide_probe "$first" 600 page-url-entry 22transfernote127001 &&
  requests_are "$baseline" || fail 'An obsolete held action staged, saved or fetched a page.'

phase='another owned window retires the held action without staging or saving'
held_x=$url_x held_y=$url_y
is_focused "$first" && xdo mousemove --window "$first" "$held_x" "$held_y" &&
  wide_probe "$first" 600 page-url-pointer "$held_x" "$held_y" 0 &&
  xdo mousedown 1 && wide_probe "$first" 600 page-url-pointer "$held_x" "$held_y" 256 &&
  foreground "$second" && ! is_focused "$first" &&
  visible_owned "$second" 'Rename fixture Second' &&
  wait_until 8 edge "$second" "$((independent_origin+146))" &&
  foreground "$first" && visible_owned "$first" 'Rename fixture Page URL' &&
  wait_until 8 page_url_target page-url-action usepageurl &&
  wide_probe "$first" 600 page-url-pointer "$held_x" "$held_y" 256 &&
  xdo mouseup 1 && wide_probe "$first" 600 page-url-pointer "$held_x" "$held_y" 0 &&
  wait_until 8 wide_probe "$first" 600 page-url-status clearedwhenthiswindowcloses &&
  wait_until 8 wide_probe "$first" 600 page-url-draft httpsexamplecom &&
  wait_until 8 wide_probe "$first" 600 page-url-entry 22transfernote127001 &&
  requests_are "$baseline" || fail 'A held action leaked across window deactivation.'

phase='dirty draft: owned loaded page and exact complete field text before any action'
visible_owned "$first" 'Rename fixture Page URL' &&
  wide_click 80 "$((page_url_base+17+28))" && fill "$first" KeepDraft &&
  wait_until 8 wide_probe "$first" 600 page-url-draft keepdraft && requests_are "$baseline" ||
  fail 'The owned field did not show the full typed draft before Use page URL.'

phase='dirty draft: exact Use page URL pointer target and refusal status'
wait_until 8 page_url_target page-url-action usepageurl && wide_click "$url_x" "$url_y" &&
  wait_until 8 wide_probe "$first" 600 page-url-status existingurldraftkept ||
  fail 'The exact action did not show that it kept the existing draft.'

phase='dirty draft: full field text, existing selection and ledger after the action'
wait_until 8 wide_probe "$first" 600 page-url-draft keepdraft ||
  fail 'The full field text was not witnessed after the refusal.'
phase='dirty draft: exact saved row after the action'
wait_until 8 wide_probe "$first" 600 page-url-entry 22transfernote127001 ||
  fail 'The exact saved row was not witnessed after the refusal.'
phase='dirty draft: the same owned page and network ledger after the action'
visible_owned "$first" 'Rename fixture Page URL' && requests_are "$baseline" ||
  fail 'The dirty-draft refusal changed the owned page or exact network ledger.'

phase='same-tab same-URL reload retires the document receipt without changing the draft'
wide_click 80 "$((page_url_base+17+28))" && press "$first" ctrl+a && press "$first" BackSpace &&
  wait_until 8 wide_probe "$first" 600 page-url-draft httpsexamplecom &&
  wait_until 8 page_url_target page-url-reload reload && wide_click "$url_x" "$url_y" &&
  wait_until 8 visible_owned "$first" 'Rename fixture Page URL Fresh' ||
  fail 'The exact owned physical Reload did not produce a fresh document at the same URL.'
baseline+=$'\nkp'
wait_until 8 requests_are "$baseline" &&
  wait_until 8 page_url_target page-url-action usepageurl && wide_click "$url_x" "$url_y" &&
  wait_until 8 wide_probe "$first" 600 page-url-status pagechangedreopensessionlinks &&
  wait_until 8 wide_probe "$first" 600 page-url-draft httpsexamplecom &&
  wait_until 8 wide_probe "$first" 600 page-url-entry 22transfernote127001 &&
  requests_are "$baseline" || fail 'An action for the pre-reload document staged or saved its address.'
press "$first" Escape && page_url_resize_from_closed &&
  xdo windowsize "$first" 600 620 &&
  wait_until 8 page_url_target page-url-action usepageurl &&
  visible_owned "$first" 'Rename fixture Page URL Fresh' && requests_are "$baseline" ||
  fail 'Explicitly reopening the shelf did not reproject the current document.'

phase='a fresh action stages the full native URL but neither adds a row nor requests it'
page_url_text="http127001${port}kp"
wide_click 80 "$((page_url_base+17+28))" &&
  press "$first" ctrl+a && press "$first" BackSpace &&
  wait_until 8 wide_probe "$first" 600 page-url-draft httpsexamplecom &&
  wait_until 8 page_url_target page-url-action usepageurl && wide_click "$url_x" "$url_y" &&
  wait_until 8 wide_probe "$first" 600 page-url-status reviewthepageurlbeforeadding &&
  wait_until 8 wide_probe "$first" 600 page-url-draft "$page_url_text" &&
  wait_until 8 wide_probe "$first" 600 page-url-scope sessionlinks &&
  wait_until 8 wide_probe "$first" 600 page-url-entry 22transfernote127001 &&
  visible_owned "$first" 'Rename fixture Page URL Fresh' &&
  visible_owned "$second" 'Rename fixture Second' && requests_are "$baseline" ||
  fail 'Staging did not preserve the complete draft, selected link or page/network ownership.'

phase='existing Add saves once, and only existing Open sends the third exact request'
wait_until 8 page_url_target page-url-add add && wide_click "$url_x" "$url_y" &&
  wait_until 8 wide_probe "$first" 600 page-url-status linkadded &&
  wait_until 8 wide_probe "$first" 600 page-url-entry "33$page_url_text" &&
  wait_until 8 wide_probe "$first" 600 page-url-scope sessionlinks &&
  wait_until 8 wide_probe "$first" 600 page-url-draft httpsexamplecom &&
  requests_are "$baseline" &&
  wide_click 65 "$((page_url_base+17+4*28))" &&
  wait_until 8 visible_owned "$first" 'Rename fixture Page URL' ||
  fail 'Explicit Add/Open did not use the exact staged path.'
baseline+=$'\nkp'
wait_until 8 requests_are "$baseline" && visible_owned "$second" 'Rename fixture Second' &&
  foreground "$second" && wait_until 8 edge "$second" "$((independent_origin+146))" ||
  fail 'The third exact request or the independent window shelf was not preserved.'

phase='normal close both windows'
missing() { ! exists "$1"; }
stopped() { ! kill -0 "$browser_pid" 2>/dev/null; }
foreground "$second" && press "$second" alt+F4 && wait_until 8 missing "$second" &&
  owned_visible_count 1 && foreground "$first" && press "$first" alt+F4 &&
  wait_until 12 stopped && wait "$browser_pid" && missing "$first" &&
  requests_are "$baseline" || fail 'The owned windows did not close normally.'
browser_pid=''
echo 'Native folder rename at 320px, link move at 456px, and page URL staging at 600px preserved exact ownership and traffic.'
