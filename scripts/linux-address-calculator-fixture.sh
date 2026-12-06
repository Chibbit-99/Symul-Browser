#!/usr/bin/env bash
# Physical address calculator in owned 320px windows on authenticated Ubuntu Xvfb.
set -euo pipefail
phase='startup'
fail() { printf 'Address calculator (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done
# Refuse to inspect native pixels or the synthetic clipboard on any X server
# other than the isolated Xvfb already started by our own wrapper.
python3 - <<'DISPLAY_CHECK' || fail 'Could not attest the dedicated Xvfb.'
import os
from pathlib import Path
import re


def proc(pid):
    return Path("/proc") / str(pid)


def cmdline(pid):
    root = proc(pid)
    if root.stat().st_uid != os.geteuid():
        return []
    return root.joinpath("cmdline").read_bytes().rstrip(b"\0").split(b"\0")


def parent(pid):
    # comm is parenthesized and may itself contain spaces or parentheses.
    return int(proc(pid).joinpath("stat").read_text().rsplit(")", 1)[1].split()[1])


def private_xvfb():
    display = os.environ.get("DISPLAY", "")
    if not re.fullmatch(r":[0-9]{1,6}(?:\.0)?", display):
        return False
    auth = Path(os.environ["XAUTHORITY"]).resolve(strict=True)
    if auth.stat().st_uid != os.geteuid() or not auth.is_file():
        return False
    pid = os.getppid()
    for _ in range(5):
        if pid <= 1:
            return False
        argv = cmdline(pid)
        if any(Path(os.fsdecode(v)).name == "xvfb-run" for v in argv[:2]):
            matches = []
            for child in (proc(pid) / "task" / str(pid) / "children").read_text().split():
                try:
                    args = cmdline(int(child))
                except FileNotFoundError:
                    continue
                if not args or Path(os.fsdecode(args[0])).name != "Xvfb":
                    continue
                if display.split(".")[0].encode("ascii") not in args or b"-listen" in args:
                    continue
                if not any(a == b"-nolisten" and b == b"tcp" for a, b in zip(args, args[1:])):
                    continue
                paths = [Path(os.fsdecode(b)).resolve(strict=True)
                         for a, b in zip(args, args[1:]) if a == b"-auth"]
                if paths == [auth]:
                    matches.append(child)
            return len(matches) == 1
        pid = parent(pid)
    return False


if os.geteuid() == 0 or not private_xvfb():
    raise SystemExit("close-window fixture requires the private Xvfb owned by this xvfb-run")
DISPLAY_CHECK
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-address-calculator.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Address calculator failed at %s.\n' "$phase" >&2
    for log in requests paint.log clipboard.log browser.log wm.log; do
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
routes = {"/current": "Current Page", "/alpha": "Open Alpha", "/other": "Other Page"}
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
<style>html,body { margin: 0; width: 100%; height: 100%; background: #1d7358 }</style>
<body tabindex="0">
<script>
const initial = document.title;
document.addEventListener("keydown", event => {
  if (!event.isTrusted || event.ctrlKey || event.altKey) return;
  if (event.key === "v") document.title = initial + " Focus";
  if (event.key === "b") document.title = initial + " Body";
});
</script>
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
  "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$root/current" \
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

# Witness exact owned 320px client geometry and page edges.
probe() {
  at "$1" || return 1
  timeout -k 1s 6s python3 - "$@" 2>"$scratch/paint.log" <<'PROBE'
import ctypes as c
import re
import subprocess
import sys

xid, expected_width = map(int, sys.argv[1:3])
if expected_width != 320 or not 0 < xid < 2**32:
    raise SystemExit("invalid isolated window probe")
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetGeometry.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(ii), c.POINTER(ii)] + [c.POINTER(uu)]*4
x.XGetGeometry.restype = ii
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

def start(stripe, color=0x1D7358):
    for y in range(38, len(stripe)-9):
        if all(pixel == color for row in stripe[y:y+10] for pixel in row):
            return y
    return None

def word_box(rows, left, top, label):
    strong = [(x, y) for y, row in enumerate(rows) for x, p in enumerate(row)
              if max((p >> 16) & 255, (p >> 8) & 255, p & 255) < 160]
    if len(strong) < 12:
        raise SystemExit("no dark calculator caption ink")
    start = max(0, min(x for x, y in strong)-6)
    stop = min(len(rows[0]), max(x for x, y in strong)+7)
    left += start
    rows = [row[start:stop] for row in rows]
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
    actual = "".join(re.sub(r"[^a-z0-9]", "", f[11].casefold()) for f in words)
    if actual != label or not words:
        raise SystemExit(f"expected isolated synthetic calculator label {label}, saw {actual}")
    boxes = [tuple(int(f[i]) for i in (6, 7, 8, 9)) for f in words]
    lx, ty = min(b[0] for b in boxes), min(b[1] for b in boxes)
    rx, by = max(b[0]+b[2] for b in boxes), max(b[1]+b[3] for b in boxes)
    if not (2*scale <= lx < rx <= (width-2)*scale and scale <= ty < by <= (height-1)*scale):
        raise SystemExit("expected the complete calculator label inside its native row")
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
        if base not in (86, 87) or edge - base not in (33, 34, 35):
            raise SystemExit(f"not the single 28px suggestion row with its 6px insets: {base}->{edge}")
        # Outermost strips fall outside tab chips and controls. The white
        # suggestion list is before the lavender tab strip on this light tree.
        strip_edges = [start(pixels(pos, 0, 4, edge), 0xF3F2F8) for pos in (4, 312)]
        if strip_edges[0] is None or strip_edges[0] != strip_edges[1]:
            raise SystemExit(f"the owned tab-strip edges disagree: {strip_edges}")
        top = strip_edges[0] - 30
        if not 40 <= top <= 64:
            raise SystemExit(f"unexpected single-row label band: {top}")
        if mode != "single":
            if mode not in ("result15", "result24", "resultunavailable"):
                raise SystemExit("unknown synthetic calculator witness")
            print(*word_box(pixels(10, top, 300, 24), 10, top, mode))
finally:
    x.XCloseDisplay(d)
PROBE
}
# The startup guard attests our private Xvfb before this synthetic-only copy.
# Read only exact calculator fixtures, never paste, then clear after use.
clipboard() {
  at "$1" && owns_wm || return 1
  timeout -k 1s 3s python3 - "$2" "${3:-}" 2>>"$scratch/clipboard.log" <<'CLIPBOARD'
import ctypes as c
import sys
import time


mode = sys.argv[1]
if mode not in ("clear", "read"):
    raise SystemExit("invalid clipboard witness mode")

ptr, xid, ii = c.c_void_p, c.c_ulong, c.c_int


class Selection(c.Structure):
    _fields_ = [("type", ii), ("serial", xid), ("send_event", ii), ("display", ptr),
                ("requestor", xid), ("selection", xid), ("target", xid),
                ("property", xid), ("time", xid)]


class XEvent(c.Union):
    _fields_ = [("type", ii), ("selection", Selection), ("pad", c.c_long * 24)]


x = c.CDLL("libX11.so.6")
px, pi = c.POINTER(xid), c.POINTER(ii)
for name, args, result in (
    ("XOpenDisplay", [c.c_char_p], ptr),
    ("XCloseDisplay", [ptr], ii),
    ("XDefaultRootWindow", [ptr], xid),
    ("XInternAtom", [ptr, c.c_char_p, ii], xid),
    ("XGetSelectionOwner", [ptr, xid], xid),
    ("XSetSelectionOwner", [ptr, xid, xid, xid], ii),
    ("XSync", [ptr, ii], ii),
    ("XFlush", [ptr], ii),
    ("XCreateSimpleWindow", [ptr, xid, ii, ii, c.c_uint, c.c_uint, c.c_uint, xid, xid], xid),
    ("XConvertSelection", [ptr, xid, xid, xid, xid, xid], ii),
    ("XPending", [ptr], ii),
    ("XNextEvent", [ptr, c.POINTER(XEvent)], ii),
    ("XGetWindowProperty", [ptr, xid, xid, c.c_long, c.c_long, ii, xid,
                           px, pi, px, px, c.POINTER(ptr)], ii),
    ("XFree", [ptr], ii),
):
    fn = getattr(x, name)
    fn.argtypes, fn.restype = args, result
d = x.XOpenDisplay(None)
if not d:
    raise SystemExit("could not authenticate to the exact private display")
try:
    clipboard = x.XInternAtom(d, b"CLIPBOARD", 0)
    if mode == "clear":
        x.XSetSelectionOwner(d, clipboard, 0, 0)
        x.XSync(d, 0)
        if x.XGetSelectionOwner(d, clipboard):
            raise SystemExit("could not establish an empty disposable clipboard")
        sys.exit(0)
    draft = sys.argv[2].encode("ascii")
    if not 1 <= len(draft) <= 97 or not draft.startswith(b"="):
        raise SystemExit("not an approved synthetic calculator draft")
    owner = x.XGetSelectionOwner(d, clipboard)
    if not owner:
        raise SystemExit("the physical Copy did not claim the cleared clipboard")
    utf8 = x.XInternAtom(d, b"UTF8_STRING", 0)
    prop = x.XInternAtom(d, b"SYMUL_TEST_NATIVE_DRAFT", 0)
    window = x.XCreateSimpleWindow(d, x.XDefaultRootWindow(d), 0, 0, 1, 1, 0, 0, 0)
    if not window:
        raise SystemExit("could not create a disposable selection requestor")
    x.XConvertSelection(d, clipboard, utf8, prop, window, 0)
    x.XFlush(d)
    event = XEvent()
    deadline = time.monotonic() + 1.5
    while time.monotonic() < deadline:
        if not x.XPending(d):
            time.sleep(0.01)
            continue
        x.XNextEvent(d, c.byref(event))
        if event.type != 31:  # SelectionNotify
            continue
        selected = event.selection
        if (selected.send_event == 0 or selected.requestor != window
                or selected.selection != clipboard or selected.target != utf8
                or selected.property != prop):
            raise SystemExit("the UTF-8 clipboard reply did not match this request")
        actual, count, extra, fmt, data = xid(), xid(), xid(), ii(), ptr()
        status = x.XGetWindowProperty(
            d, window, prop, 0, 25, 1, utf8, c.byref(actual), c.byref(fmt),
            c.byref(count), c.byref(extra), c.byref(data),
        )
        try:
            if (status != 0 or actual.value != utf8 or fmt.value != 8
                    or count.value != len(draft) or extra.value or not data
                    or x.XGetSelectionOwner(d, clipboard) != owner
                    or c.string_at(data, count.value) != draft):
                raise SystemExit("the new clipboard bytes did not match the exact synthetic draft")
            sys.exit(0)
        finally:
            if data:
                x.XFree(data)
    raise SystemExit("timed out waiting for the bounded disposable clipboard reply")
finally:
    x.XCloseDisplay(d)
CLIPBOARD
}
copy_exact_draft() {
  clipboard "$1" clear && key "$1" ctrl+a && key "$1" ctrl+c &&
    wait_for 4 clipboard "$1" read "$2" && at "$1"
}
closed() {
  measured=$(probe "$1" 320) && [[ "$measured" == 86 || "$measured" == 87 ]]
}
count_windows() {
  local want=$1
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name '^Symul \|' 2>/dev/null || true)
  [[ ${#hits[@]} == "$want" ]] || return 1
  local id
  for id in "${hits[@]}"; do
    [[ "$id" =~ ^[1-9][0-9]*$ ]] && owned "$id" || return 1
  done
}
stable() {
  local count=$1 expected=$2
  for _ in {1..6}; do
    count_windows "$count" && requests_are "$expected" || return 1
    sleep 0.2
  done
}
geometry320() {
  local actual
  actual=$(xdo getwindowgeometry --shell "$1") &&
    grep -Fxq WIDTH=320 <<<"$actual" && grep -Fxq HEIGHT=620 <<<"$actual"
}
current_page() { title "$1" "$2" && at "$1"; }
page_body() {
  wait_for 8 closed "$1" &&
    point "$1" 234 "$((measured+92))" &&
    key "$1" v && wait_for 8 current_page "$1" "$2 Focus" &&
    key "$1" b && wait_for 8 current_page "$1" "$2 Body"
}
entry() {
  key "$1" ctrl+l && wait_for 8 closed "$1" || return 1
  base=$measured
  replace_draft "$1" "$2"
}
replace_draft() { key "$1" ctrl+a && fill "$1" "$2"; }
single() { probe "$1" 320 "$base" single; }
result_label() {
  local hit
  hit=$(probe "$1" 320 "$base" "$2") && [[ "$hit" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r result_x result_y <<<"$hit"
}
idle_action() {
  key "$1" Return && key "$1" alt+Return &&
    current_page "$1" "$2" && stable 2 "$ledger"
}
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='seed two live tabs in the primary and a different ordinary window'
wait_for 25 find_title 'Current Page' || fail 'Missing the unique owned current page.'
primary=$found
front "$primary" && xdo windowsize "$primary" 320 620 && wait_for 8 geometry320 "$primary" &&
  page_body "$primary" 'Current Page' &&
  key "$primary" ctrl+t && wait_for 8 title "$primary" Start &&
  go "$primary" alpha && wait_for 8 title "$primary" 'Open Alpha' &&
  key "$primary" ctrl+Tab && page_body "$primary" 'Current Page' &&
  key "$primary" ctrl+n && wait_for 8 find_title Start ||
  fail 'Could not seed both primary tabs and open the existing ordinary secondary.'
secondary=$found
[[ "$primary" != "$secondary" ]] && front "$secondary" &&
  xdo windowsize "$secondary" 320 620 && wait_for 8 geometry320 "$secondary" &&
  go "$secondary" other && page_body "$secondary" 'Other Page' ||
  fail 'The independent native window did not own its exact loopback document.'
ledger=$'/current\n/alpha\n/other'
stable 2 "$ledger" || fail 'Unexpected setup requests.'

phase='exact positive result, plain Return, Alt+Return, inert click and exact draft'
expression='=7+4*2'
front "$primary" && page_body "$primary" 'Current Page' &&
  entry "$primary" "$expression" && wait_for 8 result_label "$primary" result15 &&
  key "$primary" Down && idle_action "$primary" 'Current Page Body' &&
  wait_for 8 single "$primary" &&
  wait_for 8 result_label "$primary" result15 && point "$primary" "$result_x" "$result_y" &&
  current_page "$primary" 'Current Page Body' && wait_for 8 single "$primary" &&
  copy_exact_draft "$primary" "$expression" && key "$primary" End &&
  title "$secondary" 'Other Page Body' && stable 2 "$ledger" ||
  fail 'Calculator display, draft, tab or request changed on an inert action.'

phase='dividing by zero and over-budget literal prefix never fall back to navigation'
invalid='=1/0'
replace_draft "$primary" "$invalid" && wait_for 8 result_label "$primary" resultunavailable &&
  idle_action "$primary" 'Current Page Body' && copy_exact_draft "$primary" "$invalid" &&
  key "$primary" End ||
  fail 'Invalid arithmetic was treated as a search, address or different draft.'
overlimit="$(printf '=%096d' 0)"
[[ ${#overlimit} == 97 ]] && replace_draft "$primary" "$overlimit" &&
  wait_for 8 result_label "$primary" resultunavailable &&
  idle_action "$primary" 'Current Page Body' && copy_exact_draft "$primary" "$overlimit" &&
  key "$primary" End ||
  fail 'The exact 97-byte claimed calculator draft did not remain local.'

phase='first Escape hides the row without releasing the calculator draft'
replace_draft "$primary" "$expression" && wait_for 8 result_label "$primary" result15 &&
  key "$primary" Escape && wait_for 8 closed "$primary" &&
  idle_action "$primary" 'Current Page Body' && wait_for 8 closed "$primary" &&
  copy_exact_draft "$primary" "$expression" && key "$primary" End &&
  key "$primary" Escape && wait_for 8 closed "$primary" &&
  key "$primary" v && wait_for 8 current_page "$primary" 'Current Page Focus' ||
  fail 'First Escape did not preserve the hidden mode or second Escape did not restore page focus.'

phase='physical blur and tab change revoke the local calculator projection'
entry "$primary" "$expression" && wait_for 8 result_label "$primary" result15 &&
  page_y=$((base+34+82)) &&
  point "$primary" 234 "$page_y" && wait_for 8 closed "$primary" &&
  key "$primary" b && wait_for 8 current_page "$primary" 'Current Page Body' ||
  fail 'A physical page focus transfer did not discard the visible calculation.'
entry "$primary" "$expression" && wait_for 8 result_label "$primary" result15 &&
  key "$primary" ctrl+Tab && wait_for 8 current_page "$primary" 'Open Alpha' &&
  wait_for 8 closed "$primary" &&
  key "$primary" ctrl+Tab && wait_for 8 current_page "$primary" 'Current Page Body' &&
  wait_for 8 closed "$primary" && stable 2 "$ledger" ||
  fail 'Tab change retained stale calculator pixels, changed identity or made a request.'

phase='deactivation revokes the old row and a second window can calculate independently'
entry "$primary" "$expression" && wait_for 8 result_label "$primary" result15 &&
  front "$secondary" && current_page "$secondary" 'Other Page Body' &&
  wait_for 8 closed "$secondary" &&
  entry "$secondary" '=3*8' && wait_for 8 result_label "$secondary" result24 &&
  front "$primary" && current_page "$primary" 'Current Page Body' &&
  wait_for 8 closed "$primary" &&
  front "$secondary" && current_page "$secondary" 'Other Page Body' &&
  wait_for 8 closed "$secondary" &&
  clipboard "$secondary" clear && stable 2 "$ledger" ||
  fail 'Window deactivation did not revoke its own calculator or changed another window.'

phase='ordinary unprefixed suggestions still route the highlighted live tab'
front "$primary" && page_body "$primary" 'Current Page' &&
  entry "$primary" 'open alpha' && wait_for 8 single "$primary" &&
  key "$primary" Down && key "$primary" Return &&
  wait_for 8 current_page "$primary" 'Open Alpha' && wait_for 8 closed "$primary" &&
  title "$secondary" 'Other Page Body' && stable 2 "$ledger" ||
  fail 'The existing address suggestion did not select the exact live tab locally.'

phase='close exact owned windows normally'
front "$secondary" && key "$secondary" alt+F4 && wait_for 8 gone "$secondary" &&
  front "$primary" && key "$primary" alt+F4 && wait_for 12 browser_gone ||
  fail 'The two ordinary clients did not close normally.'
wait "$browser"
browser=''
requests_are "$ledger" || fail 'The browser made a calculator-driven request.'
echo 'Native address calculator showed exact results, kept all submit paths local, revoked state across focus and windows, and preserved normal tab suggestions.'
