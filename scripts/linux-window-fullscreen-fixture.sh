#!/usr/bin/env bash
# Dedicated test binary under a fresh Linux Xvfb/Openbox session; no live websites.
set -euo pipefail
[[ $# == 2 && -x "$1" && "$2" == /*/libcef.so && -f "$2" &&
  ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} && "$UID" != 0 ]]
wm_helper="$(dirname -- "${BASH_SOURCE[0]}")/linux-offline-x11-ready.py"
[[ -r "$wm_helper" ]]

scratch="$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-fullscreen.XXXXXX")"
browser_pid='' server_pid='' wm_pid=''
cleanup() {
  local status=$?
  trap - EXIT
  for pid in "$browser_pid" "$server_pid" "$wm_pid"; do
    if [[ -n "$pid" ]]; then
      if jobs -pr | grep -Fxq -- "$pid"; then
        kill "$pid" 2>/dev/null || true
        for _ in {1..30}; do
          if ! jobs -pr | grep -Fxq -- "$pid"; then break; fi
          sleep 0.10
        done
        if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
      fi
      wait "$pid" 2>/dev/null || true
    fi
  done
  if (( status != 0 )); then
    for log in browser.log server.log wm.log; do
      [[ ! -f "$scratch/$log" ]] || tail -n 60 "$scratch/$log" >&2
    done
  fi
  rm -rf -- "$scratch"
  exit "$status"
}
trap cleanup EXIT
export TMPDIR="$scratch" LC_ALL=C
runtime="$(dirname -- "$2")"

wm_ready="$scratch/wm.ready"
env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout -k 3s 160s \
  python3 -B "$wm_helper" start "$wm_ready" "$(type -P openbox)" >"$scratch/wm.log" 2>&1 &
