#!/usr/bin/env bash
# Standalone synthetic Reader test under owned authenticated Xvfb.
set -euo pipefail
phase=startup
fail() { printf 'Reader fixture (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the dedicated harnessless fixture executable and pinned libcef.so.'
[[ "$UID" != 0 && -n ${XAUTHORITY:-} && -n ${DISPLAY:-} ]] ||
  fail 'Use private authenticated Xvfb as an ordinary user.'
for tool in python3 xdotool openbox timeout tesseract; do command -v "$tool" >/dev/null; done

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
    raise SystemExit("Reader fixture requires the private Xvfb owned by this xvfb-run")
DISPLAY_CHECK

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
wm_helper="$here/linux-offline-x11-ready.py"
[[ -r "$wm_helper" ]] || fail 'The owned window manager helper is missing.'
fixture_bin=$1
runtime_lib=$2
runtime=$(dirname -- "$runtime_lib")
[[ -f "$runtime/resources.pak" && -d "$runtime/locales" ]] ||
  fail 'The pinned CEF resources are incomplete.'
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-reader.XXXXXX")
export TMPDIR="$scratch"
wm_pid='' server_pid='' browser_pid=''

stop_child() {
  local pid=$1
  [[ -n "$pid" ]] || return 0
  if jobs -pr | grep -Fxq -- "$pid"; then
    kill "$pid" 2>/dev/null || true
    for _ in {1..25}; do
      jobs -pr | grep -Fxq -- "$pid" || break
      sleep 0.10
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
  fi
  wait "$pid" 2>/dev/null || true
}

cleanup() {
  local rc=$?
  trap - EXIT
  stop_child "$browser_pid"
  stop_child "$server_pid"
  stop_child "$wm_pid"
  if (( rc != 0 )); then
    printf 'Reader fixture failed at %s.\n' "$phase" >&2
    if [[ -f "$scratch/browser.log" ]]; then
      grep -E '^Reader fixture(:| failed:)' "$scratch/browser.log" |
        head -n 12 >&2 || true
    fi
    if [[ -f "$scratch/reader-paint.log" ]]; then
      grep -E '^paint (foreground-owner-unavailable|display-unavailable|client-(geometry-unavailable|geometry-outside-fixture width=[0-9]+ height=[0-9]+ depth=[0-9]+|image-unavailable)|contrast-not-article-shaped|recognizer-unavailable|readback heading=[01] paragraph=[01] literal=[01])$' \
        "$scratch/reader-paint.log" | tail -n 1 >&2 || true
    fi
    if [[ -f "$scratch/requests" ]]; then
      wc -l <"$scratch/requests" >&2 || true
    fi
  fi
  rm -rf -- "$scratch"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

wait_for() {
  local deadline=$((SECONDS + $1)); shift
  while (( SECONDS < deadline )); do
    if "$@"; then return 0; fi
    sleep 0.15
  done
  return 1
}
xdo() { timeout -k 1s 3s xdotool "$@"; }

env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 3s 180s python3 \
  "$wm_helper" start "$scratch/wm.ready" "$(type -P openbox)" >"$scratch/wm.log" 2>&1 &
wm_pid=$!
owns_wm() {
  local value
  [[ -s "$scratch/wm.ready" ]] && kill -0 "$wm_pid" 2>/dev/null || return 1
  value=$(cat -- "$scratch/wm.ready") || return 1
  [[ "$value" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 1s 2s \
    python3 "$wm_helper" verify "$value" >/dev/null 2>&1
}
wait_for 25 owns_wm || fail 'The owned Openbox did not establish foreground routing.'

: >"$scratch/requests"
env -u LD_PRELOAD -u LD_LIBRARY_PATH python3 - "$scratch" <<'SERVER' &
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import sys
base = Path(sys.argv[1])
class Listener(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass
    def handle_one_request(self):
        # Record an accepted HTTP connection even if no valid request follows.
        with (base / "requests").open("a", encoding="ascii") as out:
            out.write("unexpected\n")
        self.close_connection = True
with HTTPServer(("127.0.0.1", 0), Listener) as server:
    stage = base / "port.pending"
    stage.write_text(str(server.server_port), encoding="ascii")
    stage.replace(base / "port")
    server.serve_forever()
SERVER
server_pid=$!
wait_for 8 test -s "$scratch/port" || fail 'Expected private loopback negative witness.'
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) || fail 'Invalid fixture listener.'

phase=launch
owns_wm || fail 'The isolated Openbox changed before startup.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD SYMUL_CEF_RESOURCES="$runtime" \
  SYMUL_READER_FIXTURE_PORT="$port" LD_PRELOAD="$runtime_lib" \
  "$fixture_bin" >"$scratch/browser.log" 2>&1 &
browser_pid=$!

one_title() {
  local -a matches
  kill -0 "$browser_pid" 2>/dev/null || return 1
  mapfile -t matches < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name "^$1$" 2>/dev/null || true
  )
  [[ ${#matches[@]} == 1 && ${matches[0]} =~ ^[1-9][0-9]*$ ]] || return 1
  [[ $(xdo getwindowpid "${matches[0]}") == "$browser_pid" &&
     $(xdo getwindowname "${matches[0]}") == "$1" ]] || return 1
  printf '%s\n' "${matches[0]}"
}
foreground() {
  owns_wm && [[ $(xdo getwindowpid "$1") == "$browser_pid" &&
     $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]]
}
activate() { xdo windowactivate --sync "$1" && foreground "$1"; }
press() { foreground "$1" && xdo key --clearmodifiers "$2"; }
both_ready() {
  reader=$(one_title 'Reader isolated fixture ready') &&
  normal=$(one_title 'Reader normal fixture ready') && [[ "$reader" != "$normal" ]]
}
article_ready() { [[ $(one_title 'Reader article fixture ready') == "$reader" ]]; }
initial_reader_focus_stable() {
  if article_ready && foreground "$reader"; then
    reader_focus_streak=$((reader_focus_streak + 1))
    (( reader_focus_streak >= 2 ))
  else
    reader_focus_streak=0
    return 1
  fi
}
focus_role() {
  case "$1" in
    "$reader") printf reader ;;
    "$normal") printf normal ;;
    *) printf other ;;
  esac
}
report_initial_focus() {
  local active="unavailable" keyboard="unavailable" wm=0 article=0 ordinary=0
  owns_wm && wm=1
  article_ready && article=1
  [[ $(one_title 'Reader normal fixture ready') == "$normal" ]] && ordinary=1
  if active=$(xdo getactivewindow 2>/dev/null); then active=$(focus_role "$active"); else active=unavailable; fi
  if keyboard=$(xdo getwindowfocus 2>/dev/null); then keyboard=$(focus_role "$keyboard"); else keyboard=unavailable; fi
  printf 'Reader focus witness: wm=%s same_reader=%s same_normal=%s active=%s keyboard=%s\n' \
    "$wm" "$article" "$ordinary" "$active" "$keyboard" >&2
}
marker() { grep -Fxq -- "$1" "$scratch/browser.log"; }

read_paint() {
  # Reprove actual foreground and owned title on every captured sample.
  foreground "$reader" && article_ready || {
    printf 'paint foreground-owner-unavailable\n' >&2
    return 1
  }
  # Test-owned native window only. No image or OCR text is written or exported.
  env -u LD_PRELOAD -u LD_LIBRARY_PATH python3 - "$reader" <<'PAINT'
import ctypes as c
import os
import re
import subprocess
import sys


def missing(reason):
    print(f"paint {reason}", file=sys.stderr)
    raise SystemExit(1)


x11 = c.CDLL("libX11.so.6")
p, u, n = c.c_void_p, c.c_ulong, c.c_uint
x11.XOpenDisplay.argtypes, x11.XOpenDisplay.restype = [c.c_char_p], p
x11.XGetGeometry.argtypes = [
    p, u, c.POINTER(u), c.POINTER(c.c_int), c.POINTER(c.c_int), *([c.POINTER(n)] * 4)
]
x11.XGetImage.argtypes = [p, u, c.c_int, c.c_int, n, n, u, c.c_int]
x11.XGetImage.restype = p
x11.XGetPixel.argtypes, x11.XGetPixel.restype = [p, c.c_int, c.c_int], u
x11.XDestroyImage.argtypes, x11.XCloseDisplay.argtypes = [p], [p]
display = x11.XOpenDisplay(None)
if not display:
    missing("display-unavailable")
try:
    xid = int(sys.argv[1])
    root, left, top = u(), c.c_int(), c.c_int()
    width, height, border, depth = [n() for _ in range(4)]
    if not x11.XGetGeometry(
        display, xid, c.byref(root), c.byref(left), c.byref(top),
        *(c.byref(v) for v in (width, height, border, depth))
    ):
        missing("client-geometry-unavailable")
    if not 400 <= width.value <= 650 or not 300 <= height.value <= 620 or depth.value != 24:
        missing(f"client-geometry-outside-fixture width={width.value} height={height.value} depth={depth.value}")
    w, h = min(535, width.value), min(275, height.value)
    picture = x11.XGetImage(display, xid, 0, 0, w, h, u(-1), 2)
    if not picture:
        missing("client-image-unavailable")
    try:
        pixels, ink = bytearray(), 0
        for b in range(h):
            line = bytearray()
            for a in range(w):
                rgb = x11.XGetPixel(picture, a, b)
                gray = (77 * ((rgb >> 16) & 255) + 150 * ((rgb >> 8) & 255)
                        + 29 * (rgb & 255)) >> 8
                ink += gray < 130
                line.extend((gray, gray))
            pixels.extend(line * 2)
    finally:
        x11.XDestroyImage(picture)
finally:
    x11.XCloseDisplay(display)

if not 80 <= ink <= w * h // 3:
    missing("contrast-not-article-shaped")
pgm = f"P5\n{w * 2} {h * 2}\n255\n".encode() + pixels
try:
    out = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "6"], input=pgm,
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=True, timeout=4,
        env=dict(os.environ, OMP_THREAD_LIMIT="1"),
    ).stdout.decode("utf-8")
except (subprocess.SubprocessError, UnicodeError):
    missing("recognizer-unavailable")
words = " ".join(re.findall(r"[a-z0-9]+", out.lower()))
witnesses = [t in words for t in (
    "reader fixture landmark", "neutral synthetic text", "fixture refusal"
)]
if not all(witnesses):
    heading, paragraph, literal = map(int, witnesses)
    missing(f"readback heading={heading} paragraph={paragraph} literal={literal}")
PAINT
}

phase=overlap
reader='' normal=''
wait_for 25 both_ready && activate "$reader" && [[ ! -s "$scratch/requests" ]] ||
  fail 'Did not measure two exact native contexts before triggering Reader.'
press "$reader" alt+f || fail 'The native Reader gesture did not reach its scoped window.'
phase=article-title
wait_for 16 article_ready &&
  marker 'Reader fixture: verified article load' ||
  fail 'Native Article title and served-owner receipt did not agree.'
phase=article-refocus
# Both native requests were sent by the single original ARM gesture. That
# competing navigation may legitimately move X11 focus before the article
# title arrives. Do not repeat or suppress either navigation; re-attest and
# raise only the same Reader XID after its actual document delivery.
owns_wm && article_ready &&
  [[ $(one_title 'Reader normal fixture ready') == "$normal" ]] ||
  fail 'The two original native Reader windows changed before focus recovery.'
xdo windowactivate --sync "$reader" || {
  report_initial_focus
  fail 'Could not activate the same owned Reader document.'
}
reader_focus_streak=0
wait_for 8 initial_reader_focus_stable || {
  report_initial_focus
  fail 'The same Reader document did not acquire stable active and keyboard focus.'
}
phase=article-paint
wait_for 12 read_paint 2>"$scratch/reader-paint.log" ||
  fail 'Could not witness the exact three rendered text roles in the same native article.'
phase=overlap-no-http
[[ ! -s "$scratch/requests" ]] || fail 'Unexpected loopback connection during article mount.'

phase=replay-and-foreign
press "$reader" alt+r &&
  press "$reader" alt+F6 &&
  activate "$normal" &&
  press "$normal" alt+F6 &&
  [[ $(one_title 'Reader normal fixture ready') == "$normal" ]] &&
  activate "$reader" && wait_for 8 read_paint 2>"$scratch/reader-paint.log" && [[ ! -s "$scratch/requests" ]] ||
  fail 'Scoped replay/foreign/loopback attempts changed visual or network witness.'

phase=close
press "$reader" alt+F4 && activate "$normal" && press "$normal" alt+F4 ||
  fail 'Could not close both native test windows normally.'
stopped() { ! kill -0 "$browser_pid" 2>/dev/null; }
wait_for 12 stopped && wait "$browser_pid" ||
  fail 'Native callback, request classification or orderly drain failed.'
browser_pid=''
marker 'Reader fixture: both native owners drained' &&
  [[ ! -s "$scratch/requests" ]] && owns_wm ||
  fail 'Expected final native drain and no HTTP connections.'
echo 'Reader fixture: isolated paint and replay/foreign/no-network denial; normal drain.'
