#!/usr/bin/env bash
# Real Ctrl+R/F5 product acceptance on a private Xvfb display.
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
for tool in python3 xdotool timeout openbox; do
  command -v "$tool" >/dev/null || fail "Missing fixture dependency: $tool."
done
openbox_bin=$(type -P openbox)
browser_bin=$1
runtime=$(dirname -- "$2")
[[ -f "$runtime/resources.pak" && -d "$runtime/locales" ]] ||
  fail 'The pinned CEF runtime is incomplete.'
# Run the independent redirected-failure case before this fixture owns the display.
python3 -IB "$script_dir/linux-redirect-recovery-fixture.py" "$1" "$2"
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-reload-keys.XXXXXX")
export TMPDIR="$scratch"
browser_pid='' fixture_pid='' wm_pid=''
phase='startup'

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
  stop_child "$browser_pid"
  stop_child "$fixture_pid"
  stop_child "$wm_pid"
  if (( status != 0 )); then
    printf 'Reload shortcuts fixture stopped: stage=%s\n' "$phase" >&2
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


: >"$scratch/requests"
python3 -u - "$scratch" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
from threading import Lock

directory = Path(sys.argv[1])
lock = Lock()
ledger = []
pages = {"/source", "/other", "/draft"}


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        good = (
            self.path in pages
            and self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        )
        role = self.path[1:] if good else "unexpected"
        with lock:
            if len(ledger) >= 12:
                self.send_error(409)
                return
            ledger.append(role)
            tmp = directory / "requests-next"
            tmp.write_text("".join(tag + "\n" for tag in ledger), encoding="ascii")
            tmp.replace(directory / "requests")
            generation = ledger.count(role)
        if not good:
            self.send_error(409)
            return
        html = """<!doctype html><meta charset=utf-8>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<title>Reload keys ROLE GGEN Ready</title>
<style>
html{background:#1d7358}
main{position:fixed;inset:0}
input{position:fixed;left:28px;top:24px;width:280px;height:36px}
</style>
<main tabindex="0" aria-label="Disposable key target"><input aria-label="Disposable editor"></main>
<script>
const target = document.querySelector("main");
const editor = document.querySelector("input");
const label = "Reload keys ROLE GGEN ";
const draft = "retained sample";
editor.addEventListener("input", event => {
  if (event.isTrusted && editor.value === draft) document.title = label + "Edited";
});
target.addEventListener("keydown", event => {
  if (!event.isTrusted || event.repeat || event.metaKey || event.altKey) return;
  const plain = document.activeElement === target && event.target === target;
  const editing = document.activeElement === editor && event.target === editor && editor.value === draft;
  const key = event.key.toLowerCase();
  if (plain && key === "j" && !event.ctrlKey && !event.shiftKey) {
    document.title = label + "Focused";
  }
  if (plain && key === "r" && event.ctrlKey && event.shiftKey) {
    document.title = label + "ShiftChord";
  }
  if (editing && !event.shiftKey) {
    if (key === "r" && event.ctrlKey) document.title = label + "EditorCtrlR";
    if (key === "f5" && !event.ctrlKey) document.title = label + "EditorF5";
    if (key === "k" && !event.ctrlKey) {
      event.preventDefault();
      document.title = label + "DraftRetained";
    }
  }
});
</script>""".replace("ROLE", role.capitalize()).replace("GEN", str(generation))
        data = html.encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-cache, no-store, must-revalidate")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (directory / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture_pid=$!
