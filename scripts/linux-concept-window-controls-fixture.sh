#!/usr/bin/env bash
# Detached Linux caption acceptance. Requires the reviewed test-only HostWindow
# adapter described in the handoff, not a production binary or real profile.
# Run only under xvfb-run -a -s '-screen 0 1024x768x24 -nolisten tcp -dpi 96'.
set -euo pipefail
umask 077
export LC_ALL=C
phase='isolated start'
fail() { printf 'Native caption (%s): %s\n' "$phase" "$*" >&2; exit 1; }

(( $# == 2 )) || fail 'Pass the test-only native executable and exact pinned libcef.so.'
[[ $UID != 0 && $UID == "$EUID" && $(id -g) == "$(id -rg)" &&
   ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.0)?$ && -f ${XAUTHORITY:-} ]] ||
  fail 'Require an authenticated, ordinary-user private Xvfb.'
for name in python3 openbox xdotool xprop xwininfo timeout realpath mktemp tesseract; do
  command -v "$name" >/dev/null || fail 'A required fixture tool is missing.'
done
binary=$(realpath -e -- "$1")
library=$(realpath -e -- "$2")
runtime=${library%/*}
[[ -x "$binary" && "$library" == /*/libcef.so && -f "$library" &&
   -f "$runtime/resources.pak" && -d "$runtime/locales" ]] ||
  fail 'Expected pinned CEF resources and an existing fixture binary.'
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
[[ -r "$here/linux-offline-x11-ready.py" ]] || fail 'Owned WM helper missing.'

# Only this invocation's bounded ancestry and immediate Xvfb are examined.
python3 -I -B - <<'DISPLAY_OWNER' || fail 'Not the exact isolated Xvfb.'
import os
from pathlib import Path

uid = os.geteuid()
display = os.environ["DISPLAY"].split(".")[0].encode("ascii")
auth = Path(os.environ["XAUTHORITY"]).resolve(strict=True)
assert auth.is_file() and auth.stat().st_uid == uid

def owned(pid):
    node = Path("/proc") / str(pid)
    assert pid > 1 and node.stat().st_uid == uid
    return node

def argv(node):
    with (node / "cmdline").open("rb") as stream:
        data = stream.read(8193)
    assert len(data) <= 8192 and data.endswith(b"\0")
    return data[:-1].split(b"\0")

def name(arg):
    return Path(os.fsdecode(arg)).name

pid = os.getppid()
for _ in range(6):
    node = owned(pid)
    if any(name(arg) == "xvfb-run" for arg in argv(node)[:2]):
        children = (node / "task" / str(pid) / "children").read_text().split()
        assert len(children) <= 16
        matching = 0
        for child in children:
            try:
                args = argv(owned(int(child)))
            except FileNotFoundError:
                continue
            pairs = tuple(zip(args, args[1:]))
            if (name(args[0]) == "Xvfb" and display in args
                    and b"-listen" not in args and (b"-nolisten", b"tcp") in pairs
                    and [Path(os.fsdecode(b)).resolve(strict=True)
                         for a, b in pairs if a == b"-auth"] == [auth]):
                matching += 1
        assert matching == 1
        break
    pid = int((node / "stat").read_text().rsplit(")", 1)[1].split()[1])
else:
    raise SystemExit(1)
DISPLAY_OWNER

scratch=$(mktemp -d /tmp/symul-native-caption-XXXXXXXX)
export TMPDIR="$scratch"
browser='' server='' wm='' held=''
xdo() { timeout -k 1s 3s xdotool "$@"; }
prop() { timeout -k 1s 3s xprop "$@"; }
info() { timeout -k 1s 3s xwininfo "$@"; }
cleanup() {
  local rc=$? pid
  trap - EXIT
  [[ -z "$held" ]] || xdo mouseup 1 >/dev/null 2>&1 || true
  for pid in "$browser" "$server" "$wm"; do
    [[ -n "$pid" ]] || continue
    if jobs -pr | grep -Fxq -- "$pid"; then kill "$pid" 2>/dev/null || true; fi
    for _ in {1..20}; do
      if ! jobs -pr | grep -Fxq -- "$pid"; then break; fi
      sleep 0.1
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
    wait "$pid" 2>/dev/null || true
  done
  if (( rc )); then printf 'Native caption fixture stopped at %s.\n' "$phase" >&2; fi
  rm -rf -- "$scratch"
  exit "$rc"
}
trap cleanup EXIT
wait_for() {
  local limit=$((SECONDS+$1))
  shift
  until "$@"; do (( SECONDS < limit )) || return 1; sleep 0.1; done
}
env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 2s 170s \
  python3 -I -B "$here/linux-offline-x11-ready.py" start "$scratch/wm" "$(type -P openbox)" \
  >"$scratch/wm.log" 2>&1 &
