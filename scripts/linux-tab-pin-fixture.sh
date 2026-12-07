#!/usr/bin/env bash
# Native Pin/Unpin: strictly single-window first smoke under private Xvfb.
set -euo pipefail
umask 077
phase='owned fixture startup'
fail() { printf 'Tab pin (%s): %s\n' "$phase" "$*" >&2; exit 1; }
fixture_mode=positive
if (( $# == 3 )) && [[ $3 == --stale-resize || $3 == --observe-held-header ]]; then
  fixture_mode=${3#--}
elif (( $# != 2 )); then
  fail 'Pass ordinary Symul, exact libcef.so and optional --stale-resize or --observe-held-header.'
fi
[[ $UID != 0 && "$UID" == "$EUID" && $(id -g) == "$(id -rg)" ]] ||
  fail 'Run with the ordinary unprivileged user.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.0)?$ && -f ${XAUTHORITY:-} ]] ||
  fail 'An authenticated dedicated Xvfb display is required.'
for name in python3 openbox xdotool timeout realpath mktemp tesseract xwininfo xprop; do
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
root_geometry=$(timeout -k 1s 2s xwininfo -root)
grep -Eq '^[[:space:]]*Width:[[:space:]]+2304$' <<<"$root_geometry" &&
  grep -Eq '^[[:space:]]*Height:[[:space:]]+900$' <<<"$root_geometry" ||
  fail 'Use the exact 2304x900 private Xvfb for this diagnostic.'

scratch=$(mktemp -d /tmp/symul-native-tab-pin-XXXXXXXX)
browser='' server='' wm=''
cleanup() {
  local rc=$? pid
  trap - EXIT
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
    printf 'Tab pin failed at %s.\n' "$phase" >&2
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
title() { owned "$1" && [[ $(xdo getwindowname "$1" 2>/dev/null) == "Symul | $2" ]]; }
# This smoke authorizes just one ordinary managed XID, never a recursive
# search or an ambiguous list of auxiliary/other windows.
single_client() {
  local listing id
  local re='^_NET_CLIENT_LIST\(WINDOW\): window id # (0x[[:xdigit:]]{1,8})$'
  listing=$(LC_ALL=C timeout -k 1s 2s xprop -root _NET_CLIENT_LIST 2>/dev/null) &&
    [[ $listing =~ $re ]] || return 1
  id=$((BASH_REMATCH[1]))
  (( id > 0 )) && owned "$id" && printf '%s\n' "$id"
}
find_start() {
  local id
  id=$(single_client) && title "$id" Start || return 1
  found=$id
}
one_owner() { [[ $(single_client) == "$primary" ]]; }
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

python3 -I -B - "$scratch" >"$scratch/server.log" 2>&1 <<'SERVER' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock
import sys

root = Path(sys.argv[1])
log = root / "requests"
log.touch(exist_ok=False)
lock = Lock()
routes = {
    "/first": ("first", "First Page", "#1d7358"),
    "/second": ("second", "Second Page", "#29689d"),
    "/draft": ("draft", "Draft Page", "#5a365c"),
    "/fourth": ("fourth", "Fourth Page", "#875038"),
    "/fifth": ("fifth", "Fifth Page", "#415c38"),
    "/sixth": ("sixth", "Sixth Page", "#6f4962"),
}
class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        correct = self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        path, title, color = routes.get(self.path, ("unexpected", "Unexpected", "#601e25"))
        if not correct:
            path, title, color = "unexpected", "Unexpected", "#601e25"
        with lock, log.open("a", encoding="ascii") as out:
            print(path, file=out)
        draft = """
<a href="#edited" style="position:absolute;left:28px;top:170px;color:white">Open draft section</a>
<input id="draft" aria-label="Synthetic draft" autocomplete="off">
<script>
const field = document.getElementById("draft"), wanted = "keep this pin draft";
let reached = false, reads = 0;
addEventListener("hashchange", event => {
  if (!event.isTrusted) return;
  if (location.hash === "#edited") {
    reached = true;
    document.documentElement.style.backgroundColor = "#38566a";
    document.title = "Draft Section";
  } else if (reached && location.hash === "" && field.value === wanted) {
    document.documentElement.style.backgroundColor = "#5a365c";
    document.title = "Draft Back Retained";
  }
});
field.addEventListener("input", event => {
  if (event.isTrusted && reached && field.value === wanted) document.title = "Draft Held";
});
addEventListener("keydown", event => {
  if (!event.isTrusted || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  if (event.key === "k" && event.target !== field && reached
      && location.hash === "#edited" && field.value === wanted) {
    document.title = "Draft Retained " + ++reads;
  }
});
</script>
""" if path == "draft" else ""
        content = f"""<!doctype html><meta charset=utf-8><title>{title}</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<meta http-equiv=Content-Security-Policy content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:">
<style>html {{width:100%;height:100%;background:{color}}}
body {{margin:0;width:100%;height:100%;font:16px sans-serif}}
#draft {{position:absolute;top:230px;left:28px;width:160px}}</style>
<body tabindex="0">{draft}</body>""".encode("ascii")
        self.send_response(200 if path != "unexpected" else 409)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)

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

declare -a wanted_requests=()
ledger_exact() { printf '%s\n' "${wanted_requests[@]}" | cmp -s - "$scratch/requests"; }
requests_exact() { ledger_exact && one_owner; }
visit() {
  local window=$1 route=$2 caption=$3 token=$4 wide=$5
  key "$window" ctrl+l && key "$window" ctrl+a &&
    at "$window" && xdo type --clearmodifiers "$root/$route" &&
    key "$window" Return && wait_for 10 title "$window" "$caption" &&
    wait_for 8 closed "$window" "$wide" "$token" || return 1
  wanted_requests+=("$token")
  requests_exact
}
open_tab() {
  local window=$1
  shift
  key "$window" ctrl+t && wait_for 10 title "$window" Start && visit "$window" "$@"
}


paint() {
  local window=$1
  at "$window" &&
    timeout -k 1s 10s python3 -I -B - "$@" 2>"$scratch/paint-class.log" <<'PAINT'
import csv
import ctypes as c
import io
import os
import re
import subprocess
import sys

raw_xid, raw_width, role, mode, *args = sys.argv[1:]
xid, width = int(raw_xid), int(raw_width)
expected = {"first":0x1D7358,"second":0x29689D,"draft":0x5A365C,"edited":0x38566A,
            "fourth":0x875038,"fifth":0x415C38,"sixth":0x6F4962}[role]
if width not in (320, 719, 900) or not 0 < xid < 2**32:
    raise SystemExit("invalid isolated native probe")
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetGeometry.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(ii), c.POINTER(ii)] + [c.POINTER(uu)] * 4
x.XGetGeometry.restype = ii
x.XGetImage.argtypes, x.XGetImage.restype = [ptr, wid, ii, ii, uu, uu, wid, ii], ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ii, ii], wid
x.XDestroyImage.argtypes = [ptr]
x.XGetInputFocus.argtypes = [ptr, c.POINTER(wid), c.POINTER(ii)]
x.XGetInputFocus.restype = ii
x.XQueryTree.argtypes = [ptr,wid,c.POINTER(wid),c.POINTER(wid),c.POINTER(ptr),c.POINTER(uu)]
x.XQueryTree.restype = ii
x.XFree.argtypes = [ptr]
x.XQueryPointer.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(wid)] + [c.POINTER(ii)] * 4 + [c.POINTER(uu)]
x.XQueryPointer.restype = ii
d = x.XOpenDisplay(None)
if not d:
    raise SystemExit("no private display")

def sample(left, top, wide, height):
    if not (0 <= left < left+wide <= width and 0 <= top < top+height <= 620):
        raise SystemExit("fixture rectangle escaped its exact owned client")
    img = x.XGetImage(d, xid, left, top, wide, height, wid(-1), 2)
    if not img:
        raise SystemExit("missing exact fixture raster")
    try:
        return [[x.XGetPixel(img, i, j) & 0xFFFFFF for i in range(wide)] for j in range(height)]
    finally:
        x.XDestroyImage(img)

def solid(rgb):
    return all(pixel == expected for line in rgb for pixel in line)

def luminance(pixel):
    return (77*(pixel >> 16)+150*((pixel >> 8)&255)+29*(pixel&255)) >> 8

def caption(left, top, wide, high, want):
    gray = [[luminance(pixel) for pixel in line] for line in sample(left,top,wide,high)]
    levels = sorted(value for row in gray for value in row)
    lo, hi = levels[len(levels)//200], levels[len(levels)*3//4]
    if hi-lo < 24:
        raise SystemExit("captured caption had no exact dark/light contrast")
    normalized = [[max(0,min(255,(v-lo)*255//(hi-lo))) for v in line] for line in gray]
    return exact_caption_raster(left,top,normalized,want)

def exact_caption_raster(left, top, gray, want):
    high, wide = len(gray), len(gray[0])
    scale, pad = 4, 16
    out_width = wide*scale+2*pad
    white = b"\xff"*out_width
    rows = [white]*pad
    for line in gray:
        row = b"".join(bytes([v])*scale for v in line)
        rows.extend([b"\xff"*pad+row+b"\xff"*pad]*scale)
    rows.extend([white]*pad)
    reply = subprocess.run(["tesseract","stdin","stdout","-l","eng","--psm","7","--dpi","300","tsv"],
                           input=f"P5\n{out_width} {len(rows)}\n255\n".encode("ascii")+b"".join(rows),
                           capture_output=True, timeout=2, check=True, env={**os.environ,"OMP_THREAD_LIMIT":"1"})
    words, boxes = [], []
    for entry in csv.DictReader(io.StringIO(reply.stdout.decode("utf-8")), delimiter="\t"):
        if entry["level"] != "5":
            continue
        tokens = re.findall(r"[a-z0-9]+", entry["text"].casefold())
        if not tokens:
            continue
        words.extend(tokens)
        px,py,pw,ph = (int(entry[k]) for k in ("left","top","width","height"))
        boxes.append((px,py,pw,ph))
    actual = " ".join(words)
    if actual != want:
        raise SystemExit(f"exact known caption did not match ({len(words)} tokens, expected {len(want.split())})")
    x0,y0 = min(b[0] for b in boxes),min(b[1] for b in boxes)
    x1,y1 = max(b[0]+b[2] for b in boxes),max(b[1]+b[3] for b in boxes)
    if not (pad+scale <= x0 < x1 <= pad+(wide-1)*scale
            and pad+scale <= y0 < y1 <= pad+(high-1)*scale):
        raise SystemExit("known caption touched its independently bounded native crop: "
                         f"crop={left},{top},{wide},{high} "
                         f"insets4x={x0-pad},{y0-pad},{pad+wide*scale-x1},{pad+high*scale-y1} "
                         f"required-each={scale}")
    return left+((x0+x1)//2-pad)//scale, top+((y0+y1)//2-pad)//scale
 


def verified_revoked_search(base):
    # Distinctly positive geometry for the same focused native input: its
    # exact-blue horizontal rails cross the old Pin position into Search's
    # flex area; Search's left rail sits well left of any old Pin legend.
    frame = sample(4,base,288,41)
    blue = 0x0B57D0
    if not (any(all(pixel==blue for pixel in frame[y][16:277]) for y in (3,4))
            and any(all(pixel==blue for pixel in frame[y][16:277]) for y in (37,38))
            and any(sum(frame[y][x]==blue for y in range(9,32)) >= 19 for x in (3,4))):
        raise SystemExit("focused Search rails did not independently replace the old Pin geometry")

    content = sample(12,base+9,80,25)

    def rgb(pixel):
        return (pixel >> 16,(pixel >> 8)&255,pixel&255)

    def tinted(pixel):
        r,g,b = rgb(pixel)
        return b >= r+16 and g >= r+8

    tint = [(x,y,value) for y,row in enumerate(content) for x,value in enumerate(row)
            if tinted(value)]
    if not tint:
        # Separate ordinary-text topology: dark ink limited to the native
        # query's measured left area and enough 2-D stroke structure.
        dark = [(x,y) for y,row in enumerate(content) for x,value in enumerate(row)
                if max(rgb(value)) < 176]
        if not (12 <= len(dark) <= 350 and len({x for x,_ in dark}) >= 14
                and len({y for _,y in dark}) >= 6
                and all(14 <= x+12 <= 69 and 10 <= y+9 <= 32 for x,y in dark)):
            raise SystemExit("ordinary Search has no bounded dark query glyph")
        hit_x, hit_y = caption(8,base+8,136,26,"fourth")
        if not (24 <= hit_x <= 57 and base+14 <= hit_y <= base+30):
            raise SystemExit("ordinary Fourth did not occupy the exact Search glyph band")
        return "ordinary"

    left,right = min(x for x,_,_ in tint),max(x for x,_,_ in tint)+1
    upper,lower = min(y for _,y,_ in tint),max(y for _,y,_ in tint)+1
    if not (17 <= left+12 <= 19 and 12 <= upper+9 <= 14
            and 41 <= right-left <= 43 and 16 <= lower-upper <= 18):
        raise SystemExit("selected Search does not match the bounded native tint rectangle")
    backing = content[upper][left]
    r0,g0,b0 = rgb(backing)
    floor = luminance(backing)
    if not tinted(backing) or floor > 205:
        raise SystemExit("selected Search native fill did not have known light-on-tint polarity")
    selection = [row[left:right] for row in content[upper:lower]]
    if not (all(pixel==backing for pixel in selection[0]+selection[-1])
            and all(row[0]==backing and row[-1]==backing for row in selection)
            and sum(pixel==backing for row in selection for pixel in row)
                >= (right-left)*(lower-upper)//2):
        raise SystemExit("selected Search rectangle lacks an exact uniform native fill boundary")

    normalized = []
    ink = []
    for y,row in enumerate(selection):
        normalized_row = []
        for x,pixel in enumerate(row):
            channels = rgb(pixel)
            coverage = (luminance(pixel)-floor)/(255-floor)
            # A pixel can only move from backing toward the known light
            # foreground. Permit antialias variation but not foreign paint.
            if coverage < -0.02 or any(
                    got < start-3 or abs(got-(start+coverage*(255-start))) > 42
                    for got,start in zip(channels,(r0,g0,b0))):
                raise SystemExit("selected Search contains unexpected pixel polarity")
            value = 255-round(255*max(0,min(1,coverage)))
            normalized_row.append(value)
            if value <= 127:
                ink.append((x,y))
        normalized.append(normalized_row)
    if not (12 <= len(ink) <= 190 and len({x for x,_ in ink}) >= 14
            and len({y for _,y in ink}) >= 6):
        raise SystemExit("selected Search did not contain bounded bright glyph strokes")
    exact_caption_raster(left+12,base+9+upper,normalized,"fourth")
    return "selected"


try:
    root, gx, gy, w, h, border, depth = wid(), ii(), ii(), uu(), uu(), uu(), uu()
    focus, revert = wid(), ii()
    if (not x.XGetGeometry(d,xid,*(c.byref(v) for v in (root,gx,gy,w,h,border,depth)))
            or (w.value,h.value,depth.value) != (width,620,24)
            or not x.XGetInputFocus(d,c.byref(focus),c.byref(revert)) or focus.value != xid):
        raise SystemExit("owned native client geometry or focus changed")
    if mode == "pointer":
        if len(args) not in (2,3) or (len(args)==3 and args[2] not in ("0","1")):
            raise SystemExit("invalid physical pointer mask witness")
        qx,qy = map(int,args[:2])
        button1 = 0x100 if args[2:] == ["1"] else 0
        actual_root, child = wid(), wid()
        rx,ry,lx,ly,mask = ii(),ii(),ii(),ii(),uu()
        if (not x.XQueryPointer(d,xid,*(c.byref(v) for v in (actual_root,child,rx,ry,lx,ly,mask)))
                or (lx.value,ly.value,mask.value & 0x100) != (qx,qy,button1)):
            raise SystemExit(f"physical pointer or Button1 changed at exact owner: "
                             f"local={lx.value},{ly.value}/{bool(mask.value & 0x100):d} "
                             f"expected={qx},{qy}/{bool(button1):d}")
        ancestor = xid
        for _ in range(6):
            tree_root, parent, children, count = wid(), wid(), ptr(), uu()
            if not x.XQueryTree(d,ancestor,*(c.byref(v) for v in (tree_root,parent,children,count))):
                raise SystemExit("owned pointer ancestry unavailable")
            if children:
                x.XFree(children)
            if tree_root.value != root.value or not parent.value:
                raise SystemExit("unexpected pointer ancestry")
            if parent.value == root.value:
                break
            ancestor = parent.value
        else:
            raise SystemExit("owned pointer ancestry exceeded its bound")
        if (not x.XQueryPointer(d,root.value,*(c.byref(v) for v in (actual_root,child,rx,ry,lx,ly,mask)))
                or child.value != ancestor):
            raise SystemExit("physical pointer is above another native window")
        raise SystemExit(0)

    cols = (172 if width == 900 else 4,width-12)
    edges = []
    for col in cols:
        rows = sample(col,0,8,400)
        edges.append(next((y for y in range(40,391) if solid(rows[y:y+10])),None))
    edge = edges[0]
    if edge is None or edge != edges[1] or not all(solid(sample(col,608,8,8)) for col in cols):
        raise SystemExit("same live content color not measured on both viewport sides")
    if mode == "edge":
        print(edge)
        raise SystemExit(0)
    base, count = map(int,args[:2])
    if ((width == 900 and base != 83) or (width != 900 and not 85 <= base <= 88)
            or not 0 <= count <= 6 or edge != base + (44 + 32*count if mode != "summary" else 0)):
        raise SystemExit(f"unexpected chrome extent: base={base}, edge={edge}")
    if mode in ("pin","focus"):
        want = args[2]
        if width != 900 or not count or want not in ("pin current tab","unpin current tab"):
            raise SystemExit("invalid live Pin caption target")
        # The first native header child spans [8,144); ordinary CEF
        # LabelButton starts text after 6px of left padding. Keep 3px of
        # outer space on the left and the original right edge x139.
        hit = caption(11,base+8,128,26,want)
        if mode == "focus":
            blue = 0x0B57D0
            roof = sample(15,base,121,5)
            left = sample(3,base+10,9,18)
            right = sample(139,base+10,9,18)
            if not (any(row.count(blue) >= 108 for row in roof)
                    and any(line.count(blue) >= 13 for line in zip(*left))
                    and any(line.count(blue) >= 13 for line in zip(*right))):
                raise SystemExit("native focus did not reach the exclusive Pin button rails")
        print(*hit)
    elif mode == "summary":
        bands = ((137,11,2,12), (156,1,33,2))
        if width != 900 or count or not all(
                all(px == 0x0B57D0 for row in sample(*band) for px in row) for band in bands):
            raise SystemExit("native summary focus was not restored")
    elif mode == "held-header-bands":
        if width != 719 or count != 1 or len(args) != 2:
            raise SystemExit("bands restricted to exact held 719px one-row picker")
        # Start at the native deck baseline so the 41px chrome-only region
        # includes the top/bottom margins of the 34px header. The first
        # result starts at base+42; the real WebContents starts at base+76.
        rows = sample(4,base,288,41)

        def band(cells):
            out = {"f": [], "t": [], "d": [], "w": [], "g": [], "o": []}
            for offset, value in cells:
                r, g, b = value >> 16, (value >> 8) & 255, value & 255
                if value == 0x0B57D0:
                    kind = "f"  # exact native blue, not semantic focus
                elif b >= r+16 and g >= r+8:
                    kind = "t"  # tinted, including possible selection fill
                elif max(r,g,b) < 176:
                    kind = "d"  # same dark cutoff as the old probe
                elif min(r,g,b) >= 235:
                    kind = "w"  # bright/white
                elif max(r,g,b)-min(r,g,b) <= 12:
                    kind = "g"  # neutral mid
                else:
                    kind = "o"
                out[kind].append(offset)
            # Counts plus bounded first/last only for focus/tint/dark. Never
            # output raw RGB, captured pixels, unsupported labels or OCR text.
            counts = ",".join(f"{k}{len(v)}" for k,v in out.items())
            extents = ",".join(f"{k}{v[0]}:{v[-1]}" for k,v in out.items()
                               if k in ("f","t","d") and v)
            return f"{counts}/{extents or '-'}"

        existing = [(i+4,pixel) for i,pixel in enumerate(rows[0])]
        if existing[0][0] != 4 or existing[-1][0] != 291:
            raise SystemExit("unexpected native header sample bounds")
        for dy,row in enumerate(rows):
            cells = [(i+4,pixel) for i,pixel in enumerate(row)]
            print(f"PIN_HELD_BAND y={dy:02d} old={band(cells[:140])} shifted={band(cells[140:])}")
        try:
            # Positive painted row identifies the real filtered result
            # independently of whether the edit control paints its query.
            caption(11,base+44,230,24,"fourth page")
        except SystemExit:
            print("PIN_HELD_FILTER_ROW not-proved")
        else:
            print("PIN_HELD_FILTER_ROW exact-fourth-page")
    elif mode == "held-header-diagnostic":
        if width not in (719,900) or count != 1:
            raise SystemExit("diagnostic header is not the exact held one-row picker")

        def describe(label, left, span):
            pixels = sample(left,base+6,span,30)
            ink_x = [left+i for row in pixels for i,value in enumerate(row)
                     if max((value >> n) & 255 for n in (0,8,16)) < 176]
            blue = sum(value == 0x0B57D0 for row in pixels for value in row)
            # Exact Fourth is diagnostic here, never authorization outside
            # the original left-band release gate. No raw OCR text or pixels.
            try:
                hit = caption(left,base+8,span,26,"fourth")
                classified = f"fourth@{hit[0]},{hit[1]}"
            except SystemExit as failure:
                result = str(failure)
                if result == "exact known caption did not match (0 tokens, expected 1)":
                    classified = "zero-tokens"
                elif "independently bounded native crop" in result:
                    classified = "exact-at-crop-edge"
                elif "no exact dark/light contrast" in result:
                    classified = "no-contrast"
                else:
                    classified = "not-exact"
            run = f"{min(ink_x)}:{max(ink_x)}" if ink_x else "none"
            return f"{label}={classified}/ink={len(ink_x)}@{run}/focus-blue={blue}"

        print("held-header", describe("old",8,136), describe("shifted",150,136))
    elif mode == "search":
        if width not in (320,719) or count != 1:
            raise SystemExit("not the tested compact picker")
        caption(8,base+8,136,26,"fourth")
    elif mode == "revoked-search":
        if width not in (719,900) or count != 1:
            raise SystemExit("not the exact held one-row picker")
        caption(11,base+44,230,24,"fourth page")
        print(f"PIN_REVOKED_QUERY exact-fourth mode={verified_revoked_search(base)}")
    elif mode != "open":
        raise SystemExit("invalid native Pin probe")
finally:
    x.XCloseDisplay(d)
PAINT
}

closed() {
  local edge
  edge=$(paint "$1" "$2" "$3" edge) || return 1
  if [[ $2 == 900 ]]; then [[ $edge == 83 ]] || return 1
  else [[ $edge =~ ^(85|86|87|88)$ ]] || return 1
  fi
  observed_base=$edge
}
open_picker() {
  wait_for 8 closed "$1" "$2" "$3" || return 1
  base=$observed_base
  key "$1" ctrl+shift+a && wait_for 8 paint "$1" "$2" "$3" open "$base" "$4"
}
close_picker() { key "$1" Escape && wait_for 8 closed "$1" "$2" "$3"; }
stable_hit() {
  local first second
  first=$(paint "$@") && [[ $first =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  sleep 0.10
  second=$(paint "$@") && [[ $first == "$second" ]] || return 1
  read -r hit_x hit_y <<<"$second"
}
page_key() {
  local win=$1
  shift
  point "$win" 240 510 && key "$win" "$@"
}
resize() { at "$1" && xdo windowsize "$1" "$2" 620; }
select_slot() {
  page_key "$primary" "ctrl+$1" &&
    wait_for 8 title "$primary" "$2" && wait_for 8 closed "$primary" 900 "$3" &&
    requests_exact
}
# Every ordinal must select the exact pre-existing title AND live painted color.
order_is() {
  local index=1 tab
  local -a colors=(first second edited fourth fifth sixth)
  local -a names=('First Page' 'Second Page' "$draft_title" 'Fourth Page' 'Fifth Page' 'Sixth Page')
  for tab in "$@"; do
    select_slot "$index" "${names[tab]}" "${colors[tab]}" || return 1
    ((index+=1))
  done
}
focus_restored() {
  paint "$primary" 900 edited summary 83 0 && title "$primary" "$draft_title" && requests_exact
}
check_draft() {
  local n=$1
  page_key "$primary" k && wait_for 8 title "$primary" "Draft Retained $n" &&
    wait_for 8 closed "$primary" 900 edited && requests_exact || return 1
  draft_title="Draft Retained $n"
}
cap_stays() {
  page_key "$primary" ctrl+t && sleep 0.35 && title "$primary" 'Sixth Page' &&
    wait_for 8 closed "$primary" 900 sixth && requests_exact
}

held_client_geometry() {
  local shell mw mh
  owned "$primary" && shell=$(xdo getwindowgeometry --shell "$primary" 2>/dev/null) || return 1
  mw=$(sed -n 's/^WIDTH=\([0-9]\{1,4\}\)$/\1/p' <<<"$shell")
  mh=$(sed -n 's/^HEIGHT=\([0-9]\{1,4\}\)$/\1/p' <<<"$shell")
  [[ $mw =~ ^[0-9]{1,4}$ && $mh =~ ^[0-9]{1,4}$ ]] || return 1
  printf '%sx%s\n' "$mw" "$mh"
}

held_expected_geometry() { [[ $(held_client_geometry) == "$1"x620 ]]; }

observe_held_resize() {
  local width=$1 old_x=$2 old_y=$3 geometry observed layout_base
  phase="held/$width: settle actual client dimensions; no new activation"
  wait_for 8 held_expected_geometry "$width" || {
    geometry=$(held_client_geometry) || geometry=unavailable
    fail "Expected ${width}x620; actual $geometry; no release sent."
  }
  phase="held/$width: exact original XID, raw client focus, title and ledger"
  at "$primary" && title "$primary" "$draft_title" && requests_exact ||
    fail 'Original live owner/focus/title or exact ledger did not survive resize; no release sent.'
  printf 'PIN_HELD_DIAG width=%sx620 owned-xid=%s current=draft-known active-and-raw-focus=owned\n' "$width" "$primary"

  phase="held/$width: original physical pointer location and Button1"
  paint "$primary" "$width" edited pointer "$old_x" "$old_y" 1 ||
    fail 'The original root pointer/physical Button1 witness changed; no release sent.'
  printf 'PIN_HELD_DIAG width=%s original-root-pointer=%s,%s button1=down\n' "$width" "$old_x" "$old_y"

  phase="held/$width: independently confirm actual picker versus known closed deck"
  observed=$(paint "$primary" "$width" edited edge) ||
    fail 'No exact live viewport/geometry witness; no release sent.'
  if [[ $width == 719 && $observed =~ ^(161|162|163|164)$ ]]; then
    layout_base=$((observed-76))
  elif [[ $width == 900 && $observed == 159 ]]; then
    layout_base=83
  else
    if [[ $width == 719 && $observed =~ ^(85|86|87|88)$ ]] ||
       [[ $width == 900 && $observed == 83 ]]; then
      printf 'PIN_HELD_DIAG width=%s exact-deck-edge=%s known-closed-shape\n' "$width" "$observed"
    else
      printf 'PIN_HELD_DIAG width=%s exact-deck-edge=%s unexpected-shape\n' "$width" "$observed"
    fi
    fail 'The original open one-row picker was not proved; this diagnostic does not authorize any release.'
  fi
  printf 'PIN_HELD_DIAG width=%s exact-deck-edge=%s one-row-picker base=%s\n' "$width" "$observed" "$layout_base"
  if [[ $fixture_mode == observe-held-header ]]; then
    phase='observe held native 719 header bands, no physical release'
    paint "$primary" "$width" edited held-header-bands "$layout_base" 1 &&
      paint "$primary" "$width" edited pointer "$old_x" "$old_y" 1 &&
      title "$primary" "$draft_title" && requests_exact ||
      fail 'Bounded held header observation did not complete; no release sent.'
    echo 'PIN_HELD_HEADER_OBSERVED observation-only; no physical release and no acceptance claim.'
    # Stop the owned browser and private display through the fixture trap.
    # This branch cannot reach the regrow, mouseup, or further input.
    exit 0
  fi
  phase="held/$width: classify old and shifted header paint without moving focus"
  paint "$primary" "$width" edited held-header-diagnostic "$layout_base" 1 ||
    fail 'The exact header diagnostic could not be classified; no release sent.'

  phase="held/$width: original strict left Search replaces Pin"
  wait_for 8 paint "$primary" "$width" edited revoked-search "$layout_base" 1 &&
    paint "$primary" "$width" edited pointer "$old_x" "$old_y" 1 &&
    title "$primary" "$draft_title" && requests_exact ||
    fail 'The original strict Search/owner proof failed; no release sent.'
}

run_stale_resize() {
  local old_x old_y
  phase='held/start: prove exact ordinary Pin target over the filtered current draft'
  front "$primary" && title "$primary" "$draft_title" && open_picker "$primary" 900 edited 6 &&
    at "$primary" && xdo type --clearmodifiers Fourth &&
    wait_for 8 stable_hit "$primary" 900 edited pin "$base" 1 'pin current tab' &&
    at "$primary" && xdo mousemove --window "$primary" "$hit_x" "$hit_y" &&
    paint "$primary" 900 edited pointer "$hit_x" "$hit_y" && requests_exact ||
    fail 'No unambiguous owned live Pin target; no press sent.'
  old_x=$hit_x old_y=$hit_y

  phase='held/down: one authentic Button1 press on that old Pin target'
  # On failure while held there is no mouseup fallback: cleanup stops the
  # fixture application and xvfb-run tears down its dedicated X server.
  xdo mousedown 1 && paint "$primary" 900 edited pointer "$old_x" "$old_y" 1 ||
    fail 'Could not independently witness physical Button1 down on the old target.'
  echo 'PIN_HELD_WITNESS original-down'

  phase='held/revoke: request the same exact 719 resize'
  resize "$primary" 719 || fail 'Could not send the stock 719 resize; no release sent.'
  observe_held_resize 719 "$old_x" "$old_y"
  echo 'PIN_HELD_WITNESS compact-search-replaces-pin'

  phase='held/regrow: request the same exact 900 resize without reopening'
  resize "$primary" 900 || fail 'Could not send the stock 900 resize; no release sent.'
  observe_held_resize 900 "$old_x" "$old_y"
  echo 'PIN_HELD_WITNESS regrown-search-replaces-pin'

  phase='held/release: once at the original point after proved absence'
  xdo mouseup 1 &&
    paint "$primary" 900 edited pointer "$old_x" "$old_y" 0 &&
    wait_for 8 paint "$primary" 900 edited revoked-search 83 1 &&
    title "$primary" "$draft_title" && requests_exact ||
    fail 'Physical release did not leave the exact revoked picker/owner/draft and ledger.'
  echo 'PIN_HELD_WITNESS release-ignored'
  phase='held/outcome: original order/cap and fresh unpinned caption'
  close_picker "$primary" 900 edited && check_draft 1 &&
    order_is 0 1 2 3 4 5 && cap_stays && select_slot 3 "$draft_title" edited &&
    open_picker "$primary" 900 edited 6 &&
    wait_for 8 stable_hit "$primary" 900 edited pin "$base" 6 'pin current tab' &&
    close_picker "$primary" 900 edited && requests_exact ||
    fail 'Held release changed the exact original order, pin state, draft, cap or ledger.'
  echo 'PIN_HELD_WITNESS original-unpinned-order-and-draft'
}

phase='six distinct committed tabs and a non-last current live draft'
wait_for 24 find_start || fail 'Ordinary primary Start client not found.'
primary=$found
front "$primary" && xdo windowmove "$primary" 12 55 && resize "$primary" 900 &&
  visit "$primary" first 'First Page' first 900 || fail 'Native first tab did not load exactly once.'
routes=(second draft fourth fifth sixth)
names=('Second Page' 'Draft Page' 'Fourth Page' 'Fifth Page' 'Sixth Page')
for i in "${!routes[@]}"; do
  open_tab "$primary" "${routes[i]}" "${names[i]}" "${routes[i]}" 900 ||
    fail 'A native tab failed its distinct page paint or exact request ledger.'
done
cap_stays && select_slot 3 'Draft Page' draft ||
  fail 'The original non-last ordinal and six-tab cap were not established.'
point "$primary" 218 "$((observed_base+179))" &&
  wait_for 8 title "$primary" 'Draft Section' && wait_for 8 closed "$primary" 900 edited &&
  requests_exact && point "$primary" 310 "$((observed_base+239))" &&
  at "$primary" && xdo type --clearmodifiers 'keep this pin draft' &&
  wait_for 8 title "$primary" 'Draft Held' && requests_exact ||
  fail 'Trusted form draft and physical same-document history were not established.'
draft_title='Draft Held'

if [[ $fixture_mode == stale-resize || $fixture_mode == observe-held-header ]]; then
  run_stale_resize
else
phase='pin/open original six-row live picker'
front "$primary" && title "$primary" "$draft_title" && open_picker "$primary" 900 edited 6 ||
  fail 'The exact owned original draft picker did not open with six rows.'
echo 'PIN_WITNESS open-six'
phase='pin/filter physical Fourth to one real row'
at "$primary" && xdo type --clearmodifiers Fourth &&
  wait_for 8 paint "$primary" 900 edited open "$base" 1 && title "$primary" "$draft_title" &&
  requests_exact || fail 'Physical filtering did not leave one row over the exact original page and ledger.'
echo 'PIN_WITNESS filtered-one'
phase='pin/exact caption inside unchanged 900px Pin target crop'
wait_for 8 stable_hit "$primary" 900 edited pin "$base" 1 'pin current tab' ||
  fail 'The exact Pin current tab caption did not meet its original two-frame crop guard; no press sent.'
echo 'PIN_WITNESS exact-pin-caption'
phase='pin/physical pointer guard and single click'
at "$primary" && xdo mousemove --window "$primary" "$hit_x" "$hit_y" &&
  paint "$primary" 900 edited pointer "$hit_x" "$hit_y" && requests_exact ||
  fail 'The owned hit-point or original ledger changed; no press sent.'
echo 'PIN_WITNESS exact-pointer'
xdo click 1 || fail 'Could not send the one physical Pin press.'
echo 'PIN_WITNESS one-click-sent'
phase='pin/post-click closed picker and original current source'
wait_for 8 closed "$primary" 900 edited &&
  wait_for 8 title "$primary" "$draft_title" && requests_exact ||
  fail 'The picker did not close over the original current page and exact six-request ledger.'
echo 'PIN_WITNESS closed-original-and-ledger'
phase='pin/post-click genuine native title-summary focus'
wait_for 8 focus_restored ||
  fail 'Native Summary focus did not return; no form-witness input sent.'
echo 'PIN_WITNESS summary-focus'
phase='pin/post-click same live draft and original ledger'
check_draft 1 || fail 'The physically read live form, original viewport or six-request ledger changed.'
echo 'PIN_WITNESS live-draft-and-ledger'
phase='pin/authenticate actual new ordinals and six-tab cap'
order_is 2 0 1 3 4 5 && cap_stays && select_slot 1 "$draft_title" edited ||
  fail 'Pinned order changed the wrong tab, another relation, the cap, or the ledger.'
echo 'PIN_WITNESS exact-order-cap-and-current'

phase='at each actual compact width, focused Search occupies the absent Pin control band'
front "$primary" && title "$primary" "$draft_title" || fail 'Primary lost the original pinned page.'
for width in 719 320; do
  resize "$primary" "$width" && open_picker "$primary" "$width" edited 6 &&
    at "$primary" && xdo type --clearmodifiers Fourth &&
    wait_for 8 paint "$primary" "$width" edited search "$base" 1 &&
    close_picker "$primary" "$width" edited && title "$primary" "$draft_title" &&
    requests_exact || fail 'Compact picker changed the focused Search geometry or committed source.'
done

phase='unpin/fresh opposite caption on the next ordinary wide picker open'
resize "$primary" 900 && open_picker "$primary" 900 edited 6 &&
  wait_for 8 stable_hit "$primary" 900 edited pin "$base" 6 'unpin current tab' &&
  title "$primary" "$draft_title" && requests_exact ||
  fail 'Fresh Unpin caption, original source or ledger was not independently observed; no Unpin input sent.'
echo 'PIN_WITNESS fresh-unpin-caption-and-current'
phase='unpin/independent keyboard focus before a single Space'
key "$primary" shift+Tab &&
  wait_for 8 stable_hit "$primary" 900 edited focus "$base" 6 'unpin current tab' &&
  title "$primary" "$draft_title" && requests_exact ||
  fail 'Exact native Unpin focus or original source/ledger failed; no Space sent.'
echo 'PIN_WITNESS exact-unpin-focus'
key "$primary" space || fail 'Could not send the one physical Unpin Space.'
phase='unpin/post-key closed original picker and genuine summary focus'
wait_for 8 closed "$primary" 900 edited && wait_for 8 focus_restored ||
  fail 'Native Unpin did not return to the original page and summary focus; no form-witness input sent.'
echo 'PIN_WITNESS unpin-summary-focus'
phase='unpin/post-key live form and exact six-request ledger'
check_draft 2 || fail 'Original physically read live form and exact ledger did not survive Unpin.'
echo 'PIN_WITNESS unpin-live-draft-and-ledger'
# Unpin inserts first in the remaining band; here no other tab was pinned.
order_is 2 0 1 3 4 5 && cap_stays && select_slot 1 "$draft_title" edited &&
  open_picker "$primary" 900 edited 6 &&
  wait_for 8 stable_hit "$primary" 900 edited pin "$base" 6 'pin current tab' &&
  close_picker "$primary" 900 edited ||
  fail 'Unpin did not clear actual pin state while keeping the exact strip and cap.'

fi

phase='real native Back to previously painted same-document section, no cache or refetch'
page_key "$primary" alt+Left &&
  wait_for 10 title "$primary" 'Draft Back Retained' &&
  wait_for 8 closed "$primary" 900 draft &&
  requests_exact ||
  fail 'Real Back, draft, previous paint, sole owner, or exact request ledger was lost.'

phase='normal close of the sole exact owned window'
front "$primary" && one_owner && title "$primary" 'Draft Back Retained' &&
  key "$primary" alt+F4 && wait_for 16 browser_gone && owns_wm && gone "$primary" ||
  fail 'The single exact ordinary client did not close normally.'
wait "$browser" || fail 'Exact ordinary browser process failed to exit cleanly.'
browser=''
ledger_exact || fail 'The exact six requests changed through normal close.'
if [[ $fixture_mode == stale-resize ]]; then
  echo 'Tab Pin stale resize: an authentic held release was ignored at its old native point after 719 and regrown 900 revocation; exact original order, form, Back and six requests preserved.'
  echo 'Separate acceptance pending: second-window isolation.'
else
  echo 'Single-window native Tab Pin/Unpin: pointer and focused keyboard, exact order and six cap, retained form and same-document Back, stock 719/320 Search, and no extra GETs.'
  echo 'Separate acceptance pending: second-window isolation and stale held-button release.'
fi
