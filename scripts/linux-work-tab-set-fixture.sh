#!/usr/bin/env bash
# Native window-local Work tabs acceptance under an authenticated private Xvfb.
set -euo pipefail
umask 077
phase='owned fixture startup'
fail() { printf 'Work tabs (%s): %s\n' "$phase" "$*" >&2; exit 1; }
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

# The two-set fixture completes and tears down its own browser and window
# manager before the existing one-set acceptance begins on this display.
phase='two Work sets'
env -u LD_PRELOAD -u LD_LIBRARY_PATH python3 -IB "$here/linux-work-two-sets-fixture.py" "$binary" "$lib"
phase='owned fixture startup'

scratch=$(mktemp -d /tmp/symul-work-tab-set-XXXXXXXX)
browser='' server='' wm='' held_window='' held_return=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  # Release fixture-only input, never point into another display or session.
  if [[ -n "$held_window" ]]; then xdo mouseup 1 2>/dev/null || true; fi
  if [[ -n "$held_return" ]]; then xdo keyup Return 2>/dev/null || true; fi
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
    printf 'Work tabs failed at %s.\n' "$phase" >&2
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
routes = {
    "/a?sentinel=fixture-only": ("alpha", "Alpha Report", "#1d7358"),
    "/b": ("beta", "Beta Report", "#29689d"),
    "/c": ("cedar", "Cedar Report", "#5a365c"),
    "/side": ("side", "Side Report", "#85473e"),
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
<input id="draft" aria-label="Synthetic draft" autocomplete="off">
<script>
const field = document.getElementById("draft");
const wanted = "keep this work draft";
document.addEventListener("input", event => {
  if (event.isTrusted && event.target === field && field.value === wanted) {
    document.title = "Alpha Draft";
  }
});
document.addEventListener("keydown", event => {
  if (!event.isTrusted || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  if (event.key === "k" && event.target !== field && field.value === wanted) {
    document.title = "Alpha Retained";
  }
});
</script>
""" if path == "alpha" else ""
        content = f"""<!doctype html><meta charset=utf-8><title>{title}</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<meta http-equiv=Content-Security-Policy content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:">
<style>html,body {{margin:0;width:100%;height:100%;background:{color}}}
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
requests_exact() { printf '%s\n' "${wanted_requests[@]}" | cmp -s - "$scratch/requests"; }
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
expected = {"alpha": 0x1D7358, "beta": 0x29689D, "cedar": 0x5A365C, "side": 0x85473E}[role]
if width not in (320, 455, 456, 700) or not 0 < xid < 2**32:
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

def caption(left, top, wide, high, want):
    rgb = sample(left, top, wide, high)
    scale, pad = 4, 16
    gray = [[(77*(p >> 16)+150*((p >> 8)&255)+29*(p&255)) >> 8 for p in line] for line in rgb]
    levels = sorted(v for row in gray for v in row)
    lo, hi = levels[len(levels)//200], levels[len(levels)*3//4]
    if hi-lo < 24:
        raise SystemExit("captured caption had no exact dark/light contrast")
    out_width = wide*scale+2*pad
    white = b"\xff"*out_width
    rows = [white]*pad
    for line in gray:
        row = b"".join(bytes([max(0,min(255,(v-lo)*255//(hi-lo)))])*scale for v in line)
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
        raise SystemExit("known caption touched its independently bounded native crop")
    return left+((x0+x1)//2-pad)//scale, top+((y0+y1)//2-pad)//scale

def plus_center(rows):
    # Require one isolated, crossing pair of dark strokes. Button text can
    # shift with native sizing; neighboring search/mode letters are not +.
    ink = {(u, v) for v, row in enumerate(rows) for u, pixel in enumerate(row)
           if max((pixel >> n) & 255 for n in (0, 8, 16)) < 176}
    painted = ink.copy()
    matches = []
    while ink:
        todo = [ink.pop()]
        glyph = set(todo)
        while todo:
            u, v = todo.pop()
            for p in ((u-1, v), (u+1, v), (u, v-1), (u, v+1)):
                if p in ink:
                    ink.remove(p)
                    glyph.add(p)
                    todo.append(p)
        l, r = min(u for u, _ in glyph), max(u for u, _ in glyph)
        t, b = min(v for _, v in glyph), max(v for _, v in glyph)
        if not (4 <= r-l <= 14 and 4 <= b-t <= 14 and abs((r-l) - (b-t)) <= 3):
            continue
        if l < 3 or t < 2 or r >= len(rows[0])-3 or b >= len(rows)-2:
            continue
        if any((u, v) in painted for u in (l-3, l-2, l-1, r+1, r+2, r+3)
               for v in range(t-1, b+2)):
            continue
        i, j = (l+r)//2, (t+b)//2
        side = abs(sum(u < i-1 for u, _ in glyph) - sum(u > i+1 for u, _ in glyph))
        upright = abs(sum(v < j-1 for _, v in glyph) - sum(v > j+1 for _, v in glyph))
        if side > len(glyph)//3 or upright > len(glyph)//3:
            continue
        for u in range(i-1, i+2):
            for v in range(j-1, j+2):
                if (all((col, v) in glyph for col in range(l+1, r))
                        and all((u, row) in glyph for row in range(t+1, b))
                        and all(abs(col-u) <= 2 or abs(row-v) <= 2 for col, row in glyph)):
                    matches.append((i, j))
                    break
            else:
                continue
            break
    return matches

try:
    root, gx, gy, w, h, border, depth = wid(), ii(), ii(), uu(), uu(), uu(), uu()
    if (not x.XGetGeometry(d,xid,*(c.byref(v) for v in (root,gx,gy,w,h,border,depth)))
            or (w.value,h.value,depth.value) != (width,620,24)):
        raise SystemExit("not the exact owned client geometry")
    edges = []
    for col in (4,width-12):
        stripe = sample(col,0,8,400)
        edges.append(next((y for y in range(40,391) if solid(stripe[y:y+10])),None))
    if edges[0] is None or edges[0] != edges[1]:
        raise SystemExit(f"exact page edges disagreed: {edges}")
    edge = edges[0]
    for col in (4,width//2-4,width-12):
        for row in (edge+12,608):
            if not solid(sample(col,row,8,8)):
                raise SystemExit(f"owned page paint failed at measured {col},{row}")
    if mode=="edge":
        print(edge)
    else:
        base = int(args[0])
        if base not in (86,87):
            raise SystemExit("invalid closed chrome baseline")
        if mode=="stock":
            count = int(args[1])
            if not 1 <= count <= 3 or edge != base+44+32*count:
                raise SystemExit(f"wrong stock picker height: {edge-base}")
            right = width-128
            # Existing + is 44px, exactly 6px before the fixed 120px Recent.
            # Use the already calibrated isolated '+' glyph detector.
            plus_left = width-178
            crosses = plus_center(sample(plus_left+3,base+7,38,29))
            if len(crosses) != 1:
                raise SystemExit(f"stock New tab did not paint in its original position at {width}px")
            if width in (456, 700):
                caption(right+3,base+7,114,27,"recently closed")
                work = width-304  # before unchanged + and Recently closed
                print(*caption(work+3,base+7,114,27,"work tabs"))
            else:
                print(*caption(right+3,base+7,114,27,"recently closed"))
        elif mode=="recent":
            if edge != base+44:
                raise SystemExit(f"unexpected empty Recently closed extent: {edge-base}")
            caption(11,base+7,width-150,27,"no recently closed tabs")
            caption(width-125,base+7,114,27,"open tabs")
        elif mode in ("work", "workedit"):
            if width not in (456, 700) or (mode == "workedit" and width != 700):
                raise SystemExit("Work mode must not paint below 456px; Name requires a wide client")
            mark = int(args[1])
            labels = args[2:]
            count = len(labels)-3
            if not 0 <= count <= 3 or edge != base+110+33*count:
                raise SystemExit(f"wrong Work picker extent/caption count: {edge-base} / {count}")
            hits = []
            for index, want in enumerate(labels):
                top = base+10+33*index
                if index or width == 456:
                    hits.append(caption(12,top,width-24,22,want))
                elif mode == "workedit":
                    if want != "editor":
                        raise SystemExit("expected the explicit Name editor state")
                    caption(width-196,top,84,22,"apply")
                    hits.append(caption(width-100,top,84,22,"cancel"))
                else:
                    caption(12,top,width-120,22,want)
                    hits.append(caption(width-100,top,84,22,"name"))
            if mark >= 0:
                print(*hits[mark])
        elif mode=="pointer":
            qx,qy,pressed = map(int,args[1:])
            root, sub = wid(),wid()
            rx,ry,lx,ly,mask = ii(),ii(),ii(),ii(),uu()
            same_screen = x.XQueryPointer(
                d,xid,*(c.byref(value) for value in (root,sub,rx,ry,lx,ly,mask))
            )
            observed = lx.value,ly.value,int(bool(mask.value&0x100))
            wanted = qx,qy,pressed
            if not same_screen or observed != wanted:
                raise SystemExit(
                    f"owned pointer x,y,Button1={observed}, expected={wanted}; same_screen={int(bool(same_screen))}"
                )
        else:
            raise SystemExit("unknown native Work fixture observation")
finally:
    x.XCloseDisplay(d)
PAINT
}

closed() {
  local edge
  edge=$(paint "$1" "$2" "$3" edge) && [[ $edge == 86 || $edge == 87 ]] || return 1
  observed_base=$edge
}
open_picker() {
  wait_for 8 closed "$1" "$2" "$3" || return 1
  base=$observed_base
  key "$1" ctrl+shift+a
}
close_picker() { key "$1" Escape && wait_for 8 closed "$1" "$2" "$3"; }
hit() {
  local raw
  raw=$(paint "$@") && [[ $raw =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r hit_x hit_y <<<"$raw"
}
width_is() { xdo windowsize "$1" "$2" 620 && wait_for 8 closed "$1" "$2" "$3"; }
start_work() {
  local window=$1 role=$2 count=$3 width=${4:-456}
  open_picker "$window" "$width" "$role" &&
    wait_for 8 hit "$window" "$width" "$role" stock "$base" "$count" &&
    point "$window" "$hit_x" "$hit_y"
}


phase='seed three original documents and one ordinary independent window'
wait_for 24 find_title Start || fail 'Missing the original native Start window.'
primary=$found
front "$primary" && xdo windowsize "$primary" 456 620 &&
  visit "$primary" 'a?sentinel=fixture-only' 'Alpha Report' alpha 456 ||
  fail 'Could not navigate the exact primary to Alpha.'
point "$primary" 72 "$((observed_base+240))" &&
  at "$primary" && xdo type --clearmodifiers 'keep this work draft' &&
  wait_for 10 title "$primary" 'Alpha Draft' &&
  open_tab "$primary" b 'Beta Report' beta 456 &&
  open_tab "$primary" c 'Cedar Report' cedar 456 ||
  fail 'Could not seed the trusted page draft or additional tabs.'
point "$primary" 48 450 && key "$primary" ctrl+n && wait_for 10 find_title Start ||
  fail 'The stock ordinary secondary did not open.'
secondary=$found
[[ "$secondary" != "$primary" ]] && owners_are && front "$secondary" &&
  xdo windowsize "$secondary" 456 620 &&
  visit "$secondary" side 'Side Report' side 456 ||
  fail 'The secondary did not have its own exact first tab and document.'

phase='stock narrow Search and Recently closed, then exact 455px cutoff'
front "$primary" && width_is "$primary" 320 cedar &&
  open_picker "$primary" 320 cedar &&
  wait_for 8 hit "$primary" 320 cedar stock "$base" 3 &&
  at "$primary" && xdo type --clearmodifiers Beta &&
  wait_for 8 hit "$primary" 320 cedar stock "$base" 1 &&
  key "$primary" Return && wait_for 8 title "$primary" 'Beta Report' &&
  wait_for 8 closed "$primary" 320 beta && requests_exact ||
  fail 'Stock 320px search did not select precisely the already live Beta.'
open_picker "$primary" 320 beta &&
  wait_for 8 hit "$primary" 320 beta stock "$base" 3 &&
  point "$primary" "$hit_x" "$hit_y" &&
  wait_for 8 paint "$primary" 320 beta recent "$base" &&
  close_picker "$primary" 320 beta &&
  width_is "$primary" 455 beta && open_picker "$primary" 455 beta &&
  wait_for 8 hit "$primary" 455 beta stock "$base" 3 &&
  point "$primary" "$hit_x" "$hit_y" &&
  wait_for 8 paint "$primary" 455 beta recent "$base" &&
  close_picker "$primary" 455 beta && title "$primary" 'Beta Report' && requests_exact ||
  fail 'The rightmost stock action or Recent layout changed below 456px.'

phase='456px fixed New and Recent controls keep their native keyboard actions'
width_is "$primary" 456 beta && open_picker "$primary" 456 beta &&
  wait_for 8 hit "$primary" 456 beta stock "$base" 3 &&
  at "$primary" && xdo type --clearmodifiers Beta &&
  wait_for 8 hit "$primary" 456 beta stock "$base" 1 &&
  key "$primary" ctrl+a BackSpace &&
  wait_for 8 hit "$primary" 456 beta stock "$base" 3 &&
  key "$primary" Tab Tab Return && wait_for 10 title "$primary" Start &&
  key "$primary" ctrl+w && wait_for 10 title "$primary" 'Cedar Report' &&
  wait_for 8 closed "$primary" 456 cedar && requests_exact ||
  fail 'The 456px Search did not remain editable or keyboard New did not open one offline Start.'
open_picker "$primary" 456 cedar &&
  wait_for 8 hit "$primary" 456 cedar stock "$base" 3 &&
  key "$primary" Tab Tab Tab Return &&
  wait_for 8 paint "$primary" 456 cedar recent "$base" &&
  close_picker "$primary" 456 cedar &&
  title "$primary" 'Cedar Report' && requests_exact ||
  fail 'The fixed rightmost keyboard Recent action did not open only its stock panel.'

phase='456px Work opens without activation; mark Cedar then Alpha'
start_work "$primary" cedar 3 &&
  wait_for 8 hit "$primary" 456 cedar work "$base" 2 \
    'work tabs no marked tabs' 'back to open tabs' 'add current tab' &&
  point "$primary" "$hit_x" "$hit_y" &&
  wait_for 8 hit "$primary" 456 cedar stock "$base" 3 &&
  title "$primary" 'Cedar Report' && close_picker "$primary" 456 cedar &&
  point "$primary" 48 450 && key "$primary" ctrl+1 && wait_for 8 title "$primary" 'Alpha Draft' &&
  start_work "$primary" alpha 3 &&
  wait_for 8 paint "$primary" 456 alpha work "$base" -1 \
    'work tabs' 'back to open tabs' 'add current tab' 'tab 3 cedar report' &&
  key "$primary" Tab && key "$primary" space &&
  wait_for 8 hit "$primary" 456 alpha stock "$base" 3 &&
  title "$primary" 'Alpha Draft' && close_picker "$primary" 456 alpha && requests_exact ||
  fail 'Wide Work mode or a deliberate membership action changed the source or made a GET.'

phase='owned second window starts empty despite the local first-tab ID'
front "$secondary" && start_work "$secondary" side 1 &&
  wait_for 8 hit "$secondary" 456 side work "$base" 2 \
    'work tabs no marked tabs' 'back to open tabs' 'add current tab' &&
  point "$secondary" "$hit_x" "$hit_y" &&
  wait_for 8 hit "$secondary" 456 side stock "$base" 1 &&
  close_picker "$secondary" 456 side &&
  title "$secondary" 'Side Report' && title "$primary" 'Alpha Draft' &&
  owners_are && requests_exact ||
  fail 'Membership, focus or a native request escaped the exact owned window.'

phase='physical stale release cannot select an old visible member after Escape'
front "$primary" && point "$primary" 48 450 && key "$primary" ctrl+2 &&
  wait_for 8 title "$primary" 'Beta Report' && start_work "$primary" beta 3 &&
  wait_for 8 hit "$primary" 456 beta work "$base" 3 \
    'work tabs' 'back to open tabs' 'add current tab' 'tab 1 alpha draft' 'tab 3 cedar report' ||
  fail 'Work did not list exactly the two marked IDs in stock order.'
stale_x=$hit_x
stale_y=$hit_y
xdo mousemove --window "$primary" "$stale_x" "$stale_y" && at "$primary" &&
  paint "$primary" 456 beta pointer "$base" "$stale_x" "$stale_y" 0 ||
  fail 'The exact old member hit did not own the physical pointer.'
held_window=$primary
xdo mousedown 1 && paint "$primary" 456 beta pointer "$base" "$stale_x" "$stale_y" 1 ||
  fail 'Button1 was not held at the exact old row before Escape.'
# This held gesture must use raw keys. The ordinary key helper uses
# --clearmodifiers, which sends a mouse-up for an already held Button1.
at "$primary" && xdo key Escape && wait_for 8 closed "$primary" 456 beta &&
  title "$primary" 'Beta Report' ||
  fail 'Physical Escape did not close the owned picker over the same Beta.'
paint "$primary" 456 beta pointer "$base" "$stale_x" "$stale_y" 1 ||
  fail 'Button1 did not stay held at the exact old row after Escape.'
at "$primary" && xdo mouseup 1 ||
  fail 'Could not release the old gesture on the exact owned Beta window.'
held_window=''
paint "$primary" 456 beta pointer "$base" "$stale_x" "$stale_y" 0 &&
  wait_for 8 closed "$primary" 456 beta && title "$primary" 'Beta Report' && requests_exact ||
  fail 'A released stale row selected against the closed picker.'


phase='calibrate native keyboard-only Work re-entry before attempting a held release'
keyboard_work_beta() {
  wait_for 8 closed "$primary" 456 beta || return 1
  base=$observed_base
  # Use only native keys, without xdotool's modifier-clearing option in
  # this sequence, so it does not transiently normalize other input state.
  at "$primary" && xdo key ctrl+shift+a &&
    wait_for 8 hit "$primary" 456 beta stock "$base" 3 &&
    at "$primary" && xdo key b e t a &&
    wait_for 8 hit "$primary" 456 beta stock "$base" 1 &&
    at "$primary" && xdo key ctrl+a BackSpace &&
    wait_for 8 hit "$primary" 456 beta stock "$base" 3 &&
    at "$primary" && xdo key Tab space &&
    wait_for 8 hit "$primary" 456 beta work "$base" 3 \
      'work tabs' 'back to open tabs' 'add current tab' 'tab 1 alpha draft' 'tab 3 cedar report'
}
keyboard_work_beta && title "$primary" 'Beta Report' && requests_exact ||
  fail 'Keyboard alone did not prove Search focus and enter the exact two-member Work presentation.'
# Keep this separately armed version distinct from both the earlier native
# Escape-only negative and the later independently deliberate new selection.
recreated_x=$hit_x
recreated_y=$hit_y
xdo mousemove --window "$primary" "$recreated_x" "$recreated_y" && at "$primary" &&
  paint "$primary" 456 beta pointer "$base" "$recreated_x" "$recreated_y" 0 ||
  fail 'The old Work member did not own the available pointer at its exact caption hit.'
held_window=$primary
xdo mousedown 1 && paint "$primary" 456 beta pointer "$base" "$recreated_x" "$recreated_y" 1 ||
  fail 'The native left button was not held over the old active member.'

phase='release an old physical press over a recreated active Work member at the same point'
at "$primary" && xdo key Escape && wait_for 8 closed "$primary" 456 beta &&
  paint "$primary" 456 beta pointer "$base" "$recreated_x" "$recreated_y" 1 &&
  keyboard_work_beta &&
  [[ $hit_x == "$recreated_x" && $hit_y == "$recreated_y" ]] &&
  paint "$primary" 456 beta pointer "$base" "$recreated_x" "$recreated_y" 1 &&
  title "$primary" 'Beta Report' && requests_exact ||
  fail 'Held input did not survive an exact same-point new visible active Work member.'
at "$primary" && xdo mouseup 1 ||
  fail 'Could not deliver the original release over the recreated native member.'
held_window=''
paint "$primary" 456 beta pointer "$base" "$recreated_x" "$recreated_y" 0 &&
  wait_for 8 hit "$primary" 456 beta work "$base" 3 \
    'work tabs' 'back to open tabs' 'add current tab' 'tab 1 alpha draft' 'tab 3 cedar report' &&
  [[ $hit_x == "$recreated_x" && $hit_y == "$recreated_y" ]] &&
  at "$primary" && xdo key Tab &&
  wait_for 8 paint "$primary" 456 beta work "$base" -1 \
    'work tabs' 'back to open tabs' 'add current tab' 'tab 1 alpha draft' 'tab 3 cedar report' &&
  title "$primary" 'Beta Report' && requests_exact && close_picker "$primary" 456 beta ||
  fail 'The old release selected or changed a newly recreated active row.'

phase='fresh physical row returns the existing Alpha document and its trusted draft'
start_work "$primary" beta 3 &&
  wait_for 8 hit "$primary" 456 beta work "$base" 3 \
    'work tabs' 'back to open tabs' 'add current tab' 'tab 1 alpha draft' 'tab 3 cedar report' &&
  point "$primary" "$hit_x" "$hit_y" &&
  wait_for 8 title "$primary" 'Alpha Draft' && wait_for 8 closed "$primary" 456 alpha &&
  point "$primary" 48 450 && key "$primary" k &&
  wait_for 8 title "$primary" 'Alpha Retained' && requests_exact ||
  fail 'Selection did not return the already live exact Alpha document and draft.'

phase='remove only current membership, stock search returns after real Back'
start_work "$primary" alpha 3 &&
  wait_for 8 hit "$primary" 456 alpha work "$base" 2 \
    'work tabs' 'back to open tabs' 'remove current tab' 'tab 1 alpha retained' 'tab 3 cedar report' &&
  point "$primary" "$hit_x" "$hit_y" &&
  wait_for 8 hit "$primary" 456 alpha stock "$base" 3 && title "$primary" 'Alpha Retained' &&
  close_picker "$primary" 456 alpha && start_work "$primary" alpha 3 &&
  wait_for 8 hit "$primary" 456 alpha work "$base" 1 \
    'work tabs' 'back to open tabs' 'add current tab' 'tab 3 cedar report' &&
  point "$primary" "$hit_x" "$hit_y" &&
  wait_for 8 hit "$primary" 456 alpha stock "$base" 3 &&
  at "$primary" && xdo type --clearmodifiers Beta &&
  wait_for 8 hit "$primary" 456 alpha stock "$base" 1 &&
  key "$primary" Return && wait_for 8 title "$primary" 'Beta Report' &&
  wait_for 8 closed "$primary" 456 beta && requests_exact ||
  fail 'Remove or Back changed the focused source, live Search or membership.'

phase='confirm both owned projections stayed independent'
front "$secondary" && start_work "$secondary" side 1 &&
  wait_for 8 paint "$secondary" 456 side work "$base" -1 \
    'work tabs' 'back to open tabs' 'remove current tab' 'tab 1 side report' &&
  close_picker "$secondary" 456 side &&
  front "$primary" && start_work "$primary" beta 3 &&
  wait_for 8 paint "$primary" 456 beta work "$base" -1 \
    'work tabs' 'back to open tabs' 'add current tab' 'tab 3 cedar report' &&
  close_picker "$primary" 456 beta && title "$primary" 'Beta Report' &&
  title "$secondary" 'Side Report' && owners_are && requests_exact ||
  fail 'The same local ordinal leaked across native window owners.'

phase='stock close forgets the exact marked tab without inheriting or requesting'
point "$primary" 48 450 && key "$primary" ctrl+9 &&
  wait_for 8 title "$primary" 'Cedar Report' && wait_for 8 closed "$primary" 456 cedar &&
  key "$primary" ctrl+w && wait_for 10 title "$primary" 'Beta Report' &&
  wait_for 8 closed "$primary" 456 beta &&
  start_work "$primary" beta 2 &&
  wait_for 8 paint "$primary" 456 beta work "$base" -1 \
    'work tabs no marked tabs' 'back to open tabs' 'add current tab' &&
  close_picker "$primary" 456 beta &&
  title "$secondary" 'Side Report' && owners_are && requests_exact ||
  fail 'The closed member survived in Work or disturbed the independent owner.'

private_return_repeat() {
  owns_wm && at "$1" &&
    timeout -k 1s 3s python3 -I -B - <<'RETURN_REPEAT'
import ctypes as c

x = c.CDLL("libX11.so.6")
P, U = c.c_void_p, c.c_uint

class Keyboard(c.Structure):
    _fields_ = [
        ("click", c.c_int), ("bell", c.c_int), ("pitch", U), ("duration", U),
        ("leds", c.c_ulong), ("global_repeat", c.c_int), ("keys", c.c_ubyte * 32),
    ]

x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], P
x.XCloseDisplay.argtypes = [P]
x.XSync.argtypes = [P, c.c_int]
x.XAutoRepeatOn.argtypes = [P]
x.XKeysymToKeycode.argtypes, x.XKeysymToKeycode.restype = [P, c.c_ulong], c.c_ubyte
x.XGetKeyboardControl.argtypes = [P, c.POINTER(Keyboard)]
x.XkbSetAutoRepeatRate.argtypes = [P, U, U, U]
x.XkbGetAutoRepeatRate.argtypes = [P, U, c.POINTER(U), c.POINTER(U)]
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("could not open the exact private Xvfb for Return")
try:
    # Only the already authenticated, fixture-owned Xvfb session.
    assert x.XkbSetAutoRepeatRate(display, 0x0100, 180, 55)
    x.XAutoRepeatOn(display)
    x.XSync(display, 0)
    delay, interval = U(), U()
    assert x.XkbGetAutoRepeatRate(display, 0x0100, c.byref(delay), c.byref(interval))
    assert (delay.value, interval.value) == (180, 55)
    state = Keyboard()
    x.XGetKeyboardControl(display, c.byref(state))
    key = x.XKeysymToKeycode(display, 0xFF0D)  # XK_Return
    assert key and state.global_repeat and state.keys[key // 8] & (1 << (key % 8))
finally:
    x.XCloseDisplay(display)
RETURN_REPEAT
}

held_name_return() {
  local window=$1
  owns_wm && at "$window" || return 1
  held_return=$window
  xdo keydown Return && sleep 0.75 && at "$window" && xdo keyup Return || return 1
  held_return=''
  at "$window"
}

phase='wide Work title uses the native Name editor without replacing a member'
compact_name_base=$observed_base
front "$primary" && width_is "$primary" 700 beta && private_return_repeat "$primary" &&
  start_work "$primary" beta 2 700 &&
  wait_for 8 paint "$primary" 700 beta work "$base" -1 \
    'work tabs no marked tabs' 'back to open tabs' 'add current tab' &&
  key "$primary" Tab && key "$primary" space &&
  wait_for 8 hit "$primary" 700 beta stock "$base" 2 &&
  point "$primary" "$hit_x" "$hit_y" &&
  wait_for 8 hit "$primary" 700 beta work "$base" 0 \
    'work tabs' 'back to open tabs' 'remove current tab' 'tab 2 beta report' ||
  fail 'Wide setup did not preserve the existing mark or the Name control.'
point "$primary" "$hit_x" "$hit_y" &&
  wait_for 8 paint "$primary" 700 beta workedit "$base" -1 \
    editor 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  at "$primary" && xdo type --clearmodifiers 'Atlas Notes' && key "$primary" Return &&
  wait_for 8 paint "$primary" 700 beta workedit "$base" -1 \
    editor 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  key "$primary" Tab && held_name_return "$primary" &&
  wait_for 8 paint "$primary" 700 beta work "$base" -1 \
    'work tabs atlas notes' 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  title "$primary" 'Beta Report' && requests_exact ||
  fail 'Held Return on Apply did not settle on the caption, reopened Name, or moved the member.'

phase='invalid input and held Cancel keep the caption; deliberate Tab reaches Name'
key "$primary" Tab && key "$primary" space &&
  wait_for 8 paint "$primary" 700 beta workedit "$base" -1 \
    editor 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  key "$primary" ctrl+a && at "$primary" && xdo type --clearmodifiers 'invalid:name' &&
  key "$primary" Tab && key "$primary" space &&
  wait_for 8 paint "$primary" 700 beta workedit "$base" -1 \
    editor 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  key "$primary" Tab && key "$primary" Tab && held_name_return "$primary" &&
  wait_for 8 paint "$primary" 700 beta work "$base" -1 \
    'work tabs atlas notes' 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  title "$primary" 'Beta Report' && requests_exact ||
  fail 'Invalid or cancelled input changed the original caption, or held Cancel reopened Name.'

phase='compact crossing retires only the draft and preserves both windows'
key "$primary" Tab && key "$primary" space &&
  wait_for 8 paint "$primary" 700 beta workedit "$base" -1 \
    editor 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  key "$primary" ctrl+a && at "$primary" && xdo type --clearmodifiers 'Unsaved' &&
  at "$primary" && xdo windowsize "$primary" 456 620 &&
  wait_for 8 paint "$primary" 456 beta work "$compact_name_base" -1 \
    'work tabs' 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  close_picker "$primary" 456 beta &&
  front "$secondary" && width_is "$secondary" 700 side && start_work "$secondary" side 1 700 &&
  wait_for 8 paint "$secondary" 700 side work "$base" -1 \
    'work tabs' 'back to open tabs' 'remove current tab' 'tab 1 side report' &&
  close_picker "$secondary" 700 side &&
  front "$primary" && width_is "$primary" 700 beta && start_work "$primary" beta 2 700 &&
  wait_for 8 paint "$primary" 700 beta work "$base" -1 \
    'work tabs atlas notes' 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  title "$primary" 'Beta Report' && title "$secondary" 'Side Report' && owners_are && requests_exact ||
  fail 'Resize, a second ordinary owner, or reopen observed stale draft/member state.'

phase='explicit empty Apply restores the default caption and leaves live selection intact'
key "$primary" shift+Tab && key "$primary" space &&
  wait_for 8 paint "$primary" 700 beta workedit "$base" -1 \
    editor 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  key "$primary" ctrl+a && key "$primary" BackSpace && key "$primary" Tab && key "$primary" space &&
  wait_for 8 hit "$primary" 700 beta work "$base" 3 \
    'work tabs' 'back to open tabs' 'remove current tab' 'tab 2 beta report' &&
  point "$primary" "$hit_x" "$hit_y" && wait_for 8 closed "$primary" 700 beta &&
  title "$primary" 'Beta Report' && owners_are && requests_exact ||
  fail 'Explicit clear did not restore the original caption or live-tab action.'

phase='close both exact clients normally without requests'
front "$secondary" && key "$secondary" alt+F4 && wait_for 8 gone "$secondary" &&
  front "$primary" && key "$primary" alt+F4 && wait_for 12 browser_gone ||
  fail 'The exact ordinary native owners did not close normally.'
wait "$browser"
browser=''
requests_exact || fail 'Closing changed the exact synthetic request ledger.'
echo 'Work tabs stayed stock at 320/455, scoped mark/remove and actual live-tab selection at 456, preserved a trusted draft, rejected old releases after Escape and over a newly rendered same-position member, and isolated both owners without extra requests.'
echo 'Wide Work name: pointer, keyboard, inert held Apply/Cancel, exact caption and unchanged membership, compact draft retirement, independent owners, zero extra requests.'
