#!/usr/bin/env bash
# Opt-in native tooltip smoke; run in a fresh authenticated private Xvfb only.
# xvfb-run -a -s '-screen 0 1400x900x24 -nolisten tcp -dpi 96' \
#   bash scripts/linux-rail-title-tooltip-fixture.sh /exact/symul /exact/libcef.so [light|dark]
set -euo pipefail
umask 077
phase=prerequisites
fail() { printf 'RAIL_TOOLTIP_NO_GO_%s\n' "$phase"; exit 1; }
exec 2>/dev/null
diagnostic=0
if (( $# == 4 )) && [[ $4 == --diagnose ]]; then
  diagnostic=1
  set -- "$1" "$2" "$3"
fi
(( $# == 2 || $# == 3 )) || fail
(( ! diagnostic )) || command -v xprop >/dev/null || fail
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
# One read-only measurement pass on each of the two stock controls. Keep
# this diagnostic separate from the existing full native acceptance path.
diag_ocr() {
  local wid=$1 bounds=$2 normalized psm
  for psm in 7 11; do
    normalized=$(timeout 3s import -window "$wid" -crop "$bounds" -resize 300% png:- |
      timeout 4s tesseract stdin stdout --psm "$psm" 2>/dev/null |
      tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9') || continue
    printf '%s\n' "$normalized"
  done
}
typed_popup() {
  # Pinned Ozone X11 creates native tooltip windows directly under the root.
  # Do not recurse through Openbox frame/internal children.
  timeout -k 1s 5s python3 -I -B - "$browser" <<'PY'
import re
import subprocess
import sys

def stop(code):
    print(code, flush=True)
    raise SystemExit(2)

def read(stage, tool, *args):
    try:
        data = subprocess.run(["/usr/bin/" + tool, *args], capture_output=True,
                              timeout=0.65, check=True).stdout
    except subprocess.TimeoutExpired:
        stop(stage + "_TIMEOUT")
    except (OSError, subprocess.CalledProcessError):
        stop(stage + "_READ")
    return data.decode("ascii", "replace")

pid = int(sys.argv[1])
tree = read("ROOT", "xwininfo", "-root", "-children")
if len(tree) > 16384:
    stop("ROOT_SIZE")
header = re.findall(r"(?m)^[ \t]+([0-9]{1,4}) child(?:ren)?[:.]?[ \t]*$", tree)
ids = re.findall(r"(?m)^[ \t]+(0x[0-9a-fA-F]{1,8})[ \t]", tree)
if len(header) != 1 or int(header[0]) != len(ids) or len(set(ids)) != len(ids):
    stop("ROOT_FORMAT")
if len(ids) > 48:
    stop("ROOT_COUNT")

found = []
for xid in ids:
    props = read("PROP", "xprop", "-id", xid, "_NET_WM_WINDOW_TYPE", "_NET_WM_PID")
    kind = [line for line in props.splitlines() if line.startswith("_NET_WM_WINDOW_TYPE")]
    if len(kind) != 1:
        stop("PROP_FORMAT")
    kind = kind[0]
    if re.fullmatch(r"_NET_WM_WINDOW_TYPE:[ \t]*(?:not found|no such atom on any window)\.", kind):
        continue
    if not kind.startswith("_NET_WM_WINDOW_TYPE(ATOM) = "):
        stop("PROP_FORMAT")
    if "_NET_WM_WINDOW_TYPE_TOOLTIP" not in kind:
        continue
    info = read("INFO", "xwininfo", "-id", xid, "-stats")
    states = re.findall(r"(?m)^[ \t]*Map State:[ \t]*(IsViewable|IsUnMapped|IsUnviewable)$", info)
    if len(states) != 1:
        stop("INFO_FORMAT")
    if states[0] != "IsViewable":
        continue
    if kind != "_NET_WM_WINDOW_TYPE(ATOM) = _NET_WM_WINDOW_TYPE_TOOLTIP":
        stop("TIP_TYPE")
    if not re.search(r"(?m)^_NET_WM_PID\(CARDINAL\) = " + str(pid) + r"$", props):
        stop("TIP_PID")
    if not re.search(r"(?m)^[ \t]*Override Redirect State:[ \t]*yes$", info):
        stop("TIP_OVERRIDE")
    keys = ("Absolute upper-left X", "Absolute upper-left Y", "Width", "Height")
    fields = [re.findall(r"(?m)^[ \t]*" + k + r":[ \t]*(-?[0-9]{1,6})$", info)
              for k in keys]
    if any(len(field) != 1 for field in fields):
        stop("TIP_GEOMETRY")
    found.append(tuple(int(field[0]) for field in fields))
if len(found) > 1:
    stop("TIP_MULTIPLE")
if found:
    print(*found[0])
PY
}
popup_probe_failed() {
  local which=$1 phase=$2 rc=$3 code=$4
  if [[ $rc == 124 || $rc == 137 ]]; then
    code=DEADLINE
  elif [[ $rc == 2 ]]; then
    case "$code" in
      ROOT_READ|ROOT_TIMEOUT|ROOT_SIZE|ROOT_FORMAT|ROOT_COUNT|\
      PROP_READ|PROP_TIMEOUT|PROP_FORMAT|INFO_READ|INFO_TIMEOUT|INFO_FORMAT|\
      TIP_TYPE|TIP_PID|TIP_OVERRIDE|TIP_GEOMETRY|TIP_MULTIPLE) ;;
      *) code=PROTOCOL ;;
    esac
  else
    code=PROTOCOL
  fi
  printf 'TIP_%s_%s_POPUP_%s\n' "$which" "$phase" "$code"
}
point_info() {
  local loc client geom_x geom_y
  at && pointer_on_owner && loc=$(xdo getmouselocation --shell) &&
    client=$(timeout 3s xwininfo -id "$win") || return 1
  global_x=$(sed -n 's/^X=//p' <<<"$loc")
  global_y=$(sed -n 's/^Y=//p' <<<"$loc")
  geom_x=$(sed -n 's/^[[:space:]]*Absolute upper-left X:[[:space:]]*//p' <<<"$client")
  geom_y=$(sed -n 's/^[[:space:]]*Absolute upper-left Y:[[:space:]]*//p' <<<"$client")
  [[ $global_x =~ ^[0-9]{1,4}$ && $global_y =~ ^[0-9]{1,4}$ &&
     $geom_x =~ ^[0-9]{1,4}$ && $geom_y =~ ^[0-9]{1,4}$ &&
     $(xdo getactivewindow) == "$win" ]] &&
    (( global_x == geom_x+$1 && global_y == geom_y+$2 ))
}
diag_target() {
  local which=$1 tx=$2 ty=$3 needle=$4 marker=$5 row=$6
  local before after typ rect payload x y w h root_crop baseline
  # Read the actual row caption, not just the colored rail/page seam.
  move 260 460 && sleep 0.3 && at || return 1
  if [[ $row == alpha ]]; then
    payload=$(diag_ocr "$win" "116x28+9+$((ty-14))")
    if [[ $payload != *alpha* ]]; then
      printf 'TIP_%s_ROW_CAPTION_NOT_PROVED\n' "$which"; return 1
    fi
  fi
  typ=$(typed_popup) || { popup_probe_failed "$which" BASE "$?" "$typ"; return 1; }
  if [[ -n $typ ]]; then printf 'TIP_%s_BASE_ALREADY_HAS_POPUP\n' "$which"; return 1; fi

  move "$tx" "$ty" && point_info "$tx" "$ty" ||
    { printf 'TIP_%s_POINTER_NOT_PROVED\n' "$which"; return 1; }
  # Use the actual cursor anchor rather than inferring y+16, which clips
  # the pinned y+15 top. The fallback also covers an Aura-in-client surface.
  if (( global_x < 30 || global_x+740 > 1400 || global_y+110 > 900 )); then
    printf 'TIP_%s_POINTER_CROP_OUTSIDE\n' "$which"; return 1
  fi
  root_crop="750x105+$((global_x-20))+$((global_y+4))"
  move 260 460 && sleep 0.4 || return 1
  crop=$root_crop
  before=$(snap) || { printf 'TIP_%s_BASE_CROP_FAILED\n' "$which"; return 1; }
  baseline=$(diag_ocr root "$root_crop")
  if [[ $baseline == *"$needle"* ]]; then
    printf 'TIP_%s_BASE_NOT_INERT\n' "$which"; return 1
  fi

  move "$tx" "$ty" && point_info "$tx" "$ty" ||
    { printf 'TIP_%s_POINTER_NOT_PROVED\n' "$which"; return 1; }
  sleep 1
  at && ledger_exact && point_info "$tx" "$ty" ||
    { printf 'TIP_%s_OWNER_CHANGED\n' "$which"; return 1; }
  typ=$(typed_popup) || { popup_probe_failed "$which" AFTER "$?" "$typ"; return 1; }
  if [[ -n $typ ]]; then
    read -r x y w h <<<"$typ"
    if ! (( w >= 20 && w <= 720 && h >= 12 && h <= 120 &&
         x >= global_x-20 && x <= global_x+45 &&
         y >= global_y-10 && y <= global_y+45 &&
         x+w <= 1400 && y+h <= 900 )); then
      printf 'TIP_%s_TYPED_POPUP_OUTSIDE_EXPECTED_BOUNDS\n' "$which"; return 1
    fi
    rect="${w}x${h}+$x+$y"
    payload=$(diag_ocr root "$rect")
    local check
    check=$(typed_popup) || { popup_probe_failed "$which" RECHECK "$?" "$check"; return 1; }
    if ! at || [[ $check != "$typ" ]]; then
      printf 'TIP_%s_TYPED_POPUP_UNSTABLE\n' "$which"; return 1
    fi
    if [[ $payload == *"$needle"* ]]; then
      printf 'TIP_%s_TYPED_POPUP_EXPECTED_TEXT\n' "$which"; return 0
    elif [[ $payload == *"$marker"* ]]; then
      printf 'TIP_%s_TYPED_POPUP_PREFIX_ONLY\n' "$which"; return 1
    else
      printf 'TIP_%s_TYPED_POPUP_UNREADABLE\n' "$which"; return 1
    fi
  fi
  after=$(snap) || { printf 'TIP_%s_AFTER_CROP_FAILED\n' "$which"; return 1; }
  payload=$(diag_ocr root "$root_crop")
  if [[ $after == "$before" ]]; then
    printf 'TIP_%s_NO_TYPED_POPUP_OR_PAINT_DELTA\n' "$which"; return 1
  elif [[ $payload == *"$needle"* ]]; then
    printf 'TIP_%s_ROOT_PAINT_EXPECTED_TEXT_WITHOUT_TYPED_POPUP\n' "$which"; return 0
  elif [[ $payload == *"$marker"* && $baseline != *"$marker"* ]]; then
    printf 'TIP_%s_ROOT_PAINT_PREFIX_ONLY\n' "$which"; return 1
  else
    printf 'TIP_%s_ROOT_PAINT_CHANGED_UNCLASSIFIED\n' "$which"; return 1
  fi
}

if (( diagnostic )); then
  status=0
  # Stock fixture proves its selected Close hit at x147 on the second row.
  # No hover diagnostic sends a click or attempts focus activation.
  diag_target CLOSE 147 "$row_b" closecurrenttab closecurrent close || status=1
  diag_target BACKGROUND "$row_x" "$row_a" alphawitness alphanotebook alpha || status=1
  exit "$status"
fi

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