wm=$!
wm_ready() {
  local owner
  kill -0 "$wm" 2>/dev/null && [[ -s "$scratch/wm" ]] || return 1
  read -r owner <"$scratch/wm" && [[ "$owner" =~ ^[1-9][0-9]{0,9}$ ]] &&
    timeout -k 1s 2s python3 -I -B "$here/linux-offline-x11-ready.py" verify "$owner" >/dev/null 2>&1
}
wait_for 20 wm_ready || fail 'Owned Openbox did not establish EWMH readiness.'
[[ $(xdo getdisplaygeometry) == '1024 768' ]] || fail 'Expected private 1024x768 output.'

env -u LD_PRELOAD -u LD_LIBRARY_PATH python3 -I -B -u - "$scratch" >"$scratch/server.log" 2>&1 <<'SERVER' &
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import sys

root = Path(sys.argv[1])
page = b"""<!doctype html><meta charset=utf-8><title>Caption ready</title>
<style>
body { margin:0; background:#164f53; }
#arm { position:fixed; left:36px; bottom:36px; width:132px; height:42px; }
#surface { position:fixed; top:120px; left:26px; right:26px; bottom:104px;
           -webkit-app-region:drag; }
</style><div id=surface></div><button id=arm type=button>Arm or disarm</button>
<script>
let armed = false;
const guard = event => { event.preventDefault(); event.returnValue = true; };
// A native noneditable-page key is a separate witness from X window focus.
addEventListener('keydown', event => {
  if (!armed && event.isTrusted && event.key === 'v' && !event.repeat
      && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey) {
    document.title = 'Caption page focused';
  }
});
document.querySelector('button').addEventListener('click', () => {
  armed = !armed;
  if (armed) addEventListener('beforeunload', guard);
  else removeEventListener('beforeunload', guard);
  document.title = armed ? 'Caption armed' : 'Caption disarmed';
});
</script>"""

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        with (root / "requests").open("ab") as out:
            out.write(self.path.encode("ascii", "strict") + b"\n")
        if self.path == "/caption":
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(page)))
            self.end_headers()
            self.wfile.write(page)
        else:
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()

with HTTPServer(("127.0.0.1", 0), Handler) as server:
    (root / "port").write_text(str(server.server_port) + "\n", encoding="ascii")
    server.serve_forever()
