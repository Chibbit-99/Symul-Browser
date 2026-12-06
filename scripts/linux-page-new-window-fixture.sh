#!/usr/bin/env bash
# Physical ordinary-page Ctrl+N in owned windows on authenticated Ubuntu Xvfb.
set -euo pipefail
phase='startup'
fail() { printf 'Page Ctrl+N (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-page-new-window.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Page Ctrl+N failed at %s.\n' "$phase" >&2
    for log in requests paint.log ocr.log browser.log wm.log; do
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

def start(stripe):
    for y in range(38, len(stripe)-9):
        if all(pixel == 0x1D7358 for row in stripe[y:y+10] for pixel in row):
            return y
    return None

def word_box(rows, left, top, label):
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
    text = "".join(re.sub(r"[^a-z]", "", f[11].casefold()) for f in words)
    if text != label or not words:
        raise SystemExit(f"expected synthetic label {label!r}, saw {text!r}")
    boxes = [tuple(int(f[i]) for i in (6, 7, 8, 9)) for f in words]
    lx, ty = min(b[0] for b in boxes), min(b[1] for b in boxes)
    rx, by = max(b[0]+b[2] for b in boxes), max(b[1]+b[3] for b in boxes)
    if not (2*scale <= lx < rx <= (width-2)*scale and scale <= ty < by <= (height-1)*scale):
        raise SystemExit("expected complete native control text")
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
        if base not in (86, 87) or mode != "draft" or edge != base:
            raise SystemExit("address draft witness requires the exact closed compact page")
        word_box(pixels(186, 8, 126, 28), 186, 8, "draftsignal")
finally:
    x.XCloseDisplay(d)
PROBE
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
base=$measured
# The native Views Textfield does not paint its caret with a primary
# selection. Select only for the exact text observations; End puts the caret
# back after the unchanged draft before we send the shortcut under test.
key "$first" ctrl+l && key "$first" ctrl+a && fill "$first" 'Draft Signal' &&
  key "$first" ctrl+a && wait_for 8 probe "$first" 320 "$base" draft ||
  fail 'Could not read the exact selected draft before the shortcut.'
key "$first" End && key "$first" ctrl+n && stable 1 "$primary_ledger" &&
  key "$first" ctrl+a && wait_for 8 probe "$first" 320 "$base" draft &&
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
