#!/usr/bin/env bash
# Physical page-only Ctrl+Shift+W in owned windows on authenticated Ubuntu Xvfb.
set -euo pipefail
phase='startup'
fail() { printf 'Page Ctrl+Shift+W (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout; do command -v "$tool" >/dev/null; done
# The test can close a native window. Refuse to operate on any X server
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
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-page-close-window.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Page Ctrl+Shift+W failed at %s.\n' "$phase" >&2
    for log in requests paint.log browser.log wm.log; do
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
routes = {"/primary": "Primary Ready", "/alpha": "Secondary Alpha", "/beta": "Secondary Beta"}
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
  if (editor && event.key === "e") {
    if (event.target.value === "") document.title = initial + " Editor";
    if (event.target.value === "e") document.title = initial + " Editor kept";
  }
  if (!editor && !event.ctrlKey && !event.altKey) {
    if (event.key === "v") document.title = initial + " Focus";
    if (event.key === "b") document.title = initial + " Body";
  }
  if (!editor && event.key === "s" && !event.ctrlKey && !event.altKey) {
    document.dispatchEvent(new KeyboardEvent("keydown", {
      key: "W", code: "KeyW", ctrlKey: true, shiftKey: true, bubbles: true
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
  "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$root/primary" \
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
closed() {
  measured=$(probe "$1" 320) && [[ "$measured" == 86 || "$measured" == 87 ]]
}
menu_edge() {
  local y
  y=$(probe "$1" 320) && [[ "$y" == "$2" ]]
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
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='launch exact primary and create a normal secondary'
wait_for 25 find_title 'Primary Ready' || fail 'Missing the unique owned primary window.'
primary=$found
front "$primary" && xdo windowsize "$primary" 320 620 && wait_for 8 geometry320 "$primary" &&
  page_body "$primary" 'Primary Ready' &&
  key "$primary" ctrl+n && wait_for 8 find_title Start ||
  fail 'A normal secondary did not open from the qualified primary page.'
secondary=$found
[[ "$primary" != "$secondary" ]] &&
  front "$secondary" && current_page "$secondary" Start &&
  stable 2 '/primary' &&
  xdo windowsize "$secondary" 320 620 && wait_for 8 geometry320 "$secondary" ||
  fail 'The secondary was not a unique same-process offline Start.'

phase='load and prove both of the secondary window’s live tabs'
go "$secondary" alpha && page_body "$secondary" 'Secondary Alpha' &&
  key "$secondary" ctrl+t && wait_for 8 title "$secondary" Start &&
  go "$secondary" beta && page_body "$secondary" 'Secondary Beta' ||
  fail 'The two real synthetic secondary documents were not both loaded.'
ledger=$'/primary\n/alpha\n/beta'
key "$secondary" ctrl+Tab && page_body "$secondary" 'Secondary Alpha' &&
  key "$secondary" ctrl+Tab && page_body "$secondary" 'Secondary Beta' &&
  title "$primary" 'Primary Ready Body' && stable 2 "$ledger" ||
  fail 'The native secondary does not own both independently reachable tabs.'

phase='physical editor, Menu, modified chord and renderer synthetic event do not close'
wait_for 8 closed "$secondary" &&
  point "$secondary" 69 "$((measured+21))" && key "$secondary" e &&
  wait_for 8 current_page "$secondary" 'Secondary Beta Editor' &&
  key "$secondary" ctrl+shift+w && stable 2 "$ledger" && at "$secondary" &&
  key "$secondary" e && wait_for 8 current_page "$secondary" 'Secondary Beta Editor kept' ||
  fail 'A focused real page input did not reject the close-window shortcut.'
page_body "$secondary" 'Secondary Beta' || fail 'Could not focus the owned secondary page.'
base=$measured
key "$secondary" alt+f && wait_for 8 menu_edge "$secondary" "$((base+102))" &&
  key "$secondary" ctrl+shift+w && stable 2 "$ledger" &&
  wait_for 8 menu_edge "$secondary" "$((base+102))" &&
  key "$secondary" Escape && page_body "$secondary" 'Secondary Beta' ||
  fail 'The physical native Menu did not remain separate from the page shortcut.'
key "$secondary" ctrl+shift+alt+w && at "$secondary" &&
  key "$secondary" s && wait_for 8 current_page "$secondary" 'Secondary Beta Synthetic' &&
  stable 2 "$ledger" ||
  fail 'An extra modifier or renderer-generated KeyboardEvent closed a window.'
# Both tabs must still be reachable after the negative cases.
key "$secondary" ctrl+Tab && page_body "$secondary" 'Secondary Alpha' &&
  key "$secondary" ctrl+Tab && page_body "$secondary" 'Secondary Beta' &&
  title "$primary" 'Primary Ready Body' && stable 2 "$ledger" ||
  fail 'A negative case closed a tab or disturbed its independent window.'

phase='the exact physical chord closes the secondary window, not only its active tab'
key "$secondary" ctrl+shift+w && wait_for 10 gone "$secondary" &&
  wait_for 8 count_windows 1 && stable 1 "$ledger" &&
  front "$primary" && page_body "$primary" 'Primary Ready' ||
  fail 'The chord did not close the complete secondary without affecting the primary.'

phase='the settled native slot opens a fresh offline window'
key "$primary" ctrl+n && wait_for 8 find_title Start ||
  fail 'The normal close did not release the native window slot.'
last=$found
[[ "$last" != "$primary" && "$last" != "$secondary" ]] &&
  front "$last" && current_page "$last" Start && title "$primary" 'Primary Ready Body' &&
  stable 2 "$ledger" ||
  fail 'The fresh same-process Start reused a dead scope, loaded a page, or changed its source.'

phase='close only the remaining exact windows normally'
key "$last" alt+F4 && wait_for 8 gone "$last" &&
  front "$primary" && key "$primary" alt+F4 && wait_for 12 browser_gone ||
  fail 'The remaining owned normal windows did not close.'
wait "$browser"
browser=''
requests_are "$ledger" || fail 'Normal close changed the exact loopback ledger.'
echo 'Native page Ctrl+Shift+W closed the two-tab secondary only; editor, Menu, modifiers and synthetic event did not close, the live primary stayed, and the drained slot reopened offline.'