SERVER
server=$!
wait_for 8 test -s "$scratch/port" || fail 'Exact synthetic loopback unavailable.'
read -r port <"$scratch/port"
[[ "$port" =~ ^[0-9]{1,5}$ ]] && (( 10#$port > 0 && 10#$port <= 65535 )) ||
  fail 'Invalid fixture port.'

owned() { [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser" ]]; }
at() { owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus -f) == "$1" ]]; }
front() { wm_ready && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
owned_title() { owned "$1" && [[ $(xdo getwindowname "$1") == "Symul | $2" ]]; }
find_title() {
  local listed
  local -a ids
  # A failed X tree scan has no completeness guarantee; retry on churn.
  listed=$(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" 2>/dev/null) ||
    return 1
  mapfile -t ids <<<"$listed"
  [[ ${#ids[@]} == 1 && ${ids[0]} =~ ^[1-9][0-9]*$ ]] && owned_title "${ids[0]}" "$1" || return 1
  found=${ids[0]}
}
bounds() {
  info -id "$1" | awk '
    /Absolute upper-left X:/ {x=$NF}
    /Absolute upper-left Y:/ {y=$NF}
    /^[[:space:]]*Width:/ {w=$NF}
    /^[[:space:]]*Height:/ {h=$NF}
    END {if (x!="" && y!="" && w!="" && h!="") print x,y,w,h;else exit 1}'
}
size_is() { local b; b=$(bounds "$1") && [[ "$b" == *" $2 $3" ]]; }
frame_is() {
  local line l r t b
  owned "$1" || return 1
  line=$(prop -id "$1" _NET_FRAME_EXTENTS) || return 1
  [[ "$line" =~ =[[:space:]]([0-9]+),[[:space:]]([0-9]+),[[:space:]]([0-9]+),[[:space:]]([0-9]+)$ ]] ||
    return 1
  l=${BASH_REMATCH[1]} r=${BASH_REMATCH[2]} t=${BASH_REMATCH[3]} b=${BASH_REMATCH[4]}
  if [[ "$mode" == decorated ]]; then
    (( t >= 16 && t > l+8 && t > r+8 && t > b+8 ))
  else
    (( t <= 6 && t <= l+2 && t <= r+2 && t <= b+2 ))
  fi
}
state_is() {
  local state
  owned "$1" || return 1
  state=$(prop -id "$1" _NET_WM_STATE WM_STATE) || return 1
  case "$2" in
    restored)
      [[ "$state" == *'window state: Normal'* && "$state" != *'_NET_WM_STATE_MAXIMIZED_'* &&
         "$state" != *'_NET_WM_STATE_HIDDEN'* ]] ;;
    maximized)
      [[ "$state" == *'window state: Normal'* && "$state" == *'_NET_WM_STATE_MAXIMIZED_VERT'* &&
         "$state" == *'_NET_WM_STATE_MAXIMIZED_HORZ'* && "$state" != *'_NET_WM_STATE_FULLSCREEN'* ]] ;;
    minimized)
      [[ "$state" == *'window state: Iconic'* && "$state" == *'_NET_WM_STATE_HIDDEN'* ]] ;;
    *) return 1 ;;
  esac
}
click() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1" && xdo click 1; }
stroke() { at "$1" && xdo key --clearmodifiers "$2"; }
drag() {
  at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1" || return 1
  held=$1
  local step_x=$(( $4/2 )) step_y=$(( $5/2 ))
  xdo mousedown 1 &&
    xdo mousemove_relative -- "$step_x" "$step_y" &&
    xdo mousemove_relative -- "$(( $4-step_x ))" "$(( $5-step_y ))" &&
    xdo mouseup 1 || return 1
  held=''
}
still_bounds() { [[ $(bounds "$1") == "$2" ]]; }
moved_not_resized() {
  local x y w h
  read -r x y w h < <(bounds "$1") &&
    (( w == $4 && h == $5 && (x >= $2+18 || y >= $3+12) ))
}
resized_not_moved() {
  local x y w h
  read -r x y w h < <(bounds "$1") && (( x == $2 && y == $3 && w >= $4+20 && h == $5 ))
}
gone() { ! info -id "$1" >/dev/null 2>&1; }
not_running() { ! jobs -pr | grep -Fxq -- "$browser"; }

# The Rust test adapter reports actual native Views geometry for this window;
# the script independently checks physical state, frame extents and input.
point_for() {
  local width height
  owned "$1" && read -r _ _ width height < <(bounds "$1") || return 1
  python3 -I -B - "$witness" "$1" "$width" "$height" "$2" <<'POINT'
import json
import os
import stat
import sys
from pathlib import Path
p, xid, w, h, target = sys.argv[1:]
file = Path(p) / (str(int(xid)) + ".caption")
flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC
with os.fdopen(os.open(file, flags), "rb") as f:
    info = os.fstat(f.fileno())
    assert stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid()
    raw = f.read(2049)
assert 0 < len(raw) <= 2048
def pairs(items):
    data = dict(items)
    assert len(data) == len(items)
    return data
note = json.loads(raw, object_pairs_hook=pairs)
keys = {"minimize", "maximize", "close", "gutter"}
assert set(note) == {"mode", "xid", "width", "height", "top", "views"}
assert note["mode"] == "frameless"
assert type(note["xid"]) is int and note["xid"] == int(xid)
assert type(note["width"]) is int and note["width"] == int(w)
assert type(note["height"]) is int and note["height"] == int(h)
assert type(note["top"]) is int and 24 <= note["top"] <= 45
assert isinstance(note["views"], dict) and set(note["views"]) == keys and target in keys
rects = []
for key, rect in note["views"].items():
    assert isinstance(rect, list) and len(rect) == 4 and all(type(v) is int for v in rect)
    x, y, width, height = rect
    assert 6 <= x and (6 if key == "gutter" else 4) <= y
    assert x+width <= int(w)-6 and y+height <= note["top"]
    assert width >= (16 if key == "gutter" else 26) and height >= (12 if key == "gutter" else 26)
    assert all(x+width <= a or a+c <= x or y+height <= b or b+d <= y for a,b,c,d in rects)
    rects.append(rect)
x,y,w,h = note["views"][target]
print(x+w//2, y+h//2)
POINT
}
control() {
  local xy x y
  xy=$(point_for "$1" "$2") && [[ "$xy" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r x y <<<"$xy"
  click "$1" "$x" "$y"
}
prompt_seen() {
  [[ -f "$witness/$1.beforeunload" && ! -L "$witness/$1.beforeunload" ]] &&
    [[ $(stat -c %s -- "$witness/$1.beforeunload") -le 32 ]] &&
    cmp -s "$witness/$1.beforeunload" <(printf '%s beforeunload\n' "$1") &&
    owned "$1"
}
painted_prompt() {
  size_is "$1" 320 440 || {
    echo 'same-XID dialog geometry unavailable' >&2
    return 1
  }
  # Same-XID constrained view: both exact English native dialog labels must
  # be physically painted. Neither occurs anywhere in the loopback body.
  python3 -I -B - "$1" <<'PROMPT'
import ctypes as c
import os
import re
import subprocess
import sys

xid = int(sys.argv[1])
assert 0 < xid < 2**32
x = c.CDLL("libX11.so.6")
ptr, uint, integer, handle = c.c_void_p, c.c_uint, c.c_int, c.c_ulong
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetImage.argtypes = [ptr, handle, integer, integer, uint, uint, handle, integer]
x.XGetImage.restype = ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, integer, integer], handle
x.XDestroyImage.argtypes = [ptr]
display = x.XOpenDisplay(None)
assert display
try:
    image = x.XGetImage(display, xid, 4, 4, 312, 432, handle(-1), 2)
    assert image
    try:
        gray = bytearray()
        for y in range(432):
            row = bytearray()
            for pos in range(312):
                value = x.XGetPixel(image, pos, y)
                intensity = (77*((value >> 16) & 255)+150*((value >> 8) & 255)+29*(value & 255)) >> 8
                row.extend((intensity, intensity))
            gray.extend(row * 2)
    finally:
        x.XDestroyImage(image)
finally:
    x.XCloseDisplay(display)
ocr = subprocess.run(
    ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "11"],
    input=b"P5\n624 864\n255\n" + gray, capture_output=True, check=True, timeout=3,
    env=dict(os.environ, OMP_THREAD_LIMIT="1"),
).stdout.decode("utf-8")
lines = [" ".join(re.findall(r"[a-z]+", line.lower())) for line in ocr.splitlines()]
leave, cancel = "leave site" in lines, "cancel" in lines
if not (leave and cancel):
    changes = "changes you made may not be saved" in lines
    raise SystemExit(
        f"same-XID native prompt paint: leave={int(leave)} cancel={int(cancel)} "
        f"standard-body={int(changes)}"
    )
PROMPT
}
prompt_target() {
  local active expected
  wm_ready || { echo 'owned window manager not ready' >&2; return 1; }
  owned "$1" || { echo 'original primary no longer owned or visible to X11' >&2; return 1; }
  active=$(xdo getactivewindow 2>/dev/null) && [[ "$active" =~ ^[1-9][0-9]*$ ]] ||
    { echo 'active native XID unavailable' >&2; return 1; }
  owned "$active" || { echo 'active XID not proven same-PID' >&2; return 1; }
  # Require an independent native modal witness, not just the CEF receipt.
  if [[ "$active" == "$1" ]]; then
    at "$1" || { echo 'same-XID prompt lacks exact foreground focus' >&2; return 1; }
    painted_prompt "$1" || return 1
    at "$1" || { echo 'same-XID focus changed during paint scan' >&2; return 1; }
  else
    [[ $(xdo getwindowfocus -f 2>/dev/null) == "$active" ]] ||
      { echo 'same-PID alternate active XID does not own exact focus' >&2; return 1; }
    expected=$(printf '0x%x' "$1")
    [[ $(prop -id "$active" WM_TRANSIENT_FOR 2>/dev/null) == *"window id # $expected" ]] ||
      { echo 'same-PID focused window is not the exact primary transient' >&2; return 1; }
    [[ $(prop -id "$active" _NET_WM_STATE 2>/dev/null) == *'_NET_WM_STATE_MODAL'* ]] ||
      { echo 'exact focused transient does not attest WM modal state' >&2; return 1; }
  fi
  printf '%s\n' "$active"
}
wait_prompt_target() {
  prompt_xid=$(prompt_target "$1" 2>"$scratch/prompt-focus.log")
}
primary_status() {
  if owned "$1"; then
    echo 'Original primary XID remains owned.' >&2
  elif info -id "$1" >/dev/null 2>&1; then
    echo 'Original primary XID exists but ownership is unavailable.' >&2
  else
    echo 'Original primary XID no longer exists.' >&2
  fi
}
request_witness() {
  [[ $(grep -cx '/caption' "$scratch/requests") == "$1" ]] &&
    ! grep -qvxE '/caption|/favicon.ico' "$scratch/requests"
}

for mode in decorated frameless; do
  phase="$mode exact native launch"
  witness="$scratch/$mode"
  mkdir -- "$witness"
  env -u LD_PRELOAD -u LD_LIBRARY_PATH \
    LD_PRELOAD="$library" LD_LIBRARY_PATH="$runtime" SYMUL_CEF_RESOURCES="$runtime" \
    SYMUL_CHROME_THEME=light SYMUL_TEST_CAPTION_MODE="$mode" \
    SYMUL_TEST_CAPTION_PORT="$port" SYMUL_TEST_CAPTION_WITNESS="$witness" \
    "$binary" >"$scratch/$mode.log" 2>&1 &
  browser=$!
  wait_for 20 find_title 'Caption ready' || fail 'No exact test-mode client.'
  primary=$found
  front "$primary" && xdo windowsize --sync "$primary" 320 440 &&
    xdo windowmove --sync "$primary" 70 96 &&
    wait_for 8 size_is "$primary" 320 440 && wait_for 8 frame_is "$primary" ||
    fail 'Wrong effective frame or unusable 320px client.'
  phase="$mode physical page-focus witness"
  # The primary can initially focus the native address bar even though the
  # exact document title is visible. Click outside the synthetic drag area
  # and arm button, then require the real page to receive an unmodified key.
  wait_for 8 at "$primary" && click "$primary" 16 250 ||
    fail 'Could not focus inert content of the exact primary XID.'
  stroke "$primary" v && wait_for 8 owned_title "$primary" 'Caption page focused' ||
    fail 'The exact primary page did not receive the trusted focus key.'
  phase="$mode ordinary Ctrl+N dispatch"
  stroke "$primary" ctrl+n || fail 'Could not send Ctrl+N to the focused primary.'
  phase="$mode locate independent Start"
  wait_for 8 find_title Start ||
    fail 'No unique visible Start XID owned by the unchanged browser PID.'
  secondary=$found
  [[ "$secondary" != "$primary" ]] || fail 'Ctrl+N did not create an independent XID.'
  phase="$mode verify and place independent Start"
  front "$secondary" &&
    xdo windowsize --sync "$secondary" 320 440 && xdo windowmove --sync "$secondary" 620 112 &&
    wait_for 8 frame_is "$secondary" && front "$primary" ||
    fail 'Wrong sibling frame or native focus.'
  second_box=$(bounds "$secondary")
  if [[ "$mode" == frameless ]]; then
    phase='frameless physical controls and geometry'
    original=$(bounds "$primary")
    wait_for 8 point_for "$primary" maximize >/dev/null && control "$primary" maximize &&
      wait_for 8 state_is "$primary" maximized && wait_for 8 point_for "$primary" maximize >/dev/null &&
      control "$primary" maximize && wait_for 8 state_is "$primary" restored &&
      wait_for 8 still_bounds "$primary" "$original" ||
      fail 'Custom maximize/restore did not return exactly to the compact client.'
    control "$primary" minimize && wait_for 8 state_is "$primary" minimized &&
      front "$primary" && wait_for 8 state_is "$primary" restored &&
      wait_for 8 still_bounds "$primary" "$original" || fail 'Minimize was not real WM iconification.'
    xy=$(point_for "$primary" gutter) || fail 'Missing exact compact inert drag gutter.'
    read -r gx gy <<<"$xy"
    read -r px py pw ph <<<"$original"
    drag "$primary" "$gx" "$gy" 39 22 &&
      wait_for 8 moved_not_resized "$primary" "$px" "$py" "$pw" "$ph" ||
      fail 'Native gutter did not move the owned window.'
    before=$(bounds "$primary")
    # The loopback content includes a fake page-supplied drag region.
    drag "$primary" 182 226 56 34 && still_bounds "$primary" "$before" ||
      fail 'Page input moved or resized the native window.'
    read -r px py pw ph <<<"$before"
    drag "$primary" "$((pw-2))" 222 48 0 &&
      wait_for 8 resized_not_moved "$primary" "$px" "$py" "$pw" "$ph" ||
      fail 'Actual restored right edge did not resize while keeping origin/height.'
    xdo windowsize --sync "$primary" 320 440 && wait_for 8 point_for "$primary" close >/dev/null ||
      fail 'Returning to 320px lost the exact Close button.'
    still_bounds "$secondary" "$second_box" || fail 'A compact action moved the other window.'
  fi

  phase="$mode normal close and beforeunload veto"
  count=1
  [[ "$mode" == decorated ]] || count=2
  wait_for 8 request_witness "$count" || fail 'Unexpected HTTP outside the synthetic document/favicons.'
  request_bytes=$(wc -c <"$scratch/requests")
  click "$primary" 92 381 && wait_for 8 owned_title "$primary" 'Caption armed' ||
    fail 'Trusted pointer could not arm the real page beforeunload.'
  [[ ! -e "$witness/$primary.beforeunload" ]] || fail 'Stale prompt witness before close.'
  if [[ "$mode" == decorated ]]; then
    stroke "$primary" alt+F4 || fail 'Could not dispatch normal WM close to the armed primary.'
  else
    control "$primary" close || fail 'Could not press the native Close on the armed primary.'
  fi
  phase="$mode beforeunload observer witness"
  wait_for 8 prompt_seen "$primary" || {
    primary_status "$primary"
    fail 'No beforeunload observation for the same still-owned primary.'
  }
  phase="$mode independently attest visible native prompt"
  wait_for 8 wait_prompt_target "$primary" || {
    primary_status "$primary"
    [[ ! -s "$scratch/prompt-focus.log" ]] || tail -n 4 "$scratch/prompt-focus.log" >&2
    fail 'CEF observed beforeunload, but no independently witnessed native Cancel target.'
  }
  phase="$mode physical Escape on the exact modal"
  [[ $(xdo getactivewindow) == "$prompt_xid" &&
     $(xdo getwindowfocus -f) == "$prompt_xid" ]] && owned "$prompt_xid" &&
    xdo key --clearmodifiers Escape ||
    fail 'Native prompt focus changed before physical Escape.'
  phase="$mode return to exact primary after physical Cancel"
  wait_for 8 at "$primary" || {
    primary_status "$primary"
    fail 'Physical Escape did not restore exact original primary focus.'
  }
  owned_title "$primary" 'Caption armed' ||
    fail 'The same primary did not retain the armed document after physical Cancel.'
  click "$primary" 92 381 && wait_for 8 owned_title "$primary" 'Caption disarmed' ||
    fail 'The retained original document did not accept further physical input.'
  if [[ "$mode" == decorated ]]; then stroke "$primary" alt+F4; else control "$primary" close; fi
  wait_for 8 gone "$primary" && front "$secondary" && owned_title "$secondary" Start &&
    still_bounds "$secondary" "$second_box" || fail 'Normal Close did not leave the sibling usable.'
  stroke "$secondary" ctrl+l && at "$secondary" && stroke "$secondary" Escape ||
    fail 'Survivor did not accept its stock keyboard path.'
  stroke "$secondary" alt+F4 && wait_for 8 gone "$secondary" && wait_for 8 not_running ||
    fail 'Last normal OS close did not end the native process.'
  wait "$browser"
  browser=''
  [[ $(wc -c <"$scratch/requests") == "$request_bytes" ]] && request_witness "$count" ||
    fail 'Native controls or close guard changed the settled request ledger.'
done
echo 'Observed real decorated and frameless Linux clients, compact controls/drag/resize and guarded normal close.'
