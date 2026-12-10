#!/usr/bin/env bash
# Native open-tab suggestion preference acceptance under an authenticated private Xvfb.
set -euo pipefail
umask 077
phase='owned fixture startup'
fail() { printf 'Tab suggestions (%s): %s\n' "$phase" "$*" >&2; exit 1; }
(( $# == 2 )) || fail 'Pass the ordinary Symul executable and exact pinned libcef.so.'
[[ $UID != 0 && "$UID" == "$EUID" && $(id -g) == "$(id -rg)" ]] ||
  fail 'Run with the ordinary unprivileged user.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.0)?$ && -f ${XAUTHORITY:-} ]] ||
  fail 'An authenticated dedicated Xvfb display is required.'
for name in python3 openbox xdotool timeout realpath mktemp tesseract; do
  command -v "$name" >/dev/null || fail 'A declared fixture dependency is unavailable.'
done
binary=$(realpath -e -- "$1") && lib=$(realpath -e -- "$2") &&
  [[ $binary == /*/symul && -x $binary && $lib == /*/libcef.so && -f $lib ]] ||
  fail 'Expected the ordinary build and exact CEF runtime path.'
runtime=${lib%/*}
[[ -f $runtime/resources.pak && -d $runtime/locales ]] || fail 'Incomplete pinned CEF resources.'
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
[[ -r $here/linux-offline-x11-ready.py ]] || fail 'The native readiness helper is unavailable.'

python3 -I -B - <<'DISPLAY_CHECK' || fail 'Could not verify the exact private Xvfb owner.'
import os
from pathlib import Path

def process(pid):
    path = Path("/proc") / str(pid)
    assert path.stat().st_uid == os.geteuid()
    return path

def argv(pid):
    raw = (process(pid) / "cmdline").read_bytes()
    assert 0 < len(raw) <= 8192 and raw.endswith(b"\0")
    return raw[:-1].split(b"\0")

def parent(pid):
    return int((process(pid) / "stat").read_text().rsplit(")", 1)[1].split()[1])

display = os.environ["DISPLAY"].split(".")[0].encode("ascii")
auth = Path(os.environ["XAUTHORITY"]).resolve(strict=True)
assert auth.is_file() and auth.stat().st_uid == os.geteuid()
pid = os.getppid()
for _ in range(5):
    if pid <= 1:
        break
    if any(Path(os.fsdecode(a)).name == "xvfb-run" for a in argv(pid)[:2]):
        matches = []
        found = (process(pid) / "task" / str(pid) / "children").read_text().split()
        assert len(found) <= 16
        for child in found:
            try:
                args = argv(int(child))
            except FileNotFoundError:
                continue
            flags = tuple(zip(args, args[1:]))
            if (Path(os.fsdecode(args[0])).name == "Xvfb" and display in args
                    and b"-listen" not in args and (b"-nolisten", b"tcp") in flags
                    and [Path(os.fsdecode(b)).resolve(strict=True) for a, b in flags
                         if a == b"-auth"] == [auth]):
                matches.append(child)
        assert len(matches) == 1
        break
    pid = parent(pid)
else:
    raise SystemExit("missing bounded private Xvfb ancestry")
if pid <= 1:
    raise SystemExit("not in the isolated fixture process tree")
DISPLAY_CHECK

scratch=$(mktemp -d /tmp/symul-tab-suggestions-XXXXXXXX)
browser='' server='' wm='' held_window=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  # Release fixture-only input, never point into another display or session.
  if [[ -n "$held_window" ]]; then xdo mouseup 1 2>/dev/null || true; fi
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
  if (( rc )); then
    printf 'Tab suggestions failed at %s.\n' "$phase" >&2
    [[ ! -f "$scratch/paint-class.log" ]] || cat -- "$scratch/paint-class.log" >&2
    [[ ! -f "$scratch/requests" ]] || wc -l <"$scratch/requests" >&2
  fi
  rm -rf -- "$scratch"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
# Do not emit profile arguments, routes, complete pixels or actual data bytes.
timeout -k 2s 240s env -u LD_LIBRARY_PATH -u LD_PRELOAD python3 -I -B \
  "$here/linux-offline-x11-ready.py" start "$scratch/wm.ready" "$(type -P openbox)" \
  >"$scratch/wm.log" 2>&1 &
wm=$!
wait_for() {
  local end=$((SECONDS + $1)); shift
  while (( SECONDS < end )); do
    "$@" && return 0
    sleep 0.15
  done
  return 1
}
owns_wm() {
  local pid
  [[ -s "$scratch/wm.ready" ]] && kill -0 "$wm" 2>/dev/null || return 1
  read -r pid <"$scratch/wm.ready"
  [[ $pid =~ ^[1-9][0-9]{0,9}$ ]] &&
    timeout -k 1s 3s env -u LD_LIBRARY_PATH -u LD_PRELOAD python3 -I -B \
      "$here/linux-offline-x11-ready.py" verify "$pid" >"$scratch/wm-verify.log" 2>&1
}
wait_for 20 owns_wm || fail 'Missing the exact private window manager.'

xdo() { timeout -k 1s 3s xdotool "$@"; }
owned() { [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser" ]]; }
at() { owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus -f) == "$1" ]]; }
front() { owns_wm && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
key() {
  local window=$1
  shift
  at "$window" && xdo key --clearmodifiers "$@"
}
point() {
  local window=$1
  at "$window" && xdo mousemove --window "$window" "$2" "$3" && at "$window" &&
    xdo click 1 && xdo mousemove --window "$window" 48 520 && at "$window"
}
title() { owned "$1" && [[ $(xdo getwindowname "$1") == "Symul | $2" ]]; }
find_title() {
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" || true)
  [[ ${#hits[@]} == 1 && ${hits[0]} =~ ^[1-9][0-9]*$ ]] && owned "${hits[0]}" || return 1
  found=${hits[0]}
}
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }
owners_are() {
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name '^Symul \|' || true)
  [[ ${#hits[@]} == 2 ]] &&
    [[ ( ${hits[0]} == "$primary" && ${hits[1]} == "$secondary" ) ||
       ( ${hits[1]} == "$primary" && ${hits[0]} == "$secondary" ) ]] &&
    owned "$primary" && owned "$secondary"
}

python3 -I -B - "$scratch" >"$scratch/server.log" 2>&1 <<'SERVER' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock
import sys

root = Path(sys.argv[1])
log = root / "requests"
log.touch(exist_ok=False)
lock = Lock()
routes = {"/alpha": "Alpha Page", "/beta": "Beta Page", "/ordinary": "Ordinary Page",
          "/side-alpha": "Side Alpha", "/side-beta": "Side Beta"}

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        valid_host = self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        title = routes.get(self.path) if valid_host else None
        with lock, log.open("a", encoding="ascii") as out:
            print(self.path if title else "unexpected", file=out)
        body = f"""<!doctype html><meta charset=utf-8><title>{title or 'Unexpected'}</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<meta http-equiv=Content-Security-Policy content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:">
<style>html,body {{margin:0;width:100%;height:100%;background:#1d7358}}</style>
<body tabindex="0"><script>
document.addEventListener("keydown", event => {{
    if (event.isTrusted && event.key === "k" && document.title === "Beta Page")
        document.title = "Beta Focus";
    if (event.isTrusted && event.key === "j" && document.title === "Alpha Page")
        document.title = "Archive Ordinary Page";
}});
</script></body>""".encode("ascii")
        self.send_response(200 if title else 409)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    stage = root / "port.wait"
    stage.write_text(str(server.server_port), encoding="ascii")
    stage.replace(root / "port")
    server.serve_forever()
SERVER
server=$!
wait_for 8 test -s "$scratch/port" || fail 'Missing the private synthetic server.'
port=$(cat -- "$scratch/port")
[[ $port =~ ^[1-9][0-9]{0,4}$ ]] && (( 10#$port <= 65535 )) || fail 'Invalid loopback port.'
root="http://127.0.0.1:$port"
private="$scratch/browser"
mkdir -m 700 -- "$private" "$private/home" "$private/tmp" "$private/cache" "$private/config" \
  "$private/data" "$private/state" "$private/run"
env -i PATH=/usr/bin:/bin HOME="$private/home" TMPDIR="$private/tmp" \
  XDG_CACHE_HOME="$private/cache" XDG_CONFIG_HOME="$private/config" \
  XDG_DATA_HOME="$private/data" XDG_STATE_HOME="$private/state" \
  XDG_RUNTIME_DIR="$private/run" DISPLAY="$DISPLAY" XAUTHORITY="$XAUTHORITY" \
  LC_ALL=C.UTF-8 SYMUL_CHROME_THEME=light SYMUL_CEF_RESOURCES="$runtime" \
  LD_LIBRARY_PATH="$runtime" LD_PRELOAD="$lib" "$binary" \
  >"$scratch/browser.log" 2>&1 &
browser=$!


probe() {
  at "$1" || return 1
  timeout -k 1s 6s python3 - "$@" 2>"$scratch/paint-class.log" <<'PROBE'
import ctypes as c
import re
import subprocess
import sys

xid, expected_width = map(int, sys.argv[1:3])
if expected_width not in (320, 615, 616) or not 0 < xid < 2**32:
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
x.XQueryPointer.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(wid)] + [c.POINTER(ii)]*4 + [c.POINTER(uu)]
x.XQueryPointer.restype = ii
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

def dark_glyph(pixel):
    red, green, blue = (pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255
    return max(red, green, blue) <= 132 and max(red, green, blue) - min(red, green, blue) <= 52

def focus_contour(rows, glyph_box):
    x0, y0, x1, y1 = glyph_box
    width = len(rows[0])

    def horizontal(first, last):
        for y in range(first, last):
            row = rows[y]
            left = 0
            for right in range(1, width + 1):
                if right < width and row[right] == row[left]:
                    continue
                color = row[left]
                red, green, blue = (color >> 16) & 255, (color >> 8) & 255, color & 255
                if (max(red, green, blue) - min(red, green, blue) >= 38
                        and left <= min(16, x0-2) and right >= max(width-16, x1+2)):
                    yield (y, left, right, color)
                left = right

    matches = set()
    for top, left, right, color in horizontal(0, y0-1):
        for bottom, bl, br, bcolor in horizontal(y1+1, len(rows)):
            if color != bcolor or not 20 <= bottom-top <= 35:
                continue
            if abs(left-bl) > 3 or abs(right-br) > 3:
                continue
            middle = range(max(y0, top+3), min(y1, bottom-2))
            if len(middle) < 5:
                continue
            sides = []
            for start, stop in ((0, min(x0-1, left+3)), (max(x1+1, right-3), width)):
                hits = [x for x in range(start, stop) if
                        sum(rows[y][x] == color for y in middle) >= len(middle)-1]
                if hits:
                    sides.append(hits)
            if len(sides) == 2:
                matches.add((color, min(sides[0]), max(sides[1])))
    return len(matches) == 1

def word_box(rows, left, top, label, *, menu_text=False, outline=None):
    width, height, scale = len(rows[0]), len(rows), 4
    if menu_text:
        # The native button caption is dark and near-neutral. Keep it separate
        # from the independently visible colored focus contour.
        ink = [(x, y) for y, row in enumerate(rows) for x, pixel in enumerate(row)
               if dark_glyph(pixel)]
        if len(ink) < 12:
            raise SystemExit(f"no native caption ink in {mode}")
        ix0, iy0 = min(x for x, _ in ink), min(y for _, y in ink)
        ix1, iy1 = max(x for x, _ in ink)+1, max(y for _, y in ink)+1
        if not (2 <= ix0 < ix1 <= width-2 and 1 <= iy0 < iy1 <= height-1):
            raise SystemExit(f"native glyphs touch the {mode} crop edge")
        if outline is not None and not focus_contour(outline, (ix0, iy0+3, ix1, iy1+3)):
            raise SystemExit(f"no unique enclosing focus contour for {mode}")
        def caption_pixel(x, y, pixel):
            red, green, blue = (pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255
            if (ix0-1 <= x <= ix1 and iy0-1 <= y <= iy1
                    and max(red, green, blue) - min(red, green, blue) <= 52):
                return pixel
            return 0xFFFFFF

        # Preserve text antialiasing within the observed glyph envelope.
        rows = [[caption_pixel(x, y, pixel) for x, pixel in enumerate(row)]
                for y, row in enumerate(rows)]
    data = b"".join(
        bytes(v for p in row for v in (((p >> 16)&255, (p >> 8)&255, p&255)*scale))*scale
        for row in rows
    )
    data = f"P6\n{width*scale} {height*scale}\n255\n".encode("ascii") + data
    response = subprocess.run(["tesseract", "stdin", "stdout", "--psm", "7", "tsv"],
                              input=data, capture_output=True, timeout=2, check=True)
    words = [f for line in response.stdout.decode().splitlines()
             if len(f := line.split("\t")) == 12 and f[0] == "5"]
    text = "".join(re.sub(r"[^a-z0-9]", "", f[11].casefold()) for f in words)
    if text != label or not words:
        raise SystemExit(f"expected synthetic label {label!r}, saw {text!r}")
    boxes = [tuple(int(f[i]) for i in (6, 7, 8, 9)) for f in words]
    lx, ty = min(b[0] for b in boxes), min(b[1] for b in boxes)
    rx, by = max(b[0]+b[2] for b in boxes), max(b[1]+b[3] for b in boxes)
    if not (2*scale <= lx < rx <= (width-2)*scale and scale <= ty < by <= (height-1)*scale):
        raise SystemExit(
            f"incomplete native control text: mode={mode}, width={expected_width}, "
            f"crop=({left},{top},{width},{height}), "
            f"ocr_box_4x=({lx},{ty},{rx},{by})"
        )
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
        if base not in (86, 87):
            raise SystemExit(f"invalid closed-page base {base}")
        if mode == "pointer":
            px, py, held = map(int, sys.argv[5:8])
            child, rx, ry, winx, winy, mask = wid(), ii(), ii(), ii(), ii(), uu()
            same = x.XQueryPointer(d, xid, c.byref(root), c.byref(child), c.byref(rx),
                                   c.byref(ry), c.byref(winx), c.byref(winy), c.byref(mask))
            assert same and (winx.value, winy.value) == (px, py)
            assert bool(mask.value & (1 << 8)) == bool(held)
        elif mode in ("on", "off", "focus-on", "focus-off", "cutoff", "compact"):
            if edge != base + 102:
                raise SystemExit(f"wrong Menu height: {edge-base}")
            if mode in ("on", "off", "focus-on", "focus-off") and expected_width == 616:
                # The caption lives in the 30px control; sample the distinct
                # focus contour with both 3px row insets and the same disjoint x.
                outline = pixels(440, edge-69, 156, 36) if mode.startswith("focus-") else None
                print(*word_box(pixels(440, edge-66, 156, 30), 440, edge-66,
                                "tabsuggestions"+mode.removeprefix("focus-"),
                                menu_text=True, outline=outline))
            elif mode == "cutoff" and expected_width == 615:
                if any(p != 0xF3F2F8 for row in pixels(454, edge-62, 135, 22) for p in row):
                    raise SystemExit("the exact otherwise empty settings area is not blank")
            elif mode == "compact" and expected_width == 320:
                word_box(pixels(244, base+4, 63, 28), 244, base+4, "mute")
            else:
                raise SystemExit("invalid Menu witness")
        elif mode in ("row", "row-at", "calc", "ranked"):
            panel_height = 64 if mode == "ranked" else 34
            if edge - base not in (panel_height-1, panel_height, panel_height+1):
                raise SystemExit(f"wrong suggestion panel height: {edge-base}")
            # Like the verified calculator fixture, locate the strip on both
            # outer edges: the suggestion panel sits between toolbar and strip.
            strip = [start(pixels(pos, 0, 4, edge), 0xF3F2F8)
                     for pos in (4, expected_width-8)]
            if strip[0] is None or strip[0] != strip[1]:
                raise SystemExit(f"the owned tab-strip edges disagree: {strip}")
            top = strip[0] - panel_height
            if mode == "ranked":
                state, exact, partial = sys.argv[5:8]
                if (expected_width != 616 or not 36 <= top <= 60
                        or state not in ("none", "first")
                        or not all(re.fullmatch("[a-z0-9]{1,48}", label) for label in (exact, partial))):
                    raise SystemExit("invalid ranked suggestion paint witness")
                for i, (label, row_top) in enumerate(zip((exact, partial), (top+2, top+32))):
                    paint = 0xE7DEF4 if i == 0 and state == "first" else 0xFFFFFF
                    if any(p != paint for row in pixels(expected_width-30, row_top+8, 8, 12)
                           for p in row):
                        raise SystemExit(f"ranked row {i+1} highlight disagrees with {state}")
                    if state == "none":
                        word_box(pixels(0, row_top, expected_width, 28),
                                 0, row_top, label)
                raise SystemExit(0)
            expected = sys.argv[5]
            if not 36 <= top <= 60 or not re.fullmatch("[a-z0-9]{1,48}", expected):
                raise SystemExit("invalid native row band or synthetic expectation")
            # Isolate the entire one-row panel: 2px top inset, 28px native
            # row, 4px bottom inset. Left-aligned text cannot be assumed to
            # start safely inside an already inset crop; keep both 8px gutters.
            glyph = word_box(pixels(0, top, expected_width, 34), 0, top, expected)
            if mode == "row-at":
                px, py = map(int, sys.argv[6:8])
                # The real full-width native button has 8px side insets and
                # starts after the panel's 2px inset. Use an interior point.
                if not (10 <= px < expected_width-10 and top+4 <= py < top+28):
                    raise SystemExit("the old physical hit is outside the freshly painted row")
            else:
                print(*glyph)
        else:
            raise SystemExit("invalid fixture mode")
finally:
    x.XCloseDisplay(d)
PROBE
}


declare -a wanted=()
requests_exact() { printf '%s\n' "${wanted[@]}" | cmp -s - "$scratch/requests"; }
closed() {
  observed=$(probe "$1" "$2") && [[ "$observed" == 86 || "$observed" == 87 ]]
}
width_is() { at "$1" && xdo windowsize "$1" "$2" 620 && wait_for 8 closed "$1" "$2"; }
visit() {
  local window=$1 width=$2 route=$3 caption=$4
  key "$window" ctrl+l ctrl+a && at "$window" &&
    xdo type --clearmodifiers "$root$route" && key "$window" Return &&
    wait_for 10 title "$window" "$caption" && wait_for 8 closed "$window" "$width" || return 1
  wanted+=("$route")
  requests_exact
}
prepare_query() {
  # No --clearmodifiers: these trusted real keys are also used while a
  # genuine earlier Button1 press is deliberately still down.
  at "$1" && xdo key ctrl+l ctrl+a && at "$1" && xdo type -- "$2" && at "$1"
}
menu_hit() {
  local capture
  capture=$(probe "$1" 616 "$2" "$3") && [[ "$capture" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r menu_x menu_y <<<"$capture"
}
row_hit() {
  local capture
  capture=$(probe "$1" "$2" "$3" row "$4") && [[ "$capture" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r row_x row_y <<<"$capture"
}
no_rows() {
  local i
  for i in 1 2 3 4 5; do
    closed "$1" "$2" && title "$1" "$3" && requests_exact || return 1
    sleep 0.15
  done
}
pointer_state() { probe "$1" 616 "$base" pointer "$old_x" "$old_y" "$2"; }
hold_real_row() {
  wait_for 8 closed "$1" 616 || fail 'Missing the exact closed 616px page before holding a row.'
  base=$observed
  prepare_query "$1" 'Alpha Page' && wait_for 8 row_hit "$1" 616 "$base" "$alpha_label" ||
    fail 'The exact default suggestion row did not paint before pressing.'
  old_x=$row_x
  old_y=$row_y
  at "$1" && xdo mousemove --window "$1" "$old_x" "$old_y" && pointer_state "$1" 0 ||
    fail 'The exact suggestion row did not own the pointer before pressing.'
  held_window=$1
  xdo mousedown 1 && pointer_state "$1" 1 ||
    fail 'Button1 was not held on the measured original suggestion row.'
}
turn_off_while_held() {
  at "$1" && xdo key alt+f && wait_for 8 menu_hit "$1" "$base" on ||
    fail 'The exact Menu On control did not paint after holding the old row.'
  # New -> Find -> Tabs -> Links -> Recently closed -> Tab suggestions.
  at "$1" && xdo key Tab Tab Tab Tab Tab &&
    wait_for 8 menu_hit "$1" "$base" focus-on && pointer_state "$1" 1 ||
    fail 'The exact On control did not obtain physical keyboard focus while held.'
  at "$1" && xdo key Return ||
    fail 'Could not deliver physical Return to the observed target while held.'
  wait_for 8 menu_hit "$1" "$base" focus-off ||
    fail 'The exact focused Off control did not paint after physical Return.'
  pointer_state "$1" 1 ||
    fail 'The original Button1 press did not remain held after observing Off.'
}

phase='seed a normal wide window with one matching background page'
alpha_label="alphapage127001$port"
side_label="sidealpha127001$port"
wait_for 24 find_title Start || fail 'Could not identify the exact primary native Start.'
primary=$found
front "$primary" && xdo windowsize "$primary" 616 620 &&
  visit "$primary" 616 /alpha 'Alpha Page' &&
  key "$primary" ctrl+t && wait_for 10 title "$primary" Start &&
  visit "$primary" 616 /beta 'Beta Page' ||
  fail 'Could not load the two exact initial documents.'

phase='new control absent at exactly 615, existing compact Menu unchanged at 320'
width_is "$primary" 320 || fail 'No exact compact geometry.'
base=$observed
key "$primary" alt+f && wait_for 8 probe "$primary" 320 "$base" compact &&
  key "$primary" Escape && wait_for 8 closed "$primary" 320 &&
  width_is "$primary" 615 || fail 'The stock compact Menu did not remain intact.'
base=$observed
key "$primary" alt+f && wait_for 8 probe "$primary" 615 "$base" cutoff &&
  key "$primary" Escape && wait_for 8 closed "$primary" 615 &&
  width_is "$primary" 616 || fail 'The new setting was not confined above the cutoff.'

phase='real held row cannot activate while tab suggestions are switched Off'
hold_real_row "$primary" && turn_off_while_held "$primary" ||
  fail 'Could not prove a painted default row and physical keyboard Off while held.'
at "$primary" && xdo key Escape && wait_for 8 closed "$primary" 616 &&
  prepare_query "$primary" 'Alpha Page' && no_rows "$primary" 616 'Beta Page' &&
  pointer_state "$primary" 1 || fail 'Off did not revoke the held row or fresh matching.'
at "$primary" && xdo mouseup 1 || fail 'Could not release the exact retired hit.'
held_window=''
pointer_state "$primary" 0 && no_rows "$primary" 616 'Beta Page' &&
  key "$primary" Escape && wait_for 8 closed "$primary" 616 ||
  fail 'The retired physical click activated while Off.'

phase='Off remains scoped at 320; normal editor Escape and calculator still work'
width_is "$primary" 320 || fail 'Off did not survive resizing.'
base=$observed
prepare_query "$primary" 'Alpha Page' && no_rows "$primary" 320 'Beta Page' &&
  key "$primary" Down Return && no_rows "$primary" 320 'Beta Page' &&
  key "$primary" Escape && wait_for 8 closed "$primary" 320 &&
  prepare_query "$primary" '=7+8' &&
  wait_for 8 probe "$primary" 320 "$base" calc result15 &&
  key "$primary" Return alt+Return && requests_exact &&
  wait_for 8 probe "$primary" 320 "$base" calc result15 &&
  key "$primary" Escape && wait_for 8 closed "$primary" 320 &&
  key "$primary" Escape k && wait_for 8 title "$primary" 'Beta Focus' &&
  requests_exact || fail 'Off changed normal address keys or the local calculator.'
visit "$primary" 320 /ordinary 'Ordinary Page' ||
  fail 'An explicit ordinary URL did not make its usual one request.'

phase='a separately owned window still shows default On and activates only its own row'
point "$primary" 48 445 && key "$primary" ctrl+n && wait_for 10 find_title Start ||
  fail 'The actual second normal window did not open.'
secondary=$found
[[ "$secondary" != "$primary" ]] && owners_are && front "$secondary" &&
  xdo windowsize "$secondary" 616 620 &&
  visit "$secondary" 616 /side-alpha 'Side Alpha' &&
  key "$secondary" ctrl+t && wait_for 10 title "$secondary" Start &&
  visit "$secondary" 616 /side-beta 'Side Beta' || fail 'The independent two tabs did not load.'
base=$observed
key "$secondary" alt+f && wait_for 8 menu_hit "$secondary" "$base" on &&
  key "$secondary" Escape && wait_for 8 closed "$secondary" 616 &&
  prepare_query "$secondary" 'Side Alpha' &&
  wait_for 8 row_hit "$secondary" 616 "$base" "$side_label" &&
  point "$secondary" "$row_x" "$row_y" && wait_for 10 title "$secondary" 'Side Alpha' &&
  title "$primary" 'Ordinary Page' && requests_exact ||
  fail 'The second window inherited Off or changed the original window.'

phase='physical pointer restores On only for the first window'
front "$primary" && width_is "$primary" 616 || fail 'Could not restore the first wide client.'
base=$observed
key "$primary" alt+f && wait_for 8 menu_hit "$primary" "$base" off &&
  point "$primary" "$menu_x" "$menu_y" && wait_for 8 menu_hit "$primary" "$base" on &&
  key "$primary" Escape && wait_for 8 closed "$primary" 616 ||
  fail 'The independently painted wide control could not re-enable matching.'

phase='old press stays held through Off and On; same-position fresh row cannot take old release'
hold_real_row "$primary" && turn_off_while_held "$primary" &&
  at "$primary" && xdo key Return && wait_for 8 menu_hit "$primary" "$base" focus-on &&
  pointer_state "$primary" 1 && at "$primary" && xdo key Escape &&
  wait_for 8 closed "$primary" 616 && prepare_query "$primary" 'Alpha Page' &&
  wait_for 8 row_hit "$primary" 616 "$base" "$alpha_label" &&
  [[ "$old_x $old_y" == "$row_x $row_y" ]] && pointer_state "$primary" 1 &&
  title "$primary" 'Ordinary Page' && requests_exact ||
  fail 'Could not witness a fresh same-position row without releasing the earlier press.'
at "$primary" && xdo mouseup 1 || fail 'Could not send the true stale release.'
held_window=''
pointer_state "$primary" 0 &&
  wait_for 8 row_hit "$primary" 616 "$base" "$alpha_label" &&
  title "$primary" 'Ordinary Page' && title "$secondary" 'Side Alpha' &&
  owners_are && requests_exact || fail 'Old release activated a fresh row or changed its owner.'
point "$primary" "$row_x" "$row_y" && wait_for 10 title "$primary" 'Alpha Page' &&
  wait_for 8 closed "$primary" 616 && requests_exact ||
  fail 'The current row could not activate its existing tab on a new deliberate press.'

phase='typing retargets the same row without lending it a held click'
# Keep Alpha and Ordinary open behind a third, exactly identified foreground tab.
key "$primary" ctrl+t && wait_for 10 title "$primary" Start &&
  visit "$primary" 616 /beta 'Beta Page' &&
  hold_real_row "$primary" || fail 'Could not establish the old physical Alpha press.'
ordinary_label="ordinarypage127001$port"
# Edit the address field in place while the non-focusable row retains the old press.
# Do not dismiss, switch tab, open a Menu, or toggle the preference.
at "$primary" && xdo key ctrl+a && at "$primary" &&
  xdo type -- 'Ordinary Page' &&
  wait_for 8 probe "$primary" 616 "$base" row-at "$ordinary_label" "$old_x" "$old_y" &&
  pointer_state "$primary" 1 && title "$primary" 'Beta Page' &&
  title "$secondary" 'Side Alpha' && owners_are && requests_exact ||
  fail 'The old physical press did not survive the in-place query retarget.'
at "$primary" && xdo mouseup 1 || fail 'Could not release on the repainted exact hit.'
held_window=''
pointer_state "$primary" 0 &&
  wait_for 8 probe "$primary" 616 "$base" row-at "$ordinary_label" "$old_x" "$old_y" &&
  title "$primary" 'Beta Page' && title "$secondary" 'Side Alpha' && owners_are && requests_exact ||
  fail 'Releasing the old Alpha press selected the newly displayed Ordinary row.'
point "$primary" "$old_x" "$old_y" && wait_for 10 title "$primary" 'Ordinary Page' &&
  wait_for 8 closed "$primary" 616 && requests_exact ||
  fail 'A new deliberate click at the same point did not pick the existing Ordinary tab.'

phase='later exact title ranks above an earlier partial tab without a fetch'
point "$primary" 60 445 && key "$primary" ctrl+1 && wait_for 8 title "$primary" 'Alpha Page' &&
  point "$primary" 60 445 && key "$primary" j &&
  wait_for 8 title "$primary" 'Archive Ordinary Page' &&
  key "$primary" ctrl+3 && wait_for 8 title "$primary" 'Beta Page' &&
  wait_for 8 closed "$primary" 616 ||
  fail 'Could not establish the earlier partial and later exact title on two live tabs.'
base=$observed
archive_label="archiveordinarypage127001$port"
prepare_query "$primary" 'Ordinary Page' &&
  wait_for 8 probe "$primary" 616 "$base" ranked none "$ordinary_label" "$archive_label" &&
  title "$primary" 'Beta Page' && requests_exact ||
  fail 'The native list did not show the exact title first with no row selected.'
key "$primary" Down &&
  wait_for 8 probe "$primary" 616 "$base" ranked first "$ordinary_label" "$archive_label" &&
  title "$primary" 'Beta Page' && requests_exact ||
  fail 'Down did not preview exactly the first row without switching or fetching.'
key "$primary" Return && wait_for 8 title "$primary" 'Ordinary Page' &&
  wait_for 8 closed "$primary" 616 && title "$secondary" 'Side Alpha' && requests_exact ||
  fail 'Deliberate Down and Return did not switch to the later exact match.'

phase='exact and partial titles are not offered to another owned window'
front "$secondary" && wait_for 8 closed "$secondary" 616 &&
  prepare_query "$secondary" 'Ordinary Page' && no_rows "$secondary" 616 'Side Alpha' &&
  key "$secondary" Escape && wait_for 8 closed "$secondary" 616 &&
  title "$primary" 'Ordinary Page' && owners_are && requests_exact ||
  fail 'The same query leaked an open-tab result between windows.'

phase='normal close of both exact clients with exact unchanged ledger'
front "$secondary" && key "$secondary" alt+F4 && wait_for 12 gone "$secondary" &&
  front "$primary" && title "$primary" 'Ordinary Page' && requests_exact &&
  key "$primary" alt+F4 && wait_for 16 browser_gone &&
  owns_wm && gone "$primary" && gone "$secondary" || fail 'The two owned clients did not close normally.'
wait "$browser" || fail 'The original browser did not exit cleanly.'
browser=''
requests_exact || fail 'The normal window close changed the exact request ledger.'
printf '%s\n' 'Open-tab suggestions: scoped preference, compact input/calculator, two windows, and stale physical hits after re-enable and after an in-place query retarget.'
printf '%s\n' 'Later exact title painted before earlier partial; only Down then Enter switched, with no request or cross-window result.'
