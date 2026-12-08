#!/usr/bin/env bash
# Recover one fixture-owned split gesture after native resize, on private Xvfb.
set -euo pipefail

[[ $# == 2 && -x "$1" && "$2" == /*/libcef.so && -f "$2" && -n "${DISPLAY:-}" && -r "${XAUTHORITY:-}" && $EUID != 0 ]]
for tool in python3 openbox Xvfb xdotool timeout realpath; do command -v "$tool" >/dev/null; done
# Attest the exact private Xvfb before starting an X11 client or injecting input.
refuse_display() { printf 'Split recovery requires its own authenticated, non-listening Xvfb.\n' >&2; exit 1; }
env -u LD_PRELOAD -u LD_LIBRARY_PATH python3 - "$(type -P Xvfb)" <<'DISPLAY_CHECK' || refuse_display
import os
from pathlib import Path
import re
import sys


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
    auth_private = (auth.stat().st_mode & 0o077) == 0
    auth_parent = auth.parent.stat()
    if not auth_private and (auth_parent.st_uid != os.geteuid() or auth_parent.st_mode & 0o077):
        return False
    server = Path(sys.argv[1]).resolve(strict=True)
    server_display = display.split(".")[0].encode("ascii")
    pid = os.getppid()
    for _ in range(5):
        if pid <= 1:
            return False
        argv = cmdline(pid)
        if not argv:
            return False
        if any(Path(os.fsdecode(v)).name == "xvfb-run" for v in argv[:2]):
            matches = []
            for child in (proc(pid) / "task" / str(pid) / "children").read_text().split():
                try:
                    child_pid = int(child)
                    args = cmdline(child_pid)
                    if not args or Path(os.fsdecode(args[0])).name != "Xvfb":
                        continue
                    if (len(args) < 2 or args[1] != server_display or b"-listen" in args
                            or b"-ac" in args or parent(child_pid) != pid
                            or (proc(child_pid) / "exe").resolve(strict=True) != server):
                        continue
                    if not any(a == b"-nolisten" and b == b"tcp" for a, b in zip(args, args[1:])):
                        continue
                    paths = [Path(os.fsdecode(b)).resolve(strict=True)
                             for a, b in zip(args, args[1:]) if a == b"-auth"]
                    if paths == [auth]:
                        matches.append(child_pid)
                except (FileNotFoundError, ProcessLookupError):
                    continue
            return len(matches) == 1
        pid = parent(pid)
    return False


try:
    verified = os.geteuid() != 0 and private_xvfb()
except (OSError, ValueError, IndexError, KeyError):
    verified = False
if not verified:
    raise SystemExit(1)
DISPLAY_CHECK
binary="$(realpath -e -- "$1")"
lib="$2"
dir="$(cd -- "$(dirname -- "$0")" && pwd)"
paint="$dir/linux-split-geometry-paint.py"
wm_probe="$dir/linux-offline-x11-ready.py"
scratch="$(mktemp -d)"
browser= server= manager= window= held=0 phase=setup

stop_child() {
  local pid="$1"
  [[ -n "$pid" ]] || return 0
  kill -TERM "$pid" 2>/dev/null || true
  for _ in {1..30}; do
    if ! kill -0 "$pid" 2>/dev/null; then
      wait "$pid" 2>/dev/null || true
      return
    fi
    sleep 0.10
  done
  kill -KILL "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
}
cleanup() {
  local result=$?
  trap - EXIT
  set +e
  if (( result )); then
    printf 'Split recovery failed: %s\n' "$phase" >&2
    if [[ -n "${case_root:-}" && -f "$case_root/browser.log" ]]; then
      grep -E '^(Split pointer:|Split pointer recovery:|Split geometry:|Symul native split geometry)' \
        "$case_root/browser.log" | tail -n 18 >&2 || true
    fi
  fi
  # Never issue an unscoped gesture as cleanup. Release only on the owned
  # disposable test window while it is still the foreground window.
  if (( held )) && owned_window; then xdo mouseup 1 || true; fi
  stop_child "$browser"
  stop_child "$server"
  stop_child "$manager"
  rm -rf -- "$scratch"
  exit "$result"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

wait_for() {
  local budget="$1"
  shift
  local end=$((SECONDS + budget))
  while (( SECONDS < end )); do
    "$@" && return 0
    sleep 0.12
  done
  return 1
}
xdo() { timeout 5 xdotool "$@"; }
owned_window() {
  [[ -n "$window" && -n "$browser" ]] && kill -0 "$browser" 2>/dev/null &&
    [[ "$(xdo getwindowpid "$window" 2>/dev/null)" == "$browser" &&
       "$(xdo getactivewindow 2>/dev/null)" == "$window" ]]
}
key() { owned_window && xdo key --clearmodifiers "$@"; }
point() { owned_window && xdo mousemove --window "$window" "$1" "$2" && owned_window; }
title() { owned_window && [[ "$(xdo getwindowname "$window")" == "Symul | $1" ]]; }
# Map the exact tested web-deck width to the owned client around it.
split_rail=252
split_client_width() {
  case "$1" in
    1000|920) printf '%s\n' "$(($1 + split_rail))" ;;
    489|488|487|320) printf '%s\n' "$1" ;;
    *) return 1 ;;
  esac
}
width_is() {
  local expected_client
  expected_client="$(split_client_width "$1")" || return 1
  owned_window && [[ "$(xdo getwindowgeometry --shell "$window" | awk -F= '$1=="WIDTH"{print $2}')" == "$expected_client" ]]
}
has_line() { grep -xFq -- "$1" "$case_root/browser.log"; }
no_wrong_projection() {
  ! has_line 'Split pointer: matched release projected the right native toolbar.' &&
    ! has_line 'Split pointer: ordinary address action targeted the right owner.' &&
    ! has_line 'Split pointer: native key reached the confirmed right owner.'
}
only_two_gets() { printf 'A\nB\n' | cmp -s - "$case_root/requests"; }
window_gone() { ! xdo getwindowpid "$window" >/dev/null 2>&1; }
child_gone() { ! kill -0 "$browser" 2>/dev/null; }

