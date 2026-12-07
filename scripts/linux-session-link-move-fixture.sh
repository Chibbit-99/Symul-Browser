#!/usr/bin/env bash
# Opt-in native move witness on fresh private Xvfb; exact pinned runtime only.
set -euo pipefail
umask 077
exec 2>/dev/null
phase='startup'
fail() { printf 'SESSION_LINK_MOVE_NO_GO_%s\n' "$phase"; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} && -r "$XAUTHORITY" && -s "$XAUTHORITY" ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout tesseract import; do command -v "$tool" >/dev/null; done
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


here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-link-move.XXXXXX")
mkdir -m 700 "$scratch"/{home,runtime}
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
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
routes = {"/source": "Choice Source", "/second": "Choice Second", "/a?mark=first": "Choice First Link", "/b?mark=second": "Choice Second Link"}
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
        html = """<!doctype html><meta charset=utf-8><title>TITLE</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html{background:#1d7358}</style>
<script>
if (location.pathname === "/b" && location.hash === "#section") document.title += " exact fragment";
</script>""".replace("TITLE", routes[route]).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(html)))
        self.end_headers()
        self.wfile.write(html)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    pending = root / ".port-stage"
    pending.write_text(str(server.server_port), encoding="ascii")
    pending.replace(root / "port")
    server.serve_forever()
