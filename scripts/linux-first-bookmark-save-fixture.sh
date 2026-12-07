#!/usr/bin/env bash
# Dedicated native initial bookmark write: three ordinary private test launches.
set -euo pipefail
umask 077
phase='owned fixture startup'
fail() { printf 'First bookmark save (%s): %s\n' "$phase" "$*" >&2; exit 1; }
held_mode=0 audit_focus_mode=0
if (( $# == 3 )) && [[ $3 == --held-confirm || $3 == --audit-held-focus ]]; then
  held_mode=1
  if [[ $3 == --audit-held-focus ]]; then audit_focus_mode=1; fi
elif (( $# != 2 )); then
  fail 'Pass the ordinary Symul executable and exact pinned libcef.so (optional --held-confirm or --audit-held-focus).'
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
for helper in linux-offline-x11-ready.py; do
  [[ -r $here/$helper ]] || fail 'A declared existing native helper is unavailable.'
done

python3 -I -B - "$held_mode" <<'DISPLAY_CHECK' || fail 'Could not verify the exact private Xvfb owner.'
import os
from pathlib import Path
import shutil
import sys

held_mode = sys.argv[1] == "1"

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
if held_mode:
    assert (auth.stat().st_mode & 0o077) == 0 or (
        auth.parent.stat().st_uid == os.geteuid() and auth.parent.stat().st_mode & 0o077 == 0
    )
    executable = Path(shutil.which("Xvfb")).resolve(strict=True)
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
            if held_mode:
                try:
                    if (len(args) < 2 or args[1] != display or b"-ac" in args
                            or parent(int(child)) != pid
                            or (process(int(child)) / "exe").resolve(strict=True) != executable):
                        continue
                except (FileNotFoundError, ProcessLookupError):
                    continue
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

scratch=$(mktemp -d /tmp/symul-bookmark-first-save-XXXXXXXX)
browser='' server='' wm='' watcher=''
button_held=0 race_state='' race_x=0 race_y=0
cleanup() {
  local rc=$? pid
  trap - EXIT
  # Release only the exact still-owned pointer lease in the isolated fixture.
  if (( button_held )) && pointer_mask down "$race_x" "$race_y"; then
    xdo mouseup 1 || true
  fi
  for pid in "$watcher" "$browser" "$server" "$wm"; do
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
    printf 'First bookmark save failed at %s.\n' "$phase" >&2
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
key() { at "$window" && xdo key --clearmodifiers "$@"; }
park() { at "$window" && xdo mousemove --window "$window" 48 520 && at "$window"; }
point() {
  at "$window" && xdo mousemove --window "$window" "$1" "$2" && at "$window" &&
    xdo click 1 && park
}
title() { owned "$window" && [[ $(xdo getwindowname "$window") == "Symul | $1" ]]; }
find_title() {
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" || true)
  [[ ${#hits[@]} == 1 && ${hits[0]} =~ ^[1-9][0-9]*$ ]] && owned "${hits[0]}" || return 1
  window=${hits[0]}
}
gone() { ! jobs -pr | grep -Fxq -- "$browser"; }
close_normal() {
  at "$window" && key alt+F4 && wait_for 12 gone && wait "$browser" ||
    fail 'The exact owned process did not drain normally.'
  browser=''
}
launch() {
  local case=$1 option=$2 dir=$3 base="$scratch/profile-$1"
  [[ "$case:$option" == save:--bookmark-create-dir || "$case:$option" == \
    already:--bookmark-create-dir || "$case:$option" == read:--bookmarks-dir ]] ||
    fail 'Unknown fixed launch case.'
  [[ $dir == "$scratch"/* && -d $dir ]] || fail 'The launch directory was not synthetic.'
  mkdir -m 700 -- "$base" "$base/home" "$base/tmp" "$base/cache" "$base/config" \
    "$base/data" "$base/state" "$base/run"
  env -i PATH=/usr/bin:/bin HOME="$base/home" TMPDIR="$base/tmp" \
    XDG_CACHE_HOME="$base/cache" XDG_CONFIG_HOME="$base/config" \
    XDG_DATA_HOME="$base/data" XDG_STATE_HOME="$base/state" \
    XDG_RUNTIME_DIR="$base/run" DISPLAY="$DISPLAY" XAUTHORITY="$XAUTHORITY" \
    LC_ALL=C.UTF-8 SYMUL_CHROME_THEME=light SYMUL_CEF_RESOURCES="$runtime" \
    LD_LIBRARY_PATH="$runtime" LD_PRELOAD="$lib" "$binary" "$option=$dir" \
    >"$scratch/browser.log" 2>&1 &
  browser=$!
  wait_for 22 find_title Start && owns_wm && xdo windowactivate --sync "$window" &&
    xdo windowsize "$window" 320 620 && at "$window" ||
    fail 'Missing the positively owned new Start window.'
}

owned_helper_argv() {
  python3 -I -B - "$@" 2>"$scratch/process.log" <<'PY'
import os
import sys
from itertools import islice
from pathlib import Path

raw_parent, raw_binary, raw_store = sys.argv[1:]
pid = int(raw_parent)
base = Path("/proc")
binary_info = os.stat(raw_binary)
exe = (binary_info.st_dev, binary_info.st_ino)
uid = os.geteuid()
flag = b"--bookmark-create-dir="
private_path = os.fsencode(raw_store)
private_marker = os.fsencode(Path(raw_store).parent.name)
if not private_marker.startswith(b"bookmark-first-save-source-"):
    raise ValueError("unexpected scratch identifier")

def read(path, limit=16_384):
    with path.open("rb") as f:
        data = f.read(limit + 1)
    if len(data) > limit:
        raise ValueError("process read exceeds bound")
    return data

def identity(process):
    fields = read(process / "stat", 4096).rpartition(b") ")[2].split()
    if len(fields) < 20:
        raise ValueError("incomplete process identity")
    return int(fields[1]), int(fields[19])

def exact_exe(process):
    i = (process / "exe").stat()
    return (i.st_dev, i.st_ino) == exe and process.stat().st_uid == uid

def argv(process):
    result = read(process / "cmdline")
    if not result or not result.endswith(b"\0"):
        raise ValueError("missing bounded process argv")
    return result[:-1].split(b"\0")

parent = base / str(pid)
before = identity(parent)
if not exact_exe(parent):
    raise ValueError("unexpected rooted process identity")
args = argv(parent)
if args.count(flag + private_path) != 1 or sum(a.startswith(flag) for a in args) != 1:
    raise ValueError("missing exact positive parent option")
if any(a.startswith(b"--type=") for a in args) or identity(parent) != before:
    raise ValueError("rooted process changed")
thread_root = parent / "task"
threads = list(islice(thread_root.iterdir(), 257))
if not threads or len(threads) > 256:
    raise ValueError("unexpected browser task count")
children = set()
for thread in threads:
    if not thread.name.isascii() or not thread.name.isdecimal():
        raise ValueError("unexpected rooted task identifier")
    try:
        words = read(thread / "children", 4096).split()
    except FileNotFoundError:
        continue  # a browser thread exited during the bounded scan
    for word in words:
        if not word.isdigit() or len(word) > 10:
            raise ValueError("unexpected direct child identifier")
        children.add(int(word))
    if len(children) > 32:
        raise ValueError("unexpected browser direct-child count")
helper_types = {
    b"--type=zygote", b"--type=renderer", b"--type=gpu-process", b"--type=utility",
}
count = 0
for child in children:
    member = base / str(child)
    try:
        start = identity(member)
        if start[0] != pid or not exact_exe(member):
            continue
        arguments = argv(member)
        if identity(member) != start or not exact_exe(member):
            continue
    except (FileNotFoundError, PermissionError):
        continue  # exited or inaccessible direct children are never counted
    types = [a for a in arguments if a.startswith(b"--type=")]
    if len(types) != 1 or types[0] not in helper_types:
        continue
    if any(flag[:-1] in a or private_path in a or private_marker in a for a in arguments):
        raise SystemExit(3)  # an observed leak is final, never retry it
    count += 1
if identity(parent) != before or not exact_exe(parent) or not count:
    raise ValueError("no stable direct CEF helper positively verified")
PY
}


# The selected-path redaction marker must not also name the ordinary CEF
# profile/TMPDIR root or its legitimate helper arguments.
store_root=$(mktemp -d "$scratch/bookmark-first-save-source-XXXXXXXX")
save_dir="$store_root/new"
existing_dir="$store_root/existing"
mkdir -m 700 -- "$save_dir" "$existing_dir"
store_file() {
  python3 -I -B - "$1" "$2" "${3:-}" "$scratch/store-receipt" \
    >"$scratch/store.log" 2>&1 <<'STORE'
import json
import os
from pathlib import Path
import stat
import sys

action, raw_dir, root, ledger = sys.argv[1:]
directory = Path(raw_dir)
uid = os.geteuid()
d = os.open(directory, os.O_RDONLY | os.O_NOFOLLOW | os.O_DIRECTORY)
try:
    info = os.fstat(d)
    assert info.st_uid == uid and stat.S_IMODE(info.st_mode) == 0o700
    names = sorted(os.listdir(d))
    empty = {"version": 1, "records": []}
    canonical = lambda obj: (json.dumps(obj, indent=2, ensure_ascii=False) + "\n").encode("utf-8")
    if action == "absent":
        assert not names
    elif action == "seed-empty":
        assert not names
        fd = os.open("bookmarks.json", os.O_WRONLY | os.O_EXCL | os.O_CREAT | os.O_NOFOLLOW,
                     0o600, dir_fd=d)
        with os.fdopen(fd, "wb") as out:
            out.write(canonical(empty))
    else:
        # No leftover staging names or other changes are allowed on any settled result.
        assert names == ["bookmarks.json"]
        fd = os.open("bookmarks.json", os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=d)
        with os.fdopen(fd, "rb") as source:
            f = os.fstat(source.fileno())
            assert (stat.S_ISREG(f.st_mode) and stat.S_IMODE(f.st_mode) == 0o600
                    and f.st_uid == uid and f.st_nlink == 1 and 0 < f.st_size <= 4096)
            body = source.read(4097)
            assert len(body) == f.st_size
            identity = [f.st_dev, f.st_ino, f.st_mode, f.st_uid, f.st_nlink, f.st_mtime_ns,
                        f.st_ctime_ns, body.hex()]
        current = Path(ledger)
        if action in ("remember-empty", "verify-empty"):
            assert body == canonical(empty)
            mark = current.with_name("existing-receipt")
        elif action in ("remember-created", "verify-created"):
            # Strictly compare the independently constructed versioned document bytes.
            from urllib.parse import urlsplit
            url = urlsplit(root)
            assert (url.scheme, url.hostname, url.path, url.query, url.fragment) == (
                "http", "localhost", "/", "", "")
            assert url.port and url.username is None and url.password is None
            expected = {"version": 1, "records": [
                {"kind": "link", "id": 1, "parent": None, "order": 0,
                 "title": "localhost", "url": root},
            ]}
            assert body == canonical(expected)
            mark = current.with_name("created-receipt")
        else:
            raise AssertionError("unknown synthetic store assertion")
        data = json.dumps(identity)
        if action.startswith("remember-"):
            with mark.open("x", encoding="ascii") as record:
                record.write(data)
        else:
            assert mark.read_text(encoding="ascii") == data
finally:
    os.close(d)
STORE
}

python3 -I -B - "$scratch" >"$scratch/server.log" 2>&1 <<'SERVER' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock
import sys

state = Path(sys.argv[1])
requests = state / "requests"
requests.touch(exist_ok=False)
lock = Lock()
labels = {"/": ("root", "Bookmark Root"), "/mismatch": ("mismatch", "Bookmark Other"),
          "/readback": ("readback", "Bookmark Readback")}
class TestSite(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        correct = self.headers.get("Host") == f"localhost:{self.server.server_port}"
        label, title = labels.get(self.path, ("unexpected", "Unexpected"))
        if not correct:
            label, title = "unexpected", "Unexpected"
        with lock, requests.open("a", encoding="ascii") as ledger:
            print(label, file=ledger)
        body = f"""<!doctype html><meta charset=utf-8><title>{title}</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<meta http-equiv=Content-Security-Policy content="default-src 'none'; style-src 'unsafe-inline'; img-src data:">
<style>html,body {{ margin:0;width:100%;height:100%;background:#1d7358 }}</style>""".encode("ascii")
        self.send_response(200 if label != "unexpected" else 409)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

# Two fixed local-only options with distinct, calibrated synthetic digits.
for port in (48327, 44782):
    try:
        server = ThreadingHTTPServer(("127.0.0.1", port), TestSite)
        break
    except OSError:
        continue
else:
    raise SystemExit("no approved isolated loopback port was available")
with server:
    stage = state / "port.pending"
    stage.write_text(str(server.server_port), encoding="ascii")
    stage.replace(state / "port")
    server.serve_forever()
SERVER
server=$!
wait_for 8 test -s "$scratch/port" || fail 'Missing private loopback fixture.'
port=$(cat -- "$scratch/port")
[[ $port =~ ^[1-9][0-9]{0,4}$ ]] && (( 10#$port <= 65535 )) || fail 'Invalid private loopback port.'
root="http://localhost:$port/"
declare -a expected_requests=()
requests_exact() { printf '%s\n' "${expected_requests[@]}" | cmp -s - "$scratch/requests"; }
edge_is() { local actual; actual=$(edge) && [[ $actual == "$1 $((620 - $1))" ]]; }
closed() {
  local actual
  actual=$(edge) && [[ $actual == '86 534' || $actual == '87 533' ]] || return 1
  closed_edge=${actual%% *}
}
visit() {
  local suffix=$1 caption=$2 label=$3
  key ctrl+l && key ctrl+a && at "$window" && xdo type --clearmodifiers "${root}$suffix" &&
    key Return && wait_for 10 title "$caption" && wait_for 8 closed ||
    fail 'Could not open the exact synthetic foreground document.'
  expected_requests+=("$label")
  requests_exact || fail 'Unexpected loopback request sequence.'
}


# Scope visual evidence to fixed synthetic product captions; raw reconstructed
# OCR, storage paths, URLs and pixels never leave the private fixture.
paint() {
  at "$window" &&
    timeout -k 1s 10s python3 -I -B - "$window" "$@" \
      2>"$scratch/paint-class.log" <<'PAINT'
import ctypes as c
import hashlib
import os
import csv
import io
import re
import subprocess
import sys

raw_window, operation, *fields = sys.argv[1:]
window = int(raw_window)
assert 0 < window < 2**32
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetGeometry.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(ii), c.POINTER(ii)] + [c.POINTER(uu)] * 4
x.XGetGeometry.restype = ii
x.XGetImage.argtypes, x.XGetImage.restype = [ptr, wid, ii, ii, uu, uu, wid, ii], ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ii, ii], wid
x.XDestroyImage.argtypes = [ptr]
d = x.XOpenDisplay(None)
if not d:
    raise SystemExit("no exact owned browser display")

def pixels(left, top, width, height):
    if not (0 <= left < left + width <= 320 and 0 <= top < top + height <= 620):
        raise SystemExit("synthetic rectangle fell outside owned client")
    image = x.XGetImage(d, window, left, top, width, height, wid(-1), 2)
    if not image:
        raise SystemExit("missing exact synthetic client raster")
    try:
        return [[x.XGetPixel(image, col, row) & 0xFFFFFF for col in range(width)]
                for row in range(height)]
    finally:
        x.XDestroyImage(image)

def green(block):
    return all(pixel == 0x1D7358 for row in block for pixel in row)

def text_row(image, ybase):
    # Convert each isolated, measured text band to a padded raster. Preserve
    # word boxes from OCR so pointer hits come from the exact reviewed captions.
    scale, pad = 4, 16
    width = len(image[0]) * scale + 2 * pad
    gray = [[(77 * (p >> 16) + 150 * ((p >> 8) & 255) + 29 * (p & 255)) >> 8
             for p in row] for row in image]
    values = sorted(value for row in gray for value in row)
    dark, light = values[len(values) // 200], values[len(values) * 3 // 4]
    if light - dark < 24:
        return [], []
    white = b"\xff" * width
    data = [white] * pad
    for row in gray:
        body = b"".join(
            bytes([max(0, min(255, (value - dark) * 255 // (light - dark)))]) * scale
            for value in row
        )
        data.extend([b"\xff" * pad + body + b"\xff" * pad] * scale)
    data.extend([white] * pad)
    output = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7", "--dpi", "300", "tsv"],
        input=f"P5\n{width} {len(data)}\n255\n".encode("ascii") + b"".join(data),
        capture_output=True, timeout=2, check=True, env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    )
    words, boxes = [], []
    for item in csv.DictReader(io.StringIO(output.stdout.decode("utf-8")), delimiter="\t"):
        if item["level"] != "5":
            continue
        tokens = re.findall(r"[a-z0-9]+", item["text"].lower())
        if not tokens:
            continue
        if len(tokens) != 1:
            raise SystemExit("native caption token split cannot give an exact hit")
        words.extend(tokens)
        boxes.append((
            8 + (int(item["left"]) - pad) // scale,
            ybase + (int(item["top"]) - pad) // scale,
            (int(item["width"]) + scale - 1) // scale,
            (int(item["height"]) + scale - 1) // scale,
        ))
    return words, boxes

def dark_glyph(pixel):
    # Ignore colored focus rings and faint antialiasing outside the glyphs.
    red, green, blue = (pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255
    return max(red, green, blue) <= 132 and max(red, green, blue)-min(red, green, blue) <= 52

def colored_outline(image, x0, y0, x1, y1, origin):
    """Require one colored, enclosing native focus ring with two real sides."""
    def colors(row):
        spans = []
        start = 0
        for col in range(1, len(row) + 1):
            if col != len(row) and row[col] == row[start]:
                continue
            pixel = row[start]
            red, green, blue = (pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255
            if max(red, green, blue) - min(red, green, blue) >= 38:
                spans.append((pixel, start, col))
            start = col
        return spans

    def horizontal(start, end):
        result = []
        for y in range(max(0, start - origin), min(len(image), end - origin)):
            for pixel, left, right in colors(image[y]):
                if left <= x0 - 2 and right >= x1 + 2 and right - left <= (x1 - x0) + 44:
                    result.append((y + origin, pixel, left, right))
        return result

    matches = set()
    for top, color, left, right in horizontal(y0 - 15, y0 - 1):
        for bottom, bottom_color, bleft, bright in horizontal(y1 + 1, y1 + 15):
            if bottom_color != color or not 14 <= bottom - top <= 42:
                continue
            if abs(left - bleft) > 3 or abs(right - bright) > 3:
                continue
            middle = range(max(y0, top + 3), min(y1 + 1, bottom - 2))
            if len(middle) < 5:
                continue
            sides = []
            for lo, hi in ((max(0, left - 10), left), (right, min(320, right + 10))):
                if lo >= hi:
                    break
                side = [col for col in range(lo, hi) if
                        sum(image[y-origin][col] == color for y in middle) >= len(middle) - 1]
                if not side:
                    break
                sides.append(side)
            if len(sides) == 2:
                matches.add((color, min(sides[0]), max(sides[1])))
    return len(matches) == 1

def full_review_outline(image, x0, y0, x1, y1, origin):
    """Native Review spans the optional row; require its whole closed ring."""
    # The vertical CEF BoxLayout stretches this one focusable Review button
    # between the measured 320px client's 8px insets. Unlike Create/Cancel,
    # the label's short glyph width cannot bound its enclosing focus ring.
    if not 12 <= x0 < x1 <= 308:
        return False

    def horizontal(begin, end):
        result = []
        for y in range(max(begin, origin), min(end, origin + len(image))):
            row = image[y - origin]
            left = 0
            for right in range(1, len(row) + 1):
                if right != len(row) and row[right] == row[left]:
                    continue
                color = row[left]
                red, green, blue = (color >> 16) & 255, (color >> 8) & 255, color & 255
                if (color != 0x1D7358 and max(red, green, blue) - min(red, green, blue) >= 38
                        and 3 <= left <= 26 and 294 <= right <= 318 and right - left >= 268):
                    result.append((y, color, left, right))
                left = right
        return result

    sides = set()
    for top, color, left, right in horizontal(y0 - 18, y0 - 1):
        for bottom, bcolor, bleft, bright in horizontal(y1 + 1, y1 + 18):
            if bcolor != color or not 17 <= bottom - top <= 40:
                continue
            if abs(left - bleft) > 4 or abs(right - bright) > 4:
                continue
            middle = range(max(y0, top + 4), min(y1 + 1, bottom - 3))
            if len(middle) < 5:
                continue
            # Require both far edges in the same exact color and across the
            # actual label's vertical band. Nearby controls cannot supply just
            # one rail or a colored line above Review as proof of focus.
            present = [
                [
                    col for col in region
                    if sum(image[y - origin][col] == color for y in middle) >= len(middle) - 1
                ]
                for region in (range(3, min(17, x0)), range(max(304, x1), 319))
            ]
            if all(present):
                sides.add((color, min(present[0]), max(present[1])))
    return len(sides) == 1


def audit_outline(image, x0, y0, x1, y1, origin, legacy):
    """Fixed metrics of synthetic caption boundary only. Never prove focus."""
    histogram = {}
    digest = hashlib.sha256()
    top = bottom = left = right = 0
    for y in range(max(y0 - 22, origin), min(y1 + 22, origin + len(image))):
        for xoff in range(max(x0 - 32, 0), min(x1 + 32, 320)):
            if x0 - 2 < xoff < x1 + 2 and y0 - 2 < y < y1 + 2:
                continue  # no actual caption pixels in the fingerprint
            value = image[y-origin][xoff]
            digest.update(value.to_bytes(3, "big"))
            red, green, blue = (value >> 16) & 255, (value >> 8) & 255, value & 255
            if max(red, green, blue) - min(red, green, blue) < 38:
                continue
            histogram[value] = 1 + histogram.get(value, 0)
            if y < y0 - 2:
                top += 1
            elif y > y1 + 2:
                bottom += 1
            elif xoff <= x0 - 2:
                left += 1
            elif xoff >= x1 + 2:
                right += 1
    summary = [int(legacy), top, bottom, left, right, len(histogram)]
    # Shell retains the digest only for equality; prints the fixed numbers.
    return " ".join(str(xoff) for xoff in summary), digest.hexdigest()

def bands(image):
    runs = []
    for y, row in enumerate(image):
        # Ignore narrow vertical border artifacts; real text has repeated ink.
        if sum(dark_glyph(p) for p in row) < 5:
            continue
        if not runs or y > runs[-1][1] + 3:
            runs.append([y, y])
        else:
            runs[-1][1] = y
    if not 1 <= len(runs) <= 6:
        raise SystemExit(f"unexpected synthetic glyph-band count: {len(runs)}")
    return runs

try:
    root, gx, gy, width, height, border, depth = wid(), ii(), ii(), uu(), uu(), uu(), uu()
    if not x.XGetGeometry(d, window, *(c.byref(v) for v in (root, gx, gy, width, height, border, depth))):
        raise SystemExit("missing exact client geometry")
    if (width.value, height.value, depth.value) != (320, 620, 24):
        raise SystemExit("owned client not yet at exact fixture geometry")
    edges = []
    for xoff in (4, 308):
        stripe = pixels(xoff, 0, 8, 408)
        edge = next((y for y in range(40, 399) if green(stripe[y:y+10])), None)
        edges.append(edge)
    if edges[0] is None or edges[0] != edges[1]:
        raise SystemExit(f"synthetic edges disagree: {edges}")
    edge = edges[0]
    for xoff in (4, 156, 308):
        for y in (edge + 12, 608):
            if not green(pixels(xoff, y, 8, 8)):
                raise SystemExit(f"synthetic viewport did not fill exact sample at {xoff},{y}")
    if operation == "edge" and not fields:
        print(edge, 620-edge)
    elif operation == "mode" and len(fields) >= 4:
        stock, requested, mark, *expected_rows = fields
        stock, mark = int(stock), int(mark)
        witness = requested
        if requested in ("review-rect", "focus-confirm", "focus-cancel", "audit-confirm", "audit-cancel"):
            requested = "review"
        elif requested in ("focus-review", "audit-review"):
            requested = "idle"
        if stock not in (188, 189) or not stock+15 <= edge <= stock+190:
            raise SystemExit(f"unexpected synthetic Menu stage extent: {edge-stock}")
        image = pixels(8, stock, 304, edge-stock)
        found = bands(image)
        if requested == "review":
            # The preceding Review button is now disabled; ignore only its
            # own possible faint caption. The four visible review lines,
            # including both exact action labels, must still all be present.
            if len(found) not in (4, 5):
                raise SystemExit(f"unexpected review bands: {len(found)}")
            if len(found) == 5:
                lo, hi = found.pop(0)
                label, _ = text_row(image[max(0, lo-3):hi+4], stock+max(0, lo-3))
                if label != ["review", "first", "bookmark"]:
                    raise SystemExit("review contains an unexpected additional caption")
        if requested == "result" and len(found) == 2:
            lo, hi = found.pop(0)
            label, _ = text_row(image[max(0, lo-3):hi+4], stock+max(0, lo-3))
            if label != ["review", "first", "bookmark"]:
                raise SystemExit("result contains an unexpected additional caption")
        if len(found) != len(expected_rows):
            raise SystemExit(f"expected {len(expected_rows)} caption bands, saw {len(found)}")
        result = None
        for index, ((lo, hi), expected) in enumerate(zip(found, expected_rows, strict=True)):
            if not 5 <= hi-lo+1 <= 23:
                raise SystemExit(f"synthetic caption band {index} has unexpected height: {hi-lo+1}")
            head = max(0, lo-3)
            tail = min(len(image), hi+4)
            words, boxes = text_row(image[head:tail], stock+head)
            if words != expected.split():
                shape = "blank" if not words else f"other {len(words)} tokens"
                raise SystemExit(f"synthetic caption {index} in {requested}: {shape}")
            if index == mark:
                hit_boxes = (boxes[2:] if witness in ("focus-cancel", "audit-cancel") else boxes[:2]) \
                    if requested == "review" else boxes
                x0 = min(box[0] for box in hit_boxes)
                x1 = max(box[0]+box[2] for box in hit_boxes)
                y0 = min(box[1] for box in hit_boxes)
                y1 = max(box[1]+box[3] for box in hit_boxes)
                left_limit, right_limit = (70, 318) if witness in ("focus-cancel", "audit-cancel") else (
                    (12, 152) if requested == "review" else (12, 308))
                if not (left_limit <= x0 < x1 < right_limit and stock < y0 < y1 < edge):
                    raise SystemExit("exact action words are outside the expected side of the owned row")
                if witness == "focus-review":
                    origin = max(42, stock-22)
                    raster = pixels(0, origin, 320, min(408, edge+6)-origin)
                    if not full_review_outline(raster, x0, y0, x1, y1, origin):
                        raise SystemExit("no full-width native focus contour around exact Review")
                    result = ()
                elif witness in ("focus-confirm", "focus-cancel"):
                    raster = pixels(0, stock, 320, edge-stock)
                    if not colored_outline(raster, x0, y0, x1, y1, stock):
                        raise SystemExit("no unique enclosing native focus ring on the target caption")
                    others = boxes[:2] if witness == "focus-cancel" else boxes[2:]
                    if len(others) != 2:
                        raise SystemExit("other native review action has no exact caption")
                    ox0 = min(box[0] for box in others)
                    oy0 = min(box[1] for box in others)
                    ox1 = max(box[0]+box[2] for box in others)
                    oy1 = max(box[1]+box[3] for box in others)
                    if colored_outline(raster, ox0, oy0, ox1, oy1, stock):
                        raise SystemExit("both native review actions claim a focus contour")
                    result = ()
                elif witness.startswith("audit-"):
                    ordinary = pixels(0, stock, 320, edge-stock)
                    origin = max(42, stock-24)
                    wider = pixels(0, origin, 320, min(408, edge+8)-origin)
                    result = audit_outline(wider, x0, y0, x1, y1, origin,
                                           colored_outline(ordinary, x0, y0, x1, y1, stock))
                elif witness == "review-rect":
                    result = (x0, y0, x1, y1)
                else:
                    result = ((x0+x1)//2, (y0+y1)//2)
        if mark >= 0:
            if result is None:
                raise SystemExit("missing exact native action hit")
            if result:
                print(*result)
    else:
        raise SystemExit("unknown synthetic paint operation")
finally:
    x.XCloseDisplay(d)
PAINT
}
edge() { paint edge; }

pointer_mask() {
  at "$window" &&
    timeout -k 1s 3s python3 -I -B - "$window" "$@" <<'POINTER'
import ctypes as c
import sys

raw_window, state, raw_x, raw_y = sys.argv[1:]
window, px, py = map(int, (raw_window, raw_x, raw_y))
assert 0 < window < 2**32 and 0 <= px < 320 and 0 <= py < 620
assert state in ("up", "down")
lib = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
lib.XOpenDisplay.argtypes, lib.XOpenDisplay.restype = [c.c_char_p], ptr
lib.XCloseDisplay.argtypes = [ptr]
lib.XQueryPointer.argtypes = (
    [ptr, wid, c.POINTER(wid), c.POINTER(wid)] + [c.POINTER(ii)] * 4 + [c.POINTER(uu)]
)
lib.XQueryPointer.restype = ii
display = lib.XOpenDisplay(None)
assert display
try:
    root, child, sx, sy, x, y, mask = wid(), wid(), ii(), ii(), ii(), ii(), uu()
    assert lib.XQueryPointer(display, window, *(c.byref(v) for v in (root, child, sx, sy, x, y, mask)))
    assert root.value and (x.value, y.value) == (px, py)
    # Do not clear modifiers: xdotool can release and re-press held buttons.
    assert mask.value == ((1 << 8) if state == "down" else 0)
finally:
    lib.XCloseDisplay(display)
POINTER
}

race_pointer() { pointer_mask "$race_state" "$race_x" "$race_y"; }
race_key() {
  [[ $1 == Escape || $1 == alt+f || $1 == Tab || $1 == shift+Tab || $1 == space ]] &&
    race_pointer && xdo key "$1" && race_pointer
}


watch_dir() {
  local name=$1 directory=$2
  [[ -z "$watcher" && ( "$name" == early || "$name" == existing ) ]] || return 1
  python3 -I -B - "$directory" "$scratch/watch-$name" >"$scratch/watch.log" 2>&1 <<'WATCH' &
import ctypes as c
import os
from pathlib import Path
import select
import stat
import struct
import sys

path, output = map(Path, sys.argv[1:])
directory = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_DIRECTORY)
info = os.fstat(directory)
assert info.st_uid == os.geteuid() and stat.S_IMODE(info.st_mode) == 0o700
libc = c.CDLL(None, use_errno=True)
libc.inotify_init1.argtypes, libc.inotify_init1.restype = [c.c_int], c.c_int
libc.inotify_add_watch.argtypes = [c.c_int, c.c_char_p, c.c_uint]
libc.inotify_add_watch.restype = c.c_int
events = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
assert events >= 0
mask = 0x00000fce  # write, attrib, written-close, create/remove/move, own invalidation
watch = libc.inotify_add_watch(events, os.fsencode(f"/proc/self/fd/{directory}"), mask)
assert watch >= 0
output.with_suffix(".ready").touch(exist_ok=False)
stop = output.with_suffix(".stop")
while True:
    # Drain queued modifications before checking the controller handshake.
    stopping = stop.exists()
    if select.select([events], [], [], 0 if stopping else 0.1)[0]:
        data = os.read(events, 4096)
        if len(data) >= struct.calcsize("iIII"):
            output.with_suffix(".changed").touch(exist_ok=False)
            raise SystemExit(2)  # fail closed on every modification or overflow
        raise SystemExit(3)
    if stopping:
        break
os.close(events)
os.close(directory)
WATCH
  watcher=$!
  wait_for 8 test -f "$scratch/watch-$name.ready" && kill -0 "$watcher" 2>/dev/null
}
watch_unchanged() {
  local name=$1
  : >"$scratch/watch-$name.stop"
  local receipt=0
  wait "$watcher" || receipt=$?
  watcher=''
  (( receipt == 0 )) && [[ ! -e "$scratch/watch-$name.changed" ]]
}


menu_open() {
  wait_for 8 closed || return 1
  base=$closed_edge
  stock=$((base + 102))
  key alt+f
}
menu_close() {
  key Escape && wait_for 8 edge_is "$base"
}
find_button() {
  local kind=$1 raw
  shift
  raw=$(paint mode "$stock" "$kind" "$@") &&
    [[ $raw =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r hit_x hit_y <<<"$raw"
}
stage_review() {
  menu_open &&
    wait_for 10 find_button idle 0 'review first bookmark' &&
    point "$hit_x" "$hit_y" &&
    wait_for 10 find_button review 3 "site localhost" "http port $port" \
      'closing early can leave the result unknown' 'create bookmark cancel review'
}
result_status() {
  local wanted=$1 attempt
  # Ownership remains real; waiting for a worker result never holds the Menu
  # open as if it had a subscriber. Only a fresh physical user inspection polls.
  menu_close || return 1
  for attempt in {1..7}; do
    menu_open || return 1
    if wait_for 3 paint mode "$stock" result -1 "$wanted"; then
      confirmed_result="$wanted"
      return 0
    fi
    if [[ $wanted == 'bookmark created' ]] &&
      paint mode "$stock" result -1 'created disk sync unverified'; then
      confirmed_result='created disk sync unverified'
      return 0
    fi
    if ! paint mode "$stock" result -1 'creating reopen menu to check'; then
      return 1
    fi
    menu_close || return 1
  done
  return 1
}

# Optional native regression. Standard invocations never run or need these
# extra paint/input witnesses. No synthetic fallback on missing focus evidence.
held_card() {
  paint mode "$stock" "$1" 3 "site localhost" "http port $port" \
    'closing early can leave the result unknown' 'create bookmark cancel review'
}
held_exact_root() {
  title 'Bookmark Root' && requests_exact && store_file absent "$save_dir" &&
    [[ -n "$watcher" && ! -e "$scratch/watch-early.changed" ]] &&
    kill -0 "$watcher" 2>/dev/null && race_pointer
}
held_menu_open() {
  wait_for 8 closed || return 1
  base=$closed_edge
  stock=$((base + 102))
  race_key alt+f
}
held_menu_close() {
  race_key Escape && wait_for 8 edge_is "$base" && race_pointer
}
seek_review_by_keyboard() {
  local limit=$((SECONDS + 25)) step
  for step in {1..19}; do
    (( SECONDS < limit )) && race_pointer || return 1
    if paint mode "$stock" focus-review 0 'review first bookmark'; then
      race_pointer || return 1
      return 0
    fi
    race_key Tab || return 1
  done
  return 1
}
held_keyboard_review() {
  held_menu_open && seek_review_by_keyboard &&
    race_key space && wait_for 8 held_card focus-cancel && held_exact_root
}
held_confirm_rectangle() {
  local raw
  raw=$(held_card review-rect) &&
    [[ $raw =~ ^[0-9]{1,3}([[:blank:]][0-9]{1,3}){3}$ ]] || return 1
  read -r rect_l rect_t rect_r rect_b <<<"$raw"
}
held_stale_confirm() {
  phase='held Confirm: calibrate independent native keyboard focus with button up'
  race_state=up race_x=48 race_y=520
  park && race_pointer && held_menu_open && seek_review_by_keyboard ||
    fail 'Unsupported native focus witness: full-width Review contour was not measured.'
  race_key space && wait_for 8 held_card focus-cancel && held_exact_root ||
    fail 'The positively focused Review did not activate the full card with Cancel focused.'
  printf '%s\n' 'Held Confirm: named native Review focus and actual keyboard activation verified.'
  race_key shift+Tab && wait_for 8 held_card focus-confirm &&
    race_key Tab && wait_for 8 held_card focus-cancel && held_exact_root &&
    held_menu_close && held_exact_root ||
    fail 'Unsupported native focus witness: reversible exclusive Create/Cancel focus was not measured.'
  printf '%s\n' 'Held Confirm: independently painted keyboard focus in the exact native review.'

  phase='held Confirm: old complete card, interior press and new keyboard-only review'
  stage_review && wait_for 8 held_card focus-cancel && held_confirm_rectangle && held_exact_root ||
    fail 'Old complete review and its distinct default focus/action were not proven.'
  race_x=$(((rect_l + rect_r) / 2))
  race_y=$(((rect_t + rect_b) / 2))
  (( rect_l + 1 <= race_x && race_x <= rect_r - 2 && rect_t + 1 <= race_y && race_y <= rect_b - 2 )) ||
    fail 'The old Create point is not interior to its exact caption.'
  at "$window" && xdo mousemove --window "$window" "$race_x" "$race_y" && race_pointer ||
    fail 'No owner-bound unpressed pointer at the old Create point.'
  button_held=1
  xdo mousedown 1 || fail 'Could not send the single old physical button-down.'
  race_state=down
  race_pointer && wait_for 8 held_card focus-confirm && held_exact_root ||
    fail 'The old Create view did not show real press focus with Button1 held and no write.'
  held_menu_close && held_exact_root ||
    fail 'Escape did not retire the old complete card while preserving the held gesture.'
  held_keyboard_review && held_confirm_rectangle ||
    fail 'Could not independently rearm and measure a fresh complete card by keyboard while still held.'
  printf '%s\n' 'Held Confirm: fresh keyboard Review was independently verified before releasing Button1.'
  (( rect_l + 1 <= race_x && race_x <= rect_r - 2 && rect_t + 1 <= race_y && race_y <= rect_b - 2 )) &&
    held_exact_root ||
    fail 'The unchanged held pointer is not interior to the new Create caption.'

  phase='held Confirm: one exact old release over fresh Create, no native action or mutation'
  race_pointer && xdo mouseup 1 || fail 'Could not release the held old pointer once.'
  race_state=up
  race_pointer || fail 'Button1 did not clear at the exact unchanged owner and point.'
  button_held=0
  wait_for 8 held_card focus-cancel && held_exact_root &&
    race_key shift+Tab && wait_for 8 held_card focus-confirm && held_exact_root &&
    race_key Tab && wait_for 8 held_card focus-cancel && held_exact_root ||
    fail 'The old release did not leave the fresh review and subsequent native focus transitions intact.'
  held_menu_close && held_exact_root ||
    fail 'Post-release absence, owner, request or modification witness failed.'
  printf '%s\n' 'Held Confirm: old down, rearm without release, fresh hit intersection and one stale up caused no write.'
}

# Observation-only diagnostic: stable, bounded differences from the exact
# synthetic caption neighborhood. Never authorizes any control on paint alone.
focus_sample() {
  local target=$1 raw previous='' attempt
  for attempt in {1..5}; do
    race_pointer || return 1
    if [[ $target == review ]]; then
      raw=$(paint mode "$stock" audit-review 0 'review first bookmark') || return 1
    else
      raw=$(held_card "audit-$target") || return 1
    fi
    [[ $raw =~ ^[0-9]{1,5}([[:blank:]][0-9]{1,5}){5}[[:blank:]][0-9a-f]{64}$ ]] || return 1
    if [[ $raw == "$previous" ]]; then
      focus_metrics=${raw% *}
      focus_digest=${raw##* }
      race_pointer
      return $?
    fi
    previous=$raw
  done
  return 1
}

focus_audit() {
  local step before old metrics0 metrics1 metrics2 observed=0
  local confirm0 confirm1 confirm2 cancel0 cancel1 cancel2
  phase='focus observation only: exact synthetic Review neighborhood under physical Tab'
  race_state=up race_x=48 race_y=520
  park && held_menu_open && focus_sample review ||
    fail 'Could not sample stable native Review caption paint.'
  before=$focus_digest
  old=$before
  printf '%s\n' 'Focus audit fields: strict-outline, saturated top/bottom/left/right, distinct colors.'
  printf 'Focus audit Review step=0: %s\n' "$focus_metrics"
  for step in {1..19}; do
    race_key Tab && focus_sample review && held_exact_root ||
      fail 'Focus observation lost exact owner, safe browser state or stable Review paint.'
    if [[ $focus_digest != "$old" ]]; then
      printf 'Focus audit Review step=%d: %s changed=1 matches-initial=%d\n' \
        "$step" "$focus_metrics" "$([[ $focus_digest == "$before" ]] && printf 1 || printf 0)"
      old=$focus_digest
      observed=$((observed + 1))
    fi
  done
  printf 'Focus audit Review: observed %d changes across 19 exact non-activating Tab inputs.\n' "$observed"
  held_menu_close && held_exact_root || fail 'Unable to close the observed Menu without a side effect.'

  phase='focus observation only: physical exact Review click then forward/reverse non-activating keys'
  # This is the existing known pointer hit for Review (never a Confirm input).
  stage_review && held_exact_root && focus_sample confirm ||
    fail 'Could not sample stable exact Create caption within the complete Review card.'
  confirm0=$focus_digest
  metrics0=$focus_metrics
  focus_sample cancel || fail 'Could not sample the complete card’s Cancel target.'
  cancel0=$focus_digest
  metrics1=$focus_metrics
  race_key shift+Tab && focus_sample confirm && held_exact_root ||
    fail 'Could not observe the exact Create neighborhood after reverse Tab.'
  confirm1=$focus_digest
  metrics2=$focus_metrics
  focus_sample cancel || fail 'Could not sample Cancel after reverse Tab.'
  cancel1=$focus_digest
  printf 'Focus audit card-1 initial-Create: %s; initial-Cancel: %s; reverse-Create: %s; reverse-Cancel: %s\n' \
    "$metrics0" "$metrics1" "$metrics2" "$focus_metrics"
  race_key Tab && focus_sample confirm && held_exact_root ||
    fail 'Could not observe the exact Create neighborhood after forward Tab.'
  confirm2=$focus_digest
  metrics0=$focus_metrics
  focus_sample cancel || fail 'Could not sample Cancel after forward Tab.'
  cancel2=$focus_digest
  printf 'Focus audit card-2 forward-Create: %s; forward-Cancel: %s; Create-change=%d Create-return=%d Cancel-change=%d Cancel-return=%d\n' \
    "$metrics0" "$focus_metrics" "$([[ $confirm1 != "$confirm0" ]] && printf 1 || printf 0)" \
    "$([[ $confirm2 == "$confirm0" ]] && printf 1 || printf 0)" \
    "$([[ $cancel1 != "$cancel0" ]] && printf 1 || printf 0)" \
    "$([[ $cancel2 == "$cancel0" ]] && printf 1 || printf 0)"
  held_menu_close && held_exact_root && watch_unchanged early && close_normal &&
    store_file absent "$save_dir" && requests_exact ||
    fail 'Observation did not preserve the exact no-create/no-request boundary.'
  printf '%s\n' 'Focus audit complete; read-only paint observations, no Confirm or held gesture exercised.'
}

phase='fresh owned primary review has no write and stale site confirmation must fail'
store_file absent "$save_dir" && watch_dir early "$save_dir" ||
  fail 'Fresh destination or independent modification witness is not ready.'
launch save --bookmark-create-dir "$save_dir"
save_pid=$browser
visit '' 'Bookmark Root' root
helper_ok() {
  local result
  if owned_helper_argv "$browser" "$binary" "$save_dir"; then return 0; else result=$?; fi
  (( result != 3 )) || fail 'Private creation operand leaked into a verified native helper.'
  return 1
}
wait_for 8 helper_ok || fail 'Could not prove the exact guarded helper argv boundary.'
printf '%s\n' 'First bookmark save: exact private option absent from positively owned helper argv.'
if (( audit_focus_mode )); then
  focus_audit
  exit 0
fi
stage_review || fail 'Review did not show the full host, transport/port, warning and both actions.'
stale_x=$hit_x
stale_y=$hit_y
store_file absent "$save_dir" && requests_exact || fail 'Review created a file or made a request.'
# Leave the exact captured document; the old Create hit point is now over
# the plain synthetic page, not a new or retargeted control.
visit mismatch 'Bookmark Other' mismatch
(( stale_y > closed_edge + 40 && stale_y < 400 )) ||
  fail 'Stale coordinates are not inside the inert owned page.'
point "$stale_x" "$stale_y" && title 'Bookmark Other' && wait_for 8 edge_is "$closed_edge" &&
  store_file absent "$save_dir" && requests_exact ||
  fail 'The stale physical point affected the new document or wrote a store.'
menu_open && wait_for 10 find_button idle 0 'review first bookmark' &&
  point "$hit_x" "$hit_y" &&
  wait_for 10 paint mode "$stock" ineligible -1 'review first bookmark' 'open a site root to review' &&
  menu_close && store_file absent "$save_dir" && requests_exact ||
  fail 'The ineligible replacement document was reviewed or caused a side effect.'

phase='fresh review and deliberate exact Create publishes at most one store'
visit '' 'Bookmark Root' root
if (( held_mode )); then
  held_stale_confirm
  phase='fresh review and deliberate exact Create publishes at most one store'
fi
stage_review && store_file absent "$save_dir" && requests_exact && watch_unchanged early ||
  fail 'Fresh source review wrote early, changed its requests or lost its complete captions.'
point "$hit_x" "$hit_y" && result_status 'bookmark created' ||
  fail 'The actual Create command did not yield a recognized typed publication result.'
store_file remember-created "$save_dir" "$root" && requests_exact ||
  fail 'Native publication did not match exact versioned private bytes or request boundary.'
if [[ $confirmed_result == 'created disk sync unverified' ]]; then
  printf '%s\n' 'Native first bookmark bytes were published; directory sync was explicitly unverified.'
else
  printf '%s\n' 'Native first bookmark reported creation, and exact versioned bytes were independently verified.'
fi
menu_close
close_normal
store_file verify-created "$save_dir" "$root" && requests_exact ||
  fail 'The published entry did not survive the normal process boundary.'

phase='fresh ordinary read-only launch in a distinct process'
launch read --bookmarks-dir "$save_dir"
[[ $browser != "$save_pid" ]] || fail 'Readback did not run in a distinct process.'
visit readback 'Bookmark Readback' readback
phase='fresh read-only Menu has the exact offset Preview disclosure'
menu_open && wait_for 10 find_button read-button 0 'bookmark preview' ||
  fail 'The owned read-only Menu did not expose its exact collapsed Preview control.'
phase='one physical Preview reveal preserves saved bytes and network ledger'
point "$hit_x" "$hit_y" || fail 'Could not deliver the exact Preview disclosure click.'
store_file verify-created "$save_dir" "$root" && requests_exact ||
  fail 'Preview disclosure changed file identity, bytes, mode or network activity.'
phase='fresh read-only Menu paints the legacy three-caption preview'
if ! wait_for 10 paint mode "$stock" read -1 'bookmark preview' 'bookmarks 1 shown 1' 'localhost'; then
  if grep -Fxq 'expected 3 caption bands, saw 4' "$scratch/paint-class.log"; then
    printf '%s\n' 'FIRST_SAVE_READBACK observed-four-caption-bands' >&2
  fi
  # Diagnostic only. Inspect the entire exact expanded preview with its
  # possible fourth command. Do not activate that command or pass the test.
  if wait_for 5 paint mode "$stock" read -1 'bookmark preview' 'bookmarks 1 shown 1' \
    'localhost' 'review saved bookmark'; then
    store_file verify-created "$save_dir" "$root" && requests_exact ||
      fail 'Four-caption readback changed file identity, bytes, mode or network activity.'
    printf '%s\n' 'FIRST_SAVE_READBACK exact-preview-count-host-review bytes-and-ledger-unchanged' >&2
  fi
  fail 'Fresh read-only Menu did not match the legacy three-caption preview.'
fi
store_file verify-created "$save_dir" "$root" && requests_exact ||
  fail 'Read-only preview changed file identity, bytes, mode or network activity.'
menu_close
close_normal
store_file verify-created "$save_dir" "$root" && requests_exact ||
  fail 'Read-only process exit changed file identity, bytes, mode or network activity.'

phase='real Create against an existing valid empty file fails without overwrite'
store_file seed-empty "$existing_dir" && store_file remember-empty "$existing_dir" ||
  fail 'Could not establish the separately owned valid empty store baseline.'
watch_dir existing "$existing_dir" || fail 'Existing-store modification witness did not arm.'
launch already --bookmark-create-dir "$existing_dir"
visit '' 'Bookmark Root' root
stage_review && store_file verify-empty "$existing_dir" && requests_exact ||
  fail 'Existing-store review did not preserve the exact empty baseline.'
point "$hit_x" "$hit_y" && result_status 'not created no overwrite' ||
  fail 'Actual Create did not produce a typed non-overwrite refusal.'
store_file verify-empty "$existing_dir" && requests_exact ||
  fail 'Existing empty file identity, mode, bytes or directory inventory changed.'
menu_close
close_normal
store_file verify-empty "$existing_dir" && requests_exact && watch_unchanged existing ||
  fail 'Refused writer modified the valid store or created a staging entry.'
printf '%s\n' 'Native first bookmark required a fresh explicit Review and Create, survived a fresh read-only process, and refused the valid existing empty store without overwrite.'
