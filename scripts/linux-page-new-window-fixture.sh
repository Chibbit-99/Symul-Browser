#!/usr/bin/env bash
# Physical ordinary-page Ctrl+N in owned windows on authenticated Ubuntu Xvfb.
set -euo pipefail
phase='startup'
fail() { printf 'Page Ctrl+N (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-page-new-window.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Page Ctrl+N failed at %s.\n' "$phase" >&2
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
routes = {"/owner": "Primary Ready", "/other": "Other Ready"}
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
<style>
html,body { margin: 0; width: 100%; height: 100%; background: #1d7358 }
#edit { position: absolute; left: 18px; top: 10px; width: 108px; height: 27px }
</style>
<body tabindex="0"><input id="edit" aria-label="Synthetic field" autocomplete="off">
<script>
const initial = document.title;
document.addEventListener("keydown", event => {
  if (!event.isTrusted) return;
  const editor = event.target === document.querySelector("#edit");
  if (editor && event.key === "e") document.title = initial + " Editor";
  if (!editor && !event.ctrlKey && !event.altKey) {
    if (event.key === "v") document.title = initial + " Focus";
    if (event.key === "b") document.title = initial + " Body";
  }
  if (!editor && event.key === "s" && !event.ctrlKey && !event.altKey) {
    document.dispatchEvent(new KeyboardEvent("keydown", {
      key: "n", code: "KeyN", ctrlKey: true, bubbles: true
    }));
    document.title = initial + " Synthetic";
  }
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
  "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" \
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

# Witness exact owned client geometry, the opened page, and retained address text.
probe() {
  at "$1" || return 1
  timeout -k 1s 6s python3 - "$@" 2>"$scratch/paint.log" <<'PROBE'
import ctypes as c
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

def start(stripe):
    for y in range(38, len(stripe)-9):
        if all(pixel == 0x1D7358 for row in stripe[y:y+10] for pixel in row):
            return y
    return None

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
    print(edge)
finally:
    x.XCloseDisplay(d)
PROBE
}
# Read only this fixture's synthetic clipboard on the private Xvfb owned
# by our xvfb-run ancestor. Never connect to or reset an existing desktop.
clipboard() {
  at "$1" && owns_wm || return 1
  timeout -k 1s 3s python3 - "$2" 2>>"$scratch/clipboard.log" <<'CLIPBOARD'
import ctypes as c
import os
from pathlib import Path
import re
import sys
import time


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
    raise SystemExit("clipboard witness refuses a display not owned by this xvfb-run")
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
    draft = b"Draft Signal"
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
            d, window, prop, 0, 8, 1, utf8, c.byref(actual), c.byref(fmt),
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
    wait_for 4 clipboard "$1" read && at "$1"
}
closed() {
  measured=$(probe "$1" 320) && [[ "$measured" == 86 || "$measured" == 87 ]]
}
open_menu_edge() {
  local y
  y=$(probe "$1" 320) && [[ "$y" == "$2" ]]
}
find_edge() {
  local y
  y=$(probe "$1" 320) && (( y > $2+24 && y < $2+102 ))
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
  for _ in {1..8}; do
    count_windows "$count" || return 1
    if [[ -z "$expected" ]]; then
      [[ ! -s "$scratch/requests" ]] || return 1
    else
      requests_are "$expected" || return 1
    fi
    sleep 0.2
  done
}
geometry320() {
  local name
  name=$(xdo getwindowgeometry --shell "$1") &&
    grep -Fxq WIDTH=320 <<<"$name" && grep -Fxq HEIGHT=620 <<<"$name"
}
current_page() { title "$1" "$2" && at "$1"; }
page_body() {
  wait_for 8 closed "$1" &&
    point "$1" 234 "$((measured+92))" &&
    key "$1" v && wait_for 8 current_page "$1" "${2% Body} Focus" &&
    key "$1" b && wait_for 8 current_page "$1" "$2"
}
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='physical Ctrl+N is not an offline Start or global accelerator'
wait_for 25 find_title Start || fail 'Missing the unique offline Start window.'
first=$found
front "$first" && xdo windowsize "$first" 320 620 &&
  wait_for 8 geometry320 "$first" && point "$first" 234 250 &&
  key "$first" ctrl+n && stable 1 '' && current_page "$first" Start ||
  fail 'Start or scoped window ownership changed.'

phase='native address editor protects the unsubmitted draft'
go "$first" owner && wait_for 12 title "$first" 'Primary Ready' &&
  wait_for 8 closed "$first" || fail 'Missing the exact committed fixture page.'
primary_ledger='/owner'
key "$first" ctrl+l && key "$first" ctrl+a && fill "$first" 'Draft Signal' &&
  copy_exact_draft "$first" ||
  fail 'Could not read the exact selected draft before the shortcut.'
key "$first" End && key "$first" ctrl+n && stable 1 "$primary_ledger" &&
  copy_exact_draft "$first" && clipboard "$first" clear &&
  current_page "$first" 'Primary Ready' ||
  fail 'An address edit was replaced, submitted, or opened a window.'
key "$first" Escape && wait_for 8 closed "$first" || fail 'Could not clear the synthetic draft.'

phase='physical DOM editor, overlays, unrelated modifiers and a synthetic keyboard event'
point "$first" 69 "$((measured+21))" && key "$first" e &&
  wait_for 8 current_page "$first" 'Primary Ready Editor' &&
  key "$first" ctrl+n && stable 1 "$primary_ledger" ||
  fail 'Ctrl+N ran from a focused page input.'
page_body "$first" 'Primary Ready Body' && key "$first" ctrl+f &&
  wait_for 8 find_edge "$first" "$measured" && key "$first" ctrl+n &&
  stable 1 "$primary_ledger" && wait_for 8 find_edge "$first" "$measured" &&
  key "$first" Escape && page_body "$first" 'Primary Ready Body' ||
  fail 'The Find overlay was changed or acted as a shortcut source.'
base=$measured
key "$first" alt+f && wait_for 8 open_menu_edge "$first" "$((base+102))" &&
  key "$first" ctrl+n && stable 1 "$primary_ledger" &&
  wait_for 8 open_menu_edge "$first" "$((base+102))" &&
  key "$first" Escape && page_body "$first" 'Primary Ready Body' ||
  fail 'The native Menu was changed or acted as a shortcut source.'
key "$first" ctrl+shift+n && key "$first" ctrl+alt+n &&
  key "$first" s && wait_for 8 current_page "$first" 'Primary Ready Synthetic' &&
  stable 1 "$primary_ledger" ||
  fail 'A modified chord or the renderer’s synthetic event opened a window.'

phase='one real page chord opens a distinct same-pid offline Start'
page_body "$first" 'Primary Ready Body' && key "$first" ctrl+n &&
  wait_for 8 find_title Start || fail 'No new ordinary Start appeared.'
other=$found
[[ "$first" != "$other" ]] && front "$other" && current_page "$other" Start &&
  title "$first" 'Primary Ready Body' && stable 2 "$primary_ledger" ||
  fail 'New window did not preserve the exact source or started a network request.'

phase='the shared cap applies from each ordinary source and close drains its slot'
front "$other" && xdo windowsize "$other" 320 620 &&
  wait_for 8 geometry320 "$other" && go "$other" other &&
  page_body "$other" 'Other Ready Body' &&
  key "$other" ctrl+n && stable 2 $'/owner\n/other' &&
  front "$first" && page_body "$first" 'Primary Ready Body' &&
  key "$first" ctrl+n && stable 2 $'/owner\n/other' &&
  title "$other" 'Other Ready Body' ||
  fail 'The cap or independent window changed.'
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && page_body "$first" 'Primary Ready Body' &&
  key "$first" ctrl+n && wait_for 8 find_title Start ||
  fail 'An ordinary close did not release the slot for a new explicit press.'
last=$found
[[ "$last" != "$first" && "$last" != "$other" ]] &&
  front "$last" && stable 2 $'/owner\n/other' &&
  title "$first" 'Primary Ready Body' ||
  fail 'The replacement was not a fresh offline ordinary window.'

phase='close the exact native clients normally'
key "$last" alt+F4 && wait_for 8 gone "$last" &&
  front "$first" && key "$first" alt+F4 && wait_for 12 browser_gone ||
  fail 'The owned native windows did not close normally.'
wait "$browser"
browser=''
requests_are $'/owner\n/other' || fail 'Unexpected real fixture requests.'
echo 'Native page Ctrl+N opened a distinct offline window, retained the source, rejected editors, overlays, synthetic and modified chords, and respected the cap and normal close receipts.'