wm_pid=$!
wm_verified() {
  local owner
  kill -0 "$wm_pid" 2>/dev/null && [[ -s "$wm_ready" ]] || return 1
  owner="$(cat -- "$wm_ready")"
  [[ "$owner" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  timeout -k 1s 2s python3 -B "$wm_helper" verify "$owner" >/dev/null 2>&1
}
deadline=$((SECONDS + 27))
while ! wm_verified; do
  if (( SECONDS >= deadline )) || ! kill -0 "$wm_pid" 2>/dev/null; then
    echo 'The owned Openbox did not establish its X11/EWMH readiness.' >&2
    exit 1
  fi
  sleep 0.15
done

python3 -u - "$scratch/port" >"$scratch/server.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

PAGE = b"""<!doctype html><meta charset=utf-8><title>Fullscreen fixture ready</title>
<style>
 body { background: #f6fafc; }
 textarea { position: fixed; left: 24px; bottom: 36px; width: 320px; height: 48px; }
 button { position: fixed; left: 24px; bottom: 104px; height: 44px; }
</style>
<label for=page-draft>Fixture page draft</label>
<textarea id=page-draft autocomplete=off></textarea>
<button id=keyboard-target>Fixture keyboard target</button>
<script>
const edit = document.querySelector('textarea');
const target = document.querySelector('button');
const draft = 'synthetic page draft';
let count = 0;
edit.addEventListener('focus', e => {
  if (e.isTrusted && !count) document.title = 'Fullscreen textarea focused';
});
edit.addEventListener('input', e => {
  if (e.isTrusted && edit.value === draft && !count)
    document.title = 'Fullscreen page draft ready';
});
target.addEventListener('focus', e => {
  if (e.isTrusted && edit.value === draft && !count)
    document.title = 'Fullscreen page target ready';
});
target.addEventListener('keydown', e => {
  if (e.isTrusted && !e.repeat && e.key === 'F8' &&
      document.activeElement === target && edit.value === draft && count < 2) {
    e.preventDefault();
    document.title = 'Fullscreen page key ' + (++count);
  }
});
</script>"""

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path == '/favicon.ico':
            self.send_error(404)
            return
        if self.headers.get('Host') != f'127.0.0.1:{self.server.server_port}' or self.path != '/fullscreen-fixture':
            print('unexpected request', flush=True)
            self.send_error(404)
            return
        print('GET fullscreen fixture', flush=True)
        self.send_response(200)
        self.send_header('Content-Type', 'text/html; charset=utf-8')
        self.send_header('Cache-Control', 'no-store')
        self.send_header('Content-Length', str(len(PAGE)))
        self.end_headers()
        self.wfile.write(PAGE)

with ThreadingHTTPServer(('127.0.0.1', 0), Fixture) as http:
    Path(sys.argv[1]).write_text(str(http.server_port), encoding='ascii')
    http.serve_forever()
PY
server_pid=$!
for _ in {1..80}; do
  [[ -s "$scratch/port" ]] && break
  kill -0 "$server_pid"
  sleep 0.10
done
port="$(cat "$scratch/port")"
[[ "$port" =~ ^[0-9]{1,5}$ ]] && (( port > 0 && port <= 65535 ))

wm_verified
# Create the private log before the background child opens its redirects.
# The first receipt poll must not race a file that does not yet exist.
: > "$scratch/browser.log"
env -u LD_LIBRARY_PATH -u LD_PRELOAD SYMUL_CEF_RESOURCES="$runtime" \
  SYMUL_TEST_FULLSCREEN_PORT="$port" SYMUL_TEST_FULLSCREEN_DIR="$scratch" \
  LD_PRELOAD="$2" "$1" >"$scratch/browser.log" 2>&1 &
browser_pid=$!

wait_line() {
  local expected="$1"
  for _ in {1..90}; do
    kill -0 "$browser_pid" 2>/dev/null || break
    grep -Fxq -- "$expected" "$scratch/browser.log" && return 0
    sleep 0.10
  done
  printf 'Missing exact browser fixture line: %s\n' "$expected" >&2
  return 1
}
for _ in {1..90}; do
  kill -0 "$browser_pid"
  xid="$(sed -nE 's/^FULLSCREEN_WINDOW xid=([1-9a-f][0-9a-f]{0,15})$/\1/p' "$scratch/browser.log")"
  [[ -n "$xid" ]] && break
  sleep 0.10
done
[[ "$xid" =~ ^[1-9a-f][0-9a-f]{0,15}$ ]]
window="$((16#$xid))"
[[ "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"

owned_active() {
  [[ "$(xdotool getactivewindow 2>/dev/null)" == "$window" &&
    "$(xdotool getwindowfocus 2>/dev/null)" == "$window" &&
    "$(xdotool getwindowpid "$window" 2>/dev/null)" == "$browser_pid" ]]
}
wait_title() {
  local label="$1"
  for _ in {1..90}; do
    if owned_active && [[ "$(xdotool getwindowname "$window")" == "Symul | $label" ]]; then
      return 0
    fi
    sleep 0.10
  done
  echo "Missing exact fixture title: $label" >&2
  return 1
}
geometry() {
  xwininfo -id "$window" | awk '
    /Absolute upper-left X:/ { x=$NF }
    /Absolute upper-left Y:/ { y=$NF }
    /^[[:space:]]*Width:/ { w=$NF }
    /^[[:space:]]*Height:/ { h=$NF }
    END {if (x ~ /^-?[0-9]+$/ && y ~ /^-?[0-9]+$/ && w>0 && h>0) print x, y, w, h;
         else exit 1}'
}
native_sample() {
  local expected_bit="$1" expected_bounds="$2" prop state
  owned_active || return 1
  prop="$(xprop -id "$window" _NET_WM_STATE 2>/dev/null)" || return 1
  [[ "$prop" == _NET_WM_STATE* ]] || return 1
  state=off
  [[ "$prop" =~ (^|[[:space:],])_NET_WM_STATE_FULLSCREEN($|[[:space:],]) ]] && state=on
  [[ "$state" == "$expected_bit" && "$(geometry)" == "$expected_bounds" ]]
}
wait_native() {
  local bit="$1" bounds="$2" matches=0
  for _ in {1..90}; do
    if native_sample "$bit" "$bounds"; then
      matches="$((matches + 1))"
      (( matches == 2 )) && return 0
    else
      matches=0
    fi
    sleep 0.10
  done
  echo "Missing stable native fullscreen state $bit with bounds $bounds" >&2
  return 1
}
confirm_stage() {
  local stage="$1" bit="$2" bounds="$3"
  wait_native "$bit" "$bounds"
  native_sample "$bit" "$bounds"
  printf '%s %s %s %s\n' "$xid" "$stage" "$bit" "$bounds" >"$scratch/witness-new"
  mv -- "$scratch/witness-new" "$scratch/native-witness"
  owned_active
  xdotool key --clearmodifiers F10
  wait_line "FULLSCREEN_NATIVE stage=$stage"
  native_sample "$bit" "$bounds"
}
one_get() {
  [[ "$(cat "$scratch/server.log")" == 'GET fullscreen fixture' ]]
}

wait_title 'Fullscreen fixture ready'
xdotool windowsize --sync "$window" 720 520
xdotool windowmove --sync "$window" 60 70
owned_active
normal="$(geometry)"
read -r _ _ width height <<< "$normal"
[[ "$width" == 720 && "$height" == 520 ]]
[[ "$(xdotool getdisplaygeometry)" == '1024 768' ]]
wait_native off "$normal"
one_get

# F11 while the existing native editor holds an unsubmitted draft is inert.
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/address-draft-never-submit"
xdotool key --clearmodifiers F11
wait_line 'FULLSCREEN_ADDRESS_DRAFT observed'
wait_native off "$normal"
xdotool key --clearmodifiers F9
wait_line 'FULLSCREEN_ADDRESS_DRAFT unchanged'
one_get
# Explicit Escape uses current product behavior: cancel the address draft.
xdotool key --clearmodifiers Escape

# Physical click into a visible synthetic page editor, then Tab to its button.
# The measured 720px concept client reserves 252px beside the live page.
owned_active
xdotool mousemove --window "$window" "$((252 + 80))" "$((height - 55))" click 1
wait_title 'Fullscreen textarea focused'
xdotool type --clearmodifiers 'synthetic page draft'
wait_title 'Fullscreen page draft ready'
xdotool key --clearmodifiers Tab
wait_title 'Fullscreen page target ready'

# Trusted F11 comes through the exact main BrowserView; F10 only checks the
# independent exact-XID WM receipt. It does not switch focus or change mode.
xdotool key --clearmodifiers F11
wait_line 'FULLSCREEN_REQUEST stage=1'
confirm_stage 1 on '0 0 1024 768'
owned_active
xdotool key --clearmodifiers F8
wait_title 'Fullscreen page key 1'
one_get
xdotool key --clearmodifiers F11
wait_line 'FULLSCREEN_REQUEST stage=2'
confirm_stage 2 off "$normal"
owned_active
xdotool key --clearmodifiers F8
wait_title 'Fullscreen page key 2'
one_get

owned_active
xdotool key --clearmodifiers alt+F4
for _ in {1..80}; do
  if ! kill -0 "$browser_pid" 2>/dev/null; then break; fi
  sleep 0.15
done
if kill -0 "$browser_pid" 2>/dev/null; then
  echo 'Fullscreen fixture window did not close normally.' >&2
  exit 1
fi
wait "$browser_pid"
browser_pid=''
! xwininfo -id "$window" >/dev/null 2>&1
[[ "$(grep -xcF 'FULLSCREEN_WINDOW clean-close' "$scratch/browser.log")" == 1 ]]
one_get
echo 'Fullscreen fixture verified physical F11, exact native restore, page focus/draft and one document GET.'
