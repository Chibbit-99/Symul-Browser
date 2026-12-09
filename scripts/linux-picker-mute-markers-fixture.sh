#!/usr/bin/env bash
# Ordinary Ubuntu CEF acceptance for live Mute and Pin markers at 320px.
set -euo pipefail
phase='startup'
fail() { printf 'Picker mute markers (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-picker-mute-markers.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Picker mute markers failed at %s.\n' "$phase" >&2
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
routes = {"/a": "Harbor Alpha", "/b": "Ridge Beta",
          "/remote": "Cedar Window", "/twin": "Harbor Alpha"}
lock = Lock()

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        host = "localhost" if self.path == "/twin" else "127.0.0.1"
        route = self.path if (self.path in routes and
                             self.headers.get("Host") == f"{host}:{self.server.server_port}") else "unexpected"
        with lock, (root / "requests").open("a", encoding="ascii") as record:
            print(route, file=record)
        if route == "unexpected":
            self.send_error(409)
            return
        html = """<!doctype html><meta charset=utf-8><title>ROLE</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html { background: #1d7358 }</style>
""".replace("ROLE", routes[route])
        if route in ("/a", "/twin"):
            page_identity = "Harbor Body" if route == "/a" else "Twin Body"
            html += """<style>body{margin:0;min-height:100vh}</style><body tabindex="0"><script>
const original = document.title;
document.addEventListener("keydown", e => {
  if (!e.isTrusted || e.repeat || e.altKey || e.ctrlKey || e.shiftKey || e.metaKey ||
      e.target !== document.body || document.activeElement !== document.body) return;
  if (e.key === "b") document.title = "BODY_IDENTITY";
  if (e.key === "v") document.title = original;
});
</script>""".replace("BODY_IDENTITY", page_identity)
        html = html.encode("ascii")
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
  local target=$root
  if [[ "$2" == twin ]]; then target="http://localhost:$port"; fi
  front "$1" && key "$1" ctrl+l && key "$1" ctrl+a &&
    fill "$1" "$target/$2" && key "$1" Return
}
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
deck() {
  local out
  at "$1" || return 1
  if [[ ${2:-} == 3 ]]; then
    out=$(observe "$1" three-row-edge 86 2>"$scratch/paint.log") || return 1
  else
    out=$(timeout -k 1s 3s python3 "$here/linux-deck-paint.py" "$1" 320 one \
      2>"$scratch/paint.log") || return 1
  fi
  [[ "$out" =~ ^([0-9]{2,3})\ ([0-9]{3})$ ]] || return 1
  top=${BASH_REMATCH[1]}
  extent=${BASH_REMATCH[2]}
  (( top + extent == 620 ))
}
edge() { deck "$1" && (( top == $2 )); }
# The owned 320x620 paint probe has observed both closed edge rows.
# Keep exactly that pair, not a tolerance that could include open chrome.
closed() { deck "$1" && (( top == 86 || top == 87 )); }
open_tab() { key "$1" ctrl+t && wait_for 8 title "$1" Start && go "$1" "$2"; }

page_click() { wait_for 8 closed "$1" && point "$1" 160 290 && at "$1"; }
owned_picker() {
  [[ "$2" =~ ^[1-3]$ ]] && deck "$1" "$2" &&
    (( top - 44 - 32 * $2 == 86 || top - 44 - 32 * $2 == 87 ))
}
observe() {
  at "$1" || return 1
  timeout -k 1s 8s python3 - "$here/linux-history-text.py" "$@" <<'OBSERVE'
from collections import Counter
import ctypes as c
import os
import re
import runpy
import subprocess
import sys

path, xid, mode, origin, *expectations = sys.argv[1:]
xid, origin = int(xid), int(origin)
wide = mode in ("pin", "pin-edge")
if not (0 < xid < 2**32) or (origin != 83 if wide else origin not in (86, 87)):
    raise SystemExit("invalid isolated measure")
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetGeometry.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(ii), c.POINTER(ii)] + [c.POINTER(uu)]*4
x.XGetGeometry.restype = ii
x.XGetImage.argtypes, x.XGetImage.restype = [ptr, wid, ii, ii, uu, uu, wid, ii], ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ii, ii], wid
x.XDestroyImage.argtypes = [ptr]
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("no private display")
env = dict(os.environ, OMP_THREAD_LIMIT="1")

