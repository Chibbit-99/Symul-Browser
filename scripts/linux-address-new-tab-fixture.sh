#!/usr/bin/env bash
# Ordinary Symul address Alt+Enter test. Use a private Xvfb display.
set -euo pipefail

fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -f "$2" ]] ||
  fail 'Pass the absolute ordinary browser executable and pinned libcef.so paths.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ &&
  -n ${XAUTHORITY:-} && "$UID" != 0 ]] || fail 'Use a private authenticated non-root Xvfb display.'
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
wm_helper="$script_dir/linux-offline-x11-ready.py"
deck_helper="$script_dir/linux-deck-paint.py"
preview="$script_dir/run-linux-preview.sh"
[[ -r "$wm_helper" && -r "$deck_helper" && -x "$preview" ]] ||
  fail 'The product fixture needs the existing private Xvfb, paint, and preview helpers.'
for tool in python3 xdotool timeout openbox xev stdbuf; do
  command -v "$tool" >/dev/null || fail "Missing fixture dependency: $tool."
done
openbox_bin=$(type -P openbox)
browser_bin=$1
runtime=$(dirname -- "$2")
[[ -f "$runtime/resources.pak" && -d "$runtime/locales" ]] ||
  fail 'The pinned CEF runtime is incomplete.'
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-address-new-tab.XXXXXX")
export TMPDIR="$scratch"
browser_pid='' fixture_pid='' wm_pid='' key_probe_pid=''
phase='startup'
held=0

stop_child() {
  local pid=$1
  [[ -n "$pid" ]] || return 0
  if jobs -pr | grep -Fxq -- "$pid"; then
    kill "$pid" 2>/dev/null || true
    for _ in {1..30}; do
      if ! jobs -pr | grep -Fxq -- "$pid"; then break; fi
      sleep 0.10
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
  fi
  wait "$pid" 2>/dev/null || true
}