env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 3s 300s python3 \
  "$wm_probe" start "$scratch/openbox.pid" "$(type -P openbox)" >"$scratch/openbox.log" 2>&1 &
manager=$!
wm_ready() {
  local pid
  [[ -s "$scratch/openbox.pid" ]] && read -r pid <"$scratch/openbox.pid" &&
    [[ "$pid" =~ ^[1-9][0-9]*$ ]] &&
    timeout -k 1s 3s python3 "$wm_probe" verify "$pid" >/dev/null 2>&1
}
wait_for 24 wm_ready

# A fixed X11 sample is allowed only after independent XID, active-window,
# width and lease checks. Emits only a synthetic address digest or boolean.
cat >"$scratch/paint-witness.py" <<'PY'
import ctypes as c
import hashlib
import sys

xid, edge = map(int, sys.argv[1:3])
mode = sys.argv[3]
if not 0 < xid < 2**32 or mode not in {"address-a", "address-b", "resized", "base", "released", "second", "key"}:
    raise SystemExit(1)
if mode in {"base", "released", "second", "key"} and not 42 <= edge <= 218:
    raise SystemExit(1)
GREEN, BLUE, GUTTER = 0x1D7358, 0x29689D, 0xCD50D8
RAIL = 252
x = c.CDLL("libX11.so.6")
ptr, win, uint, num = c.c_void_p, c.c_ulong, c.c_uint, c.c_int
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [ptr], num
x.XGetGeometry.argtypes = [
    ptr, win, c.POINTER(win), c.POINTER(num), c.POINTER(num), c.POINTER(uint),
    c.POINTER(uint), c.POINTER(uint), c.POINTER(uint),
]
x.XGetGeometry.restype = num
x.XGetImage.argtypes = [ptr, win, num, num, uint, uint, win, num]
x.XGetImage.restype = ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, num, num], win
x.XDestroyImage.argtypes, x.XDestroyImage.restype = [ptr], num
d = x.XOpenDisplay(None)
if not d:
    raise SystemExit(1)


def sample(left, top, width, height):
    image = x.XGetImage(d, xid, left, top, width, height, win(-1), 2)
    if not image:
        raise SystemExit(1)
    try:
        return [
            x.XGetPixel(image, xx, yy) & 0xFFFFFF
            for yy in range(height) for xx in range(width)
        ]
    finally:
        x.XDestroyImage(image)


