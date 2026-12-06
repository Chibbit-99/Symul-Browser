#!/usr/bin/env bash
# Real page-only F6 address selection on a private Xvfb display.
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
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-f6-address.XXXXXX")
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
    printf 'F6 address fixture stopped: stage=%s\n' "$phase" >&2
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
from threading import Lock
import sys

directory = Path(sys.argv[1])
lock = Lock()
ledger = []


def record(role):
    with lock:
        if len(ledger) >= 6:
            return False
        ledger.append(role)
        tmp = directory / "requests-next"
        tmp.write_text("".join(tag + "\n" for tag in ledger), encoding="ascii")
        tmp.replace(directory / "requests")
        return True


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        pages = {"/f6-source": "Source", "/f6-target": "Target"}
        role = pages.get(self.path)
        if not role or self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}":
            record("unexpected")
            self.send_error(409)
            return
        if not record(self.path[1:]):
            self.send_error(409)
            return
        html = """<!doctype html><meta charset=utf-8>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<title>F6 fixture ROLE</title>
<style>
html{background:#1d7358}
main{position:fixed;inset:0}
textarea{position:fixed;left:28px;top:24px;width:195px;height:38px}
</style>
""".replace("ROLE", role)
        if role == "Source":
            html += """
<main tabindex="0" aria-label="Disposable native focus fixture">
<textarea aria-label="Disposable web editor"></textarea>
</main>
<script>
const target = document.querySelector("main");
const editor = document.querySelector("textarea");
const draft = "synthetic editor draft";
let focusKeys = 0;
editor.addEventListener("input", event => {
  if (event.isTrusted && editor.value === draft) document.title = "F6 fixture Editor typed";
});
target.addEventListener("keydown", event => {
  if (!event.isTrusted || event.repeat || event.metaKey || event.ctrlKey) return;
  const plain = event.target === target && document.activeElement === target;
  const editing = event.target === editor && document.activeElement === editor && editor.value === draft;
  const key = event.key.toLowerCase();
  if (plain && key === "f6" && event.shiftKey && !event.altKey) {
    event.preventDefault();
    document.title = "F6 fixture Modified key retained";
  }
  if (event.shiftKey) return;
  if (editing && key === "f6" && !event.altKey) {
    event.preventDefault();
    document.title = "F6 fixture Editor chord";
  }
  if (editing && key === "k" && !event.altKey) {
    event.preventDefault();
    document.title = "F6 fixture Editor retained";
  }
  if (plain && key === "j" && !event.altKey) document.title = "F6 fixture Page owned " + (++focusKeys);
});
</script>
"""
        raw = html.encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)


with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    pending = directory / ".port-stage"
    pending.write_text(str(server.server_port), encoding="ascii")
    pending.replace(directory / "port")
    server.serve_forever()
PY
fixture_pid=$!
wait_until 8 test -s "$scratch/port" || fail 'The fixture loopback listener did not start.'
port=$(cat "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) || fail 'Invalid loopback port.'
root="http://127.0.0.1:$port"

phase='own the real source and create an independent offline Start tab'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$browser_bin" "$runtime" >/dev/null ||
  fail 'The pinned CEF preview runtime did not pass its check.'
verify_window_manager || fail 'The isolated window manager changed.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" "$browser_bin" "$runtime" \
  "--start-url=$root/f6-source" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
find_source() { window=$(discover 'F6 fixture Source'); }
wait_until 25 find_source && owned_visible_count 1 && foreground "$window" &&
  xdo windowsize "$window" 320 620 || fail 'The exact compact source window did not appear.'

exact_focus() {
  [[ $(xdo getwindowpid "$window") == "$browser_pid" &&
    $(xdo getactivewindow) == "$window" && $(xdo getwindowfocus -f) == "$window" ]]
}
press() { exact_focus && xdo key --clearmodifiers "$1"; }
fill() { exact_focus && xdo type --clearmodifiers "$1"; }
title() { visible_owned "$window" "F6 fixture $1"; }
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
deck_ready() {
  local pixels
  pixels=$(timeout -k 1s 3s python3 "$deck_helper" "$window" 320 one 2>/dev/null) || return 1
  [[ "$pixels" =~ ^([0-9]{2,3})\ [0-9]{3}$ ]] || return 1
  top="${BASH_REMATCH[1]}"
}
page_click() {
  wait_until 7 deck_ready && exact_focus &&
    xdo mousemove --window "$window" "$1" "$((top + $2))" &&
    exact_focus && xdo click 1
}
stable() {
  local expected_title=$1 ledger=$2 deadline=$((SECONDS + 2))
  while (( SECONDS <= deadline )); do
    exact_focus && title "$expected_title" && requests_are "$ledger" || return 1
    sleep 0.15
  done
}
requests_are f6-source && press ctrl+t && wait_until 8 visible_owned "$window" Start &&
  press ctrl+shift+Tab && wait_until 8 title Source && requests_are f6-source ||
  fail 'The independent offline tab or exact original page changed.'

phase='trusted editable web content keeps its F6 and text'
page_click 125 45 && fill 'synthetic editor draft' && wait_until 8 title 'Editor typed' &&
  press F6 && wait_until 8 title 'Editor chord' && press k &&
  wait_until 8 title 'Editor retained' && stable 'Editor retained' f6-source ||
  fail 'F6 stole the editable web focus or disturbed its draft.'

phase='page-only focus and full-selection gesture; Escape restores page without a GET'
page_click 260 94 && press shift+F6 && wait_until 8 title 'Modified key retained' &&
  press j && wait_until 8 title 'Page owned 1' &&
  press F6 && fill "$root/discarded" && press Escape &&
  press j && wait_until 8 title 'Page owned 2' &&
  stable 'Page owned 2' f6-source ||
  fail 'The real address draft was not cancelled back to the original page.'

phase='one exact submission and no collateral toolbar reselection'
# No Ctrl+A: the first F6 must be what allows this absolute URL to replace
# the current address. Once typing began, a second physical F6 must not
# reselect the native toolbar draft, or the suffix alone would be submitted.
press F6 && fill "$root/f6-" && press F6 && fill 'target' &&
  stable 'Page owned 2' f6-source && press Return &&
  wait_until 8 title Target &&
  stable Target $'f6-source\nf6-target' ||
  fail 'The one submitted destination was not the exact concatenated draft.'

phase='independent offline tab and normal close'
press ctrl+Tab && wait_until 8 visible_owned "$window" Start &&
  press ctrl+shift+Tab && wait_until 8 title Target &&
  requests_are $'f6-source\nf6-target' && owned_visible_count 1 ||
  fail 'The shortcut disturbed the other tab or changed the owned window.'
stopped() { ! kill -0 "$browser_pid" 2>/dev/null; }
press alt+F4 && wait_until 12 stopped && wait "$browser_pid" &&
  ! exists "$window" && requests_are $'f6-source\nf6-target' ||
  fail 'Normal closure did not preserve the exact request count.'
browser_pid=''
echo 'Native page F6 selected the address at 320 pixels, Escape did not fetch, and one explicit submit kept the toolbar draft.'