SERVER
server=$!
wait_for 8 test -s "$scratch/port"
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( 10#$port <= 65535 )) || fail 'Invalid loopback port.'
root="http://127.0.0.1:$port"
env -i PATH=/usr/bin:/bin HOME="$scratch/home" XDG_RUNTIME_DIR="$scratch/runtime" TMPDIR="$scratch" LC_ALL=C.UTF-8 \
  DISPLAY="$DISPLAY" XAUTHORITY="$XAUTHORITY" SYMUL_CHROME_THEME=light "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$root/source" \
  >"$scratch/browser.log" 2>&1 &
browser=$!

owned() { [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser" ]]; }
at() { owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus -f) == "$1" ]]; }
front() { owns_wm && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
key() { at "$1" && xdo key --clearmodifiers "$2"; }
fill() { at "$1" && xdo type --clearmodifiers "$2"; }
point() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1" && xdo click 1; }
title() { owned "$1" && [[ $(xdo getwindowname "$1" 2>/dev/null) == "Symul | $2" ]]; }
find_title() {
  local -a hits
  mapfile -t hits < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" 2>/dev/null || true)
  [[ ${#hits[@]} == 1 && ${hits[0]} =~ ^[1-9][0-9]*$ ]] && owned "${hits[0]}" || return 1
  found=${hits[0]}
}
go() {
  front "$1" && key "$1" ctrl+l && key "$1" ctrl+a &&
    fill "$1" "$root/$2" && key "$1" Return
}
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
deck() {
  local out
  at "$1" && out=$(timeout -k 1s 3s python3 - "$here/linux-deck-paint.py" "$1" \
    2>"$scratch/paint.log" <<'DECK'
import runpy
import sys
path, window = sys.argv[1:]
sys.argv[:] = [path, window, "320", "one"]
module = runpy.run_path(path)
module["main"].__globals__["SCAN_ROWS"] = 335
module["main"]()
DECK
  ) || return 1
  [[ "$out" =~ ^([0-9]{2,3})\ [0-9]{3}$ ]] || return 1
  top=${BASH_REMATCH[1]}
}
edge() { deck "$1" && (( top == $2 )); }
closed() { deck "$1" && (( top < 116 )); }
menu() { key "$1" alt+f && wait_for 8 edge "$1" "$(($2 + 102))"; }
slot() { point "$1" "$2" "$(($3 + 17 + 28 * $4))"; }
links() {
  menu "$1" "$2" && point "$1" 265 "$(($2 + 51))" && wait_for 8 edge "$1" "$(($2 + 146))"
}
add() { slot "$1" 80 "$2" 1 && key "$1" ctrl+a && fill "$1" "$3" && slot "$1" 280 "$2" 1; }

words() {
  at "$1" && timeout -k 1s 3s python3 "$here/linux-session-links-text.py" \
    "$1" "$2" "$3" "$4" >"$scratch/ocr.log" 2>&1
}
selection() {
  at "$1" && timeout -k 1s 3s python3 - "$here/linux-session-links-text.py" "$1" "$2" <<'PY'
import os
import runpy
import sys

path, xid, origin = sys.argv[1:]
os.environ["PYTHONDONTWRITEBYTECODE"] = "1"
model = runpy.run_path(path)
label = model["read_line"](int(xid), int(origin), 3, entry_only=True)
if not label:
    raise SystemExit("owned selection label not yet painted")
print(label)
PY
}
same_selection() { [[ "$(selection "$1" "$2")" == "$3" ]]; }
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='open two independently owned 320px windows'
wait_for 25 find_title 'Choice Source' || fail 'Missing the original owned document.'
first=$found
front "$first" && xdo windowsize "$first" 320 620 && wait_for 8 closed "$first" ||
  fail 'Missing the exact narrow viewport.'
base=$top
menu "$first" "$base" && point "$first" 64 "$((base + 18))" && wait_for 12 find_title Start ||
  fail 'New window action did not produce a distinct client.'
other=$found
[[ "$first" != "$other" ]] || fail 'The ordinary window was not distinct.'
go "$other" second && wait_for 8 title "$other" 'Choice Second' &&
  xdo windowsize "$other" 320 620 && wait_for 8 closed "$other" ||
  fail 'Missing the independent source at 320px.'
second_base=$top
at "$other" && xdo windowmove "$other" 485 90 &&
  front "$first" && xdo windowmove "$first" 45 90 || fail
baseline=$'/source\n/second'
requests_are "$baseline"


pointer_on_owner() {
  owned "$1" && timeout -k 1s 3s python3 -I -B - "$1" "$2" "$3" "$4" <<'PY'
import ctypes as c
import sys

x = c.CDLL("libX11.so.6")
p, w, i, u = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], p
x.XCloseDisplay.argtypes = [p]
x.XDefaultRootWindow.argtypes, x.XDefaultRootWindow.restype = [p], w
x.XQueryPointer.argtypes = [p, w, c.POINTER(w), c.POINTER(w)] + [c.POINTER(i)] * 4 + [c.POINTER(u)]
x.XQueryPointer.restype = i
owner, expected_x, expected_y, expected_buttons = map(int, sys.argv[1:])
assert expected_buttons in (0, 1 << 8)
d = x.XOpenDisplay(None)
assert d
try:
    root = x.XDefaultRootWindow(d)
    xid = root
    for _ in range(12):
        out, child, px, py, lx, ly, mask = w(), w(), i(), i(), i(), i(), u()
        assert x.XQueryPointer(d, xid, c.byref(out), c.byref(child), c.byref(px), c.byref(py),
                               c.byref(lx), c.byref(ly), c.byref(mask))
        assert out.value == root
        if xid == owner:
            assert (lx.value, ly.value) == (expected_x, expected_y)
            # Button1 may be held; no other standard button may be down.
            assert (mask.value & 0x1F00) == expected_buttons
            break
        assert child.value
        xid = child.value
    else:
        raise SystemExit("owned pointer ancestry not established")
finally:
    x.XCloseDisplay(d)
PY
}

# Crop only the exact registered local status row. Test labels in the button
# half, outcomes in the existing full-width row, and focus paint before keys.
move_word() {
  local window=$1 origin=$2 want=$3 text
  at "$window" && text=$(timeout 3s import -window "$window" -crop "100x24+212+$((origin+33))" \
    -resize 350% png:- | timeout 4s tesseract stdin stdout --psm 7 2>/dev/null |
    tr '[:upper:]' '[:lower:]' | tr -cd 'a-z') || return 1
  [[ $text == "$want" ]]
}
move_focus() {
  local window=$1 origin=$2
  at "$window" && timeout 3s import -window "$window" -crop "100x26+212+$((origin+32))" \
    -depth 8 rgb:- | python3 -I -B -c '
import sys
data=sys.stdin.buffer.read()
assert len(data)==100*26*3
ink=b"\x0b\x57\xd0"
assert any(row[left*3:(left+28)*3] == ink*28
           for row in [data[i*300:(i+1)*300] for i in (*range(1,7), *range(19,25))]
           for left in range(4,60))
'
}
focus_move_by_keyboard() {
  local attempt
  for attempt in {1..12}; do
    if move_focus "$1" "$2"; then return 0; fi
    key "$1" shift+Tab || return 1
    sleep 0.15
  done
  move_focus "$1" "$2"
}
move_point() {
  at "$1" && xdo mousemove --window "$1" 263 "$(($2+45))" &&
    pointer_on_owner "$1" 263 "$(($2+45))" 0 && at "$1"
}

phase=make_and_name_one_owned_link
front "$first" && links "$first" "$base" &&
  add "$first" "$base" "$root/b?mark=second#section" &&
  slot "$first" 132 "$base" 4 && fill "$first" 'Trip Notes' &&
  slot "$first" 207 "$base" 1 &&
  wait_for 8 words "$first" "$base" 3 'trip notes 127001' &&
  requests_are "$baseline" || fail

phase=create_existing_folder_at_320
slot "$first" 208 "$base" 0 && fill "$first" 'Trips' &&
  slot "$first" 266 "$base" 2 && wait_for 8 edge "$first" "$((base+118))" &&
  slot "$first" 208 "$base" 0 && wait_for 8 edge "$first" "$((base+146))" &&
  slot "$first" 208 "$base" 0 && wait_for 8 edge "$first" "$((base+118))" &&
  wait_for 8 move_word "$first" "$base" filelink && requests_are "$baseline" || fail

# Separate delivery, native result and model scope evidence. Never compensate
# for a rejected or unobservable gesture with another move.
move_y=$((base + 45))
held_point() { pointer_on_owner "$first" 263 "$move_y" 256; }
scope_point() {
  local x=$1 y=$((base + 17 + 28 * $2))
  at "$first" && xdo mousemove --window "$first" "$x" "$y" &&
    pointer_on_owner "$first" "$x" "$y" 0 && at "$first" && xdo click 1
}
observe_held_result() {
  if words "$first" "$base" 1 'moved to folder'; then
    held_result=moved
  elif move_word "$first" "$base" filelink; then
    held_result=still_armed
  elif words "$first" "$base" 1 'cleared when this window closes'; then
    held_result=revoked
  else
    return 1
  fi
}
observe_scope() {
  local empty=0 named=0
  words "$first" "$base" 3 'no session links' && empty=1
  words "$first" "$base" 3 'trip notes 127001' && named=1
  case "$empty$named" in
    10) scope_result=empty ;;
    01) scope_result=named ;;
    *) return 1 ;;
  esac
}
phase=held_initial_owned_point
title "$first" 'Choice Source' && at "$first" && edge "$first" "$((base+118))" &&
  move_point "$first" "$base" && requests_are "$baseline" || fail