def pixels(left, top, width, height):
    image = x.XGetImage(display, xid, left, top, width, height, wid(-1), 2)
    if not image:
        raise SystemExit("missing owned pixels")
    try:
        return [[x.XGetPixel(image, col, row) & 0xFFFFFF for col in range(width)]
                for row in range(height)]
    finally:
        x.XDestroyImage(image)

def three_row_edge():
    # Stock scan ends at row 219, before this picker can expose any page.
    # Reuse its exact edge classifier, with room for the later of the two
    # allowed closed origins plus the full confirmation stripe.
    probe = runpy.run_path(os.path.join(os.path.dirname(path), "linux-deck-paint.py"))
    left, right, center = probe["viewport_columns"](320, 0)
    width = probe["X_OFFSETS"]
    color = probe["PALETTES"]["one"]
    expected = origin + 44 + 32*3
    depth = expected + 1 + probe["CONFIRM_ROWS"]
    sides = [pixels(col, 0, width, depth) for col in (left, right)]
    starts = [probe["viewport_top"](stripe, stripe, color) for stripe in sides]
    start = probe["viewport_top"](*sides, color)
    if start not in (expected, expected+1):
        raise SystemExit(f"wrong owned three-row deck edge: left={starts[0]}, right={starts[1]}")
    for col in (left, right, center):
        for top in (start + 12, 620 - 12):
            if any(p != color for row in pixels(col, top, width, 8) for p in row):
                raise SystemExit(f"partial owned three-row deck: x={col} y={top}")
    print(start, 620 - start)

