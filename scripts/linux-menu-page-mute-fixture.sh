#!/usr/bin/env bash
# Test the existing CEF mute flag and its discoverable menu disclosure, not playback.
set -euo pipefail
fail() { printf 'Page sound fixture: %s\n' "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -f "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use an authenticated private Xvfb display as a non-root user.'
for tool in python3 xdotool timeout openbox tesseract; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-menu-mute.XXXXXX")
export TMPDIR="$scratch"
browser='' server='' wm='' phase='startup'
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Page sound fixture stopped at: %s\n' "$phase" >&2
    if [[ -n ${first:-} ]] && owned "$first"; then
      printf 'Owned primary client title: %s\n' "$(xdo getwindowname "$first" 2>/dev/null || true)" >&2
    fi
    for log in paint.log requests browser.log wm.log; do
      [[ ! -f "$scratch/$log" ]] || tail -n 20 "$scratch/$log" >&2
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
own_wm() {
  local pid
  [[ -s "$scratch/wm" ]] && kill -0 "$wm" 2>/dev/null || return 1
  pid=$(cat -- "$scratch/wm") || return 1
  [[ "$pid" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  timeout -k 1s 2s python3 "$here/linux-offline-x11-ready.py" verify "$pid" >/dev/null 2>&1
}
wait_for 25 own_wm || fail 'The isolated window manager was not verified.'
: >"$scratch/requests"
python3 -u - "$scratch" <<'SERVER' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

local = Path(sys.argv[1])
pages = {"/prior": "Earlier", "/a": "Page A", "/b": "Page B", "/c": "Window C"}

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        with (local / "requests").open("a", encoding="ascii") as f:
            print(self.path if self.path in pages else "unexpected", file=f)
        if self.path not in pages:
            self.send_error(404)
            return
        html = '''<!doctype html><meta charset=utf-8><title>TITLE</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22/%3E">
<style>html{background:#1d7358;color:white}
label{position:absolute;left:40px;right:40px;top:36px;overflow:hidden}
input{max-width:100%;box-sizing:border-box}</style>
<label>Disposable draft <input id="edit"></label>
<script>
if (location.pathname === "/a") {
  const field = document.querySelector("input");
  field.addEventListener("input", e => {
    if (!e.isTrusted) return;
    document.title = field.value === "draft stays" ? "Page A draft ready" : "Page A draft input pending";
  });
  addEventListener("keydown", e => {
    if (!e.isTrusted || e.ctrlKey || e.altKey || e.shiftKey || e.metaKey || e.target === field) return;
    if (e.key === "j") {
      // Do not deliver the focus key's default character into the just-focused field.
      e.preventDefault();
      field.focus();
      if (document.activeElement === field) document.title = "Page A draft focused";
    }
    if (e.key === "k" && field.value === "draft stays") document.title = "Page A draft kept";
  });
}
</script>'''.replace("TITLE", pages[self.path]).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(html)))
        self.end_headers()
        self.wfile.write(html)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (local / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
SERVER
server=$!
wait_for 8 test -s "$scratch/port" || fail 'No disposable loopback fixture.'
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( 10#$port <= 65535 )) || fail 'Invalid fixture port.'
origin="http://127.0.0.1:$port"
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light \
  "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$origin/prior" \
  >"$scratch/browser.log" 2>&1 &
browser=$!
owned() { [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser" ]]; }
at() { owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]]; }
front() { own_wm && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
key() { at "$1" && xdo key --clearmodifiers "$2"; }
point() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1" && xdo click 1; }
title() { owned "$1" && [[ $(xdo getwindowname "$1" 2>/dev/null) == "Symul | $2" ]]; }
find_title() {
  local -a matches
  mapfile -t matches < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" 2>/dev/null || true)
  [[ ${#matches[@]} == 1 && ${matches[0]} =~ ^[1-9][0-9]*$ ]] && owned "${matches[0]}" || return 1
  found=${matches[0]}
}
go() {
  front "$1" && key "$1" ctrl+l && key "$1" ctrl+a &&
    xdo type --clearmodifiers "$origin/$2" && key "$1" Return
}
page_key() { front "$1" && point "$1" 150 465 && key "$1" "$2"; }
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }

# Result coordinates are accepted only from the owned client's painted button.
probe() {
  at "$1" || return 1
  timeout -k 1s 4s python3 - "$@" <<'PROBE'
import ctypes as c
import re
import subprocess
import sys

xid = int(sys.argv[1])
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetGeometry.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(ii), c.POINTER(ii)] + [c.POINTER(uu)]*4
x.XGetGeometry.restype = ii
x.XGetImage.argtypes = [ptr, wid, ii, ii, uu, uu, wid, ii]
x.XGetImage.restype = ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ii, ii], wid
x.XDestroyImage.argtypes = [ptr]
d = x.XOpenDisplay(None)
if not d:
    raise SystemExit("no private X display")

def image(left, top, width, height):
    src = x.XGetImage(d, xid, left, top, width, height, wid(-1), 2)
    if not src:
        raise SystemExit("could not capture the exact client")
    try:
        return [[x.XGetPixel(src, u, v) & 0xffffff for u in range(width)]
                for v in range(height)]
    finally:
        x.XDestroyImage(src)

def green(pixels):
    return all(p == 0x1d7358 for row in pixels for p in row)

try:
    root, a, b = wid(), ii(), ii()
    w, h, border, depth = uu(), uu(), uu(), uu()
    if not x.XGetGeometry(d, xid, *(c.byref(v) for v in (root, a, b, w, h, border, depth))):
        raise SystemExit("no owned client geometry")
    if (w.value, h.value, depth.value) != (320, 620, 24):
        raise SystemExit("expected exact 320x620 24-bit client")
    edges = []
    for col in (4, 308):
        rows = image(col, 0, 8, 290)
        e = next((i for i in range(42, 276) if green(rows[i:i+10])), None)
        if e is None or not green(image(col, 608, 8, 8)):
            raise SystemExit("fixture did not paint both viewport strips to the bottom")
        edges.append(e)
    if edges[0] != edges[1]:
        raise SystemExit(f"viewport edges differ: {edges}")
    edge = edges[0]
    if len(sys.argv) == 2:
        print(edge)
    else:
        closed, expected = int(sys.argv[2]), sys.argv[3]
        if edge - closed != 102:
            raise SystemExit(f"expected the full stock menu over chrome edge {closed}, got {edge}")
        left, top, width, height, zoom = 244, closed+4, 63, 28, 4
        rows = image(left, top, width, height)
        scaled = bytearray()
        for row in rows:
            scan = bytes(v for p in row for v in (((p >> 16)&255, (p >> 8)&255, p&255) * zoom))
            scaled.extend(scan * zoom)
        ppm = f"P6\n{width*zoom} {height*zoom}\n255\n".encode("ascii") + scaled
        out = subprocess.run(["tesseract", "stdin", "stdout", "--psm", "7", "tsv"],
                             input=ppm, capture_output=True, timeout=2, check=True)
        matches = [(int(f[6]), int(f[7]), int(f[8]), int(f[9]))
                   for line in out.stdout.decode().splitlines()
                   if len(f := line.split("\t")) == 12 and f[0] == "5"
                   and re.sub(r"[^A-Za-z]", "", f[11]).casefold() == expected.casefold()]
        if len(matches) != 1:
            raise SystemExit(f"no unique painted {expected} label")
        u, v, cw, ch = matches.pop()
        if not (0 <= u < u+cw <= width*zoom and 0 <= v < v+ch <= height*zoom):
            raise SystemExit("label bounds extend beyond the measured menu button")
        print(left + (2*u+cw)//(2*zoom), top + (2*v+ch)//(2*zoom))
finally:
    x.XCloseDisplay(d)
PROBE
}

closed_edge() {
  local edge
  edge=$(probe "$1" 2>"$scratch/paint.log") || return 1
  [[ "$edge" =~ ^[0-9]+$ ]] || return 1
  base=$edge
}
restore_edge() { [[ $(probe "$1" 2>"$scratch/paint.log") == "$base" ]]; }
fresh_label() {
  local p
  p=$(probe "$1" "$base" "$2" 2>"$scratch/paint.log") || return 1
  [[ "$p" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  [[ "$p" == "$last_label" ]] || { last_label=$p; return 1; }
  read -r label_x label_y <<<"$p"
}
wait_label() { local last_label=''; wait_for 8 fresh_label "$1" "$2"; }
narrow() { front "$1" && xdo windowsize "$1" 320 620 && wait_for 8 closed_edge "$1"; }
open_at() { narrow "$1" && key "$1" alt+f && wait_label "$1" "$2"; }
close_at() { key "$1" Escape && wait_for 8 restore_edge "$1"; }

wait_for 25 find_title Earlier || fail 'Missing the exact source window.'
first=$found
go "$first" a && wait_for 12 title "$first" 'Page A' || fail 'Missing source A.'
phase='seed the second same-origin tab'
page_key "$first" ctrl+t && wait_for 8 title "$first" Start &&
  go "$first" b && wait_for 8 title "$first" 'Page B' || fail 'Missing source B.'
page_key "$first" ctrl+1 && wait_for 8 title "$first" 'Page A' || fail 'Could not select A.'
phase='paint the original narrow document and physically focus its draft'
narrow "$first" && title "$first" 'Page A' || fail 'The exact narrow source did not paint.'
page_key "$first" j && wait_for 8 title "$first" 'Page A draft focused' ||
  fail 'The trusted page key did not focus the original input.'
phase='type the exact original draft after its focus receipt'
at "$first" && xdo type --clearmodifiers 'draft stays' &&
  wait_for 8 title "$first" 'Page A draft ready' || fail 'Could not seed the original draft.'
phase='seed the independent normal window'
open_at "$first" Mute || fail 'Missing the available Mute menu label.'
point "$first" 64 "$((base + 18))" && wait_for 8 find_title Start || fail 'New window did not open.'
other=$found
[[ "$first" != "$other" ]] || fail 'Expected different exact windows.'
go "$other" c && wait_for 8 title "$other" 'Window C' || fail 'Missing window C.'
baseline=$'/prior\n/a\n/b\n/c'
requests_are "$baseline" || fail 'Unexpected seed requests.'

phase='narrow physical pointer toggles the exact owned native flag'
open_at "$first" Mute || fail 'The source did not paint Mute before the click.'
point "$first" "$label_x" "$label_y" && wait_label "$first" Unmute ||
  fail 'The painted Mute button did not become Unmute.'
stale_x=$label_x stale_y=$label_y
title "$first" 'Page A draft ready' && requests_are "$baseline" ||
  fail 'Mute navigated or changed the source.'
close_at "$first" && point "$first" "$stale_x" "$stale_y" ||
  fail 'Escape did not close the menu before the stale position click.'
open_at "$first" Unmute && close_at "$first" || fail 'A stale hidden region changed the flag.'

phase='two same-origin tabs and a second ordinary window keep independent flags'
page_key "$first" ctrl+2 && wait_for 8 title "$first" 'Page B' &&
  open_at "$first" Mute && close_at "$first" || fail 'The inactive same-origin tab changed.'
open_at "$other" Mute && title "$other" 'Window C' && close_at "$other" ||
  fail 'The second ordinary window changed.'
page_key "$first" ctrl+1 && wait_for 8 title "$first" 'Page A draft ready' &&
  open_at "$first" Unmute || fail 'The original page flag was not retained.'

phase='keyboard inverses the original flag and preserves draft/history'
key "$first" shift+Tab && key "$first" Return && wait_label "$first" Mute ||
  fail 'Physical keyboard did not activate Unmute on the original page.'
close_at "$first" && open_at "$first" Mute && close_at "$first" ||
  fail 'A fresh menu did not read the engine flag back.'
page_key "$first" k && wait_for 8 title "$first" 'Page A draft kept' &&
  requests_are "$baseline" || fail 'The original in-document draft did not survive.'
page_key "$first" alt+Left && wait_for 8 title "$first" Earlier &&
  title "$other" 'Window C' || fail 'Back history or window ownership changed.'

phase='normal close of the exact ordinary windows'
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
closed_browser() { ! jobs -pr | grep -Fxq -- "$browser"; }
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" ||
  fail 'The second ordinary window did not close.'
front "$first" && key "$first" alt+F4 && wait_for 12 closed_browser ||
  fail 'The first ordinary window did not close normally.'
wait "$browser"
browser=''
echo 'Native Menu Mute/Unmute: 320px pointer/keyboard, per-page CEF flag isolation, no action-caused GET, draft and Back retained; no audio-output measurement.'
