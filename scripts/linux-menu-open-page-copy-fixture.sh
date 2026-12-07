#!/usr/bin/env bash
# Native Open page in new tab acceptance under an authenticated private Xvfb.
set -euo pipefail
umask 077
phase='owned fixture startup'
fail() { printf 'Open page (%s): %s\n' "$phase" "$*" >&2; exit 1; }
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

scratch=$(mktemp -d /tmp/symul-open-page-XXXXXXXX)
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
    printf 'Open page failed at %s.\n' "$phase" >&2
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
source_visits = 0
routes = {"/before": "Before Page", "/side": "Side Page",
          "/query?fixture=synthetic": "Query Page", "/fragment": "Fragment Page",
          "/form": "Form Page", "/failed": "Failed Page",
          **{f"/cap{i}": f"Cap Page {i}" for i in range(1, 6)}}
class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def serve_fixture(self):
        global source_visits
        host_ok = self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        address, title, form, status = "unexpected", "Unexpected", "", 409
        if host_ok and self.command == "GET" and self.path in routes:
            address, title, status = self.path, routes[self.path], 200
            if address == "/form":
                form = '<form action="/posted" method="post"><input type="hidden" name="fixture" value="synthetic"><button>Submit fixture</button></form>'
            if address == "/failed":
                status = 404
        elif host_ok and self.command == "POST" and self.path == "/posted":
            length = self.headers.get("Content-Length")
            if length == "17" and self.rfile.read(17) == b"fixture=synthetic":
                address, title, status = "/posted", "Posted Page", 200
        with lock:
            if host_ok and self.command == "GET" and self.path == "/source":
                source_visits += 1
                address, status = "/source", 200
                title = "Original Page" if source_visits == 1 else "Fresh Page"
                form = """
<input id="draft" aria-label="Synthetic draft" autocomplete="off">
<script>
const field = document.getElementById("draft");
const initial = document.title;
document.addEventListener("input", event => {
    if (event.isTrusted && event.target === field && initial === "Original Page"
            && field.value === "keep this synthetic draft") document.title = "Original Draft";
});
document.addEventListener("keydown", event => {
    if (!event.isTrusted || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey
            || event.key !== "k" || event.target === field) return;
    if (initial === "Original Page" && field.value === "keep this synthetic draft")
        document.title = "Original Retained";
    if (initial === "Fresh Page" && field.value === "") document.title = "Fresh Empty";
});
</script>
"""
            with log.open("a", encoding="ascii") as out:
                print(f"{self.command} {address}", file=out)
        body = f"""<!doctype html><meta charset=utf-8><title>{title}</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<meta http-equiv=Content-Security-Policy content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:; form-action 'self'">
<style>html,body {{margin:0;width:100%;height:100%;background:#1d7358}}
form,#draft {{position:absolute;top:220px;left:28px;width:160px}}</style>
<body tabindex="0">{form}</body>""".encode("ascii")
        self.send_response(status)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    do_GET = serve_fixture
    do_POST = serve_fixture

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
if expected_width not in (320, 599, 600) or not 0 < xid < 2**32:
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
        if base not in (86, 87):
            raise SystemExit(f"invalid closed-page base {base}")
        if mode == "pointer":
            px, py, held = map(int, sys.argv[5:8])
            child, rx, ry, winx, winy, mask = wid(), ii(), ii(), ii(), ii(), uu()
            same = x.XQueryPointer(d, xid, c.byref(root), c.byref(child), c.byref(rx),
                                   c.byref(ry), c.byref(winx), c.byref(winy), c.byref(mask))
            assert same and (winx.value, winy.value) == (px, py)
            assert bool(mask.value & (1 << 8)) == bool(held)
        else:
            if edge != base + 102:
                raise SystemExit(f"wrong Menu height: {edge-base}")
            if mode == "command" and expected_width == 600:
                print(*word_box(pixels(418, edge-30, 154, 25),
                                418, edge-30, "openpageinnewtab"))
            elif mode == "absent" and expected_width >= 599:
                if any(p != 0xF3F2F8 for row in pixels(423, edge-28, 140, 22) for p in row):
                    raise SystemExit("the exact otherwise empty extra menu area is not blank")
            elif mode == "compact" and expected_width == 320:
                word_box(pixels(244, base+4, 63, 28), 244, base+4, "mute")
            else:
                raise SystemExit("invalid Menu witness")
finally:
    x.XCloseDisplay(d)
PROBE
}

