#!/usr/bin/env bash
# Native Session Links folder rename on a private Xvfb display.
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
for tool in python3 xdotool timeout openbox; do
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
pages = {"/source": "Source", "/saved": "Saved", "/second": "Second"}
lock = Lock()
seen = []


def record(tag):
    with lock:
        if len(seen) >= 5:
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

phase='normal close both windows'
missing() { ! exists "$1"; }
stopped() { ! kill -0 "$browser_pid" 2>/dev/null; }
foreground "$second" && press "$second" alt+F4 && wait_until 8 missing "$second" &&
  owned_visible_count 1 && foreground "$first" && press "$first" alt+F4 &&
  wait_until 12 stopped && wait "$browser_pid" && missing "$first" &&
  requests_are $'source\nsaved\nsecond' || fail 'The owned windows did not close normally.'
browser_pid=''
echo 'Native folder rename at 320 pixels preserved the exact saved link and stayed window-local.'