wait_until 8 test -s "$scratch/port" || fail 'The loopback fixture did not start.'
port=$(cat "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) || fail 'Invalid fixture port.'
source_url="http://127.0.0.1:$port/source"
other_url="http://127.0.0.1:$port/other"
draft_url="http://127.0.0.1:$port/draft"

phase='open ordinary browser with two live pages'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$browser_bin" "$runtime" >/dev/null ||
  fail 'The pinned preview runtime did not pass its check.'
verify_window_manager || fail 'The isolated window manager changed.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" "$browser_bin" "$runtime" \
  "--start-url=$source_url" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
find_source() { window=$(discover 'Reload keys Source G1 Ready'); }
wait_until 25 find_source && owned_visible_count 1 ||
  fail 'The ordinary browser did not expose its expected source window.'
foreground "$window" && xdo windowsize "$window" 1000 620 ||
  fail 'Could not set the established wide browser dimensions.'

focused() {
  [[ $(xdo getwindowpid "$window") == "$browser_pid" &&
    $(xdo getactivewindow) == "$window" && $(xdo getwindowfocus -f) == "$window" ]]
}
press() { focused && xdo key --clearmodifiers "$1"; }
fill() { focused && xdo type --clearmodifiers "$1"; }
title() { visible_owned "$window" "Reload keys $1 G$2 $3"; }
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
deck_ready() {
  local result
  result=$(timeout -k 1s 3s python3 "$deck_helper" "$window" 1000 one --concept-rail 2>/dev/null) || return 1
  [[ "$result" =~ ^([0-9]{2,3})\ [0-9]{3}$ ]] || return 1
  page_top="${BASH_REMATCH[1]}"
  page_left=252  # Qualified by the actual adjacent rail/deck paint above.
}
click() {
  focused && xdo mousemove --window "$window" "$1" "$2" && focused && xdo click 1
}
page_focus() {
  wait_until 7 deck_ready && click "$((page_left + 400))" "$((page_top + 90))" &&
    press j && wait_until 7 title "$1" "$2" Focused
}
editor_click() { wait_until 7 deck_ready && click "$((page_left + 110))" "$((page_top + 45))"; }
draft_address() { press ctrl+l && press ctrl+a && fill "$1"; }
steady() {
  local expected=$1 role=$2 gen=$3 label=$4 end=$((SECONDS + 2))
  while (( SECONDS <= end )); do
    focused && title "$role" "$gen" "$label" && requests_are "$expected" || return 1
    sleep 0.15
  done
}

expected='source'
requests_are "$expected" && press ctrl+t && wait_until 8 visible_owned "$window" Start &&
  draft_address "$other_url" && press Return && wait_until 8 title Other 1 Ready ||
  fail 'Could not prepare the independent second tab.'
expected+=$'\nother'
requests_are "$expected" && editor_click && fill 'retained sample' &&
  wait_until 8 title Other 1 Edited && press ctrl+shift+Tab &&
  wait_until 8 title Source 1 Ready || fail 'The other tab draft or source activation failed.'

phase='ignore wrong modifier and reload only the active original tab'
page_focus Source 1 && press ctrl+shift+r &&
  wait_until 8 title Source 1 ShiftChord &&
  steady "$expected" Source 1 ShiftChord ||
  fail 'The wrong modifier did not reach the same source without a reload.'
press ctrl+r && wait_until 8 title Source 2 Ready ||
  fail 'Physical Ctrl+R did not reload the owned source.'
expected+=$'\nsource'
steady "$expected" Source 2 Ready || fail 'Ctrl+R did not issue exactly one source GET.'
page_focus Source 2 && press F5 && wait_until 8 title Source 3 Ready ||
  fail 'Physical F5 did not reload the owned source.'
expected+=$'\nsource'
steady "$expected" Source 3 Ready || fail 'F5 did not issue exactly one source GET.'

phase='preserve current web editor and native toolbar Reload'
editor_click && fill 'retained sample' && wait_until 8 title Source 3 Edited &&
  press ctrl+r && wait_until 8 title Source 3 EditorCtrlR &&
  press F5 && wait_until 8 title Source 3 EditorF5 && press k &&
  wait_until 8 title Source 3 DraftRetained &&
  steady "$expected" Source 3 DraftRetained ||
  fail 'A shortcut stole web editor ownership or reloaded its document.'
wait_until 7 deck_ready && (( page_top >= 70 )) && click 96 59 &&
  wait_until 8 title Source 4 Ready || fail 'Physical native Reload did not fetch.'
expected+=$'\nsource'
steady "$expected" Source 4 Ready || fail 'Native Reload did not issue exactly one GET.'

phase='the other live tab is unchanged and an unsent editor stays local'
press ctrl+Tab && wait_until 8 title Other 1 Edited && editor_click &&
  press ctrl+r && wait_until 8 title Other 1 EditorCtrlR &&
  press F5 && wait_until 8 title Other 1 EditorF5 &&
  press k && wait_until 8 title Other 1 DraftRetained &&
  steady "$expected" Other 1 DraftRetained && press ctrl+shift+Tab &&
  wait_until 8 title Source 4 Ready ||
  fail 'Reload touched the independent tab or changed its unsent page draft.'
draft_address "$draft_url" && press ctrl+r && press F5 &&
  steady "$expected" Source 4 Ready && press Return &&
  wait_until 8 title Draft 1 Ready ||
  fail 'Reload left the native address field or damaged the exact unsent draft.'
expected+=$'\ndraft'
steady "$expected" Draft 1 Ready && owned_visible_count 1 ||
  fail 'The native editor dispatched an unexpected request or opened a window.'

# This fixture uses separate physical presses; it does not certify genuine
# server autorepeat. The Rust matcher checks the engine's repeat flag.
phase='normal close'
shut() { ! kill -0 "$browser_pid" 2>/dev/null; }
press alt+F4 && wait_until 12 shut && wait "$browser_pid" &&
  ! exists "$window" && requests_are "$expected" || fail 'Normal close did not retain the exact ledger.'
browser_pid=''
echo 'Real Ctrl+R, F5 and toolbar Reload affected only the active page; both editors retained their drafts.'