declare -a wanted=()
requests_exact() { printf '%s\n' "${wanted[@]}" | cmp -s - "$scratch/requests"; }
closed() {
  observed=$(probe "$1" "$2") && [[ "$observed" == 86 || "$observed" == 87 ]]
}
visit() {
  local window=$1 width=$2 route=$3 caption=$4 ledger=$5
  key "$window" ctrl+l ctrl+a && at "$window" &&
    xdo type --clearmodifiers "$root/$route" && key "$window" Return &&
    wait_for 10 title "$window" "$caption" && wait_for 8 closed "$window" "$width" || return 1
  wanted+=("GET $ledger")
  requests_exact
}
menu() {
  wait_for 8 closed "$1" "$2" || return 1
  closed_base=$observed
  key "$1" alt+f
}
measure_hit() {
  local result
  result=$(probe "$1" 600 "$closed_base" command) && [[ "$result" =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r hit_x hit_y <<<"$result"
}
no_command() {
  menu "$1" 600 && wait_for 8 probe "$1" 600 "$closed_base" absent &&
    key "$1" Escape && wait_for 8 closed "$1" 600 && requests_exact
}
window_size() {
  at "$1" && xdo windowsize "$1" "$2" 620 && wait_for 8 closed "$1" "$2"
}

phase='seed a finished primary document with an exact trusted text draft'
wait_for 24 find_title Start || fail 'Missing the exact original Start.'
primary=$found
front "$primary" && xdo windowsize "$primary" 600 620 &&
  visit "$primary" 600 before 'Before Page' /before &&
  visit "$primary" 600 source 'Original Page' /source &&
  point "$primary" 72 "$((observed+230))" && at "$primary" &&
  xdo type --clearmodifiers 'keep this synthetic draft' &&
  wait_for 8 title "$primary" 'Original Draft' || fail 'Could not seed exact page and draft.'

phase='unchanged compact 320 and exact 599 cutoff with the same source'
window_size "$primary" 320 && menu "$primary" 320 &&
  wait_for 8 probe "$primary" 320 "$closed_base" compact &&
  key "$primary" Escape && wait_for 8 closed "$primary" 320 &&
  window_size "$primary" 599 && menu "$primary" 599 &&
  wait_for 8 probe "$primary" 599 "$closed_base" absent &&
  key "$primary" Escape && wait_for 8 closed "$primary" 599 &&
  title "$primary" 'Original Draft' && requests_exact || fail 'Narrow stock controls or scope changed.'

phase='seed an exact distinct normal second window without changing either source'
point "$primary" 48 445 && key "$primary" ctrl+n && wait_for 10 find_title Start ||
  fail 'Could not open the ordinary secondary window.'
secondary=$found
[[ "$secondary" != "$primary" ]] && owners_are && front "$secondary" &&
  xdo windowsize "$secondary" 600 620 &&
  visit "$secondary" 600 side 'Side Page' /side ||
  fail 'Could not attest the exact independent window.'

phase='deactivate and reactivate while an actual old Menu press is held'
front "$primary" && window_size "$primary" 600 && menu "$primary" 600 &&
  wait_for 8 measure_hit "$primary" && requests_exact ||
  fail 'Could not measure the fresh native command at exactly 600.'
stale_x=$hit_x
stale_y=$hit_y
at "$primary" && xdo mousemove --window "$primary" "$stale_x" "$stale_y" &&
  probe "$primary" 600 "$closed_base" pointer "$stale_x" "$stale_y" 0 ||
  fail 'Old command did not own the exact pointer.'
held_window=$primary
xdo mousedown 1 &&
  probe "$primary" 600 "$closed_base" pointer "$stale_x" "$stale_y" 1 &&
  front "$secondary" && title "$secondary" 'Side Page' && front "$primary" &&
  wait_for 8 probe "$primary" 600 "$closed_base" absent &&
  probe "$primary" 600 "$closed_base" pointer "$stale_x" "$stale_y" 1 ||
  fail 'Owner change did not retire the old painted control before release.'
# Raw keys keep Button1 down. The ordinary helper with --clearmodifiers
# releases held mouse input. Require an exact new painted hit while still held.
at "$primary" && xdo key Escape && wait_for 8 closed "$primary" 600 &&
  probe "$primary" 600 "$closed_base" pointer "$stale_x" "$stale_y" 1 &&
  at "$primary" && xdo key alt+f && wait_for 8 measure_hit "$primary" &&
  [[ "$hit_x $hit_y" == "$stale_x $stale_y" ]] &&
  probe "$primary" 600 "$closed_base" pointer "$stale_x" "$stale_y" 1 &&
  requests_exact || fail 'Did not witness the new command under the unchanged old press.'
at "$primary" && xdo mouseup 1 || fail 'Could not release the old owned press.'
held_window=''
probe "$primary" 600 "$closed_base" pointer "$stale_x" "$stale_y" 0 &&
  wait_for 8 measure_hit "$primary" &&
  title "$primary" 'Original Draft' && title "$secondary" 'Side Page' &&
  owners_are && requests_exact && key "$primary" Escape &&
  wait_for 8 closed "$primary" 600 || fail 'A stale release activated the replacement command or changed an owner.'

phase='fresh pointer activation opens one new tab and an empty new document'
menu "$primary" 600 && wait_for 8 measure_hit "$primary" &&
  point "$primary" "$hit_x" "$hit_y" && wait_for 10 title "$primary" 'Fresh Page' &&
  wait_for 8 closed "$primary" 600 || fail 'Physical fresh open did not create the new page.'
wanted+=('GET /source')
requests_exact && title "$secondary" 'Side Page' && owners_are &&
  point "$primary" 72 450 && key "$primary" k && wait_for 8 title "$primary" 'Fresh Empty' &&
  key "$primary" ctrl+w && wait_for 10 title "$primary" 'Original Draft' &&
  wait_for 8 closed "$primary" 600 && point "$primary" 72 450 && key "$primary" k &&
  wait_for 8 title "$primary" 'Original Retained' && requests_exact ||
  fail 'A document/draft leaked, the source remounted, or the request ledger changed.'

phase='independent physical keyboard Menu activation uses the same exact fresh destination'
menu "$primary" 600 && wait_for 8 measure_hit "$primary" ||
  fail 'The correct wide command did not return for a new presentation.'
# Start at focused New. Traversal keeps prior commands in their stock order,
# then reaches the appended row control after Focus timer.
key "$primary" Tab Tab Tab Tab Tab Tab Tab Tab Tab Return &&
  wait_for 10 title "$primary" 'Fresh Page' && wait_for 8 closed "$primary" 600 ||
  fail 'Native Menu key traversal did not activate the independently painted command.'
wanted+=('GET /source')
requests_exact && point "$primary" 72 450 && key "$primary" k &&
  wait_for 8 title "$primary" 'Fresh Empty' && key "$primary" ctrl+w &&
  wait_for 10 title "$primary" 'Original Retained' && title "$secondary" 'Side Page' &&
  owners_are && requests_exact || fail 'Keyboard open was not exactly one independent fresh tab.'

phase='fast tab cap refuses the command with six independently loaded receipts'
for i in 1 2 3 4 5; do
  key "$primary" ctrl+t && wait_for 10 title "$primary" Start &&
    visit "$primary" 600 "cap$i" "Cap Page $i" "/cap$i" || fail 'A cap tab is missing.'
done
point "$primary" 72 450 && key "$primary" ctrl+1 &&
  wait_for 8 title "$primary" 'Original Retained' &&
  no_command "$primary" && title "$secondary" 'Side Page' && requests_exact ||
  fail 'The still-owned source offered a fresh open at the six-tab boundary.'
# Free a separate tab using stock input so cap cannot explain the next negatives.
point "$primary" 72 450 && key "$primary" ctrl+6 &&
  wait_for 8 title "$primary" 'Cap Page 5' && key "$primary" ctrl+w &&
  wait_for 8 title "$primary" 'Cap Page 4' && point "$primary" 72 450 && key "$primary" ctrl+1 &&
  wait_for 8 title "$primary" 'Original Retained' &&
  menu "$primary" 600 && wait_for 8 measure_hit "$primary" &&
  key "$primary" Escape && wait_for 8 closed "$primary" 600 && requests_exact ||
  fail 'Could not positively establish an ordinary live slot again.'

phase='reject query, fragment, failed and real POST current entries'
visit "$primary" 600 'query?fixture=synthetic' 'Query Page' '/query?fixture=synthetic' &&
  no_command "$primary" &&
  visit "$primary" 600 'fragment#section' 'Fragment Page' '/fragment' &&
  no_command "$primary" &&
  visit "$primary" 600 failed 'Failed Page' /failed && no_command "$primary" &&
  visit "$primary" 600 form 'Form Page' /form &&
  point "$primary" 72 "$((observed+232))" && wait_for 10 title "$primary" 'Posted Page' &&
  wait_for 8 closed "$primary" 600 || fail 'A known ineligible document was not established or blocked.'
wanted+=('POST /posted')
requests_exact && no_command "$primary" && title "$secondary" 'Side Page' &&
  owners_are && requests_exact || fail 'A non-replayable or secondary entry affected the request ledger.'

# Use the stock Openbox close gesture, not xdotool windowclose, which
# directly destroys the X window and skips the normal CEF close path.
phase='send the normal close gesture to the exact secondary'
front "$secondary" && title "$secondary" 'Side Page' && key "$secondary" alt+F4 ||
  fail 'Could not send the normal close gesture to the owned secondary.'
phase='confirm the secondary XID disappeared'
wait_for 12 gone "$secondary" || fail 'The secondary XID survived the normal close gesture.'
phase='confirm the exact primary and ledger survived the secondary close'
front "$primary" && title "$primary" 'Posted Page' ||
  fail 'The expected surviving primary title, focus or ownership did not match.'
requests_exact || fail 'Closing the secondary changed the exact request ledger.'
phase='send the normal close gesture to the exact surviving primary'
key "$primary" alt+F4 || fail 'Could not send the normal close gesture to the owned primary.'
phase='confirm the browser exited normally and both exact native windows are gone'
wait_for 16 browser_gone || fail 'Browser did not terminate after closing the last window.'
owns_wm && gone "$secondary" && gone "$primary" ||
  fail 'Could not independently confirm both native windows are gone.'
wait "$browser" || fail 'The original browser process exited unsuccessfully.'
browser=''
phase='confirm the exact request ledger after both normal closes'
requests_exact || fail 'A normal close changed the exact synthetic request ledger.'
printf '%s\n' 'Open page in new tab: scoped fresh GET, compact/cap gates, two owners, stale physical owner loss and ineligible sources'