try:
    parts = [win(), num(), num(), uint(), uint(), uint(), uint()]
    if not x.XGetGeometry(d, xid, *map(c.byref, parts)):
        raise SystemExit(1)
    _, _, _, width, height, _, depth = [part.value for part in parts]
    deck_width = 920 if mode == "resized" else 1000
    if (width, height, depth) != (deck_width + RAIL, 650, 24):
        raise SystemExit(1)
    rail_pixels = sample(RAIL - 4, 300, 4, 8)
    if rail_pixels[0] not in (0xDEE1E6, 0x1F1F23) or rail_pixels != [rail_pixels[0]] * 32:
        raise SystemExit(1)
    if mode in {"address-a", "address-b"}:
        # Calibrate with each actual single active pane. The stock split
        # edge probe deliberately recognizes only green A, not blue B.
        background = GREEN if mode == "address-a" else BLUE
        if sample(RAIL, 300, 8, 8) != [background] * 64:
            raise SystemExit(1)
        # Actual wide address editor, below the new titlebar (y=36).
        pixels = sample(180, 47, 580, 24)
        # A solid/empty address crop cannot calibrate the native witness.
        if len(set(pixels)) < 8:
            raise SystemExit(1)
        digest = hashlib.sha256()
        for pixel in pixels:
            digest.update(pixel.to_bytes(3, "big"))
        print(digest.hexdigest())
    elif mode == "resized":
        # 920px keeps the held pointer inside the right pane. Require the
        # whole resized pair, not merely an X11 window size or left color.
        stripe = sample(RAIL + 4, 42, 4, 188)
        edge = next(
            (42 + dy for dy in range(179) if stripe[4 * dy:4 * dy + 40] == [GREEN] * 40),
            None,
        )
        if edge is None or sample(RAIL, edge, 4, 10) != [GREEN] * 40:
            raise SystemExit(1)
        expected = [GREEN] * 456 + [GUTTER] * 8 + [BLUE] * 456
        for row in (edge + 16, (edge + height) // 2, height - 12):
            if sample(RAIL, row, deck_width, 1) != expected:
                raise SystemExit(1)
    else:
        release = {"base": BLUE, "released": 0xF9D65C, "second": 0xA34AD3, "key": 0xA34AD3}[mode]
        key = 0xFA6E31 if mode == "key" else BLUE
        if (sample(RAIL + 524, edge + 82, 12, 12) != [release] * 144
                or sample(RAIL + 524, edge + 112, 12, 12) != [key] * 144):
            raise SystemExit(1)
finally:
    x.XCloseDisplay(d)
PY

port_ready() {
  [[ -s "$case_root/port" ]] && read -r port <"$case_root/port" &&
    [[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && ((port <= 65535))
}
get_start_window() {
  window="$(xdo search --all --onlyvisible --pid "$browser" --name '^Symul \| Start$' 2>/dev/null)" &&
    [[ "$window" =~ ^[1-9][0-9]{0,9}$ && "$(xdo getwindowpid "$window")" == "$browser" ]]
}
navigate() {
  key ctrl+l ctrl+a &&
    owned_window && xdo type --clearmodifiers "http://127.0.0.1:$port/symul-split-fixture-$1" &&
    key Return && wait_for 10 title "Split Geometry $2"
}
edge_now() {
  owned_window && edge="$(python3 "$paint" "$window" edge)" && [[ "$edge" =~ ^[0-9]{2,3}$ ]] &&
    (( edge >= 42 && edge <= 218 ))
}
geometry() {
  width_is "$1" || return 1
  if [[ "$1" == 920 && "$2" == 456 && "$3" == 456 ]]; then
    paint_sample resized
  else
    python3 "$paint" "$window" "$1" "$2" "$3" >/dev/null
  fi
}
paint_sample() {
  owned_window && python3 "$scratch/paint-witness.py" "$window" "${edge:-0}" "$1"
}
stable_address() {
  local mode="$1" previous="" now="" consecutive=0
  local deadline=$((SECONDS + 8))
  while (( SECONDS < deadline )); do
    if now="$(paint_sample "$mode")"; then
      if [[ "$previous" == "$now" ]]; then (( consecutive += 1 ))
      else consecutive=1; previous="$now"; fi
      if (( consecutive >= 3 )); then
        printf '%s\n' "$now"
        return 0
      fi
    else
      consecutive=0
    fi
    sleep 0.15
  done
  return 1
}
apply_geometry() {
  local width="$1" left="$2" right="$3" sample client
  client="$(split_client_width "$width")" || return 1
  owned_window && xdo windowsize "$window" "$client" 650 &&
    wait_for 8 width_is "$width" && wait_for 8 edge_now &&
    point "$((client / 2))" "$((edge - 15))" && xdo click 1 &&
    wait_for 8 geometry "$width" "$left" "$right" || return 1
  # Require three successful settled paint samples (not one fleeting frame).
  for sample in 1 2; do
    sleep 0.15
    geometry "$width" "$left" "$right" || return 1
  done
  only_two_gets
}

run_recovery() {
  case_root="$scratch/recovery"
  mkdir -m 700 -- "$case_root"
  : >"$case_root/requests"
  phase='isolated synthetic loopback server'
  python3 - "$case_root" <<'PY' >"$case_root/server.log" 2>&1 &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import os
import sys
import threading

root = Path(sys.argv[1])
records = {
    "/symul-split-fixture-a": ("A", "#1d7358"),
    "/symul-split-fixture-b": ("B", "#29689d"),
}
icon = '<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">'
lock = threading.Lock()


class LocalFixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        record = records.get(self.path)
        host = self.headers.get("Host")
        with lock, (root / "requests").open("a", encoding="ascii") as log:
            log.write((record[0] if record and host == self.server.exact_host else "unexpected") + "\n")
        if record is None or host != self.server.exact_host:
            self.send_error(409)
            return
        label, color = record
        page = (
            f'<!doctype html><meta charset=utf-8>{icon}<title>Fixture loading</title>'
            f'<style>html{{background:{color}}}i{{position:fixed;left:18px;top:80px;width:18px;height:18px;pointer-events:none}}'
            '#key{top:110px}</style><i id="witness"></i><i id="key"></i><script>'
            f'addEventListener("load",()=>requestAnimationFrame(()=>document.title="Split Geometry {label}"));'
        )
        if label == "B":
            page += (
                'let releases=0;'
                'addEventListener("pointerup",e=>{'
                'if(e.isTrusted&&e.pointerType==="mouse"&&e.button===0&&e.buttons===0'
                '&&!e.shiftKey&&!e.altKey&&!e.ctrlKey&&!e.metaKey'
                '&&Math.abs(e.clientX-248)<=2&&Math.abs(e.clientY-130)<=2){'
                'releases++;document.getElementById("witness").style.backgroundColor='
                'releases===1?"#f9d65c":releases===2?"#a34ad3":"#ff0000";}'
                '},{capture:true});addEventListener("keydown",e=>{'
                'if(e.isTrusted&&!e.repeat&&e.key==="k"&&releases===2'
                '&&!e.shiftKey&&!e.altKey&&!e.ctrlKey&&!e.metaKey)'
                'document.getElementById("key").style.backgroundColor="#fa6e31";'
                '},{capture:true});'
            )
        body = (page + '</script>').encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


with ThreadingHTTPServer(("127.0.0.1", 0), LocalFixture) as server:
    server.exact_host = f"127.0.0.1:{server.server_port}"
    pending = root / "port.pending"
    with pending.open("x", encoding="ascii") as ready:
        ready.write(f"{server.server_port}\n")
    os.replace(pending, root / "port")
    server.serve_forever()
PY
  server=$!
  wait_for 8 port_ready
  phase='dedicated CEF XID and exact two committed loopback panes'
  env TMPDIR="$case_root" SYMUL_TEST_SPLIT_POINTER=recover-bounds SYMUL_TEST_SPLIT_LOOPBACK_PORT="$port" \
    LD_PRELOAD="$lib" "$binary" >"$case_root/browser.log" 2>&1 &
  browser=$!
  wait_for 24 get_start_window
  xdo windowactivate --sync "$window"
  owned_window && xdo windowsize "$window" "$(split_client_width 1000)" 650 && wait_for 8 width_is 1000 || return 1
  navigate a A
  key ctrl+t && wait_for 8 title Start || return 1
  navigate b B
  local b_address a_address final_address
  phase='calibrate the two painted single-pane addresses'
  b_address="$(stable_address address-b)"
  key ctrl+Tab && wait_for 8 title 'Split Geometry A' && only_two_gets
  a_address="$(stable_address address-a)"
  [[ "$a_address" != "$b_address" ]]

  phase='existing layout gates join both pane owners'
  apply_geometry 1000 496 496
  apply_geometry 489 241 240
  apply_geometry 488 240 240
  apply_geometry 487 487 0
  apply_geometry 320 320 0
  apply_geometry 488 240 240
  apply_geometry 1000 496 496
  wait_for 8 edge_now && wait_for 8 paint_sample base

  phase='existing late-focus fence, exact left owner and physical right down'
  point "$(((1000 + split_rail) / 2))" "$((edge - 15))" && xdo click 1 || return 1
  wait_for 8 has_line 'Split pointer: unrelated native peer focus left the toolbar on the left.'
  key ctrl+l
  wait_for 8 has_line 'Split pointer: native chrome action fenced while peer focus was unrelated.'
  point "$(((1000 + split_rail) / 2))" "$((edge - 15))" && xdo click 1 || return 1
  wait_for 8 has_line 'Split pointer: left native owner restored for physical click.'
  [[ "$(stable_address address-a)" == "$a_address" ]]
  point "$((split_rail + 752))" "$((edge + 130))" && xdo mousedown 1 || return 1
  held=1
  wait_for 8 has_line 'Split pointer: down witnessed while toolbar still belongs to the left.'

  phase='resize revokes the held press; return to the original measured pair'
  owned_window && xdo windowsize "$window" "$(split_client_width 920)" 650 || return 1
  wait_for 8 geometry 920 456 456
  wait_for 8 has_line 'Split pointer recovery: native bounds revoked the original press.'
  owned_window && xdo windowsize "$window" "$(split_client_width 1000)" 650 || return 1
  wait_for 8 geometry 1000 496 496
  wait_for 8 edge_now
  point "$((split_rail + 752))" "$((edge + 130))"

  phase='old native Up drained; first trusted renderer release and left toolbar'
  owned_window && xdo mouseup 1 || return 1
  held=0
  wait_for 8 has_line 'Split pointer recovery: revoked release drained without a toolbar action.'
  wait_for 8 paint_sample released
  [[ "$(stable_address address-a)" == "$a_address" ]]
  title 'Split Geometry A' && geometry 1000 496 496 && no_wrong_projection && only_two_gets || return 1

  phase='explicit owned Apply; fresh physical Down cannot project the right toolbar'
  point "$(((1000 + split_rail) / 2))" "$((edge - 15))" && xdo click 1 || return 1
  wait_for 8 has_line 'Split pointer recovery: physical Apply rearmed the settled layout and restored left focus.'
  point "$((split_rail + 752))" "$((edge + 130))" && xdo mousedown 1 || return 1
  held=1
  wait_for 8 has_line 'Split pointer recovery: newer down kept the toolbar on the left.'
  [[ "$(stable_address address-a)" == "$a_address" ]]
  title 'Split Geometry A' && paint_sample released && no_wrong_projection && only_two_gets || return 1

  phase='fresh native Up; second trusted renderer release, exact right title and address'
  owned_window && xdo mouseup 1 || return 1
  held=0
  wait_for 8 has_line 'Split pointer recovery: newer matched release projected the right native toolbar.'
  wait_for 8 paint_sample second
  wait_for 8 title 'Split Geometry B'
  final_address="$(stable_address address-a)"
  [[ "$final_address" == "$b_address" && "$final_address" != "$a_address" ]]
  geometry 1000 496 496 && only_two_gets || return 1

  phase='normal right-owned Ctrl+L, Escape and trusted right document key'
  key ctrl+l
  wait_for 8 has_line 'Split pointer: ordinary address action targeted the right owner.'
  key Escape
  wait_for 8 has_line 'Split pointer: native focus returned from address to right.'
  key k
  wait_for 8 has_line 'Split pointer: native key reached the confirmed right owner.'
  wait_for 8 paint_sample key
  title 'Split Geometry B' && only_two_gets || return 1

  phase='normal window-manager close and verified runner status'
  key alt+F4
  wait_for 12 window_gone && wait_for 12 child_gone
  wait "$browser"
  browser='' window=''
  [[ "$(grep -xcF 'Symul native split geometry verified after normal close.' "$case_root/browser.log")" == 1 ]]
  [[ "$(grep -xcF 'Split pointer recovery: native bounds revoked the original press.' "$case_root/browser.log")" == 1 ]]
  [[ "$(grep -xcF 'Split pointer recovery: revoked release drained without a toolbar action.' "$case_root/browser.log")" == 1 ]]
  [[ "$(grep -xcF 'Split pointer recovery: newer matched release projected the right native toolbar.' "$case_root/browser.log")" == 1 ]]
  [[ "$(grep -xcF 'Split pointer: matched release projected the right native toolbar.' "$case_root/browser.log")" == 1 ]]
  only_two_gets
  stop_child "$server"
  server=''
  printf 'Split recovery verified a newer deliberate release after the old one drained without projection.\n'
}

run_recovery
