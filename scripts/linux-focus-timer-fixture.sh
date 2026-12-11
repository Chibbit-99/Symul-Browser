#!/usr/bin/env bash
# Physical Focus timer on the two owned windows of authenticated Ubuntu Xvfb.
set -euo pipefail
phase='startup'
fail() { printf 'Focus timer (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done
# Refuse native input and paint inspection on any X server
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
    raise SystemExit("focus timer fixture requires the private Xvfb owned by this xvfb-run")
DISPLAY_CHECK
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-focus-timer.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Focus timer failed at %s.\n' "$phase" >&2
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
routes = {"/primary": "Primary Ready"}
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
document.addEventListener("keydown", event => {
  if (!event.isTrusted || event.ctrlKey || event.altKey) return;
  if (event.key === "v") document.title = "Primary Focus";
  if (event.key === "Enter" && event.repeat) document.title = "Primary Repeat";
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
point() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1" && xdo click 1; }
park_pointer() { at "$1" && xdo mousemove --window "$1" 48 420 && at "$1"; }
title() { owned "$1" && [[ $(xdo getwindowname "$1" 2>/dev/null) == "Symul | $2" ]]; }
find_title() {
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" 2>/dev/null || true)
  [[ ${#hits[@]} == 1 && ${hits[0]} =~ ^[1-9][0-9]*$ ]] && owned "${hits[0]}" || return 1
  found=${hits[0]}
}
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }

# Match the already passing stock About fixture's exact package-version witness.
mapfile -t versions < <(sed -n 's/^version = "\([0-9A-Za-z.+-]*\)"$/\1/p' "$here/../Cargo.toml")
[[ ${#versions[@]} == 1 && ${versions[0]} =~ ^[0-9]+\.[0-9]+\.[0-9]+([.+-][A-Za-z0-9.+-]+)?$ ]] ||
  fail 'Expected one package version in the current trusted fixture source.'
version=${versions[0]}

# Witness exact owned client geometry and page edges at each tested width.
probe() {
  local surface
  at "$1" || return 1
  if [[ -n ${secondary:-} && "$1" == "$secondary" && "$1" != "$primary" ]]; then
    title "$1" Start || return 1
    surface=offline-start
  elif [[ "$1" == "$primary" ]]; then
    surface=solid-primary
  else
    return 1
  fi
  timeout -k 1s 6s python3 - "$@" "$version" "$surface" 2>"$scratch/paint.log" <<'PROBE'
from collections import Counter
import ctypes as c
import re
import subprocess
import sys

surface, version = sys.argv.pop(), sys.argv.pop()
xid, expected_width = map(int, sys.argv[1:3])
if expected_width not in (320, 431, 432, 559, 560, 631, 632, 715, 716, 827, 828, 959, 960) or not 0 < xid < 2**32:
    raise SystemExit("invalid isolated window probe")
if surface not in ("solid-primary", "offline-start") or (
    surface == "offline-start" and expected_width != 432
):
    raise SystemExit("invalid fixture surface and width")
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetGeometry.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(ii), c.POINTER(ii)] + [c.POINTER(uu)]*4
x.XGetGeometry.restype = ii
x.XQueryPointer.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(wid)] + [c.POINTER(ii)]*4 + [c.POINTER(uu)]
x.XQueryPointer.restype = ii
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

def local_pointer(with_mask=False):
    root, child = wid(), wid()
    gx, gy, local_x, local_y, keys = ii(), ii(), ii(), ii(), uu()
    if not x.XQueryPointer(d, xid, *(c.byref(v) for v in
                           (root, child, gx, gy, local_x, local_y, keys))):
        return None
    position = (local_x.value, local_y.value)
    return (*position, keys.value) if with_mask else position


def start(stripe, color):
    for y in range(38, len(stripe)-9):
        if all(pixel == color for row in stripe[y:y+10] for pixel in row):
            return y
    return None

def caption(rgb, left, top):
    # Crop only the dark-ink envelope within the bounded native row, then
    # pad it so OCR sees the complete label with no neighboring widgets.
    strong = [(x, y) for y, row in enumerate(rgb) for x, p in enumerate(row)
              if max((p >> 16) & 255, (p >> 8) & 255, p & 255) < 160]
    def reject(reason):
        bounds = (
            (min(x for x, y in strong), max(x for x, y in strong),
             min(y for x, y in strong), max(y for x, y in strong))
            if strong else None
        )
        runs = tuple(
            sum((x, y)[axis] == position for x, y in strong)
            for axis, position in
            ((0, 0), (0, len(rgb[0])-1), (1, 0), (1, len(rgb)-1))
        )
        colors = Counter(rgb[y][x] for x, y in strong).most_common(5)
        raise SystemExit(
            f"{reason}: width={expected_width} base={sys.argv[3]} mode={sys.argv[4]} "
            f"crop={left},{top},{len(rgb[0])},{len(rgb)} "
            f"ink={len(strong)} extent={bounds} edge-counts={runs} "
            f"dark-colors={[(f'{value:06x}', count) for value, count in colors]}"
        )
    if len(strong) < 12:
        reject("the native timer row has no visible dark caption ink")
    x0, x1 = min(x for x, y in strong), max(x for x, y in strong)
    if not 1 <= x0 < x1 < len(rgb[0])-1:
        reject("timer caption touches a neighbor crop boundary")
    y0, y1 = min(y for x, y in strong), max(y for x, y in strong)
    if not 1 <= y0 < y1 < len(rgb)-1:
        reject("timer caption touches a neighboring row")
    scale, pad = 4, 6
    width = (x1-x0+1 + 2*pad)*scale
    border = b"\xff" * width
    rows = [border] * (pad*scale)
    for line in rgb[y0:y1+1]:
        gray = [(77*((p >> 16)&255)+150*((p >> 8)&255)+29*(p&255)) >> 8
                for p in line[x0:x1+1]]
        row = b"\xff"*(pad*scale) + b"".join(bytes([a])*scale for a in gray) + b"\xff"*(pad*scale)
        rows.extend([row]*scale)
    rows.extend([border]*(pad*scale))
    response = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7"],
        input=f"P5\n{width} {len(rows)}\n255\n".encode("ascii")+b"".join(rows),
        capture_output=True, timeout=2, check=True,
    )
    normalized = "".join(re.findall(r"[a-z0-9]+", response.stdout.decode("ascii", errors="ignore").lower()))
    return normalized, (left+(x0+x1)//2, top+(y0+y1)//2)


def expect_label(left, top, wide, tall, label):
    actual, hit = caption(pixels(left, top, wide, tall), left, top)
    if actual != label:
        raise SystemExit(
            f"expected exact synthetic caption {label}, saw {actual}: "
            f"width={expected_width} base={sys.argv[3]} mode={sys.argv[4]} "
            f"crop={left},{top},{wide},{tall}"
        )
    return hit

def blue_focus_halo(raster, width):
    # Pinned CEF paints the native two-DIP halo outside the View slot.
    # Native observations at 560px had 28-pixel sides and 58/59-pixel rails.
    height, full_width = len(raster), width + 8
    if height != 38 or any(len(row) != full_width for row in raster):
        return False

    def blue(pixel):
        red, green, blue = (pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255
        return blue > red + 55 and blue > green + 25

    def caps(row):
        left = 0
        for right in range(1, full_width+1):
            if right != full_width and row[right] == row[left]:
                continue
            if (right-left >= width-10 and abs(left+right-full_width) <= 4
                    and blue(row[left])):
                yield row[left], left, right
            left = right

    def contiguous(color, column, first, last):
        longest = current = 0
        for y in range(first, last):
            current = current+1 if raster[y][column] == color else 0
            longest = max(longest, current)
        return longest >= 22

    for upper in range(8):
        for color, left, right in caps(raster[upper]):
            for lower in range(height-8, height):
                for other, lower_left, lower_right in caps(raster[lower]):
                    if (other != color or lower-upper < 31 or abs(left-lower_left) > 3
                            or abs(right-lower_right) > 3):
                        continue
                    left_side = [x for x in range(9) if x <= left+1
                                 and contiguous(color, x, upper+5, lower-4)]
                    right_side = [x for x in range(full_width-9, full_width) if x >= right-2
                                  and contiguous(color, x, upper+5, lower-4)]
                    if any(abs(a+b-(full_width-1)) <= 4 for a in left_side for b in right_side):
                        return True
    return False


def about_caption(crop):
    # The stock disclosure is a disabled, left-aligned full-row label. Use its
    # existing full-row contrast witness instead of a centered button ink box.
    gray = [[(77*(p >> 16) + 150*((p >> 8) & 255) + 29*(p & 255)) >> 8 for p in row]
            for row in crop]
    values = sorted(value for row in gray for value in row)
    low, high = values[len(values) // 200], values[len(values) * 3 // 4]
    if high - low < 32:
        raise SystemExit(f"stock About caption contrast mismatch at {expected_width}px")
    scale, pad = 4, 16
    out_width = len(gray[0]) * scale + 2 * pad
    raster = [b"\xff" * out_width] * pad
    for row in gray:
        samples = bytes(max(0, min(255, (value-low)*255//(high-low))) for value in row)
        expanded = b"\xff" * pad + b"".join(bytes([value]) * scale for value in samples) + b"\xff" * pad
        raster.extend([expanded] * scale)
    raster.extend([b"\xff" * out_width] * pad)
    header = f"P5\n{out_width} {len(raster)}\n255\n".encode("ascii")
    completed = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7", "--dpi", "300"],
        input=header + b"".join(raster), stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, check=True, timeout=3)
    words = lambda value: re.findall(r"[a-z0-9]+", value.casefold())
    expected = words(f"Symul {version} Linux developer preview")
    actual = words(completed.stdout.decode("utf-8"))
    if actual != expected:
        raise SystemExit(
            f"expected exact stock About words at width={expected_width}, "
            f"saw={actual} expected={expected}"
        )


try:
    root, dx, dy = wid(), ii(), ii()
    width, height, border, depth = uu(), uu(), uu(), uu()
    if not x.XGetGeometry(d, xid, *(c.byref(v) for v in (root, dx, dy, width, height, border, depth))):
        raise SystemExit("missing exact client geometry")
    if (width.value, height.value, depth.value) != (expected_width, 620, 24):
        raise SystemExit(f"invalid client geometry: {width.value}x{height.value}x{depth.value}")
    deck_left = 256 if expected_width >= 827 else 4
    sample = pixels(deck_left, 608, 8, 8)
    color = sample[0][0]
    if surface == "solid-primary":
        allowed_colors = (0x1D7358,)
        right = expected_width-12, 8
        witness = ((deck_left, 8), (expected_width//2-4, 8), right)
    else:
        allowed_colors = (0xFFFFFF, 0x202124)
        # Unlike the flat HTTP fixture, the exact offline Start page is a
        # scrollable CSS document (launch.rs) with a 1rem content inset.
        # Sample its near-right canvas margin at x=411..414 instead of
        # x=420..427, where a traditional scrollbar can paint.
        # Do not derive this secondary's geometry from the primary window.
        right = expected_width-21, 4
        witness = ((4, 8), right)
    if color not in allowed_colors:
        raise SystemExit(f"unexpected {surface} viewport canvas {color:#x}")
    stripes = [pixels(left, 0, wide, 260) for left, wide in ((deck_left, 8), right)]
    edges = [start(stripe, color) for stripe in stripes]
    if edges[0] is None or edges[0] != edges[1]:
        row = edges[0] if edges[0] is not None else 86
        outer = pixels(expected_width-12, row, 8, 10)
        def colors(block):
            counts = Counter(p for span in block for p in span).most_common(4)
            return [(f"{p:06x}", n) for p, n in counts]
        raise SystemExit(
            f"disagreeing {surface} fixture edges: {edges}; width={expected_width}; "
            f"canvas={color:06x} row={row} near-right={right}:"
            f"{colors(stripes[1][row:row+10])}, outer-right={colors(outer)}"
        )
    edge = edges[0]
    if deck_left == 256:
        for top in (edge+12, 608):
            seam = pixels(248, top, 8, 8)
            if not all(all(p != color for p in row[:4]) and all(p == color for p in row[4:])
                       for row in seam):
                raise SystemExit("exact 252px vertical rail/deck seam did not paint")
    for left, wide in witness:
        for top in (edge+8, 608):
            raster = pixels(left, top, wide, 8)
            if any(p != color for row in raster for p in row):
                counts = Counter(p for row in raster for p in row).most_common(4)
                palette = [(f"{p:06x}", count) for p, count in counts]
                raise SystemExit(
                    f"{surface} paint did not reach the full measured viewport: "
                    f"width={expected_width}, edge={edge}, crop={left},{top},{wide},8, "
                    f"colors={palette}, owned-client pointer={local_pointer()}"
                )
    if len(sys.argv) == 3:
        print(edge)
    else:
        base, mode = int(sys.argv[3]), sys.argv[4]
        if base not in ((83,) if expected_width >= 827 else (86, 87)):
            raise SystemExit("invalid exact timer viewport baseline")
        if mode in ("entry", "no-entry", "about-button", "about-open"):
            if mode == "about-open":
                if not 132 <= edge-base <= 136 or expected_width not in (320, 431):
                    raise SystemExit("stock About disclosure has wrong compact height")
            elif edge != base+102:
                raise SystemExit(f"stock Menu edge mismatch at exact width {expected_width}: {edge-base}")
            if mode == "entry":
                if expected_width not in (432, 560, 631, 632, 715, 716):
                    raise SystemExit("timer entry test requires an eligible exact width")
                print(*expect_label(298, edge-29, 110, 25, "focustimer"))
            elif mode == "no-entry":
                if expected_width == 432:
                    raise SystemExit("absence requires compact cutoff")
                if any(p != 0xF3F2F8 for row in pixels(298, edge-29, min(110, expected_width-308), 24)
                       for p in row):
                    raise SystemExit("a button occupied the compact blank timer slot")
                # Native Close tab spans x219..290; exclude its perimeter
                # and the preceding History gap, keeping the centered text.
                expect_label(222, edge-29, 66, 22, "closetab")
            elif mode == "about-button":
                # Native About spans x126..237, y=base+3..base+32.
                # Only its interior can contain the centered button caption.
                print(*expect_label(131, base+7, 102, 22, "aboutsymul"))
            else:
                about_caption(pixels(8, edge-31, 304, 28))
        else:
            if expected_width not in (432, 559, 560, 631, 632, 715, 716, 827, 828, 959, 960) or edge != base+38:
                raise SystemExit(f"timer panel did not paint its 38px owned height: {edge-base}")
            top = edge-33
            if mode in ("ready", "parked-ready"):
                if mode == "parked-ready" and local_pointer() != (48, 420):
                    raise SystemExit("pointer not at the exact inert point in the owned page")
                expect_label(9, top, 186, 28, "focustimer2500ready")
            elif mode in ("short", "medium", "long", "focused-start", "focused-done",
                          "short-focused", "medium-focused", "rounds-focused",
                          "short-rounds-focused"):
                if expected_width not in (560, 631, 632, 716, 827, 828):
                    raise SystemExit("preset label requires an exact eligible test width")
                has_medium = expected_width in (632, 716, 827, 828)
                long_left = 550 if has_medium else 480
                if mode in ("short", "medium", "long"):
                    if mode == "medium" and not has_medium:
                        raise SystemExit("15-minute label requires all preset slots")
                    left, label = {"short": (410, "5min"), "medium": (480, "15min"),
                                   "long": (long_left, "50min")}[mode]
                    print(*expect_label(left+2, top, 60, 28, label))
                else:
                    if local_pointer() != (48, 420):
                        raise SystemExit("focus witness requires a parked pointer in the owned client")
                    slots = [("start", 202, 65), ("done", 339, 65), ("5min", 410, 64)]
                    if has_medium:
                        slots.append(("15min", 480, 64))
                    slots.append(("50min", long_left, 64))
                    if expected_width in (716, 827, 828):
                        slots.append(("rounds", 620, 86))
                    if expected_width == 828:
                        slots.append(("155rounds", 712, 106))
                    wanted = {"focused-start": "start", "focused-done": "done",
                              "short-focused": "5min", "medium-focused": "15min",
                              "rounds-focused": "rounds", "short-rounds-focused": "155rounds"}[mode]
                    if not any(name == wanted for name, _, _ in slots):
                        raise SystemExit("requested focus target is not visible at this width")
                    origin, padding = slots[0][1]-4, 4
                    right = slots[-1][1] + slots[-1][2] + padding
                    frame = pixels(origin, top-1-padding, right-origin, 30+2*padding)
                    focused = tuple(
                        name for name, left, wide in slots
                        if blue_focus_halo(
                            [row[left-padding-origin:left+wide+padding-origin] for row in frame],
                            wide,
                        )
                    )
                    if focused != (wanted,):
                        raise SystemExit(f"expected exclusive painted focus on {wanted}; saw {focused}")
                    _, left, wide = next(slot for slot in slots if slot[0] == wanted)
                    # Confirm the caption from the same immutable focus frame.
                    body = [row[left+2-origin:left+wide-2-origin] for row in frame[5:33]]
                    name, _ = caption(body, left+2, top)
                    if name != wanted:
                        raise SystemExit("native focus ring did not surround the exact caption")
            elif mode == "rounds-blank":
                if expected_width != 715:
                    raise SystemExit("rounds absence requires the exact lower width")
                expect_label(9, top, 186, 28, "focustimer2500ready")
                reference = pixels(expected_width-8, top, 4, 28)
                if any(pixel != ref[0] or len(set(ref)) != 1
                       for row, ref in zip(pixels(620, top, expected_width-8-620, 28), reference)
                       for pixel in row):
                    raise SystemExit("a round action occupied its hidden slot at 715px")
            elif mode == "short-rounds-blank":
                if expected_width != 827:
                    raise SystemExit("short round absence requires the exact lower width")
                expect_label(622, top, 82, 28, "rounds")
                reference = pixels(expected_width-8, top, 4, 28)
                if any(pixel != ref[0] or len(set(ref)) != 1
                       for row, ref in zip(pixels(712, top, expected_width-8-712, 28), reference)
                       for pixel in row):
                    raise SystemExit("a short round action occupied its hidden slot at 827px")
            elif mode in ("round-end", "round-break-ready", "round-next-ready",
                          "round-focus-clock", "round-short-focus-clock", "round-break-clock"):
                if expected_width not in (716, 828):
                    raise SystemExit("round action requires the exact eligible width")
                if mode == "round-end":
                    print(*expect_label(412, top, 82, 28, "endearly"))
                elif mode in ("round-break-ready", "round-next-ready"):
                    finished, button = ("focusendedearly", "startbreak") if mode == "round-break-ready" else (
                        "breakendedearly", "nextfocus")
                    expect_label(9, top, 186, 28, finished)
                    print(*expect_label(412, top, 82, 28, button))
                else:
                    period = "break" if mode == "round-break-clock" else "focus"
                    actual, _ = caption(pixels(9, top, 115, 28), 9, top)
                    token = re.fullmatch(r"([0-9]{2})([0-9]{2})" + period, actual)
                    expect_label(132, top, 63, 28, "pause")
                    if not token:
                        raise SystemExit(f"expected the actual {period} countdown, saw {actual}")
                    minutes, seconds = map(int, token.groups())
                    limit = {"round-focus-clock": 1500, "round-short-focus-clock": 900,
                             "round-break-clock": 300}[mode]
                    if not 0 <= seconds <= 59 or not limit - 30 <= 60*minutes + seconds <= limit:
                        raise SystemExit(f"invalid real {period} clock {minutes:02}:{seconds:02}")
            elif mode in ("restart", "restart-focused"):
                if expected_width not in (560, 631, 632) and (mode != "restart" or expected_width != 960):
                    raise SystemExit("Restart needs an exact wide paused client")
                expect_label(203, top, 63, 28, "resume")
                if mode == "restart":
                    print(*expect_label(412, top, 70, 28, "restart"))
                else:
                    if local_pointer() != (48, 420):
                        raise SystemExit("Restart focus needs a parked pointer in the owned page")
                    slots = (("pause", 131, 65), ("resume", 202, 65), ("stop", 273, 60),
                             ("done", 339, 65), ("restart", 410, 74))
                    origin, padding = slots[0][1]-4, 4
                    right = slots[-1][1]+slots[-1][2]+padding
                    frame = pixels(origin, top-1-padding, right-origin, 38)
                    focused = tuple(
                        name for name, left, wide in slots
                        if blue_focus_halo(
                            [row[left-padding-origin:left+wide+padding-origin] for row in frame],
                            wide,
                        )
                    )
                    if focused != ("restart",):
                        raise SystemExit(f"expected exclusive Restart focus; saw {focused}")
                    name, _ = caption(
                        [row[412-origin:482-origin] for row in frame[5:33]], 412, top,
                    )
                    if name != "restart":
                        raise SystemExit("Restart focus ring did not surround the same caption")
            elif mode in ("preset-slots-blank", "medium-slot-blank"):
                if mode == "medium-slot-blank" and expected_width != 631:
                    raise SystemExit("15-minute absence requires a narrower exact preset width")
                empty_from = 550 if mode == "medium-slot-blank" else 410
                reference = pixels(expected_width-8, top, 4, 28)
                if any(pixel != ref[0] or len(set(ref)) != 1
                       for row, ref in zip(pixels(empty_from, top, expected_width-8-empty_from, 28), reference)
                       for pixel in row):
                    raise SystemExit("unexpected chrome in the hidden preset slots")
            elif mode == "custom-hidden":
                if expected_width != 959:
                    raise SystemExit("custom entry absence requires the exact 959px cutoff")
                expect_label(714, top, 102, 28, "155rounds")
                reference = pixels(expected_width-8, top, 4, 28)
                if any(pixel != ref[0] or len(set(ref)) != 1
                       for row, ref in zip(pixels(824, top, 112, 28), reference)
                       for pixel in row):
                    raise SystemExit("a custom timer control still occupies the cutoff slot")
            elif mode in ("custom-entry", "custom-less", "custom-more", "custom-start",
                          "custom-cancel", "custom-draft"):
                if expected_width != 960:
                    raise SystemExit("custom timer controls require the exact 960px owned client")
                if mode in ("custom-start", "custom-draft"):
                    minutes = int(sys.argv[5])
                    if minutes not in (25, 30, 35):
                        raise SystemExit("unexpected exact synthetic custom duration")
                    expect_label(9, top, 186, 28, f"custom{minutes}min")
                    if mode == "custom-start":
                        print(*expect_label(544, top, 128, 28, f"start{minutes}min"))
                else:
                    left, wide, label = {
                        "custom-entry": (826, 108, "customtimer"),
                        "custom-less": (412, 56, "less"),
                        "custom-more": (478, 56, "more"),
                        "custom-cancel": (682, 66, "cancel"),
                    }[mode]
                    print(*expect_label(left, top, wide, 28, label))
            elif mode in ("custom-focus-ready", "custom-focus-entry", "custom-focus-action",
                          "custom-value"):
                if expected_width != 960 or local_pointer() != (48, 420):
                    raise SystemExit("custom keyboard witness needs the exact parked owned client")
                if mode in ("custom-focus-ready", "custom-focus-entry"):
                    wanted = "start" if mode == "custom-focus-ready" else "customtimer"
                    slots = [("start", 202, 65), ("done", 339, 65), ("5min", 410, 64),
                             ("15min", 480, 64), ("50min", 550, 64), ("rounds", 620, 86),
                             ("155rounds", 712, 106), ("customtimer", 824, 112)]
                else:
                    shown, _ = caption(pixels(9, top, 186, 28), 9, top)
                    match = re.fullmatch(r"custom([0-9]{1,2})min", shown)
                    if not match:
                        raise SystemExit(f"expected a review draft, not a countdown: {shown!r}")
                    minutes = int(match[1])
                    if not 5 <= minutes <= 90 or minutes % 5:
                        raise SystemExit(f"unexpected custom duration: {minutes}")
                    expect_label(544, top, 128, 28, f"start{minutes}min")
                    if mode == "custom-value":
                        print(minutes)
                    else:
                        wanted = f"start{minutes}min" if sys.argv[5] == "start" else sys.argv[5]
                        slots = [("done", 339, 65), ("less", 410, 60), ("more", 476, 60),
                                 (f"start{minutes}min", 542, 132), ("cancel", 680, 70)]
                if mode != "custom-value":
                    focus = [
                        name for name, left, wide in slots
                        if blue_focus_halo(pixels(left-4, top-5, wide+8, 38), wide)
                    ]
                    if focus != [wanted]:
                        raise SystemExit(f"expected exclusive custom focus {wanted}, saw {focus}")
                    _, left, wide = next(slot for slot in slots if slot[0] == wanted)
                    expect_label(left+2, top, wide-4, 28, wanted)
            elif mode == "custom-pointer":
                if (expected_width not in (959, 960)
                        or local_pointer(with_mask=True) != tuple(map(int, sys.argv[5:8]))):
                    raise SystemExit("the exact owned pointer or physical Button1 state changed")
            elif mode in ("custom-running", "custom-paused"):
                if expected_width != 960:
                    raise SystemExit("custom clock requires exact wide geometry")
                actual, _ = caption(pixels(9, top, 115, 28), 9, top)
                if mode == "custom-running":
                    expect_label(132, top, 63, 28, "pause")
                    token = re.fullmatch(r"([0-9]{2})([0-9]{2})[a-z]+", actual)
                else:
                    expect_label(203, top, 63, 28, "resume")
                    token = re.fullmatch(r"([0-9]{2})([0-9]{2})paused", actual)
                if not token:
                    raise SystemExit(f"expected custom countdown digits, saw {actual!r}")
                minutes, seconds = map(int, token.groups())
                if not 0 <= seconds <= 59 or not 1 <= 60*minutes+seconds <= 5400:
                    raise SystemExit(f"invalid custom clock: {minutes:02}:{seconds:02}")
                print(60*minutes+seconds)
            elif mode in ("running", "paused", "preset-running", "preset-paused"):
                # Same 38px row and fixed Stop/Done slots. The active clock now
                # uses a narrower, independently bounded caption.
                actual, _ = caption(pixels(9, top, 115, 28), 9, top)
                if mode in ("running", "preset-running"):
                    # Numeric OCR keeps its previous suffix tolerance. The
                    # independently painted Pause button proves active mode.
                    expect_label(132, top, 63, 28, "pause")
                    token = re.fullmatch(r"([0-9]{2})([0-9]{2})[a-z]+", actual)
                else:
                    expect_label(203, top, 63, 28, "resume")
                    token = re.fullmatch(r"([0-9]{2})([0-9]{2})paused", actual)
                if not token:
                    raise SystemExit(f"expected measured digits in the timer status, saw {actual}")
                minutes, seconds = map(int, token.groups())
                limit = 3000 if mode.startswith("preset-") and expected_width == 560 else 1500
                if not 0 <= seconds <= 59 or not 1 <= 60*minutes+seconds <= limit:
                    raise SystemExit(f"invalid real timer clock: {minutes:02}:{seconds:02}")
                print(60*minutes+seconds)
            elif mode == "start":
                print(*expect_label(203, top, 63, 28, "start"))
            elif mode == "stop":
                print(*expect_label(274, top, 58, 28, "stop"))
            elif mode == "pause":
                print(*expect_label(132, top, 63, 28, "pause"))
            elif mode == "resume":
                print(*expect_label(203, top, 63, 28, "resume"))
            elif mode == "done":
                print(*expect_label(340, top, 63, 28, "done"))
            else:
                raise SystemExit("unknown timer witness")
finally:
    x.XCloseDisplay(d)
PROBE
}
closed() {
  measured=$(probe "$1" "$2") && [[ "$measured" == 86 || "$measured" == 87 ]]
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
edge_is() {
  local actual
  actual=$(probe "$1" "$2") && [[ "$actual" == "$3" ]]
}
open_menu() {
  wait_for 8 closed "$1" "$2" || return 1
  base=$measured
  key "$1" alt+f && wait_for 8 edge_is "$1" "$2" "$((base+102))"
}
hit_label() {
  local raw
  raw=$(probe "$1" "$2" "$base" "$3") && [[ "$raw" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r target_x target_y <<<"$raw"
}
pause_sample() {
  # A failed ownership check before Python must not leave a prior probe's receipt.
  : >"$scratch/paint.log"
  hit_label "$@"
}
pause_caption() {
  if wait_for 8 pause_sample "$1" 432 pause; then return 0; fi
  local report='root-crop=unknown attribution=unknown' observed
  if owns_wm && at "$1" &&
    observed=$(timeout -k 1s 2s python3 - "$1" "$base" "$scratch/paint.log" 2>/dev/null <<'ROOT_CAPTURE'
import ctypes as c
import sys


def authority(ancestry, watch, snapshot, quiet, crop, rect):
    chain = ancestry()
    if not chain:
        return "unknown", "unknown"
    watch(chain)
    before = snapshot(chain, rect)
    if before is None or not quiet():
        return "unknown", "unknown"
    pixels = crop(chain[0], *before)
    after = snapshot(chain, rect)
    if not quiet():
        return "unknown", "unknown"
    if before != after:
        return "unknown", "changed"
    if pixels is None:
        return "unknown", "stable"
    if all(p == 0x1D7358 for p in pixels):
        return "exact-green", "stable"
    if all(p == 0 for p in pixels):
        return "black", "stable"
    return "other", "stable"


def failed_center(log, base):
    # Keep this narrowly tied to the original, final owned-client rejection.
    # In particular, do not diagnose an OCR, ownership, edge or bottom failure.
    with open(log, encoding="ascii", errors="replace") as record:
        line = record.readline(4096)
    point = (212, base + 46)
    prefix = ("solid-primary paint did not reach the full measured viewport: "
              f"width=432, edge={base + 38}, crop={point[0]},{point[1]},8,8, colors=")
    if base in (86, 87) and line.startswith(prefix):
        return point
    return None


def owned_crop(chain, left, top, rect, translate):
    # Checking only the outer frame or corners could miss a sibling
    # overlapping the middle. Translate identifies the mapped top child.
    root, client = chain[0], chain[-1]
    parents = tuple(zip(chain, chain[1:]))
    for b in range(8):
        for a in range(8):
            for parent, child in parents:
                at = translate(root, parent, left + a, top + b)
                if at is None or at[2] != child:
                    return False
            # An overlapping mapped descendant is not certified by the
            # top-level window's PID. Refuse even if it might be ours.
            if translate(root, client, left + a, top + b) != (rect[0] + a, rect[1] + b, 0):
                return False
    return True


def compare(client, rect):
    x = c.CDLL("libX11.so.6")
    ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
    pw, pi, pu = c.POINTER(wid), c.POINTER(ii), c.POINTER(uu)
    declare = {
        "XOpenDisplay": ([c.c_char_p], ptr),
        "XCloseDisplay": ([ptr], ii),
        "XFree": ([ptr], ii),
        "XGetGeometry": ([ptr, wid, pw, pi, pi, pu, pu, pu, pu], ii),
        "XQueryTree": ([ptr, wid, pw, pw, c.POINTER(pw), pu], ii),
        "XGetInputFocus": ([ptr, pw, pi], ii),
        "XTranslateCoordinates": ([ptr, wid, wid, ii, ii, pi, pi, pw], ii),
        "XSelectInput": ([ptr, wid, c.c_long], ii),
        "XSync": ([ptr, ii], ii),
        "XPending": ([ptr], ii),
        "XSetErrorHandler": ([ptr], ptr),
        "XGetImage": ([ptr, wid, ii, ii, uu, uu, wid, ii], ptr),
        "XGetPixel": ([ptr, ii, ii], wid),
        "XDestroyImage": ([ptr], ii),
    }
    for name, (args, result) in declare.items():
        function = getattr(x, name)
        function.argtypes, function.restype = args, result
    d = x.XOpenDisplay(None)
    if not d:
        return "unknown", "unknown"
    errored = False

    @c.CFUNCTYPE(ii, ptr, ptr)
    def note_error(_display, _event):
        nonlocal errored
        errored = True
        return 0

    saved = x.XSetErrorHandler(c.cast(note_error, ptr))

    def geometry(w):
        root, z1, z2, width, height, border, depth = wid(), ii(), ii(), uu(), uu(), uu(), uu()
        if x.XGetGeometry(d, w, *(c.byref(v) for v in (root, z1, z2, width, height, border, depth))):
            return root.value, width.value, height.value, depth.value
        return (0, 0, 0, 0)

    def ancestry():
        root, width, height, depth = geometry(client)
        if not root or (width, height, depth) != (432, 620, 24):
            return None
        path = [client]
        for _ in range(8):
            seen_root, parent, count = wid(), wid(), uu()
            children = pw()
            try:
                ok = x.XQueryTree(d, path[-1], c.byref(seen_root), c.byref(parent),
                                  c.byref(children), c.byref(count))
                if not ok or seen_root.value != root or not parent.value or parent.value in path:
                    return None
            finally:
                if children:
                    x.XFree(c.cast(children, ptr))
            path.append(parent.value)
            if parent.value == root:
                return tuple(reversed(path))
        return None

    def watch(chain):
        # StructureNotify, SubstructureNotify and FocusChange; none redirects
        # input or interferes with the fixture's sole window manager.
        for w in chain:
            x.XSelectInput(d, w, (1 << 17) | (1 << 19) | (1 << 21))
        x.XSync(d, 0)

    def quiet():
        x.XSync(d, 0)
        return not errored and not x.XPending(d)

    def translate(source, destination, left, top):
        a, b, branch = ii(), ii(), wid()
        if x.XTranslateCoordinates(d, source, destination, left, top,
                                    c.byref(a), c.byref(b), c.byref(branch)):
            return a.value, b.value, branch.value
        return None

    def snapshot(chain, rect):
        focus, revert = wid(), ii()
        if (not x.XGetInputFocus(d, c.byref(focus), c.byref(revert)) or
                focus.value != client or ancestry() != chain):
            return None
        root = chain[0]
        same_root, width, height, depth = geometry(root)
        translated = translate(client, root, *rect)
        if translated is None:
            return None
        left, top, branch = translated
        if branch != chain[1] or same_root != root or depth != 24 or not (
            0 <= left <= width - 8 and 0 <= top <= height - 8
        ):
            return None
        return (left, top) if owned_crop(chain, left, top, rect, translate) else None

    def crop(root, left, top):
        img = x.XGetImage(d, root, left, top, 8, 8, wid(-1), 2)
        if not img:
            return None
        try:
            return [x.XGetPixel(img, a, b) & 0xFFFFFF for b in range(8) for a in range(8)]
        finally:
            x.XDestroyImage(img)

    try:
        return authority(ancestry, watch, snapshot, quiet, crop, rect)
    finally:
        x.XSync(d, 0)
        x.XSetErrorHandler(saved)
        x.XCloseDisplay(d)


def main():
    client, base = map(int, sys.argv[1:3])
    rect = failed_center(sys.argv[3], base)
    result = "unknown", "unknown"
    if rect is not None and 0 < client < 2**32:
        result = compare(client, rect)
    print(f"root-crop={result[0]} attribution={result[1]}")


if __name__ == "__main__":
    main()
ROOT_CAPTURE
    ) && at "$1"; then
    case "$observed" in
      'root-crop=exact-green attribution=stable'|'root-crop=black attribution=stable'|\
      'root-crop=other attribution=stable'|'root-crop=unknown attribution=stable'|\
      'root-crop=unknown attribution=changed') report="$observed" ;;
    esac
  fi
  printf 'Focus post-failure comparator: %s\n' "$report" >&2
  return 1
}
open_timer() {
  local width=${2:-432}
  open_menu "$1" "$width" && wait_for 8 hit_label "$1" "$width" entry &&
    point "$1" "$target_x" "$target_y" && wait_for 8 edge_is "$1" "$width" "$((base+38))"
}
ready() { probe "$1" 432 "$base" ready; }
parked_ready() { probe "$1" 432 "$base" parked-ready; }
clock_below() {
  local got
  got=$(probe "$1" 432 "$base" running) &&
    [[ "$got" =~ ^[0-9]{3,4}$ ]] &&
    (( got < $2 && got >= $2-60 )) || return 1
  clock_seconds=$got
}
clock_close_enough() {
  local got
  got=$(probe "$1" 432 "$base" running) &&
    [[ "$got" =~ ^[0-9]{3,4}$ ]] &&
    (( got <= $2 && got >= $2-30 )) || return 1
  clock_seconds=$got
}
paused_at() {
  local got
  got=$(probe "$1" 432 "$base" paused) &&
    [[ "$got" =~ ^[0-9]{3,4}$ ]] && (( got <= $2 && got >= $2-40 )) || return 1
  paused_seconds=$got
}
paused_is() { [[ "$(probe "$1" 432 "$base" paused)" == "$2" ]]; }
repeat_return() { at "$1" && xdo key --clearmodifiers --repeat 4 --delay 55 Return && at "$1"; }
hold_return() {
  at "$1" || return 1
  if ! xdo keydown Return; then
    xdo keyup Return || true
    return 1
  fi
  sleep 1.15
  xdo keyup Return && at "$1"
}
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='exact compact menu cutoff and unaffected About disclosure'
wait_for 25 find_title 'Primary Ready' || fail 'Missing the exact primary fixture window.'
primary=$found
front "$primary" || fail 'Could not activate our owned primary window.'
for width in 320 431; do
  xdo windowsize "$primary" "$width" 620 && open_menu "$primary" "$width" &&
    wait_for 8 probe "$primary" "$width" "$base" no-entry &&
    wait_for 8 hit_label "$primary" "$width" about-button &&
    point "$primary" "$target_x" "$target_y" &&
    wait_for 8 probe "$primary" "$width" "$base" about-open &&
    key "$primary" Escape && wait_for 8 closed "$primary" "$width" ||
    fail 'A narrow timer entry appeared or the stock About disclosure changed.'
done
requests_are '/primary' || fail 'The exact one-request baseline changed.'

phase='same-process secondary opens offline and is independently ready'
xdo windowsize "$primary" 432 620 && wait_for 8 closed "$primary" 432 &&
  point "$primary" 234 "$((measured+92))" &&
  key "$primary" v && wait_for 8 title "$primary" 'Primary Focus' &&
  hold_return "$primary" && wait_for 8 title "$primary" 'Primary Repeat' &&
  key "$primary" v && wait_for 8 title "$primary" 'Primary Focus' &&
  key "$primary" ctrl+n && wait_for 8 find_title Start ||
  fail 'No trusted autorepeat witness or no normal secondary from the live source.'
secondary=$found
[[ "$primary" != "$secondary" ]] && front "$secondary" &&
  xdo windowsize "$secondary" 432 620 && open_timer "$secondary" &&
  wait_for 8 ready "$secondary" && wait_for 8 hit_label "$secondary" 432 done &&
  point "$secondary" "$target_x" "$target_y" && wait_for 8 closed "$secondary" 432 &&
  title "$secondary" Start && count_windows 2 && requests_are '/primary' ||
  fail 'The same-process secondary did not start with an independent ready timer.'

phase='native keyboard Start, exact 25:00 preset and actual elapsed time'
front "$primary" && open_timer "$primary" && wait_for 8 ready "$primary" &&
  key "$primary" Return && wait_for 12 clock_below "$primary" 1500 ||
  fail 'Native Start focus did not begin a visibly advancing real timer.'
before_deactivation=$clock_seconds
wait_for 8 clock_close_enough "$primary" "$before_deactivation" ||
  fail 'A second observed native clock sample did not stay monotonic.'
before_deactivation=$clock_seconds

phase='active window switch hides the old panel without transferring its timer'
front "$secondary" && title "$secondary" Start && wait_for 8 closed "$secondary" 432 &&
  open_timer "$secondary" && wait_for 8 ready "$secondary" &&
  wait_for 8 hit_label "$secondary" 432 done &&
  point "$secondary" "$target_x" "$target_y" && wait_for 8 closed "$secondary" 432 &&
  front "$primary" && wait_for 8 closed "$primary" 432 &&
  open_timer "$primary" && wait_for 12 clock_below "$primary" "$before_deactivation" ||
  fail 'Deactivation retained the old panel, leaked state, or lost elapsed real time.'
before_resize=$clock_seconds

phase='resize revokes the stale hit and reopening reflects elapsed real time'
xdo windowsize "$primary" 431 620 && wait_for 8 closed "$primary" 431 &&
  open_menu "$primary" 431 && wait_for 8 probe "$primary" 431 "$base" no-entry &&
  point "$primary" 353 "$((base+102-17))" &&
  wait_for 8 probe "$primary" 431 "$base" no-entry &&
  key "$primary" Escape && wait_for 8 closed "$primary" 431 &&
  xdo windowsize "$primary" 432 620 && open_timer "$primary" &&
  wait_for 12 clock_below "$primary" "$before_resize" ||
  fail 'A stale compact coordinate could act, or resized countdown did not continue independently.'

phase='pre-input running clock and owned Pause paint'
clock_close_enough "$primary" "$before_resize" ||
  fail 'The running timer was not verified before Pause input.'
pause_caption "$primary" ||
  fail 'The owned page and Pause caption paint were not verified; no Pause input was sent.'

phase='painted Pause freezes the owned timer and repeated activation is inert'
# The existing reopen focuses Stop. Go back across distinct fixed Resume
# and Pause controls after verifying the painted caption above.
key "$primary" shift+Tab && key "$primary" shift+Tab &&
  repeat_return "$primary" && wait_for 8 paused_at "$primary" "$clock_seconds" &&
  wait_for 8 hit_label "$primary" 432 resume ||
  fail 'Keyboard Pause did not freeze the current timer, or repeated Return was redirected.'
frozen=$paused_seconds
for _ in {1..3}; do
  sleep 0.9
  paused_is "$primary" "$frozen" || fail 'The frozen clock did not survive its retired pulse.'
done
repeat_return "$primary" && paused_is "$primary" "$frozen" ||
  fail 'Repeated activation landed on Resume or Stop.'

phase='a separate owned window stays ready; reopening preserves the paused clock'
front "$secondary" && open_timer "$secondary" && wait_for 8 ready "$secondary" &&
  wait_for 8 hit_label "$secondary" 432 done &&
  point "$secondary" "$target_x" "$target_y" && wait_for 8 closed "$secondary" 432 &&
  front "$primary" && wait_for 8 closed "$primary" 432 && open_timer "$primary" &&
  wait_for 8 paused_is "$primary" "$frozen" && requests_are '/primary' ||
  fail 'Pause was shared with the other window, or lost while the panel was hidden.'

phase='painted Resume continues the same remainder without an automatic opposite action'
wait_for 8 hit_label "$primary" 432 resume &&
  key "$primary" shift+Tab && repeat_return "$primary" &&
  wait_for 12 clock_below "$primary" "$frozen" &&
  wait_for 8 hit_label "$primary" 432 pause && requests_are '/primary' ||
  fail 'Keyboard Resume did not continue the same timer, or repeated Return changed its state.'

phase='pointer Stop resets the timer and a retired repaint never revives it'
wait_for 8 hit_label "$primary" 432 stop && point "$primary" "$target_x" "$target_y" ||
  fail 'Could not physically press Stop in the owned timer panel.'
# The Stop control has a native tooltip. Leave it by moving (not clicking)
# into the inert synthetic page, so hover chrome is not a countdown witness.
park_pointer "$primary" || fail 'Could not move away from the Stop tooltip.'
wait_for 8 parked_ready "$primary" || fail 'Physical Stop did not restore native 25:00 readiness.'
for _ in {1..5}; do
  sleep 0.3
  parked_ready "$primary" || fail 'Lost the stopped Ready witness while a retired wake could run.'
done

phase='physical pointer Start, keyboard Stop, and Done restore Menu focus'
wait_for 8 hit_label "$primary" 432 start && point "$primary" "$target_x" "$target_y" &&
  wait_for 12 clock_below "$primary" 1500 &&
  key "$primary" Return && wait_for 8 ready "$primary" &&
  wait_for 8 hit_label "$primary" 432 done && point "$primary" "$target_x" "$target_y" &&
  wait_for 8 closed "$primary" 432 && key "$primary" space &&
  wait_for 8 hit_label "$primary" 432 entry &&
  key "$primary" Escape && wait_for 8 closed "$primary" 432 &&
  title "$primary" 'Primary Focus' && title "$secondary" Start && requests_are '/primary' ||
  fail 'The reverse input paths or native Menu focus restoration changed the source.'

preset_range() {
  local observed
  observed=$(probe "$1" 560 "$base" "$2") &&
    [[ "$observed" =~ ^[0-9]{3,4}$ ]] &&
    (( observed > $3-30 && observed <= $3 )) || return 1
  preset_seconds=$observed
}

phase='wide one-shot presets paint without changing the old 25-minute start'
xdo windowsize "$primary" 560 620 && open_timer "$primary" 560 &&
  park_pointer "$primary" && wait_for 8 probe "$primary" 560 "$base" ready &&
  wait_for 8 hit_label "$primary" 560 short && wait_for 8 hit_label "$primary" 560 long ||
  fail 'No exact wide Ready row with both visible preset labels.'
# One positive frame per physical step. Transient paint can go blank, so
# don't require the ring to persist in a second frame or send another key.
wait_for 5 probe "$primary" 560 "$base" focused-start && at "$primary" &&
  key "$primary" Tab && wait_for 5 probe "$primary" 560 "$base" focused-done && at "$primary" &&
  key "$primary" Tab && wait_for 5 probe "$primary" 560 "$base" short-focused && at "$primary" ||
  fail 'No visible exclusive Start → Done → 5 min focus in the exact owned 560px Ready row.'

phase='narrowing the focused preset retires it without redirecting Return'
xdo windowsize "$primary" 432 620 && wait_for 8 ready "$primary" &&
  wait_for 8 probe "$primary" 432 "$base" preset-slots-blank &&
  repeat_return "$primary" && wait_for 8 ready "$primary" &&
  key "$primary" Tab && key "$primary" Return && wait_for 8 clock_close_enough "$primary" 1500 &&
  wait_for 8 hit_label "$primary" 432 stop && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 ready "$primary" ||
  fail 'Resize ran a preset or left keyboard focus unable to reach the default Start.'

phase='five-minute break starts by pointer and same-row keys still pause it'
xdo windowsize "$primary" 560 620 && wait_for 8 hit_label "$primary" 560 short &&
  point "$primary" "$target_x" "$target_y" && park_pointer "$primary" &&
  wait_for 8 preset_range "$primary" preset-running 300 &&
  wait_for 8 probe "$primary" 560 "$base" preset-slots-blank &&
  wait_for 8 hit_label "$primary" 560 pause && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 preset_range "$primary" preset-paused 300 ||
  fail 'Five-minute action was not a real pausable countdown in its owning window.'
break_frozen=$preset_seconds

phase='switching windows never transfers a preset and reopen preserves paused remainder'
front "$secondary" && open_timer "$secondary" && wait_for 8 ready "$secondary" &&
  wait_for 8 hit_label "$secondary" 432 done && point "$secondary" "$target_x" "$target_y" &&
  wait_for 8 closed "$secondary" 432 && front "$primary" && open_timer "$primary" 560 &&
  park_pointer "$primary" && wait_for 8 preset_range "$primary" preset-paused 300 &&
  [[ "$preset_seconds" == "$break_frozen" ]] &&
  wait_for 8 hit_label "$primary" 560 stop && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 probe "$primary" 560 "$base" ready ||
  fail 'Preset state was shared, changed while paused, or Stop changed the 25-minute default.'

phase='keyboard 50-minute start and repeated Return never trigger Stop or the short preset'
wait_for 8 hit_label "$primary" 560 long &&
  key "$primary" Tab && key "$primary" Tab && key "$primary" Tab &&
  repeat_return "$primary" && wait_for 8 preset_range "$primary" preset-running 3000 &&
  wait_for 8 probe "$primary" 560 "$base" preset-slots-blank &&
  wait_for 8 hit_label "$primary" 560 stop && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 probe "$primary" 560 "$base" ready &&
  requests_are '/primary' ||
  fail 'Long preset was not an owned 50-minute countdown or did not reset to Ready.'

phase='15-minute preset only appears at its exact three-button threshold'
xdo windowsize "$primary" 631 620 && park_pointer "$primary" &&
  wait_for 8 probe "$primary" 631 "$base" ready &&
  wait_for 8 hit_label "$primary" 631 short && wait_for 8 hit_label "$primary" 631 long &&
  wait_for 8 probe "$primary" 631 "$base" medium-slot-blank &&
  xdo windowsize "$primary" 632 620 && park_pointer "$primary" &&
  wait_for 8 hit_label "$primary" 632 short && wait_for 8 hit_label "$primary" 632 medium &&
  wait_for 8 hit_label "$primary" 632 long ||
  fail 'Expected 5/50 at 631px and exact 5/15/50 at 632px.'

focus_medium() {
  wait_for 5 probe "$1" 632 "$base" focused-start &&
    key "$1" Tab && wait_for 5 probe "$1" 632 "$base" focused-done &&
    key "$1" Tab && wait_for 5 probe "$1" 632 "$base" short-focused &&
    key "$1" Tab && wait_for 5 probe "$1" 632 "$base" medium-focused
}
focus_medium "$primary" || fail 'Did not see the owned keyboard path to 15 min.'
phase='shrinking with 15 min focused must not reroute an already targeted Return'
xdo windowsize "$primary" 631 620 && wait_for 8 probe "$primary" 631 "$base" ready &&
  wait_for 8 probe "$primary" 631 "$base" medium-slot-blank &&
  hold_return "$primary" && wait_for 8 probe "$primary" 631 "$base" ready &&
  key "$primary" Tab && xdo windowsize "$primary" 632 620 && park_pointer "$primary" &&
  focus_medium "$primary" ||
  fail 'Retiring only 15 min activated another command or stranded keyboard focus.'

medium_clock() {
  local value
  value=$(probe "$1" 632 "$base" "$2") &&
    [[ "$value" =~ ^[0-9]{3}$ ]] && (( value <= 900 && value > 870 )) || return 1
  observed_medium=$value
}
phase='holding Return on 15 min starts exactly one owned countdown'
hold_return "$primary" && wait_for 8 medium_clock "$primary" running &&
  wait_for 8 probe "$primary" 632 "$base" preset-slots-blank &&
  wait_for 8 hit_label "$primary" 632 pause && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 medium_clock "$primary" paused ||
  fail 'The deliberate 15-minute action did not start and pause a real 900-second countdown.'
medium_frozen=$observed_medium
phase='15-minute state stays in the original window and Stop preserves default readiness'
front "$secondary" && open_timer "$secondary" && wait_for 8 ready "$secondary" &&
  front "$primary" && open_timer "$primary" 632 && park_pointer "$primary" &&
  wait_for 8 medium_clock "$primary" paused && [[ "$observed_medium" == "$medium_frozen" ]] &&
  wait_for 8 hit_label "$primary" 632 stop && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 probe "$primary" 632 "$base" ready &&
  wait_for 8 hit_label "$primary" 632 short && wait_for 8 hit_label "$primary" 632 medium &&
  wait_for 8 hit_label "$primary" 632 long && requests_are '/primary' ||
  fail '15-minute state transferred windows, unexpectedly ticked, or replaced 25-minute readiness.'

phase='a paused short break exposes a separate wide Restart action'
xdo windowsize "$primary" 560 620 && wait_for 8 hit_label "$primary" 560 short &&
  point "$primary" "$target_x" "$target_y" && park_pointer "$primary" &&
  wait_for 16 preset_range "$primary" preset-running 291 &&
  wait_for 8 probe "$primary" 560 "$base" preset-slots-blank &&
  wait_for 8 hit_label "$primary" 560 pause && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 preset_range "$primary" preset-paused 291 &&
  wait_for 8 hit_label "$primary" 560 restart && requests_are '/primary' ||
  fail 'Did not verify an elapsed five-minute countdown and its exact paused Restart control.'
restart_frozen=$preset_seconds

focus_restart() {
  # A fresh presentation of a paused timer focuses Stop. Tab through
  # Done to Restart, then prove the exclusive native paint before input.
  wait_for 8 hit_label "$1" 560 done && point "$1" "$target_x" "$target_y" &&
    wait_for 8 closed "$1" 560 && open_timer "$1" 560 && park_pointer "$1" &&
    key "$1" Tab && key "$1" Tab && wait_for 8 probe "$1" 560 "$base" restart-focused
}
focus_restart "$primary" || fail 'Did not see the owned keyboard path to Restart.'

phase='narrowing retires Restart without retargeting held Return'
xdo windowsize "$primary" 559 620 &&
  wait_for 8 probe "$primary" 559 "$base" preset-slots-blank &&
  [[ "$(probe "$primary" 559 "$base" paused)" == "$restart_frozen" ]] &&
  hold_return "$primary" &&
  [[ "$(probe "$primary" 559 "$base" paused)" == "$restart_frozen" ]] &&
  xdo windowsize "$primary" 560 620 && wait_for 8 hit_label "$primary" 560 restart &&
  focus_restart "$primary" ||
  fail 'A retired Restart escaped its width or redirected input to another action.'

phase='deliberate Restart restores five minutes and never acts again while running'
hold_return "$primary" && wait_for 8 preset_range "$primary" preset-running 300 &&
  (( preset_seconds >= 295 && preset_seconds > restart_frozen )) &&
  wait_for 8 probe "$primary" 560 "$base" preset-slots-blank ||
  fail 'Restart did not restore the selected five-minute period exactly once.'
restarted_clock=$preset_seconds
hold_return "$primary" &&
  wait_for 12 preset_range "$primary" preset-running "$((restarted_clock - 1))" &&
  later_restart_clock=$preset_seconds &&
  (( later_restart_clock < restarted_clock )) ||
  fail 'A second held Return reset, stopped or paused the running timer.'

phase='Restart remains local; Stop still returns to the original default'
front "$secondary" && open_timer "$secondary" && wait_for 8 ready "$secondary" &&
  front "$primary" && open_timer "$primary" 560 && park_pointer "$primary" &&
  wait_for 8 preset_range "$primary" preset-running "$later_restart_clock" &&
  wait_for 8 hit_label "$primary" 560 stop && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 probe "$primary" 560 "$base" ready &&
  title "$primary" 'Primary Focus' && title "$secondary" Start && requests_are '/primary' ||
  fail 'Restart transferred or froze state, changed default readiness, or fetched from the fixture.'

phase='rounds appear only at the exact compact fit and start once by held keyboard input'
xdo windowsize "$primary" 715 620 && park_pointer "$primary" &&
  wait_for 8 probe "$primary" 715 "$base" rounds-blank &&
  xdo windowsize "$primary" 716 620 && park_pointer "$primary" &&
  wait_for 8 probe "$primary" 716 "$base" focused-start ||
  fail 'The compact 715/716px round-control fit or old Ready focus changed.'
for _ in {1..5}; do key "$primary" Tab || fail 'Lost the exact ordinary timer owner.'; done
wait_for 8 probe "$primary" 716 "$base" rounds-focused &&
  hold_return "$primary" && wait_for 8 probe "$primary" 716 "$base" round-focus-clock ||
  fail 'The positively focused Rounds control did not start exactly one real 25-minute phase.'

phase='early focus end stays behind a separate positively painted break action'
wait_for 8 hit_label "$primary" 716 round-end && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 hit_label "$primary" 716 round-break-ready ||
  fail 'Explicit End early did not stop the focus phase and show a distinct break action.'
sleep 1.2
wait_for 8 hit_label "$primary" 716 round-break-ready &&
  point "$primary" "$target_x" "$target_y" && park_pointer "$primary" &&
  wait_for 8 probe "$primary" 716 "$base" round-break-clock ||
  fail 'Break started on its own, or its deliberate native control did not start five minutes.'

phase='early break end requires a separate next focus action'
wait_for 8 hit_label "$primary" 716 round-end && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 hit_label "$primary" 716 round-next-ready &&
  point "$primary" "$target_x" "$target_y" && park_pointer "$primary" &&
  wait_for 8 probe "$primary" 716 "$base" round-focus-clock ||
  fail 'The second deliberate boundary did not expose and start the next focus phase.'

phase='rounds belong to one ordinary window and Stop restores one-shot readiness'
front "$secondary" && open_timer "$secondary" && wait_for 8 ready "$secondary" &&
  front "$primary" && open_timer "$primary" 716 && park_pointer "$primary" &&
  wait_for 8 probe "$primary" 716 "$base" round-focus-clock &&
  wait_for 8 hit_label "$primary" 716 stop && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 probe "$primary" 716 "$base" ready &&
  title "$primary" 'Primary Focus' && title "$secondary" Start && requests_are '/primary' ||
  fail 'Rounds transferred owner, restarted on reopen, or changed the ordinary timer/ledger.'

phase='short rounds need the exact 828px slot and independently painted keyboard focus'
wait_for 8 hit_label "$primary" 716 done && point "$primary" "$target_x" "$target_y" &&
  open_timer "$primary" 716 &&
  xdo windowsize "$primary" 827 620 && park_pointer "$primary" ||
  fail 'Could not establish the existing Ready timer before widening.'
base=83
wait_for 8 probe "$primary" 827 "$base" short-rounds-blank &&
  xdo windowsize "$primary" 828 620 && park_pointer "$primary" &&
  wait_for 8 probe "$primary" 828 "$base" focused-start ||
  fail 'Short rounds occupied the lower slot or changed the standard Ready focus.'
for _ in {1..6}; do key "$primary" Tab || fail 'Lost the exact ordinary timer owner.'; done
wait_for 8 probe "$primary" 828 "$base" short-rounds-focused &&
  hold_return "$primary" && wait_for 8 probe "$primary" 828 "$base" round-short-focus-clock &&
  title "$primary" 'Primary Focus' && requests_are '/primary' ||
  fail 'The focused short cadence did not start exactly one 15-minute period.'

phase='short cadence stays with its window when the second owner is active and the first narrows'
front "$secondary" && open_timer "$secondary" && wait_for 8 ready "$secondary" &&
  front "$primary" && xdo windowsize "$primary" 716 620 &&
  open_timer "$primary" 716 && park_pointer "$primary" &&
  wait_for 8 probe "$primary" 716 "$base" round-short-focus-clock &&
  title "$primary" 'Primary Focus' && title "$secondary" Start && requests_are '/primary' ||
  fail 'Short rounds transferred to the peer, stopped, reset on narrowing, or fetched.'

phase='short cadence still requires a separate five-minute break and next 15-minute focus'
wait_for 8 hit_label "$primary" 716 round-end && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 hit_label "$primary" 716 round-break-ready &&
  point "$primary" "$target_x" "$target_y" && park_pointer "$primary" &&
  wait_for 8 probe "$primary" 716 "$base" round-break-clock &&
  wait_for 8 hit_label "$primary" 716 round-end && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 hit_label "$primary" 716 round-next-ready &&
  point "$primary" "$target_x" "$target_y" && park_pointer "$primary" &&
  wait_for 8 probe "$primary" 716 "$base" round-short-focus-clock &&
  wait_for 8 hit_label "$primary" 716 stop && point "$primary" "$target_x" "$target_y" &&
  park_pointer "$primary" && wait_for 8 probe "$primary" 716 "$base" ready &&
  title "$primary" 'Primary Focus' && title "$secondary" Start && requests_are '/primary' ||
  fail 'Short rounds changed cadence, auto-advanced, or altered the exact owner/ledger.'

click_custom() {
  local raw
  raw=$(probe "$1" 960 "$base" "$2" "${@:3}") &&
    [[ "$raw" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r target_x target_y <<<"$raw"
  point "$1" "$target_x" "$target_y"
}
custom_clock() {
  local value
  value=$(probe "$1" 960 "$base" "$2") && [[ "$value" =~ ^[0-9]{3,4}$ ]] &&
    (( value >= $3 && value <= $4 )) || return 1
  custom_seconds=$value
}

phase='custom timer starts with a draft only and is absent on the exact 959px cutoff'
xdo windowsize "$primary" 959 620 && park_pointer "$primary" || fail 'Could not reach the cutoff.'
base=83
wait_for 8 probe "$primary" 959 "$base" custom-hidden &&
  xdo windowsize "$primary" 960 620 &&
  wait_for 8 click_custom "$primary" custom-entry &&
  wait_for 8 probe "$primary" 960 "$base" custom-draft 25 &&
  wait_for 8 click_custom "$primary" custom-more &&
  wait_for 8 probe "$primary" 960 "$base" custom-draft 30 &&
  wait_for 8 click_custom "$primary" custom-less &&
  wait_for 8 probe "$primary" 960 "$base" custom-draft 25 &&
  wait_for 8 click_custom "$primary" custom-cancel &&
  wait_for 8 probe "$primary" 960 "$base" ready && requests_are '/primary' ||
  fail 'The custom duration did not remain an exact unsaved draft and cancel cleanly.'

phase='deactivation setup: exact 30-minute draft in the owned 960px primary'
wait_for 8 click_custom "$primary" custom-entry &&
  wait_for 8 click_custom "$primary" custom-more &&
  wait_for 8 probe "$primary" 960 "$base" custom-draft 30 &&
  title "$primary" 'Primary Focus' && requests_are '/primary' ||
  fail 'The primary custom draft was not positively witnessed before switching owners.'

phase='deactivation: the independent owned secondary takes foreground'
front "$secondary" && ! at "$primary" && title "$secondary" Start ||
  fail 'Could not establish the independent foreground and keyboard owner.'

phase='deactivation: open the independent secondary through its stock 432px timer entry'
open_timer "$secondary" ||
  fail 'The secondary did not reopen its original compact timer from the native Menu.'

phase='deactivation: the secondary remains exact 25-minute Ready'
wait_for 8 ready "$secondary" && title "$secondary" Start && requests_are '/primary' ||
  fail 'The independent timer, exact page or one-request ledger changed.'

phase='deactivation: the original primary retakes foreground without a resize'
front "$primary" && ! at "$secondary" && title "$primary" 'Primary Focus' ||
  fail 'Could not restore the exact original owned primary.'

phase='deactivation: positively prove the primary timer closed at the exact 960px Concept edge'
# closed() is the stock classic-width 86/87 witness. At 960px the exact
# Concept page edge is 83 (a visible timer would instead place it at 121).
wait_for 8 edge_is "$primary" 960 83 ||
  fail "The 960px primary timer did not close on deactivation (edge: $(probe "$primary" 960 || true))."

phase='deactivation: use the stock 716px timer entry after proving the wide panel closed'
xdo windowsize "$primary" 716 620 && open_timer "$primary" 716 ||
  fail 'Could not reopen the original primary with its exact stock native Menu entry.'

phase='deactivation: the new 960px draft starts from 25, not the retired 30'
xdo windowsize "$primary" 960 620 || fail 'Could not restore the approved custom width.'
base=83
wait_for 8 click_custom "$primary" custom-entry &&
  wait_for 8 probe "$primary" 960 "$base" custom-draft 25 ||
  fail 'A new draft inherited the canceled 30-minute choice.'

phase='deactivation: cancel leaves both exact pages and the one-request ledger unchanged'
wait_for 8 click_custom "$primary" custom-cancel &&
  wait_for 8 probe "$primary" 960 "$base" ready &&
  title "$primary" 'Primary Focus' && title "$secondary" Start && requests_are '/primary' ||
  fail 'Cancel after returning to the primary changed the timer, either page, or network.'

hold_custom_key() {
  at "$1" && [[ "$2" == Return || "$2" == space ]] || return 1
  if ! xdo keydown "$2"; then
    xdo keyup "$2" || true
    return 1
  fi
  sleep 1.15
  xdo keyup "$2" && at "$1"
}

phase='physical keyboard opens Custom and keeps Enter/Space confined to the focused role'
wait_for 8 hit_label "$primary" 960 done && point "$primary" "$target_x" "$target_y" &&
  wait_for 8 edge_is "$primary" 960 83 &&
  xdo windowsize "$primary" 716 620 && open_timer "$primary" 716 &&
  xdo windowsize "$primary" 960 620 && park_pointer "$primary" ||
  fail 'Could not restore the exact stock opening focus before the keyboard flow.'
base=83
wait_for 8 hit_label "$primary" 960 custom-entry &&
  wait_for 8 probe "$primary" 960 "$base" custom-focus-ready ||
  fail 'The owned original Start was not focused with the new entry mounted.'
for _ in {1..7}; do key "$primary" Tab || fail 'Lost the owned native keyboard route.'; done
wait_for 8 probe "$primary" 960 "$base" custom-focus-entry &&
  hold_custom_key "$primary" Return &&
  wait_for 8 probe "$primary" 960 "$base" custom-draft 25 &&
  key "$primary" Tab && wait_for 8 probe "$primary" 960 "$base" custom-focus-action done &&
  key "$primary" Tab && wait_for 8 probe "$primary" 960 "$base" custom-focus-action less &&
  key "$primary" Tab && wait_for 8 probe "$primary" 960 "$base" custom-focus-action more &&
  hold_custom_key "$primary" Return &&
  wait_for 8 probe "$primary" 960 "$base" custom-focus-action more &&
  adjusted=$(probe "$primary" 960 "$base" custom-value) &&
  [[ "$adjusted" =~ ^[0-9]{2}$ ]] && (( adjusted >= 30 && adjusted <= 90 )) &&
  key "$primary" shift+Tab && wait_for 8 probe "$primary" 960 "$base" custom-focus-action less &&
  hold_custom_key "$primary" space &&
  wait_for 8 probe "$primary" 960 "$base" custom-focus-action less &&
  key "$primary" Tab && wait_for 8 probe "$primary" 960 "$base" custom-focus-action more &&
  key "$primary" Tab && wait_for 8 probe "$primary" 960 "$base" custom-focus-action start &&
  key "$primary" Tab && wait_for 8 probe "$primary" 960 "$base" custom-focus-action cancel &&
  key "$primary" shift+Tab && wait_for 8 probe "$primary" 960 "$base" custom-focus-action start &&
  chosen=$(probe "$primary" 960 "$base" custom-value) &&
  [[ "$chosen" =~ ^[0-9]{1,2}$ ]] && (( chosen >= 5 && chosen <= 90 )) ||
  fail 'Held keyboard input left its exact role or focus restarted.'
key "$primary" Return &&
  wait_for 8 custom_clock "$primary" custom-running "$((chosen*60-12))" "$((chosen*60))" &&
  wait_for 8 hit_label "$primary" 960 stop && point "$primary" "$target_x" "$target_y" &&
  wait_for 8 probe "$primary" 960 "$base" ready &&
  title "$primary" 'Primary Focus' && title "$secondary" Start && requests_are '/primary' ||
  fail 'Only the separately focused native Start should run exactly the displayed duration.'

phase='held custom Start is stale across 959/960 and cannot run a preset on release'
wait_for 8 click_custom "$primary" custom-entry &&
  wait_for 8 click_custom "$primary" custom-more &&
  wait_for 8 click_custom "$primary" custom-more &&
  raw=$(probe "$primary" 960 "$base" custom-start 35) &&
  [[ "$raw" =~ ^[0-9]+\ [0-9]+$ ]] &&
  read -r held_x held_y <<<"$raw" &&
  at "$primary" && xdo mousemove --window "$primary" "$held_x" "$held_y" &&
  probe "$primary" 960 "$base" custom-pointer "$held_x" "$held_y" 0 &&
  xdo mousedown 1 &&
  probe "$primary" 960 "$base" custom-pointer "$held_x" "$held_y" 256 &&
  xdo windowsize "$primary" 959 620 &&
  wait_for 8 probe "$primary" 959 "$base" custom-hidden &&
  probe "$primary" 959 "$base" custom-pointer "$held_x" "$held_y" 256 &&
  xdo windowsize "$primary" 960 620 &&
  wait_for 8 hit_label "$primary" 960 custom-entry &&
  probe "$primary" 960 "$base" custom-pointer "$held_x" "$held_y" 256 &&
  xdo mouseup 1 &&
  probe "$primary" 960 "$base" custom-pointer "$held_x" "$held_y" 0 &&
  wait_for 8 probe "$primary" 960 "$base" ready && requests_are '/primary' ||
  fail 'The retired Start changed either the exact custom draft state or the ordinary countdown.'

phase='one deliberate Start uses the exact non-preset duration and freezes on Pause'
wait_for 8 click_custom "$primary" custom-entry &&
  wait_for 8 probe "$primary" 960 "$base" custom-draft 25 &&
  wait_for 8 click_custom "$primary" custom-more &&
  wait_for 8 click_custom "$primary" custom-more &&
  wait_for 8 click_custom "$primary" custom-start 35 &&
  wait_for 8 custom_clock "$primary" custom-running 2080 2100 &&
  before_pause=$custom_seconds &&
  wait_for 8 custom_clock "$primary" custom-running 2070 "$((before_pause-1))" &&
  wait_for 8 hit_label "$primary" 960 pause && point "$primary" "$target_x" "$target_y" &&
  wait_for 8 custom_clock "$primary" custom-paused 2065 "$before_pause" &&
  frozen=$custom_seconds && title "$primary" 'Primary Focus' && requests_are '/primary' ||
  fail 'The deliberate custom Start did not produce one exact 35-minute, pausable countdown.'

phase='the second window is unchanged; reopening still owns the exact paused custom duration'
front "$secondary" && open_timer "$secondary" && wait_for 8 ready "$secondary" &&
  front "$primary" && xdo windowsize "$primary" 716 620 &&
  open_timer "$primary" 716 && xdo windowsize "$primary" 960 620 ||
  fail 'Could not re-open the exact paused primary after checking the independent owner.'
base=83
wait_for 8 custom_clock "$primary" custom-paused "$frozen" "$frozen" &&
  wait_for 8 hit_label "$primary" 960 restart && point "$primary" "$target_x" "$target_y" &&
  wait_for 8 custom_clock "$primary" custom-running "$((frozen+1))" 2100 &&
  wait_for 8 hit_label "$primary" 960 stop && point "$primary" "$target_x" "$target_y" &&
  wait_for 8 probe "$primary" 960 "$base" ready &&
  title "$primary" 'Primary Focus' && title "$secondary" Start && requests_are '/primary' ||
  fail 'Custom restart/reset lost the selected period, original default or exact window scope.'

phase='close the two exact ordinary windows normally'
front "$secondary" && key "$secondary" alt+F4 && wait_for 8 gone "$secondary" &&
  front "$primary" && key "$primary" alt+F4 && wait_for 12 browser_gone ||
  fail 'The exact ordinary clients did not close normally.'
wait "$browser"
browser=''
requests_are '/primary' || fail 'A timer action changed the one-request ledger.'
echo 'Native Focus timer preserved compact behavior and verified all three wide one-shot presets, calibrated held Enter, resize/focus, window isolation, and the unchanged one-request ledger.'
echo 'Paused wide Restart restored the original short-break period, did not repeat or leak, and preserved the 25-minute default.'
echo 'Window-local 25/5 rounds: exact compact fit, held-key opt-in, deliberate early boundaries, two native phase switches, separate window, Stop, and unchanged requests; natural expiry is not tested here.'
echo 'Custom timer: non-preset 35-minute draft, explicit start, stale held resize refusal, exact restart and no requests.'
echo 'Window-local 15/5 rounds: exact wide fit, owned keyboard focus, unaffected second window, deliberate break and next focus, Stop and unchanged requests.'