cleanup() {
  local status=$?
  trap - EXIT
  if (( held )); then xdo keyup Return Shift_L Alt_L 2>/dev/null || true; fi
  stop_child "$key_probe_pid"
  stop_child "$browser_pid"
  stop_child "$fixture_pid"
  stop_child "$wm_pid"
  if (( status != 0 )); then
    printf 'Address new-tab fixture stopped: stage=%s\n' "$phase" >&2
    [[ ! -r "$scratch/requests" ]] || cat "$scratch/requests" >&2
  fi
  rm -rf -- "$scratch"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

wait_until() {
  local timeout_secs=$1
  shift
  local deadline=$((SECONDS + timeout_secs))
  while (( SECONDS < deadline )); do
    if "$@"; then return 0; fi
    sleep 0.15
  done
  return 1
}

xdo() { timeout -k 1s 3s xdotool "$@"; }
exists() { xdo getwindowgeometry "$1" >/dev/null 2>&1; }
visible_owned() {
  local window=$1 name=$2
  local -a matches
  mapfile -t matches < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name "^Symul \\| $name$" 2>/dev/null || true
  )
  [[ ${#matches[@]} == 1 && ${matches[0]} == "$window" &&
    $(xdo getwindowpid "$window" 2>/dev/null) == "$browser_pid" ]]
}
discover() {
  local -a matches
  mapfile -t matches < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name "^Symul \\| $1$" 2>/dev/null || true
  )
  [[ ${#matches[@]} == 1 && ${matches[0]} =~ ^[1-9][0-9]*$ ]] || return 1
  visible_owned "${matches[0]}" "$1" || return 1
  printf '%s\n' "${matches[0]}"
}
foreground() {
  [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser_pid" ]] &&
    xdo windowactivate --sync "$1" &&
    [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]]
}
owned_visible_count() {
  kill -0 "$browser_pid" 2>/dev/null || return 1
  local -a matches
  mapfile -t matches < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name '^Symul( \| .*)?$' 2>/dev/null || true
  )
  [[ ${#matches[@]} == "$1" ]]
}
requests_are() {
  local expected=$1
  printf '%s\n' "$expected" | cmp -s - "$case_dir/requests"
}

wm_ready="$scratch/window-manager.ready"
env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout -k 3s 360s \
  python3 "$wm_helper" start "$wm_ready" "$openbox_bin" >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!
verify_window_manager() {
  local owner
  kill -0 "$wm_pid" 2>/dev/null && [[ -s "$wm_ready" ]] || return 1
  owner=$(cat -- "$wm_ready")
  [[ "$owner" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout -k 1s 2s \
    python3 "$wm_helper" verify "$owner" >"$scratch/window-manager-verify.log" 2>&1
}
wait_until 27 verify_window_manager ||
  fail 'The owned Openbox did not establish its X11 selection and EWMH activation.'


python3 -u - "$scratch" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
from threading import Lock

directory = Path(sys.argv[1])
pages = {"/source": "Source", "/new": "Destination", "/plain": "Plain Enter"}
lock = Lock()
seen = []


def record(tag):
    with lock:
        if len(seen) >= 5:
            return
        seen.append(tag)
        staged = directory / "requests.next"
        staged.write_text("\n".join(seen) + "\n", encoding="ascii")
        staged.replace(directory / "requests")


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        role = pages.get(self.path)
        if not role or self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}":
            record("unexpected")
            self.send_error(409)
            return
        record(self.path[1:])
        html = """<!doctype html><meta charset=utf-8>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html{background:#1d7358;color:white}
textarea{position:fixed;left:20px;right:20px;top:32px;height:44px;font:18px sans-serif}</style>
<title>Address fixture TITLE</title>
""".replace("TITLE", role)
        if role == "Source":
            html += """
<textarea aria-label="Disposable page draft"></textarea>
<script>
const editor = document.querySelector("textarea");
const draft = "retained synthetic draft";
editor.addEventListener("input", event => {
  if (event.isTrusted && editor.value === draft) document.title = "Address fixture Source edited";
});
editor.addEventListener("keydown", event => {
  if (!event.isTrusted || document.activeElement !== editor || editor.value !== draft) return;
  if (event.altKey && event.key === "Enter") {
    event.preventDefault();
    document.title = "Address fixture Source page chord";
  } else if (!event.altKey && event.key === "k") {
    event.preventDefault();
    document.title = "Address fixture Source retained";
  }
});
</script>
"""
        content = html.encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)


with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (directory / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture_pid=$!
case_dir="$scratch"
: >"$scratch/requests"
wait_until 8 test -s "$scratch/port" || fail 'The synthetic loopback listener did not start.'
port="$(cat -- "$scratch/port")"
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) ||
  fail 'The synthetic loopback port is invalid.'

phase='open exact ordinary CEF source'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$browser_bin" "$runtime" >/dev/null ||
  fail 'Pinned CEF runtime does not pass the preview check.'
verify_window_manager || fail 'The owned Openbox changed before CEF startup.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" "$browser_bin" "$runtime" \
  "--start-url=http://127.0.0.1:$port/source" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
find_source() { window="$(discover 'Address fixture Source')"; }
wait_until 25 find_source && owned_visible_count 1 && requests_are source ||
  fail 'Expected exactly one owned ordinary window at the source.'
foreground "$window" && xdo windowsize "$window" 320 620 ||
  fail 'Could not open the compact source viewport.'

page_editor_pos() {
  local image
  image="$(timeout -k 1s 2s python3 "$deck_helper" "$window" 320 one 2>/dev/null)" || return 1
  [[ "$image" =~ ^([0-9]{2,3})\ [0-9]{2,4}$ ]] || return 1
  page_top="${BASH_REMATCH[1]}"
}
page_press() {
  foreground "$window" && wait_until 8 page_editor_pos &&
    xdo mousemove --window "$window" 160 "$((page_top + 52))" click 1 &&
    [[ "$(xdo getactivewindow)" == "$window" && "$(xdo getwindowfocus)" == "$window" ]]
}
typed_address() {
  foreground "$window" &&
    xdo key --clearmodifiers ctrl+l ctrl+a &&
    xdo type --clearmodifiers "$1"
}
assert_original() {
  visible_owned "$window" 'Address fixture Source page chord' &&
    owned_visible_count 1 && requests_are source
}

phase='distinct physical page editor does not invoke native shortcut'
page_press && xdo type --clearmodifiers 'retained synthetic draft' &&
  wait_until 8 visible_owned "$window" 'Address fixture Source edited' &&
  xdo key --clearmodifiers alt+Return &&
  wait_until 8 visible_owned "$window" 'Address fixture Source page chord' &&
  assert_original || fail 'The physical page editor did not keep the chord and original document.'
phase='credential rejection and exact held keyboard variant'
typed_address "http://synthetic:fixture@127.0.0.1:$port/rejected" &&
  xdo key --clearmodifiers alt+Return && assert_original ||
  fail 'Credential-bearing address changed the original or fetched a document.'
typed_address "http://127.0.0.1:$port/rejected" && assert_original ||
  fail 'Preparing a real repeat witness touched navigation.'
# Observe only synthetic physical key events from the exact owned keyboard
# focus XID. xev is a separate read-only X client on this private Xvfb.
focus_xid="$(xdo getwindowfocus -f)"
[[ "$focus_xid" == "$window" ]] || fail 'Cannot observe exact keyboard focus for the repeat check.'
stdbuf -oL xev -id "$focus_xid" -event keyboard >"$scratch/keys.log" 2>&1 &
key_probe_pid=$!
observer_ready() { grep -Eq 'keysym 0xffe1, Shift_L' "$scratch/keys.log"; }
# Calibrate the isolated read-only event subscription with only a modifier
# that cannot submit an address. There is no Return key press during setup.
for _ in {1..3}; do
  xdo key Shift_L || fail 'The repeat observation modifier could not be sent.'
  if wait_until 2 observer_ready; then break; fi
done
observer_ready && assert_original || fail 'Owned X11 keyboard observation is not ready.'
key_count() {
  awk -v mods="$1" '
    /^KeyPress event,/ { press=1; next }
    /^KeyRelease event,/ { press=0; next }
    press && $1 == "state" && $2 == mods "," && $0 ~ /keysym 0xff0d, Return/ { n++; press=0 }
    END { print n+0 }' "$scratch/keys.log"
}
shifted_seen() { [[ "$(key_count 0x9)" -ge 1 ]]; }
alt_repeated() { [[ "$(key_count 0x8)" -ge 2 ]]; }
held=1
xdo keydown Alt_L keydown Shift_L keydown Return &&
  wait_until 8 shifted_seen && assert_original ||
  fail 'A genuine Shift+Alt+Return press was not rejected in the owned editor.'
# No second Return keydown is sent. The only possible new Alt+Return presses
# are genuine X-server autorepeat of the same physical key still held.
xdo keyup Shift_L && wait_until 8 alt_repeated && assert_original ||
  fail 'Genuine held-key repeats were unavailable or changed the original document.'
xdo keyup Return keyup Alt_L || fail 'Could not release the fixture-only held keys.'
held=0
stop_child "$key_probe_pid"
key_probe_pid=''

phase='exact new tab and unchanged original history/document'
typed_address "http://127.0.0.1:$port/new" &&
  xdo key --clearmodifiers alt+Return &&
  wait_until 12 visible_owned "$window" 'Address fixture Destination' &&
  owned_visible_count 1 && requests_are $'source\nnew' ||
  fail 'One genuine native Alt+Enter did not open exactly one same-window destination.'
xdo key --clearmodifiers ctrl+shift+Tab &&
  wait_until 8 visible_owned "$window" 'Address fixture Source page chord' &&
  page_press && xdo key --clearmodifiers k &&
  wait_until 8 visible_owned "$window" 'Address fixture Source retained' &&
  requests_are $'source\nnew' ||
  fail 'The original document or its user draft did not survive the explicit new tab.'
xdo key --clearmodifiers ctrl+Tab &&
  wait_until 8 visible_owned "$window" 'Address fixture Destination' &&
  requests_are $'source\nnew' ||
  fail 'The destination was not reachable as the next live tab without a reload.'

phase='six-tab cap does not fall through to same-tab navigation'
for _ in {1..4}; do
  xdo key --clearmodifiers ctrl+t && wait_until 8 visible_owned "$window" Start ||
    fail 'Could not prepare exactly the four additional Start tabs.'
done
typed_address "http://127.0.0.1:$port/rejected" &&
  xdo key --clearmodifiers alt+Return &&
  visible_owned "$window" Start && owned_visible_count 1 && requests_are $'source\nnew' ||
  fail 'Cap rejection navigated the existing source or fetched a document.'
typed_address "http://127.0.0.1:$port/plain" &&
  xdo key --clearmodifiers Return &&
  wait_until 10 visible_owned "$window" 'Address fixture Plain Enter' &&
  requests_are $'source\nnew\nplain' ||
  fail 'Plain Enter did not remain the existing same-tab action.'

phase='normal WM close'
foreground "$window" && xdo key --clearmodifiers alt+F4 ||
  fail 'Could not request normal close.'
browser_stopped() { ! kill -0 "$browser_pid" 2>/dev/null; }
wait_until 12 browser_stopped && wait "$browser_pid" ||
  fail 'Normal product shutdown did not complete.'
browser_pid=''
xdo getdisplaygeometry >/dev/null || fail 'Xvfb disappeared before close verification.'
! exists "$window" || fail 'The original host still exists after normal shutdown.'
stop_child "$fixture_pid"
fixture_pid=''
requests_are $'source\nnew\nplain' || fail 'Unexpected request by shutdown.'
echo 'Native address Alt+Enter, exact repeat rejection, source retention, cap and plain Enter verified.'
