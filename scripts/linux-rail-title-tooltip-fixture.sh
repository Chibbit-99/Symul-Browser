#!/usr/bin/env bash
# Opt-in native tooltip smoke; run in a fresh authenticated private Xvfb only.
# xvfb-run -a -s '-screen 0 1400x900x24 -nolisten tcp -dpi 96' \
#   bash scripts/linux-rail-title-tooltip-fixture.sh /exact/symul /exact/libcef.so [light|dark]
set -euo pipefail
umask 077
phase=prerequisites
fail() { printf 'RAIL_TOOLTIP_NO_GO_%s\n' "$phase"; exit 1; }
exec 2>/dev/null
(( $# == 2 || $# == 3 )) || fail
theme=${3:-light}
[[ $theme == light || $theme == dark ]] || fail
[[ $UID != 0 && "$UID" == "$EUID" && $(id -g) == "$(id -rg)" ]] ||
  fail 'Run with the ordinary unprivileged user.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.0)?$ && -f ${XAUTHORITY:-} ]] ||
  fail 'An authenticated dedicated Xvfb display is required.'
for name in python3 openbox xdotool xwininfo timeout realpath mktemp tesseract import; do
  command -v "$name" >/dev/null || fail 'A declared fixture dependency is unavailable.'
done
binary=$(realpath -e -- "$1") && lib=$(realpath -e -- "$2") &&
  [[ $binary == /*/symul && -x $binary && $lib == /*/libcef.so && -f $lib ]] ||
  fail 'Expected the ordinary build and exact CEF runtime path.'
runtime=${lib%/*}
[[ -f $runtime/resources.pak && -d $runtime/locales ]] || fail 'Incomplete pinned CEF resources.'
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
[[ -r $here/linux-offline-x11-ready.py ]] || fail 'The native readiness helper is unavailable.'

phase=private_display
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
assert auth.is_file() and auth.stat().st_uid == os.geteuid() and not auth.stat().st_mode & 0o077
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

scratch=$(mktemp -d /tmp/symul-rail-tooltip.XXXXXXXX)
mkdir -m 700 "$scratch"/{home,tmp,run}
export TMPDIR="$scratch/tmp" LC_ALL=C.UTF-8
browser='' server='' wm=''
cleanup() {
  local pid
  for pid in "$browser" "$server" "$wm"; do
    [[ -n $pid ]] || continue
    if jobs -pr | grep -Fxq -- "$pid"; then kill "$pid" 2>/dev/null || true; fi
    wait "$pid" 2>/dev/null || true
  done
  rm -rf -- "$scratch"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
phase=private_wm
env -i PATH=/usr/bin:/bin HOME="$scratch/home" DISPLAY="$DISPLAY" XAUTHORITY="$XAUTHORITY" \
  timeout -k 2s 110s python3 -I -B "$here/linux-offline-x11-ready.py" start "$scratch/wm.ready" /usr/bin/openbox \
  >"$scratch/wm.log" 2>&1 &
wm=$!
wait_for() {
  local until=$((SECONDS + $1)); shift
  while (( SECONDS < until )); do "$@" && return 0; sleep 0.15; done
  return 1
}
owns_wm() {
  local pid
  [[ -s $scratch/wm.ready ]] && kill -0 "$wm" 2>/dev/null || return 1
  read -r pid <"$scratch/wm.ready"
  [[ $pid =~ ^[1-9][0-9]{0,9}$ ]] &&
    timeout -k 1s 3s python3 -I -B "$here/linux-offline-x11-ready.py" verify "$pid" >/dev/null 2>&1
}
wait_for 16 owns_wm || fail

alpha='Alpha notebook has a synthetic long description ending in ALPHA WITNESS'
beta='Beta notebook has a different synthetic description ending in BRAVO WITNESS'
updated='Alpha notebook now has a different synthetic title ending in CHARLIE WITNESS'
restricted='Alpha notebook now has a different synthetic title ending in https://hidden.test/private DELTA WITNESS'
phase=local_server
python3 -I -B - "$scratch" "$alpha" "$beta" "$updated" "$restricted" >"$scratch/server.log" 2>&1 <<'PY' &
from html import escape
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import json
import sys

root = Path(sys.argv[1])
alpha, beta, updated, restricted = sys.argv[2:]
ledger = root / "ledger"
ledger.touch(exist_ok=False)

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        wanted = self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        pages = {"/alpha": alpha, "/beta": beta}
        route = self.path if wanted and self.path in pages else "unexpected"
        with ledger.open("a", encoding="ascii") as file:
            print(route, file=file)
        if route == "unexpected":
            self.send_error(409)
            return
        transitions = json.dumps({"v": updated, "x": restricted} if route == "/alpha" else {})
        data = (f"<!doctype html><meta charset=utf-8><title>{escape(pages[route])}</title>"
                '<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">'
                '<style>html,body{margin:0;width:100%;height:100%;background:#1d7358}</style>'
                '<body tabindex="0">'
                '<script>document.addEventListener("keydown", e => {'
                f'const next = {transitions};'
                'if(e.isTrusted && e.target === document.body && document.activeElement === document.body &&'
                '!e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey && Object.hasOwn(next,e.key))'
                'document.title=next[e.key];});</script>').encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Security-Policy",
                         "default-src 'none'; img-src data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

with HTTPServer(("127.0.0.1", 0), Handler) as server:
    staging = root / "port.tmp"
    staging.write_text(f"{server.server_port}\n", encoding="ascii")
    staging.replace(root / "port")
    server.serve_forever()
PY
server=$!
wait_for 5 test -s "$scratch/port" || fail
read -r port <"$scratch/port"
[[ $port =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) || fail
route="http://127.0.0.1:$port"
ledger_exact() { [[ $(cat -- "$scratch/ledger") == $'/alpha\n/beta' ]]; }

phase=ordinary_exact_owner
env -i PATH=/usr/bin:/bin HOME="$scratch/home" TMPDIR="$scratch/tmp" XDG_RUNTIME_DIR="$scratch/run" LC_ALL=C.UTF-8 \
  DISPLAY="$DISPLAY" XAUTHORITY="$XAUTHORITY" SYMUL_CEF_RESOURCES="$runtime" SYMUL_CHROME_THEME="$theme" \
  LD_PRELOAD="$lib" LD_LIBRARY_PATH="$runtime" "$binary" "--start-url=$route/alpha" >"$scratch/browser.log" 2>&1 &
browser=$!
xdo() { timeout -k 1s 3s xdotool "$@"; }
owned() { [[ $1 =~ ^[1-9][0-9]{0,11}$ && $(xdo getwindowpid "$1") == "$browser" ]]; }
find() {
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name '^Symul \|' || true)
  (( ${#hits[@]} == 1 )) && owned "${hits[0]}" && win=${hits[0]}
}
at() { owns_wm && owned "$win" && [[ $(xdo getactivewindow) == "$win" && $(xdo getwindowfocus -f) == "$win" ]]; }
title() { at && [[ $(xdo getwindowname "$win") == "Symul | $1" ]]; }
key() { at && xdo key --clearmodifiers "$@"; }
move() { at && xdo mousemove --window "$win" "$1" "$2" && at; }
pointer_on_owner() {
  at && timeout -k 1s 3s python3 -I -B - "$win" <<'PY'
import ctypes as c
import sys

x = c.CDLL("libX11.so.6")
p, w, i, u = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], p
x.XCloseDisplay.argtypes = [p]
x.XDefaultRootWindow.argtypes, x.XDefaultRootWindow.restype = [p], w
x.XQueryPointer.argtypes = [p, w, c.POINTER(w), c.POINTER(w)] + [c.POINTER(i)] * 4 + [c.POINTER(u)]
x.XQueryPointer.restype = i
owner = int(sys.argv[1])
d = x.XOpenDisplay(None)
assert d
try:
    root = x.XDefaultRootWindow(d)
    xid = root
    for _ in range(12):
        if xid == owner:
            break
        out, child, px, py, lx, ly, mask = w(), w(), i(), i(), i(), i(), u()
        assert x.XQueryPointer(d, xid, c.byref(out), c.byref(child), c.byref(px), c.byref(py),
                               c.byref(lx), c.byref(ly), c.byref(mask))
        assert out.value == root and child.value
        xid = child.value
    assert xid == owner
finally:
    x.XCloseDisplay(d)
PY
}
press() { move 260 460 && sleep 0.25 && move "$1" "$2" && pointer_on_owner && at && xdo click 1 && at; }
wait_for 20 find && wait_for 7 title "$alpha" &&
  at && xdo windowsize "$win" 900 620 && at && xdo windowmove "$win" 48 70 || fail
key ctrl+t && wait_for 8 title Start &&
  key ctrl+l ctrl+a && at && xdo type --clearmodifiers "$route/beta" &&
  key Return && wait_for 10 title "$beta" && ledger_exact || fail

# Measure the synthetic page's first solid stripe on both sides of the rail
# from the owned client before computing row centers. Never save raw pixels.
edge_for() {
  local width=$1 x=$2 expected=$3 probe
  at || return 1
  probe=$(timeout 4s xwininfo -id "$win") || return 1
  grep -Eq "Width:[[:space:]]+${width}$" <<<"$probe" || return 1
  timeout 5s import -window "$win" -crop "5x180+$x+0" -depth 8 rgb:- |
    python3 -I -B -c '
import sys
data=sys.stdin.buffer.read()
assert len(data)==5*180*3
green=b"\x1d\x73\x58"*5
edges=[y for y in range(38,155) if data[y*15:(y+10)*15] == green*10]
if sys.argv[1] == "none":
    assert not edges
else:
    assert edges
    print(edges[0])
' "$expected"
}
read_edge() { edge=$(edge_for 900 174 present) && edge_for 900 5 none && (( edge > 38 && edge < 154 )); }
wait_for 7 read_edge || fail
row_x=64
row_a=$((edge+24))
row_b=$((edge+60))
crop_here() {
  local point gx gy
  at && point=$(xdo getmouselocation --shell) || return 1
  gx=$(sed -n 's/^X=//p' <<<"$point")
  gy=$(sed -n 's/^Y=//p' <<<"$point")
  [[ $gx =~ ^[0-9]{1,4}$ && $gy =~ ^[0-9]{1,4}$ ]] || return 1
  (( gx >= 32 && gx + 728 < 1400 && gy + 98 < 900 )) || return 1
  crop="760x80+$((gx-32))+$((gy+16))"
}
ocr() {
  at && timeout 4s import -window root -crop "$crop" -resize 300% png:- |
    timeout 5s tesseract stdin stdout --psm 11 2>/dev/null |
    tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9'
}
sees() { local words; words=$(ocr) && [[ $words == *"$1"* ]]; }
hover() {
  local y=$1 needle=$2
  move 260 460 && sleep 0.25 && move "$row_x" "$y" && crop_here &&
    wait_for 7 sees "$needle" && ledger_exact
}
snap() { at && timeout 4s import -window root -crop "$crop" -depth 8 rgb:- | sha256sum; }
stable_no_tip() {
  local y=$1 baseline now words
  move "$row_x" "$y" && crop_here && move 260 460 && sleep 0.4 || return 1
  baseline=$(snap) || return 1
  move "$row_x" "$y" && sleep 1.5 || return 1
  now=$(snap) || return 1
  [[ $baseline == "$now" ]] && words=$(ocr) && [[ $words != *witness* ]] && ledger_exact
}
phase=background_title
hover "$row_a" alphawitness && title "$beta" || fail
phase=selected_title
hover "$row_b" bravowitness && title "$beta" || fail
phase=title_update
press "$row_x" "$row_a" && wait_for 8 title "$alpha" &&
  press 346 420 && key v && wait_for 8 title "$updated" &&
  hover "$row_a" charliewitness && title "$updated" || fail
phase=restricted_title
press 346 420 && key x && wait_for 8 title "$restricted" &&
  stable_no_tip "$row_a" || fail
phase=retired_row
press "$row_x" "$row_b" && wait_for 8 title "$beta" &&
  key ctrl+w && wait_for 8 title "$restricted" && stable_no_tip "$row_b" || fail
phase=compact_no_rail
at && xdo windowsize "$win" 719 620 || fail
wait_for 7 edge_for 719 5 present >/dev/null && stable_no_tip "$row_a" &&
  title "$restricted" || fail
printf 'RAIL_TOOLTIP_NATIVE_SYNTHETIC_PASS\n'