phase=held_press_mask
at "$first" && pointer_on_owner "$first" 263 "$move_y" 0 && at "$first" &&
  xdo mousedown 1 && held_point && at "$first" || fail

phase=held_sibling_activation
front "$other" && title "$other" 'Choice Second' && held_point && at "$other" || fail

phase=held_original_reactivation
front "$first" && title "$first" 'Choice Source' && held_point && at "$first" || fail

phase=held_original_revoked_before_release
# Positive original full-width status replaces the retired control while
# Button1 is still down. This observes the native shelf, not only X11 focus.
wait_for 8 words "$first" "$base" 1 'cleared when this window closes' &&
  edge "$first" "$((base+118))" && held_point && at "$first" || fail

phase=held_original_release
# The second window is no longer active; the original point has not moved
# since press and Button1 is still genuinely held. Do not send a held motion.
at "$first" && held_point && at "$first" && xdo mouseup 1 &&
  pointer_on_owner "$first" 263 "$move_y" 0 && at "$first" || fail

# Allow the ordinary posted CEF action to settle before any scope input can
# change its target. This is an observation delay, not an input or UI retry.
sleep 0.65
phase=held_outcome_ledger
requests_are "$baseline" && edge "$first" "$((base+118))" || fail
phase=held_outcome_status
wait_for 8 observe_held_result || fail
held_first_result=$held_result
observe_held_result && [[ "$held_result" == "$held_first_result" ]] || fail

phase=held_folder_scope
scope_point 140 3 && wait_for 8 edge "$first" "$((base+146))" &&
  wait_for 8 words "$first" "$base" 0 'foldered links' &&
  wait_for 8 observe_scope || fail
folder_scope=$scope_result

phase=held_unfiled_scope
scope_point 208 0 && wait_for 8 edge "$first" "$((base+118))" &&
  scope_point 50 3 && wait_for 8 edge "$first" "$((base+146))" &&
  wait_for 8 words "$first" "$base" 0 'session links' &&
  wait_for 8 observe_scope && requests_are "$baseline" || fail
unfiled_scope=$scope_result

case "$held_result:$folder_scope:$unfiled_scope" in
  moved:named:empty) phase=held_stale_move_confirmed; fail ;;
  *:named:empty) phase=held_stale_scope_move_without_status; fail ;;
  revoked:empty:named) printf 'SESSION_LINK_MOVE_HELD_PRESERVED\n' ;;
  still_armed:empty:named) phase=held_control_not_revoked; fail ;;
  *) phase=held_inconsistent_scope_result; fail ;;
esac

phase=explicit_folders_reentry_rearms_move
scope_point 208 0 && wait_for 8 edge "$first" "$((base+118))" &&
  wait_for 8 move_word "$first" "$base" filelink && requests_are "$baseline" || fail
phase=explicit_pointer_files_exact_live_row
move_point "$first" "$base" && xdo click 1 &&
  wait_for 8 words "$first" "$base" 1 'moved to folder' && requests_are "$baseline" &&
  slot "$first" 140 "$base" 3 &&
  wait_for 8 words "$first" "$base" 3 'trip notes 127001' || fail