def menu_hit():
    left, top, width, height, factor = 244, origin + 4, 63, 28, 4
    rgb = pixels(left, top, width, height)
    rows = [bytes(v for p in row for v in (((p >> 16) & 255, (p >> 8) & 255, p & 255) * factor))
            for row in rgb]
    ppm = f"P6\n{width*factor} {height*factor}\n255\n".encode("ascii")
    ppm += b"".join(row * factor for row in rows)
    result = subprocess.run(["tesseract", "stdin", "stdout", "--psm", "7", "tsv"],
                            input=ppm, capture_output=True, timeout=2, check=True, env=env)
    words = [parts for line in result.stdout.decode().splitlines()
             if len(parts := line.split("\t")) == 12 and parts[0] == "5"]
    label = re.sub(r"[^a-z]", "", "".join(word[11] for word in words).casefold())
    if len(words) != 1 or label != expectations[0]:
        raise SystemExit(f"Expected owned menu label {expectations[0]!r}, got {label!r}")
    u, v, w, h = (int(words[0][k]) for k in (6, 7, 8, 9))
    if not (2*factor <= u < u+w <= (width-2)*factor and factor <= v < v+h <= (height-1)*factor):
        raise SystemExit("the owned menu label is clipped")
    print(left + (u+w//2)//factor, top + (v+h//2)//factor)

def pin_edge(expected):
    # The green synthetic deck must begin on the exact same row at its
    # two edges, and continue through the bottom of the 900px client.
    for left in (256, 888):
        rgb = pixels(left, 60, 8, 190)
        green = [all(p == 0x1d7358 for p in row) for row in rgb]
        first = next((60 + i for i in range(len(green) - 9) if all(green[i:i+10])), None)
        if first != expected or not all(p == 0x1d7358
                                        for row in pixels(left, 608, 8, 8) for p in row):
            raise SystemExit("wrong owned wide deck edge")

def pin_hit(want):
    # The existing first wide action occupies this header band. Require
    # complete contained words before returning a physical click point.
    left, top, width, height, factor = 11, origin + 8, 128, 26, 3
    rgb = pixels(left, top, width, height)
    rows = [bytes(v for p in row for v in (((p >> 16) & 255, (p >> 8) & 255, p & 255) * factor))
            for row in rgb]
    ppm = f"P6\n{width*factor} {height*factor}\n255\n".encode("ascii")
    ppm += b"".join(row * factor for row in rows)
    result = subprocess.run(["tesseract", "stdin", "stdout", "--psm", "7", "tsv"],
                            input=ppm, capture_output=True, timeout=2, check=True, env=env)
    words = [parts for line in result.stdout.decode().splitlines()
             if len(parts := line.split("\t")) == 12 and parts[0] == "5"]
    if [word[11].lower() for word in words] != want.split():
        raise SystemExit("missing exact wide pin action")
    boxes = [tuple(int(word[i]) for i in (6, 7, 8, 9)) for word in words]
    if not all(factor <= u < u+w <= (width-1)*factor and
               factor <= v < v+h <= (height-1)*factor for u, v, w, h in boxes):
        raise SystemExit("clipped wide pin action")
    u, v, w, h = boxes[0]
    print(left + (u+w//2)//factor, top + (v+h//2)//factor)

def rows_selected():
    read_line = runpy.run_path(path)["optical_line"]
    for index, item in enumerate(expectations):
        chosen, want = item.split(":", 1)
        if chosen not in ("0", "1") or not re.fullmatch(
                r"(?:pinned )?(?:muted )?(?:(?:127001|localhost) )?[a-z ]{6,30}", want):
            raise SystemExit("invalid synthetic row expectation")
        # Native picker: 4 px top, 34 px header, 4 px gap, then 28+4 per row.
        pix = pixels(8, origin + 45 + 32*index, 304, 22)
        palette, freq = Counter(color for row in pix for color in row).most_common(1)[0]
        expected = 0xE7DEF4 if chosen == "1" else 0xF3F2F8
        if palette != expected or freq*3 < 2*304*22:
            raise SystemExit(f"Row {index+1} expected color {expected:06x}, got {palette:06x}")
        got = re.sub(r"\b127 *0 *0 *1(?= )", "127001", read_line(pix, env))
        if got != want:
            raise SystemExit(f"Row {index+1} expected exact {want!r}, got {got!r}")

try:
    root, px, py, width, height, border, depth = wid(), ii(), ii(), uu(), uu(), uu(), uu()
    if (not x.XGetGeometry(display, xid, *(c.byref(v) for v in (root, px, py, width, height, border, depth)))
            or (width.value, height.value, depth.value) != (900 if wide else 320, 620, 24)):
        raise SystemExit("not the exact expected client")
    if mode == "menu" and expectations in (["mute"], ["unmute"]):
        menu_hit()
    elif mode == "three-row-edge" and origin == 86 and not expectations:
        three_row_edge()
    elif mode == "rows" and 1 <= len(expectations) <= 3:
        rows_selected()
    elif mode == "pin-edge" and expectations in (["closed"], ["2"], ["3"]):
        pin_edge(origin if expectations[0] == "closed" else origin + 44 + 32*int(expectations[0]))
    elif mode == "pin" and len(expectations) == 2 and expectations[0] in ("2", "3") and expectations[1] in (
            "pin current tab", "unpin current tab"):
        pin_edge(origin + 44 + 32*int(expectations[0]))
        pin_hit(expectations[1])
    else:
        raise SystemExit("invalid probe mode")
finally:
    x.XCloseDisplay(display)
OBSERVE
}
witness_rows() {
  local win=$1 count=$2
  shift 2
  local origin
  [[ $# -eq $count ]] && owned_picker "$win" "$count" || return 1
  origin=$((top - 44 - 32*count))
  observe "$win" rows "$origin" "$@" 2>"$scratch/ocr.log" &&
    owned_picker "$win" "$count" && (( top - 44 - 32*count == origin ))
}
wide_edge() {
  title "$1" "$2" && observe "$1" pin-edge 83 "$3" 2>"$scratch/ocr.log" &&
    at "$1" && title "$1" "$2"
}
wide_pin_hit() {
  local hit
  title "$1" "$2" && hit=$(observe "$1" pin 83 "$3" "$4" 2>"$scratch/ocr.log") &&
    at "$1" && title "$1" "$2" && [[ "$hit" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r hit_x hit_y <<<"$hit"
}
wide_pin_action() {
  local win=$1 source=$2 count=$3 action=$4
  at "$win" && xdo windowsize "$win" 900 620 &&
    wait_for 8 wide_edge "$win" "$source" closed &&
    xdo mousemove --window "$win" 4 20 && key "$win" ctrl+shift+a &&
    wait_for 8 wide_pin_hit "$win" "$source" "$count" "$action" &&
    point "$win" "$hit_x" "$hit_y" && wait_for 8 wide_edge "$win" "$source" closed
}
audio_hit() {
  local match
  edge "$1" "$(($2 + 102))" &&
    match=$(observe "$1" menu "$2" "$3" 2>"$scratch/ocr.log") &&
    [[ "$match" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r hit_x hit_y <<<"$match"
}
audio_menu() {
  wait_for 8 closed "$1" || return 1
  menu_origin=$top
  key "$1" alt+f && wait_for 8 audio_hit "$1" "$menu_origin" "$2"
}
open_picker() {
  wait_for 8 closed "$1" &&
    xdo mousemove --window "$1" 4 20 &&
    key "$1" ctrl+shift+a && at "$1"
}
close_picker() { key "$1" Escape && wait_for 8 closed "$1"; }
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='create two tabs and an independent ordinary window'
wait_for 25 find_title Start || fail 'Missing the unique offline launch client.'
first=$found
# Navigate from a live Start document so A can earn the same fresh host
# receipt as Twin. A process startup URL may have no prior frame token.
front "$first" && xdo windowsize --sync "$first" 320 620 && go "$first" a &&
  wait_for 8 title "$first" 'Harbor Alpha' && page_click "$first" &&
  open_tab "$first" b && wait_for 8 title "$first" 'Ridge Beta' ||
  fail 'Could not create the exact narrow two-tab source.'
audio_menu "$first" mute && point "$first" 64 "$((menu_origin + 18))" &&
  wait_for 12 find_title Start || fail 'Could not open the independent window.'
other=$found
[[ "$first" != "$other" ]] && go "$other" remote &&
  wait_for 8 title "$other" 'Cedar Window' || fail 'Missing independent document.'
baseline=$'/a\n/b\n/remote'
requests_are "$baseline" || fail 'Unexpected setup requests.'

phase='physical Mute on A and return to unmuted B'
front "$first" && page_click "$first" && key "$first" ctrl+1 &&
  wait_for 8 title "$first" 'Harbor Alpha' &&
  audio_menu "$first" mute && point "$first" "$hit_x" "$hit_y" &&
  wait_for 8 audio_hit "$first" "$menu_origin" unmute &&
  key "$first" Escape && page_click "$first" && key "$first" ctrl+2 &&
  wait_for 8 title "$first" 'Ridge Beta' && requests_are "$baseline" ||
  fail 'The original menu did not set the source engine flag independently.'

phase='read both live rows while B is the active page'
open_picker "$first" &&
  wait_for 8 witness_rows "$first" 2 '0:muted harbor alpha' '1:ridge beta' &&
  title "$first" 'Ridge Beta' && requests_are "$baseline" ||
  fail 'The background mute marker and active row did not paint independently.'

phase='arrow and text filter reproject the same marked identity without activation'
key "$first" Up &&
  wait_for 8 witness_rows "$first" 2 '1:muted harbor alpha' '0:ridge beta' &&
  fill "$first" Harbor &&
  wait_for 8 witness_rows "$first" 1 '1:muted harbor alpha' &&
  key "$first" ctrl+a && key "$first" BackSpace &&
  wait_for 8 witness_rows "$first" 2 '1:muted harbor alpha' '0:ridge beta' &&
  title "$first" 'Ridge Beta' && requests_are "$baseline" ||
  fail 'Picker selection or filter changed the page or the muted identity.'

phase='Escape returns to the summary and independent picker shows no inherited flag'
close_picker "$first" && key "$first" Return &&
  wait_for 8 witness_rows "$first" 2 '0:muted harbor alpha' '1:ridge beta' &&
  close_picker "$first" && title "$first" 'Ridge Beta' &&
  front "$other" && xdo windowsize "$other" 320 620 && open_picker "$other" &&
  wait_for 8 witness_rows "$other" 1 '1:cedar window' &&
  close_picker "$other" && title "$other" 'Cedar Window' && requests_are "$baseline" ||
  fail 'A reopened or foreign picker had the wrong marker, ownership or focus.'

phase='existing physical Unmute makes the A marker disappear'
front "$first" && page_click "$first" && key "$first" ctrl+1 &&
  wait_for 8 title "$first" 'Harbor Alpha' && audio_menu "$first" unmute &&
  point "$first" "$hit_x" "$hit_y" && wait_for 8 audio_hit "$first" "$menu_origin" mute &&
  key "$first" Escape && page_click "$first" && key "$first" ctrl+2 &&
  wait_for 8 title "$first" 'Ridge Beta' && open_picker "$first" &&
  wait_for 8 witness_rows "$first" 2 '0:harbor alpha' '1:ridge beta' &&
  close_picker "$first" && title "$first" 'Ridge Beta' &&
  title "$other" 'Cedar Window' && requests_are "$baseline" ||
  fail 'Unmute did not clear only A’s indicator without another request.'

phase='existing wide Pin identity is visible in compact Search without a new action'
front "$first" && page_click "$first" && key "$first" ctrl+1 &&
  wait_for 8 title "$first" 'Harbor Alpha' &&
  wide_pin_action "$first" 'Harbor Alpha' 2 'pin current tab' &&
  xdo windowsize "$first" 320 620 && open_picker "$first" &&
  wait_for 8 witness_rows "$first" 2 '1:pinned harbor alpha' '0:ridge beta' &&
  title "$first" 'Harbor Alpha' && close_picker "$first" && requests_are "$baseline" ||
  fail 'The physical wide Pin did not mark the same live compact row.'

phase='pinned and muted state stays on the right duplicate-title host'
audio_menu "$first" mute && point "$first" "$hit_x" "$hit_y" &&
  wait_for 8 audio_hit "$first" "$menu_origin" unmute &&
  key "$first" Escape && page_click "$first" && open_tab "$first" twin &&
  wait_for 8 title "$first" 'Harbor Alpha' ||
  fail 'Could not set the real mute flag or open the exact duplicate fixture.'
baseline+=$'\n/twin'
page_click "$first" && key "$first" b && wait_for 8 title "$first" 'Twin Body' &&
  key "$first" v && wait_for 8 title "$first" 'Harbor Alpha' &&
  key "$first" ctrl+2 && wait_for 8 title "$first" 'Ridge Beta' && open_picker "$first" &&
  wait_for 8 witness_rows "$first" 3 '0:pinned muted 127001 harbor alpha' '1:ridge beta' '0:localhost harbor alpha' &&
  title "$first" 'Ridge Beta' && requests_are "$baseline" ||
  fail 'Combined marker, title, host, and selected-row identity did not all paint.'

phase='the pin marker is not synthetic search text'
fill "$first" Pinned && wait_for 8 witness_rows "$first" 1 '0:no matching tabs' &&
  title "$first" 'Ridge Beta' && requests_are "$baseline" && close_picker "$first" ||
  fail 'Displayed Pin state changed real title matching, focus, or requests.'

phase='existing wide Unpin clears only Pin while mute and duplicate hosts remain'
page_click "$first" && key "$first" ctrl+1 && wait_for 8 title "$first" 'Harbor Alpha' &&
  page_click "$first" && key "$first" b && wait_for 8 title "$first" 'Harbor Body' &&
  key "$first" v && wait_for 8 title "$first" 'Harbor Alpha' &&
  wide_pin_action "$first" 'Harbor Alpha' 3 'unpin current tab' &&
  xdo windowsize "$first" 320 620 && page_click "$first" &&
  key "$first" ctrl+2 && wait_for 8 title "$first" 'Ridge Beta' && open_picker "$first" &&
  wait_for 8 witness_rows "$first" 3 '0:muted 127001 harbor alpha' '1:ridge beta' '0:localhost harbor alpha' &&
  title "$first" 'Ridge Beta' && close_picker "$first" && requests_are "$baseline" ||
  fail 'The owned Unpin changed another row, the mute flag, or the request ledger.'

phase='the independent compact picker has no inherited pin or mute'
front "$other" && title "$other" 'Cedar Window' && open_picker "$other" &&
  wait_for 8 witness_rows "$other" 1 '1:cedar window' &&
  title "$other" 'Cedar Window' && close_picker "$other" && requests_are "$baseline" ||
  fail 'The independent compact picker inherited a marker.'

phase='normal close of both same-process native clients'
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 12 browser_gone ||
  fail 'The two owned native windows did not close normally.'
wait "$browser"
browser=''
requests_are "$baseline" || fail 'Window close changed the request ledger.'
echo 'Native picker at 320px painted the muted background row and independent selection, preserved filter and window isolation, and removed the marker after physical Unmute without another request.'
echo 'Native picker at 320px showed Pin and Mute on the exact duplicate-title host, kept selection and filter independent, and cleared only Pin after owned wide Unpin. Exact navigation ledger unchanged.'
