#!/usr/bin/env bash
# Native wide concept chrome and real vertical rail under an authenticated private Xvfb.
set -euo pipefail
umask 077
phase='owned fixture startup'
fail() { printf 'Concept chrome (%s): %s\n' "$phase" "$*" >&2; exit 1; }
fixture_mode=wide
if (( $# == 3 )) && [[ $3 == --minimum-six-behavior ]]; then
  fixture_mode=minimum-six-behavior
elif (( $# == 3 )) && [[ $3 == --long-title-tooltip ]]; then
  fixture_mode=long-title-tooltip
elif (( $# != 2 )); then
  fail 'Pass Symul, exact libcef.so, and optional --minimum-six-behavior or --long-title-tooltip.'
fi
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

scratch=$(mktemp -d /tmp/symul-concept-chrome-XXXXXXXX)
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
    printf 'Concept chrome failed at %s.\n' "$phase" >&2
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

python3 -I -B - "$scratch" "$fixture_mode" >"$scratch/server.log" 2>&1 <<'SERVER' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock
import sys

root = Path(sys.argv[1])
log = root / "requests"
log.touch(exist_ok=False)
lock = Lock()
routes = {"/alpha": "Alpha Page", "/beta": "Beta Page", "/cedar": "Cedar Page"}
if sys.argv[2] == "minimum-six-behavior":
    routes.update({"/delta": "Delta Page", "/echo": "Echo Page", "/fox": "Fox Page"})
elif sys.argv[2] == "long-title-tooltip":
    routes.clear()
    routes.update({
        "/alpha": "Local browser fixture with a very long title Amber",
        "/beta": "Local browser fixture with a very long title Green",
    })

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
    if (event.isTrusted && event.key === "k" &&
        document.title === "Local browser fixture with a very long title Green")
        document.title = "Local browser fixture with a very long title Violet";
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
if expected_width not in (320, 719, 720, 900, 1280) or not 0 < xid < 2**32:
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

def pixels(left, top, width, height, window=xid):
    img = x.XGetImage(d, window, left, top, width, height, wid(-1), 2)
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
    text = "".join(re.sub(r"[^a-z0-9]", "", f[11].casefold()) for f in words)
    if text != label or not words:
        raise SystemExit(f"expected synthetic label {label!r}, saw {text!r}")
    boxes = [tuple(int(f[i]) for i in (6, 7, 8, 9)) for f in words]
    lx, ty = min(b[0] for b in boxes), min(b[1] for b in boxes)
    rx, by = max(b[0]+b[2] for b in boxes), max(b[1]+b[3] for b in boxes)
    if not (2*scale <= lx < rx <= (width-2)*scale and scale <= ty < by <= (height-1)*scale):
        raise SystemExit(
            f"native label {label!r} did not fit: crop={left},{top},{width},{height} "
            f"glyphs4x={lx},{ty},{rx},{by}"
        )
    return left+(lx+rx)//(2*scale), top+(ty+by)//(2*scale)

def tooltip_ocr_observations(rows, expected):
    # These are one-shot observations after the original assertion fails.
    # None can pass the fixture. Use the same captured popup and vary one
    # recognition input at a time; log only geometry/counts and categories.
    names = ("local", "browser", "fixture", "with", "a", "very", "long", "title", expected)
    want = "".join(names)
    width, height = len(rows[0]), len(rows)
    result = []
    for psm, scale, inset in ((7, 4, 0), (6, 4, 0), (7, 2, 0), (7, 4, 2)):
        w, h = width - 2*inset, height - 2*inset
        case = f"psm={psm} scale={scale} inset={inset} popup={width}x{height}"
        try:
            if w < 1 or h < 1:
                raise ValueError("empty")
            raster = rows[inset:height-inset]
            data = b"".join(
                bytes(v for p in row[inset:width-inset]
                      for v in (((p >> 16)&255, (p >> 8)&255, p&255)*scale))*scale
                for row in raster
            )
            ppm = f"P6\n{w*scale} {h*scale}\n255\n".encode("ascii") + data
            ocr = subprocess.run(["tesseract", "stdin", "stdout", "--psm", str(psm), "tsv"],
                                 input=ppm, capture_output=True, timeout=0.9, check=True)
            words = [f for line in ocr.stdout.decode().splitlines()
                     if len(f := line.split("\t")) == 12 and f[0] == "5"]
            tokens = tuple(re.sub(r"[^a-z0-9]", "", f[11].casefold()) for f in words)
            if not words or not any(tokens):
                result.append(f"{case} no-words")
                continue
            joined = "".join(tokens)
            boxes = [tuple(int(f[i]) for i in (6, 7, 8, 9)) for f in words]
            lx, ty = min(b[0] for b in boxes), min(b[1] for b in boxes)
            rx, by = max(b[0]+b[2] for b in boxes), max(b[1]+b[3] for b in boxes)
            lines = len({tuple(f[1:5]) for f in words})
            fit = 2*scale <= lx < rx <= (w-2)*scale and scale <= ty < by <= (h-1)*scale
            if joined == want:
                category = "exact-tokenization" if tokens == names else "exact-joined-mixed-tokenization"
            elif joined and want.startswith(joined):
                category = "prefix-only"
            elif joined.startswith("".join(names[:-1])):
                category = "prefix-with-wrong-suffix"
            elif joined.endswith(expected):
                category = "suffix-with-wrong-prefix"
            else:
                category = "non-exact-text"
            # Report coordinates in physical pixels plus offsets relative to
            # the measured popup, not absolute screen geometry or OCR text.
            bounds = (lx//scale + inset, ty//scale + inset,
                      (rx+scale-1)//scale + inset, (by+scale-1)//scale + inset)
            result.append(f"{case} {category} words={len(words)} lines={lines} box={bounds} margins={fit}")
        except subprocess.TimeoutExpired:
            result.append(f"{case} ocr-timeout")
        except (OSError, ValueError, subprocess.SubprocessError):
            result.append(f"{case} ocr-unavailable")
    return result


def tooltip_words(root, aim_x, aim_y, expected, pid, diagnose=False):
    # Read only one mapped, unoccluded tooltip with this private process's
    # identity. QueryTree includes override-redirect children; a WM list or
    # a root crop would not establish popup ownership or readable paint.
    class Attr(c.Structure):
        _fields_ = (
            [(k, ii) for k in ("x", "y", "width", "height", "border_width", "depth")] +
            [("visual", ptr), ("root", wid), ("window_class", ii), ("bit_gravity", ii),
             ("win_gravity", ii), ("backing_store", ii), ("backing_planes", wid),
             ("backing_pixel", wid), ("save_under", ii), ("colormap", wid),
             ("map_installed", ii), ("map_state", ii), ("all_event_masks", c.c_long),
             ("your_event_mask", c.c_long), ("do_not_propagate_mask", c.c_long),
             ("override_redirect", ii), ("screen", ptr)]
        )

    x.XGetWindowAttributes.argtypes, x.XGetWindowAttributes.restype = [ptr, wid, c.POINTER(Attr)], ii
    x.XTranslateCoordinates.argtypes = [ptr, wid, wid, ii, ii, c.POINTER(ii), c.POINTER(ii), c.POINTER(wid)]
    x.XTranslateCoordinates.restype = ii
    x.XQueryTree.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(wid), c.POINTER(c.POINTER(wid)), c.POINTER(uu)]
    x.XQueryTree.restype = ii
    x.XInternAtom.argtypes, x.XInternAtom.restype = [ptr, c.c_char_p, ii], wid
    x.XGetWindowProperty.argtypes = [ptr, wid, wid, c.c_long, c.c_long, ii, wid, c.POINTER(wid),
                                    c.POINTER(ii), c.POINTER(wid), c.POINTER(wid), c.POINTER(ptr)]
    x.XGetWindowProperty.restype = ii
    x.XFree.argtypes, x.XFree.restype = [ptr], ii
    x.XSetErrorHandler.argtypes, x.XSetErrorHandler.restype = [ptr], ptr
    x.XSync.argtypes, x.XSync.restype = [ptr, ii], ii
    errors = []

    @c.CFUNCTYPE(ii, ptr, ptr)
    def x_error(_display, _event):
        # Popup windows can unmap between two requests. Refuse that sample
        # without logging server-generated XIDs or other window properties.
        errors.append(True)
        return 0

    previous = x.XSetErrorHandler(c.cast(x_error, ptr))

    def atom(name):
        return x.XInternAtom(d, name, 1)

    def property_values(w, name, kind):
        actual, bits, count, remaining, result = wid(), ii(), wid(), wid(), ptr()
        try:
            status = x.XGetWindowProperty(d, w, name, 0, 8, 0, kind, c.byref(actual),
                                          c.byref(bits), c.byref(count), c.byref(remaining), c.byref(result))
            if status or actual.value != kind or bits.value != 32 or remaining.value or not result:
                return ()
            items = c.cast(result, c.POINTER(wid))
            return tuple(items[i] for i in range(count.value))
        finally:
            if result:
                x.XFree(result)

    def attrs(w):
        result = Attr()
        return result if x.XGetWindowAttributes(d, w, c.byref(result)) else None

    def origin(w, u=0, v=0):
        left, top, child = ii(), ii(), wid()
        if x.XTranslateCoordinates(d, w, root, u, v, c.byref(left), c.byref(top), c.byref(child)):
            return left.value, top.value
        raise ValueError("geometry-unavailable")

    def children(w):
        base, parent, values, count = wid(), wid(), c.POINTER(wid)(), uu()
        try:
            if not x.XQueryTree(d, w, c.byref(base), c.byref(parent), c.byref(values), c.byref(count)):
                raise ValueError("tree-unavailable")
            if count.value > 96:
                raise ValueError("tree-limit")
            return [values[i] for i in range(count.value)]
        finally:
            if values:
                x.XFree(values)

    def rect(w, a):
        a_left, a_top = origin(w)
        return a_left, a_top, a_left + a.width, a_top + a.height

    def overlap(a, b):
        return a[0] < b[2] and b[0] < a[2] and a[1] < b[3] and b[1] < a[3]

    def visible(a):
        return a is not None and a.window_class == 1 and a.map_state == 2

    try:
        a_pid, a_kind, a_tooltip = (atom(n) for n in (b"_NET_WM_PID", b"_NET_WM_WINDOW_TYPE",
                                                     b"_NET_WM_WINDOW_TYPE_TOOLTIP"))
        screen = attrs(root)
        anchor = origin(xid, aim_x, aim_y)
        if not (a_pid and a_kind and screen and property_values(xid, a_pid, 6) == (pid,)):
            raise ValueError("owner-unavailable")

        def inspect():
            stack = [((root,), 0)]
            candidates = []
            unknown = False
            count = 0
            while stack:
                parent, depth = stack.pop()
                for w in children(parent[-1]):
                    count += 1
                    if count > 96:
                        raise ValueError("tree-limit")
                    a = attrs(w)
                    if not visible(a):
                        continue
                    # Include root popups, reparented WM frames and (if
                    # present) a separate window below the exact client.
                    if depth < 3:
                        stack.append((parent + (w,), depth + 1))
                    if w == xid:
                        continue
                    is_tooltip = a_tooltip != 0 and a_tooltip in property_values(w, a_kind, 4)
                    plausible_size = 45 <= a.width <= 640 and 12 <= a.height <= 112
                    if not (is_tooltip or (a.override_redirect and plausible_size)):
                        continue
                    bounds = rect(w, a)
                    near = abs(bounds[0] - anchor[0]) <= 48 and abs(bounds[1] - anchor[1]) <= 48
                    if is_tooltip and property_values(w, a_pid, 6) == (pid,):
                        candidates.append((parent + (w,), bounds, a.depth, near, plausible_size))
                    elif near:
                        unknown = True
            return candidates, unknown

        def clear_stack(path, bounds):
            for parent, current in zip(path, path[1:]):
                stacking = children(parent)  # bottom to top
                if current not in stacking:
                    raise ValueError("popup-tree-changed")
                for higher in stacking[stacking.index(current)+1:]:
                    a = attrs(higher)
                    if visible(a) and overlap(rect(higher, a), bounds):
                        return False
            return True

        candidates, unknown = inspect()
        if errors:
            raise ValueError("window-sample-changed")
        if not candidates:
            if unknown:
                raise ValueError("unverified-popup-near-anchor")
            print("TOOLTIP_SURFACE no-owned-typed-popup", file=sys.stderr)
            return "none"
        if len(candidates) != 1 or unknown:
            raise ValueError("ambiguous-popup")
        path, box, depth, near, plausible_size = candidates[0]
        if not near:
            raise ValueError("owned-popup-outside-anchor")
        if expected == "none":
            raise ValueError("owned-popup-still-mapped")
        if not plausible_size:
            raise ValueError("owned-popup-outside-size-envelope")
        def pointer_at_anchor():
            pointer_root, child, rx, ry, wx, wy, flags = wid(), wid(), ii(), ii(), ii(), ii(), uu()
            return x.XQueryPointer(d, xid, c.byref(pointer_root), c.byref(child),
                                   *(c.byref(v) for v in (rx, ry, wx, wy, flags))) and \
                (wx.value, wy.value) == (aim_x, aim_y) and pointer_root.value == root

        if not pointer_at_anchor():
            raise ValueError("pointer-not-at-exact-anchor")
        if not (depth in (24, 32) and 0 <= box[0] < box[2] <= screen.width and
                0 <= box[1] < box[3] <= screen.height and clear_stack(path, box)):
            raise ValueError("popup-not-wholly-visible")
        width, height = box[2] - box[0], box[3] - box[1]
        rows = pixels(0, 0, width, height, path[-1])
        allowed = ("amber", "green", "violet")
        observations = []
        if diagnose:
            observations = tooltip_ocr_observations(rows, expected)
        else:
            try:
                prefix = "localbrowserfixturewithaverylongtitle"
                # The original exact normalized title and margin gate is unchanged.
                # Suppress its ordinary OCR text dump here.
                word_box(rows, 0, 0, prefix + expected)
            except (SystemExit, OSError, subprocess.SubprocessError):
                raise ValueError("owned-popup-text-not-exact") from None
        if expected not in allowed or inspect() != (candidates, False) or \
                not clear_stack(path, box) or not pointer_at_anchor() or errors:
            raise ValueError("popup-changed-during-capture")
        if diagnose:
            for observation in observations:
                print("TOOLTIP_OBSERVATION", observation, file=sys.stderr)
            raise ValueError("diagnostic-only-original-gate-failed")
        print("TOOLTIP_SURFACE exact-owned-visible-popup", file=sys.stderr)
        return expected
    except (ValueError, SystemExit) as reason:
        if isinstance(reason, ValueError):
            raise SystemExit("TOOLTIP_SURFACE " + str(reason)) from None
        raise SystemExit("TOOLTIP_SURFACE target-capture-unavailable") from None
    finally:
        x.XSync(d, 0)
        x.XSetErrorHandler(previous)


BADGE_SIZE = 20
BADGE_INSETS = (5, 3, 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 3, 5)


def badge_bounds(rows):
    # Find the exact native badge, excluding the app icon and adjacent title.
    blue = [(x, y) for y, row in enumerate(rows) for x, px in enumerate(row)
            if px == 0x1A73E8]
    # Count solid coverage against the exact rounded mask, not its square box.
    # The bounding box and every corner below are still checked independently.
    mask_area = sum(BADGE_SIZE - 2*inset for inset in BADGE_INSETS)
    if len(blue)*5 < mask_area*4:
        raise SystemExit(f"native tab count badge lacks solid accent: {len(blue)}/{mask_area}")
    lx, rx = min(x for x, _ in blue), max(x for x, _ in blue) + 1
    ty, by = min(y for _, y in blue), max(y for _, y in blue) + 1
    if (rx - lx, by - ty) != (BADGE_SIZE, BADGE_SIZE) or not (3 <= lx and rx <= len(rows[0]) - 3):
        raise SystemExit("count is not an isolated complete native badge")
    for y, inset in enumerate(BADGE_INSETS):
        row = rows[ty + y][lx:rx]
        if (row[:inset] + row[BADGE_SIZE-inset:] != [0xDEE1E6] * (2*inset)
                or row[inset] != 0x1A73E8 or row[BADGE_SIZE-1-inset] != 0x1A73E8):
            raise SystemExit("native tab counter is not rounded")
    return lx, rx, ty, by


def centered_badge_ink(red, max_red):
    if max_red < 225:
        raise SystemExit("native count contains no light glyph")
    # Allow ink side bearings and odd-pixel centering, not a left-edge glyph.
    cutoff = (26 + max_red) // 2
    ink_x = [x for row in red for x, level in enumerate(row) if level >= cutoff]
    left, right = min(ink_x), len(red[0]) - 1 - max(ink_x)
    if min(left, right) < 3 or abs(left - right) > 3:
        raise SystemExit(f"native tab count not centered: ink gutters {left}/{right}")


def badge_digit(rows, expected):
    lx, rx, ty, by = badge_bounds(rows)
    # Keep antialias coverage instead of thresholding the tiny digit for OCR.
    red = [[(px >> 16) & 255 if inset <= x < BADGE_SIZE-inset else 26
            for x, px in enumerate(row[lx:rx])]
           for inset, row in zip(BADGE_INSETS, rows[ty:by])]
    max_red = max(max(row) for row in red)
    centered_badge_ink(red, max_red)
    scale = 4
    gray = b"".join(bytes(value for level in row for value in
                         [255 - max(0, level - 26) * 255 // (max_red - 26)] * scale) * scale
                    for row in red)
    data = f"P5\n{BADGE_SIZE*scale} {BADGE_SIZE*scale}\n255\n".encode("ascii") + gray
    response = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", "10", "-c", "tessedit_char_whitelist=123456"],
        input=data, capture_output=True, timeout=2, check=True,
    )
    if response.stdout.decode().strip() != expected:
        raise SystemExit("native tab count glyph did not match the exact expected digit")


def minimum_focus_readout(rows, edge, action):
    # The previous horizontal-only check accepted row five's bottom stroke
    # (observed y269) as row six's top. Require a top stroke PLUS both side
    # strokes wholly inside the same row. Do not inspect its clipped bottom.
    ink = 0x0B57D0
    def roof(top, left, right):
        return any(
            all(p == ink for p in rows[y][left:right])
            and all(p == ink for p in rows[y+1][left:right])
            for y in range(top-4, top+1)
        )

    def wall(top, left, right):
        # Eight consecutive exact pixels at one x, clear of rounded corners.
        return any(
            all(rows[y][x_pos] == ink for y in range(start, start+8))
            for x_pos in range(left, right)
            for start in range(top+6, top+11)
        )

    shapes = []
    for ordinal in range(6):
        top = 8 + 36*ordinal
        # The rail has 8px insets per side and the attached Close is 26px
        # wide; thus the select/close join is near x218, not the rail edge.
        left = wall(top, 3, 14)
        join = wall(top, 212, 224)
        right = wall(top, 238, 251)
        sides = (left, join, right)
        if sides == (True, False, True) and roof(top, 24, 124):
            shapes.append("full-select")
        elif sides == (True, True, False) and roof(top, 24, 124):
            shapes.append("short-select")
        elif sides == (False, True, True) and roof(top, 223, 239):
            shapes.append("close")
        else:
            shapes.append("ambiguous" if sum(sides) >= 2 else "none")
    wanted = "full-select" if action == "select" else "close"
    strict = shapes == ["none"]*5 + [wanted]

    def tone(pixel):
        if pixel == 0x0B57D0:
            return "A"
        if pixel == 0x1A73E8:
            return "B"
        r, g, b = (pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255
        return "C" if b >= 128 and b >= r+32 and b >= g+32 else ""

    ranks = []
    for ordinal in range(6):
        top = 8 + 36*ordinal
        best = (0, 0, 0, "")
        for y in range(top-3, min(top+33, len(rows))):
            run = 0
            run_tone = ""
            for x_pos, pixel in enumerate(rows[y][8:244]):
                color = tone(pixel)
                if color and color == run_tone:
                    run += 1
                else:
                    run = int(bool(color))
                run_tone = color
                if run > best[0]:
                    best = (run, x_pos-run+9, edge+y, color)
        length, x_start, absolute_y, color = best
        ranks.append(
            f"{ordinal+1}:{color}{length}@{x_start}:{absolute_y}" if length >= 6
            else f"{ordinal+1}:none"
        )
    return f"strict={'hit' if strict else 'miss'} targets={','.join(shapes)} rows={','.join(ranks)}"

try:
    root, dx, dy = wid(), ii(), ii()
    width, height, border, depth = uu(), uu(), uu(), uu()
    if not x.XGetGeometry(d, xid, *(c.byref(v) for v in (root, dx, dy, width, height, border, depth))):
        raise SystemExit("missing exact client geometry")
    mode = sys.argv[3]
    minimum = mode.startswith("minimum-")
    expected_height = 300 if minimum else 620
    if ((minimum and expected_width != 720)
            or (width.value, height.value, depth.value) != (expected_width, expected_height, 24)):
        raise SystemExit(f"invalid client geometry: {width.value}x{height.value}x{depth.value}")
    expected_rail = 252 if expected_width >= 720 else 0
    columns = (expected_rail+4, expected_width-12)
    edges = [start(pixels(pos, 0, 8, 240)) for pos in columns]
    if edges[0] is None or edges[0] != edges[1]:
        raise SystemExit(f"disagreeing content boundaries: {edges}")
    edge = edges[0]
    if minimum and edge != 83:
        raise SystemExit(f"minimum wide browser did not have the exact y83 deck edge: {edge}")
    for x0 in columns:
        for y0 in (edge+12, expected_height-12):
            if any(c != 0x1D7358 for row in pixels(x0, y0, 8, 8) for c in row):
                raise SystemExit("fixture paint did not reach the clipped deck")
    if expected_rail:
        # At the minimum width/height the sixth row can reach the bottom.
        # Qualify x=251/252 from adjacent owned pixels, not the row fill.
        if minimum:
            for y0 in (edge+12, expected_height-12):
                if any(row[:4] != [0xDEE1E6]*4 or row[4:] != [0x1D7358]*4
                       for row in pixels(expected_rail-4, y0, 8, 8)):
                    raise SystemExit("minimum client lost the exact native rail/page seam")
        else:
            for y0 in (edge+144, 608):
                if any(c != 0xDEE1E6 for row in pixels(4, y0, 8, 8) for c in row):
                    raise SystemExit("the left rail paint did not remain separate from the live web deck")
        if any(c != 0xDEE1E6 for row in pixels(500, 12, 12, 8) for c in row):
            raise SystemExit("the exact neutral branded titlebar did not paint")
        if any(c != 0xFFFFFF for row in pixels(expected_width-66, 37, 8, 4) for c in row):
            raise SystemExit("neutral toolbar did not follow the titlebar")
        # Require real template chrome above the deck, not just backgrounds.
        if mode in ("wide", "wide-focused"):
            # Real brand ink ends at x132; the neighboring card's focus
            # ring begins at x137. Do not feed that ring into brand OCR.
            word_box(pixels(35, 5, 100, 26), 35, 5, "symulbrowser")
            title = sys.argv[4]
            if not re.fullmatch("[a-z]{1,24}", title):
                raise SystemExit("invalid synthetic title")
            # The icon is left of x169. The count shifts with the actual
            # title width: crop just to the left of the separately painted
            # badge, leaving the full glyph and the original OCR margins.
            badge_x, _, _, _ = badge_bounds(pixels(225, 5, 39, 26))
            title_left, title_right = 169, 225 + badge_x - 3
            if not 58 <= title_right - title_left <= 76:
                raise SystemExit("unexpected native fixture title span")
            word_box(pixels(title_left, 5, title_right - title_left, 26), title_left, 5, title)
            if mode == "wide-focused":
                # Independently require the native keyboard focus ring after
                # Escape, instead of erasing it or trusting title text alone.
                badge_left = 225 + badge_x
                bands = (
                    (137, 11, 2, 12),
                    (badge_left - 2, 11, 2, 12),
                    (156, 1, badge_left - 172, 2),
                    (156, 33, badge_left - 172, 2),
                )
                if not all(all(c == 0x0B57D0 for row in pixels(*band) for c in row)
                           for band in bands):
                    raise SystemExit("the exact native title card focus ring did not return")
        if mode == "rounded-card":
            _, rx, _, _ = badge_bounds(pixels(225, 5, 39, 26))
            left, right = 140, 225 + rx + 4
            card = pixels(left, 4, right-left, 28)
            insets = (5, 3, 2, 1, 1) + (0,) * 18 + (1, 1, 2, 3, 5)
            neutral, outline = 0xDEE1E6, 0xDADCE0
            for y, (row, inset) in enumerate(zip(card, insets)):
                if row[:inset] + row[len(row)-inset:] != [neutral] * (2*inset):
                    raise SystemExit("title and count frame has square corners")
                if row[inset] != outline or row[len(row)-1-inset] != outline:
                    raise SystemExit("title and count frame has an open outline")
                if y in (0, 27) and any(c != outline for c in row[inset:len(row)-inset]):
                    raise SystemExit("title and count frame is not one continuous border")
        if mode == "badge-hit":
            lx, rx, ty, by = badge_bounds(pixels(225, 5, 39, 26))
            print(225 + (lx + rx) // 2, 5 + (ty + by) // 2)
        elif mode in ("count", "minimum-count"):
            badge_digit(pixels(225, 5, 39, 26), sys.argv[4])
        if mode == "minimum-row":
            ordinal, label = int(sys.argv[4]), sys.argv[5]
            if (ordinal, label) not in enumerate(
                ("alphapage", "betapage", "cedarpage", "deltapage", "echopage", "foxpage")
            ):
                raise SystemExit("invalid minimum synthetic row")
            top = edge + 8 + 36*ordinal
            tall = min(28, expected_height - top - 2)
            if tall < 24:
                raise SystemExit(f"minimum row {ordinal+1} lacks its visible caption interior: {tall}")
            # A complete, contained glyph defines the physical hit; don't
            # capture pixels below the actual 300px client.
            # Keep the same right edge; exclude the neutral mark at x16..31.
            print(*word_box(pixels(34, top+2, 98, tall), 34, top+2, label))
        if mode == "minimum-focus-trace":
            action = sys.argv[4]
            if action not in ("select", "close"):
                raise SystemExit("invalid minimum focus probe")
            print(minimum_focus_readout(pixels(0, edge, expected_rail, expected_height-edge), edge, action))
        if mode == "minimum-pointer":
            want_x, want_y = map(int, sys.argv[4:6])
            sixth_top = edge + 8 + 36*5
            if not (10 <= want_x < 132 and sixth_top+2 <= want_y < expected_height-2):
                raise SystemExit("invalid minimum label hit")
            current = root.value
            for _ in range(8):
                child, rx, ry, wx, wy, flags = wid(), ii(), ii(), ii(), ii(), uu()
                if not x.XQueryPointer(d, current, c.byref(root), c.byref(child),
                                       *(c.byref(v) for v in (rx, ry, wx, wy, flags))):
                    raise SystemExit("minimum pointer ancestry unavailable")
                if current == xid:
                    if child.value or (wx.value, wy.value) != (want_x, want_y):
                        raise SystemExit("minimum physical pointer is not on the exact fixture client")
                    break
                if child.value in (0, current):
                    raise SystemExit("minimum fixture client is not the real pointer target")
                current = child.value
            else:
                raise SystemExit("minimum pointer ancestry exceeds its bound")
        if mode == "row":
            ordinal, label = int(sys.argv[4]), sys.argv[5]
            if not 0 <= ordinal < 3 or not re.fullmatch("[a-z]{1,24}", label):
                raise SystemExit("invalid synthetic row")
            top = edge+8+36*ordinal
            print(*word_box(pixels(34, top+2, 98, 28), 34, top+2, label))
        if mode == "menu" and not 178 <= edge <= 196:
            raise SystemExit(f"right toolbar Menu did not reach its painted bound: edge={edge}")
        if mode == "picker":
            if not 151 <= edge <= 235:
                raise SystemExit(f"title card picker did not reach its painted bound: edge={edge}")
            right = expected_width-126
            word_box(pixels(right, 88, 116, 32), right, 88, "recentlyclosed")
        if mode not in ("menu", "picker") and not 78 <= edge <= 96:
            raise SystemExit(f"unexpected closed wide deck boundary: {edge}")
    elif mode not in ("compact", "tooltip") or not 85 <= edge <= 88:
        raise SystemExit(f"stock compact web deck or mode changed: {edge}")
    if mode == "tooltip":
        aim_x, aim_y = map(int, sys.argv[4:6])
        expected, owner_pid = sys.argv[6:8]
        if expected not in ("none", "amber", "green", "violet") or not owner_pid.isdecimal():
            raise SystemExit("invalid tooltip phase/owner")
        modifiers = sys.argv[8:]
        if modifiers not in ([], ["diagnose"], ["inset-ab"]):
            raise SystemExit("invalid tooltip observation mode")
        if modifiers == ["inset-ab"]:
            # Same first 32px row. x12 is inside the select button (starts at
            # x8) but left of its x16 native content inset and child label.
            if not (expected_width == 900 and aim_x == 12 and aim_y == edge+24 and expected == "amber"):
                raise SystemExit("invalid isolated inset observation")
        elif not (expected_width == 900 and aim_x == 76 and aim_y in (edge+24, edge+60) or
                  expected_width == 320 and aim_x == 76 and aim_y == edge-18):
            raise SystemExit("invalid tooltip control bounds")
        print(tooltip_words(root.value, aim_x, aim_y, expected, int(owner_pid), modifiers == ["diagnose"]))
    elif mode not in ("row", "minimum-row", "minimum-focus-trace"):
        print(edge)
finally:
    x.XCloseDisplay(d)
PROBE
}


declare -a wanted=()
requests_exact() { printf '%s\n' "${wanted[@]}" | cmp -s - "$scratch/requests"; }
visit() {
  local window=$1 route=$2 caption=$3
  key "$window" ctrl+l ctrl+a && at "$window" &&
    xdo type --clearmodifiers "$root$route" && key "$window" Return &&
    wait_for 10 title "$window" "$caption" || return 1
  wanted+=("$route")
  requests_exact
}
row_hit() {
  local xy
  xy=$(probe "$1" "$2" row "$3" "$4") && [[ "$xy" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r hit_x hit_y <<<"$xy"
}
width_is() {
  at "$1" && xdo windowsize "$1" "$2" 620 &&
    wait_for 8 probe "$1" "$2" "$3" "${4:-}" >/dev/null
}

# Bounded fixture-only diagnostics; do not export screenshots or raw paths.
diagnostic_failure() {
  if [[ -n "${primary:-}" ]] && owned "$primary"; then
    if at "$primary"; then echo "fixture-owned client active"; else echo "fixture-owned client inactive"; fi
    printf 'synthetic page route counts: '
    local -a tracked=(alpha beta cedar)
    if [[ "$fixture_mode" == minimum-six-behavior ]]; then tracked+=(delta echo fox); fi
    for route in "${tracked[@]}"; do grep -cFx "/$route" "$scratch/requests" || :; done
    [[ -s $scratch/paint-class.log ]] && cat -- "$scratch/paint-class.log"
  fi
  fail "$*"
}
phase='launch and resize exact client'
wait_for 24 find_title Start || fail 'Could not identify the exact native Start client.'
primary=$found
if [[ "$fixture_mode" == minimum-six-behavior ]]; then
  phase='minimum wide real client geometry'
  front "$primary" && xdo windowsize "$primary" 720 300 ||
    fail 'The private X11 client could not be resized normally.'
  minimum_geometry() {
    local geometry
    at "$primary" && geometry=$(xdo getwindowgeometry --shell "$primary") &&
      grep -Fxq 'WIDTH=720' <<<"$geometry" && grep -Fxq 'HEIGHT=300' <<<"$geometry"
  }
  if ! wait_for 8 minimum_geometry; then
    xdo getwindowgeometry --shell "$primary" | grep -E '^(WIDTH|HEIGHT)=[0-9]+$' >&2 || true
    fail 'The X11 client did not accept exactly 720×300; no larger geometry is substituted.'
  fi

  minimum_title() { at "$primary" && title "$primary" "$1"; }
  minimum_row() {
    local xy
    xy=$(probe "$primary" 720 minimum-row "$1" "$2") &&
      [[ "$xy" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
    read -r hit_x hit_y <<<"$xy"
  }
  minimum_focus_trace() {
    local want=$1 step=$2 frame=$3 receipt
    if receipt=$(probe "$primary" 720 minimum-focus-trace "$want") &&
      [[ "$receipt" =~ ^strict=(hit|miss)\ targets=[a-z,-]+\ rows=[A-Za-z0-9,:@]+$ ]]; then
      printf 'MINIMUM_RAIL_FOCUS want=%s step=%s frame=%s %s\n' "$want" "$step" "$frame" "$receipt" >&2
      [[ "$receipt" == 'strict=hit '* ]]
    else
      printf 'MINIMUM_RAIL_FOCUS want=%s step=%s frame=%s class=probe-unavailable\n' "$want" "$step" "$frame" >&2
      return 1
    fi
  }
  minimum_tab_until_focus() {
    local want=$1 caption=$2 step
    key "$primary" ctrl+l || return 1
    minimum_title "$caption" && requests_exact || return 1
    minimum_focus_trace "$want" 0 baseline || :
    for step in {1..12}; do
      minimum_title "$caption" && requests_exact && key "$primary" Tab || return 1
      if minimum_focus_trace "$want" "$step" first; then
        sleep 0.08
        minimum_title "$caption" && requests_exact &&
          minimum_focus_trace "$want" "$step" confirmation
        return $?
      fi
      # A delayed-only receipt stays diagnostic; do not send Space for it.
      sleep 0.08
      minimum_title "$caption" && requests_exact || return 1
      minimum_focus_trace "$want" "$step" delayed || :
    done
    return 1
  }

  phase='six separate loopback tabs in the exact native client'
  minimum_routes=(alpha beta cedar delta echo fox)
  minimum_titles=('Alpha Page' 'Beta Page' 'Cedar Page' 'Delta Page' 'Echo Page' 'Fox Page')
  minimum_labels=(alphapage betapage cedarpage deltapage echopage foxpage)
  for n in "${!minimum_routes[@]}"; do
    if (( n != 0 )); then
      key "$primary" ctrl+t && wait_for 10 minimum_title Start ||
        fail 'Could not create an ordinary distinct Start tab.'
    fi
    visit "$primary" "/${minimum_routes[n]}" "${minimum_titles[n]}" ||
      fail 'A distinct loopback page did not commit exactly once.'
  done
  xdo mousemove --window "$primary" 500 200 && at "$primary" && minimum_geometry ||
    diagnostic_failure 'The exact native client was lost before inspection.'
  for n in "${!minimum_labels[@]}"; do
    wait_for 8 minimum_row "$n" "${minimum_labels[n]}" ||
      diagnostic_failure "Native rail caption $((n+1)) was not complete in its measured row."
  done

  phase='measured sixth pointer selection without a reload'
  key "$primary" ctrl+l Tab Tab Tab Tab Tab space && wait_for 8 minimum_title 'Alpha Page' &&
    requests_exact && wait_for 8 minimum_row 5 foxpage ||
    diagnostic_failure 'Could not focus a different tab and read its sixth mounted neighbor.'
  at "$primary" && xdo mousemove --window "$primary" "$hit_x" "$hit_y" &&
    probe "$primary" 720 minimum-pointer "$hit_x" "$hit_y" >/dev/null &&
    minimum_title 'Alpha Page' && requests_exact && xdo click 1 &&
    at "$primary" && xdo mousemove --window "$primary" 500 200 &&
    wait_for 8 minimum_title 'Fox Page' && requests_exact ||
    diagnostic_failure 'The sixth measured rail caption was not actually pointer selectable.'

  phase='keyboard baseline switches from Fox to Alpha'
  minimum_title 'Fox Page' && requests_exact &&
    key "$primary" ctrl+l Tab Tab Tab Tab Tab space && wait_for 8 minimum_title 'Alpha Page' && requests_exact ||
    diagnostic_failure 'The trusted baseline shortcut did not establish Alpha and the exact ledger.'
  phase='physical keyboard traversal to sixth select without activating'
  minimum_tab_until_focus select 'Alpha Page' ||
    diagnostic_failure 'Twelve bounded native Tab steps did not prove sixth-select focus.'
  phase='physical keyboard activation of verified sixth select'
  minimum_title 'Alpha Page' && requests_exact && key "$primary" space &&
    wait_for 8 minimum_title 'Fox Page' && requests_exact ||
    diagnostic_failure 'Verified sixth-select focus did not yield the expected Fox activation.'

  phase='minimum native badge paint and count with six live tabs'
  minimum_title 'Fox Page' && requests_exact &&
    wait_for 8 probe "$primary" 720 minimum-count 6 >/dev/null &&
    minimum_title 'Fox Page' && requests_exact ||
    diagnostic_failure 'The centered native badge did not show six in the exact client.'

  phase='physical keyboard traversal to sixth close without activating'
  minimum_tab_until_focus close 'Fox Page' ||
    diagnostic_failure 'Twelve bounded native Tab steps did not prove sixth-close focus.'
  phase='physical keyboard close on exact active sixth rail control'
  minimum_title 'Fox Page' && requests_exact && key "$primary" space &&
    wait_for 8 minimum_title 'Echo Page' && requests_exact ||
    diagnostic_failure 'Verified sixth-close focus did not close Fox to the expected Echo tab.'
  for n in 0 1 2 3 4; do
    wait_for 8 minimum_row "$n" "${minimum_labels[n]}" ||
      diagnostic_failure "A surviving native rail caption $((n+1)) unexpectedly changed."
  done
  phase='minimum native badge paint and count after closing sixth tab'
  minimum_title 'Echo Page' && requests_exact &&
    wait_for 8 probe "$primary" 720 minimum-count 5 >/dev/null &&
    minimum_title 'Echo Page' && requests_exact ||
    diagnostic_failure 'The centered native badge did not show five in the exact client.'

  minimum_geometry && requests_exact && front "$primary" && key "$primary" alt+F4 &&
    wait_for 16 browser_gone && owns_wm && gone "$primary" ||
    fail 'The same minimum native client did not close normally.'
  wait "$browser" || fail 'The actual minimum browser process did not exit cleanly.'
  browser=''
  requests_exact || fail 'Minimum rail interactions changed the exact six requests.'
  printf '%s\n' 'Native 720×300: centered badges six and five; six painted tab captions; sixth selected by real pointer/keyboard and closed by keyboard, with no extra loopback requests.'
  exit 0
fi
front "$primary" && xdo windowsize "$primary" 900 620 ||
  diagnostic_failure 'Could not resize the owned native client.'
if [[ "$fixture_mode" == long-title-tooltip ]]; then
  phase='owned two-tab tooltip baseline'
  amber='Local browser fixture with a very long title Amber'
  green='Local browser fixture with a very long title Green'
  violet='Local browser fixture with a very long title Violet'
  visit "$primary" /alpha "$amber" &&
    key "$primary" ctrl+t && wait_for 10 title "$primary" Start &&
    visit "$primary" /beta "$green" &&
    wait_for 8 probe "$primary" 900 plain >/dev/null ||
    diagnostic_failure 'The two mounted native tabs or closed chrome did not settle.'
  edge=$(probe "$primary" 900 plain)
  x=76
  first=$((edge+24))
  second=$((edge+60))
  tooltip_outcome() {
    printf 'TOOLTIP_CHECK %s\n' "$1" >"$scratch/tooltip-check.log"
    return 1
  }
  tooltip_is() {
    local got
    : >"$scratch/paint-class.log"
    if ! got=$(probe "$primary" "$1" tooltip "$x" "$2" "$3" "$browser"); then
      if at "$primary"; then
        tooltip_outcome probe-unavailable-owner-present
      else
        tooltip_outcome probe-unavailable-owner-not-confirmed
      fi
      return 1
    fi
    if [[ $got != "$3" ]]; then
      if [[ $got == none ]]; then
        tooltip_outcome expected-title-not-recognized
      elif [[ $3 == none ]]; then
        tooltip_outcome fixture-title-still-recognized
      else
        tooltip_outcome different-fixture-title-recognized
      fi
      return 1
    fi
    at "$primary" || { tooltip_outcome owner-not-confirmed; return 1; }
    title "$primary" "$4" || { tooltip_outcome active-title-mismatch; return 1; }
    requests_exact || { tooltip_outcome request-ledger-mismatch; return 1; }
  }
  tooltip_phase() {
    phase=$1
    : >"$scratch/tooltip-check.log"
    : >"$scratch/paint-class.log"
  }
  tooltip_failure() {
    [[ ! -s $scratch/tooltip-check.log ]] || cat -- "$scratch/tooltip-check.log" >&2
    diagnostic_failure "$*"
  }
  move_to() { at "$primary" && xdo mousemove --window "$primary" "$x" "$1" && at "$primary"; }
  away() { at "$primary" && xdo mousemove --window "$primary" 290 410 && at "$primary"; }

  tooltip_phase 'wide first row neutral baseline'
  away && tooltip_is 900 "$first" none "$green" ||
    tooltip_failure 'The neutral wide baseline was not verified.'
  tooltip_phase 'wide first row pointer enter'
  move_to "$first" || tooltip_failure 'The first wide pointer move lost the owned client.'
  inset_tooltip_ab() {
    local got
    # Start from observed disappearance of the typed popup, not an OCR
    # miss or an elapsed delay. No input is delivered to a tooltip.
    if ! away || ! wait_for 8 tooltip_is 900 "$first" none "$green"; then
      printf '%s\n' 'TOOLTIP_AB inset not-attempted-neutral-unproved' >&2
      return
    fi
    printf '%s\n' 'TOOLTIP_AB neutral no-owned-typed-popup' >&2
    if ! at "$primary" ||
       ! xdo mousemove --window "$primary" 12 "$first" ||
       ! at "$primary"; then
      printf '%s\n' 'TOOLTIP_AB inset owner-lost-before-observation' >&2
      return
    fi
    inset_exact() {
      got=$(probe "$primary" 900 tooltip 12 "$first" amber "$browser" inset-ab) &&
        [[ $got == amber ]] && at "$primary" && title "$primary" "$green" && requests_exact
    }
    if wait_for 8 inset_exact; then
      printf '%s\n' 'TOOLTIP_AB inset exact-owned-suffix' >&2
    elif at "$primary" && title "$primary" "$green" && requests_exact; then
      # The probe logs only bounded surface categories, never OCR text.
      printf '%s\n' 'TOOLTIP_AB inset owned-suffix-unproved' >&2
      grep -E '^TOOLTIP_SURFACE [a-z-]+$' "$scratch/paint-class.log" >&2 || :
    else
      printf '%s\n' 'TOOLTIP_AB inset owner-title-or-ledger-changed' >&2
    fi
  }
  tooltip_phase 'wide first row exact hover title'
  if ! wait_for 8 tooltip_is 900 "$first" amber "$green"; then
    if grep -Fxq 'TOOLTIP_SURFACE owned-popup-text-not-exact' "$scratch/paint-class.log"; then
      # Both paths are non-accepting. Preserve the centered report before
      # probing a second location, then return the original failure.
      printf '%s\n' 'TOOLTIP_AB center owned-popup-text-not-exact' >&2
      probe "$primary" 900 tooltip "$x" "$first" amber "$browser" diagnose >/dev/null || :
      cp -- "$scratch/paint-class.log" "$scratch/center-paint-class.log"
      cp -- "$scratch/tooltip-check.log" "$scratch/center-tooltip-check.log"
      inset_tooltip_ab
      mv -- "$scratch/center-paint-class.log" "$scratch/paint-class.log"
      mv -- "$scratch/center-tooltip-check.log" "$scratch/tooltip-check.log"
    fi
    tooltip_failure 'The first wide full title was not verified.'
  fi
  tooltip_phase 'wide first row pointer departure'
  away && wait_for 8 tooltip_is 900 "$first" none "$green" ||
    tooltip_failure 'Wide first-row departure was not verified.'
  tooltip_phase 'wide second row pointer enter'
  move_to "$second" || tooltip_failure 'The second wide pointer move lost the owned client.'
  tooltip_phase 'wide second row exact hover title'
  wait_for 8 tooltip_is 900 "$second" green "$green" ||
    tooltip_failure 'The second wide full title was not verified.'

  tooltip_phase 'same active document renames and enters compact mode'
  point "$primary" 310 360 && key "$primary" k && wait_for 8 title "$primary" "$violet" &&
    width_is "$primary" 320 compact ||
    diagnostic_failure 'The running synthetic tab did not rename or enter compact mode.'
  edge=$(probe "$primary" 320 compact)
  summary=$((edge-18))
  tooltip_phase 'compact summary neutral baseline'
  away && tooltip_is 320 "$summary" none "$violet" ||
    tooltip_failure 'The neutral compact baseline was not verified.'
  tooltip_phase 'compact summary pointer enter'
  move_to "$summary" || tooltip_failure 'The compact pointer move lost the owned client.'
  tooltip_phase 'compact summary exact current hover title'
  wait_for 8 tooltip_is 320 "$summary" violet "$violet" ||
    tooltip_failure 'The renamed compact title was not verified.'
  tooltip_phase 'compact summary pointer departure'
  away && wait_for 8 tooltip_is 320 "$summary" none "$violet" ||
    tooltip_failure 'Compact departure was not verified.'
  tooltip_phase 'compact keyboard tab search'
  key "$primary" ctrl+shift+a && xdo type --clearmodifiers amber &&
    key "$primary" Down Return && wait_for 8 title "$primary" "$amber" &&
    wait_for 8 probe "$primary" 320 compact >/dev/null && requests_exact ||
    diagnostic_failure 'Keyboard-only tab search did not select the earlier mounted page.'

  phase='normal tooltip fixture close'
  front "$primary" && key "$primary" alt+F4 && wait_for 16 browser_gone &&
    owns_wm && gone "$primary" && wait "$browser" ||
    fail 'The isolated native browser did not close cleanly.'
  browser=''
  requests_exact || fail 'Tooltip fixture changed the request ledger.'
  printf '%s\n' 'Native long titles: two wide rows and the live compact title disclose the correct suffix without navigation.'
  exit 0
fi
phase='first loopback page'
visit "$primary" /alpha 'Alpha Page' || diagnostic_failure 'First visit/title/no-extra-request gate failed.'
phase='new tab after first loopback page'
key "$primary" ctrl+t && wait_for 10 title "$primary" Start ||
  diagnostic_failure 'Ctrl+T or new Start title failed after Alpha.'
phase='second loopback page'
visit "$primary" /beta 'Beta Page' || diagnostic_failure 'Second visit/title/no-extra-request gate failed.'
phase='new tab after second loopback page'
key "$primary" ctrl+t && wait_for 10 title "$primary" Start ||
  diagnostic_failure 'Ctrl+T or new Start title failed after Beta.'
phase='third loopback page and real paint'
visit "$primary" /cedar 'Cedar Page' &&
  wait_for 8 probe "$primary" 900 wide cedarpage >/dev/null &&
  wait_for 8 probe "$primary" 900 count 3 >/dev/null ||
  diagnostic_failure 'Third visit or actual branded card, count, toolbar and clipped content not observed.'
for item in '0 alphapage' '1 betapage' '2 cedarpage'; do
  read -r slot label <<<"$item"
  wait_for 8 row_hit "$primary" 900 "$slot" "$label" ||
    fail 'A logical tab did not paint in its exact native vertical rail row.'
done

phase='actual rail click and keyboard select existing views without a reload'
wait_for 8 row_hit "$primary" 900 1 betapage && point "$primary" "$hit_x" "$hit_y" &&
  wait_for 8 title "$primary" 'Beta Page' && requests_exact &&
  key "$primary" ctrl+l Tab Tab Tab Tab Tab space && wait_for 8 title "$primary" 'Alpha Page' &&
  requests_exact || fail 'Native vertical row keyboard/pointer selection changed the request ledger or owner.'

phase='wide Alpha paint before physical Menu press'
wait_for 8 probe "$primary" 900 wide alphapage >/dev/null ||
  diagnostic_failure 'The full active card did not settle before the Menu gesture.'
phase='one rounded frame around the title and tab count'
wait_for 8 probe "$primary" 900 rounded-card >/dev/null ||
  diagnostic_failure 'The title and counter do not share a rounded native outline.'
phase='physical press of the measured right-side Menu control'
# Exact owned 900px raster: Menu at x860–891/y44–73, title card at x141–261/y4–31.
point "$primary" 876 59 || diagnostic_failure 'The physical Menu click lost the owned foreground client.'
phase='native Menu is open after the physical right-side press'
wait_for 8 probe "$primary" 900 menu >/dev/null &&
  title "$primary" 'Alpha Page' && requests_exact ||
  diagnostic_failure 'The Menu did not paint or changed the selected page/request ledger.'
phase='Escape closes the physical Menu and restores full Alpha paint'
key "$primary" Escape && wait_for 8 probe "$primary" 900 wide alphapage >/dev/null &&
  title "$primary" 'Alpha Page' && requests_exact ||
  diagnostic_failure 'The physical Menu did not close cleanly or altered the selected page.'
phase='physical launch from the rounded native tab counter'
badge_point="$(probe "$primary" 900 badge-hit)" &&
  read -r badge_hit_x badge_hit_y <<<"$badge_point" &&
  [[ "$badge_hit_x" =~ ^[0-9]+$ && "$badge_hit_y" =~ ^[0-9]+$ ]] &&
  point "$primary" "$badge_hit_x" "$badge_hit_y" &&
  wait_for 8 probe "$primary" 900 picker >/dev/null &&
  title "$primary" 'Alpha Page' && requests_exact &&
  key "$primary" Escape && wait_for 8 probe "$primary" 900 wide alphapage >/dev/null ||
  diagnostic_failure 'The rounded native counter did not open and close the existing picker.'
phase='physical press of the measured title card'
point "$primary" 190 18 || diagnostic_failure 'The physical title card click lost the owned foreground client.'
phase='actual in-window picker after the physical title card press'
wait_for 8 probe "$primary" 900 picker >/dev/null &&
  title "$primary" 'Alpha Page' && requests_exact ||
  diagnostic_failure 'The picker did not paint its actual Recently closed control or changed the page.'
phase='Escape closes the in-window picker and restores Alpha card focus'
key "$primary" Escape && wait_for 8 probe "$primary" 900 wide-focused alphapage >/dev/null &&
  title "$primary" 'Alpha Page' && requests_exact ||
  diagnostic_failure 'The physical picker did not close cleanly or altered the selected page.'

phase='actual selected rail close never navigates or closes a different source'
wait_for 8 row_hit "$primary" 900 1 betapage && point "$primary" "$hit_x" "$hit_y" &&
  wait_for 8 title "$primary" 'Beta Page' &&
  edge=$(probe "$primary" 900 wide betapage) &&
  point "$primary" 231 "$((edge+8+36+16))" &&
  wait_for 8 title "$primary" 'Cedar Page' &&
  wait_for 8 row_hit "$primary" 900 0 alphapage &&
  wait_for 8 row_hit "$primary" 900 1 cedarpage && requests_exact ||
  fail 'Close did not remove only the selected native rail tab.'

phase='responsive boundary and existing compact behavior'
width_is "$primary" 719 compact &&
  width_is "$primary" 320 compact &&
  title "$primary" 'Cedar Page' &&
  key "$primary" ctrl+l Escape && key "$primary" ctrl+shift+a Escape &&
  wait_for 8 probe "$primary" 320 compact >/dev/null &&
  width_is "$primary" 720 wide cedarpage &&
  wait_for 8 row_hit "$primary" 720 1 cedarpage &&
  width_is "$primary" 1280 wide cedarpage &&
  wait_for 8 row_hit "$primary" 1280 1 cedarpage &&
  title "$primary" 'Cedar Page' && requests_exact ||
  fail 'Compact fallback, mounted page or wide rail failed to survive resizing.'

phase='normal owned close'
front "$primary" && key "$primary" alt+F4 &&
  wait_for 16 browser_gone && owns_wm && gone "$primary" ||
  fail 'The exact native window did not close normally.'
wait "$browser" || fail 'The actual browser process did not exit cleanly.'
browser=''
requests_exact || fail 'Normal close changed the request ledger.'
printf '%s\n' 'Native concept chrome and vertical tab rail: 900/1280 paint, physical controls, same mounted tabs, and 719/320/720 viewport transitions.'