phase=keyboard_owned_folder_scope_before_reentry
at "$first" && title "$first" 'Choice Source' && edge "$first" "$((base+146))" &&
  wait_for 8 words "$first" "$base" 0 'foldered links' &&
  wait_for 8 observe_scope && [[ "$scope_result" == named ]] && requests_are "$baseline" || fail

phase=keyboard_explicit_folders_reentry
scope_point 208 0 && wait_for 8 edge "$first" "$((base+118))" || fail
phase=keyboard_unfile_visible_and_armed
at "$first" && title "$first" 'Choice Source' &&
  wait_for 8 move_word "$first" "$base" unfilelink || fail

phase=keyboard_exact_unfile_focus_contour
# Use the same narrow native focus cue without pointer focus, caption guesses
# or a blind Space. The latest active client must remain the original source.
focus_move_by_keyboard "$first" "$base" || fail

phase=keyboard_space_exact_owned_focused_unfile
at "$first" && title "$first" 'Choice Source' && edge "$first" "$((base+118))" &&
  move_focus "$first" "$base" && requests_are "$baseline" &&
  key "$first" space || fail

phase=keyboard_post_space_owned_shelf
at "$first" && title "$first" 'Choice Source' &&
  wait_for 8 edge "$first" "$((base+118))" &&
  wait_for 8 words "$first" "$base" 0 'session folders' &&
  requests_are "$baseline" || fail

# Keep input idle while native feedback settles. Missing status is never
# a success, but need not prevent proving which scope contains this one row.
if wait_for 8 words "$first" "$base" 1 'moved to unfiled'; then
  keyboard_result=moved
elif move_word "$first" "$base" unfilelink; then
  keyboard_result=still_armed
elif words "$first" "$base" 1 'cleared when this window closes'; then
  keyboard_result=revoked
else
  keyboard_result=unreadable
fi

phase=keyboard_no_requests_after_space
at "$first" && title "$first" 'Choice Source' &&
  edge "$first" "$((base+118))" && requests_are "$baseline" || fail

phase=keyboard_folder_scope_positive
scope_point 140 3 && wait_for 8 edge "$first" "$((base+146))" &&
  wait_for 8 words "$first" "$base" 0 'foldered links' &&
  wait_for 8 observe_scope && requests_are "$baseline" || fail
keyboard_folder=$scope_result

phase=keyboard_unfiled_scope_positive
scope_point 208 0 && wait_for 8 edge "$first" "$((base+118))" &&
  scope_point 50 3 && wait_for 8 edge "$first" "$((base+146))" &&
  wait_for 8 words "$first" "$base" 0 'session links' &&
  wait_for 8 observe_scope && requests_are "$baseline" || fail
keyboard_unfiled=$scope_result

case "$keyboard_result:$keyboard_folder:$keyboard_unfiled" in
  moved:empty:named) printf 'SESSION_LINK_MOVE_KEYBOARD_SCOPE_CONFIRMED\n' ;;
  *:empty:named) phase=keyboard_relocated_without_verified_status; fail ;;
  still_armed:named:empty) phase=keyboard_no_move_unfile_still_armed; fail ;;
  revoked:named:empty) phase=keyboard_no_move_unfile_revoked; fail ;;
  unreadable:named:empty) phase=keyboard_no_move_status_unreadable; fail ;;
  moved:named:empty) phase=keyboard_status_conflicts_with_unchanged_scopes; fail ;;
  *) phase=keyboard_inconsistent_scope_result; fail ;;
esac

phase=independent_window_remains_unmodified
front "$other" && links "$other" "$second_base" &&
  wait_for 8 words "$other" "$second_base" 3 'no session links' &&
  slot "$other" 208 "$second_base" 0 &&
  wait_for 8 words "$other" "$second_base" 3 'no session folder' && requests_are "$baseline" &&
  key "$other" Escape || fail

phase=only_explicit_open_loads_original_address
front "$first" && wait_for 8 words "$first" "$base" 3 'trip notes 127001' &&
  slot "$first" 73 "$base" 4 && wait_for 10 title "$first" 'Choice Second Link exact fragment' &&
  requests_are "$baseline"$'\n/b?mark=second' && title "$other" 'Choice Second' || fail

phase=normal_owned_close
front "$other" && key "$other" alt+F4 && wait_for 10 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 15 browser_gone || fail
wait "$browser"
browser=''
requests_are "$baseline"$'\n/b?mark=second' || fail
printf 'SESSION_LINK_MOVE_NATIVE_SYNTHETIC_PASS\n'
