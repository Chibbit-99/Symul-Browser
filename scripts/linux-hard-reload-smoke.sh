#!/usr/bin/env bash
# Real ordinary and cache-bypassing reload on a private Xvfb display.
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
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-hard-reload.XXXXXX")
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
    printf 'Cache-bypassing reload fixture stopped: stage=%s\n' "$phase" >&2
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
source_visits = 0
etag_old = '"symul-cache-fixture-v1"'
etag_new = '"symul-cache-fixture-v2"'


def record(role):
    with lock:
        if len(ledger) >= 12:
            return False
        ledger.append(role)
        tmp = directory / "requests-next"
        tmp.write_text("".join(tag + "\n" for tag in ledger), encoding="ascii")
        tmp.replace(directory / "requests")
        return True


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reject(self, category):
        record(category)
        self.send_error(409)

    def unexpected_method(self):
        self.reject("reject-method")

    do_POST = unexpected_method
    do_HEAD = unexpected_method
    do_OPTIONS = unexpected_method

    def unexpected_source(self, visit, etags, dates):
        # A bounded enum describing only our synthetic fixture request.
        # Actual header values, addresses and body are never logged.
        ordinal = {1: "one", 2: "two", 3: "three"}.get(visit, "later")
        validator = (
            "absent" if not etags else "old" if etags == [etag_old] else "other"
        )
        date = "present" if dates else "absent"
        controls = [item.lower().strip() for item in self.headers.get_all("Cache-Control", [])]
        if not controls:
            cache = "absent"
        elif controls == ["max-age=0"]:
            cache = "max-age-zero"
        elif controls == ["no-cache"]:
            cache = "no-cache"
        else:
            cache = "other"
        pragmas = [item.lower().strip() for item in self.headers.get_all("Pragma", [])]
        pragma = "absent" if not pragmas else "no-cache" if pragmas == ["no-cache"] else "other"
        self.reject(
            f"reject-source:{ordinal}:etag-{validator}:date-{date}:cache-{cache}:pragma-{pragma}"
        )

    def do_GET(self):
        global source_visits
        if self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}":
            self.reject("reject-host")
            return
        if self.path == "/source":
            with lock:
                source_visits += 1
                visit = source_visits
            etags = self.headers.get_all("If-None-Match", [])
            dates = self.headers.get_all("If-Modified-Since", [])
            if visit == 1 and not etags and not dates and record("source-200-v1"):
                self.document("Source V1", etag_old)
                return
            if visit == 2 and etags == [etag_old] and not dates and record("source-304-v1"):
                self.send_response(304)
                self.send_header("Cache-Control", "public, max-age=600")
                self.send_header("ETag", etag_old)
                self.end_headers()
                return
            if visit == 3 and not etags and not dates and record("source-200-v2-no-validator"):
                self.document("Source V2", etag_new)
                return
            self.unexpected_source(visit, etags, dates)
            return
        elif self.path in ("/other", "/draft") and record(self.path[1:]):
            self.document(self.path[1:].capitalize(), None)
            return
        self.reject("reject-favicon" if self.path == "/favicon.ico" else "reject-route")

    def document(self, role, etag):
        html = """<!doctype html><meta charset=utf-8>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<title>Cache fixture ROLE Ready</title>
<style>
html{background:#1d7358}
main{position:fixed;inset:0}
input{position:fixed;left:28px;top:24px;width:280px;height:36px}
</style>
<main tabindex="0" aria-label="Disposable key target"><input aria-label="Disposable text editor"></main>
<script>
const target = document.querySelector("main");
const editor = document.querySelector("input");
const label = "Cache fixture ROLE ";
const draft = "keep this sample";
editor.addEventListener("input", event => {
  if (event.isTrusted && editor.value === draft) document.title = label + "Edited";
});
target.addEventListener("keydown", event => {
  if (!event.isTrusted || event.repeat || event.metaKey || event.altKey) return;
  const plain = document.activeElement === target && event.target === target;
  const editing = document.activeElement === editor && event.target === editor && editor.value === draft;
  if (plain && !event.ctrlKey && !event.shiftKey && event.key === "j") {
    document.title = label + "Focused";
  }
  if (plain && event.ctrlKey && event.shiftKey && event.key.toLowerCase() === "r") {
    document.title = label + "OtherChord";
  }
  if (editing && !event.ctrlKey && event.shiftKey && event.key === "F5") {
    document.title = label + "EditorShiftF5";
  }
  if (editing && !event.ctrlKey && !event.shiftKey && event.key === "k") {
    event.preventDefault();
    document.title = label + "DraftRetained";
  }
});
</script>""".replace("ROLE", role)
        data = html.encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "public, max-age=600" if etag else "no-store")
        if etag:
            self.send_header("ETag", etag)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (directory / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture_pid=$!
wait_until 8 test -s "$scratch/port" || fail 'The cache proof loopback fixture did not start.'
port=$(cat "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) || fail 'Invalid fixture port.'
base="http://127.0.0.1:$port"

phase='ordinary browser and an independent live tab'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$browser_bin" "$runtime" >/dev/null ||
  fail 'The pinned preview runtime did not pass its check.'
verify_window_manager || fail 'The isolated window manager changed.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" "$browser_bin" "$runtime" \
  "--start-url=$base/source" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
find_source() { window=$(discover 'Cache fixture Source V1 Ready'); }
wait_until 25 find_source && owned_visible_count 1 && foreground "$window" &&
  xdo windowsize "$window" 1000 620 || fail 'Missing the one wide browser window.'

focused() {
  [[ $(xdo getwindowpid "$window") == "$browser_pid" &&
    $(xdo getactivewindow) == "$window" && $(xdo getwindowfocus -f) == "$window" ]]
}
press() { focused && xdo key --clearmodifiers "$1"; }
fill() { focused && xdo type --clearmodifiers "$1"; }
title() { visible_owned "$window" "Cache fixture $1"; }
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
deck_ready() {
  local info
  info=$(timeout -k 1s 3s python3 "$deck_helper" "$window" 1000 one 2>/dev/null) || return 1
  [[ "$info" =~ ^([0-9]{2,3})\ [0-9]{3}$ ]] || return 1
  page_top="${BASH_REMATCH[1]}"
}
click_page() {
  wait_until 7 deck_ready && focused &&
    xdo mousemove --window "$window" "$1" "$((page_top + $2))" &&
    focused && xdo click 1
}
page_focus() {
  click_page 400 90 && press j && wait_until 8 title "$1 Focused"
}
address() { press ctrl+l && press ctrl+a && fill "$1"; }
steady() {
  local expected=$1 caption=$2 end=$((SECONDS + 2))
  while (( SECONDS <= end )); do
    focused && title "$caption" && requests_are "$expected" || return 1
    sleep 0.15
  done
}
expected='source-200-v1'
requests_are "$expected" && press ctrl+t && wait_until 8 visible_owned "$window" Start &&
  address "$base/other" && press Return && wait_until 8 title 'Other Ready' ||
  fail 'Could not prepare the independent page.'
expected+=$'\nother'
requests_are "$expected" && click_page 110 45 && fill 'keep this sample' &&
  wait_until 8 title 'Other Edited' && press ctrl+shift+Tab &&
  wait_until 8 title 'Source V1 Ready' || fail 'The independent editor or original page is missing.'

phase='preserve wrong-modifier input and prove ordinary F5 actually revalidates'
page_focus 'Source V1' && press ctrl+shift+r && wait_until 8 title 'Source V1 OtherChord' &&
  steady "$expected" 'Source V1 OtherChord' ||
  fail 'Ctrl+Shift+R did not stay outside the exact Shift+F5 binding.'
press F5 && wait_until 8 title 'Source V1 Ready' ||
  fail 'F5 did not render the same cache body after its revalidation request.'
expected+=$'\nsource-304-v1'
steady "$expected" 'Source V1 Ready' ||
  fail 'Ordinary F5 did not validate exactly the old ETag and receive 304.'

phase='physical Shift+F5 bypasses the observed cache entry'
page_focus 'Source V1' && press shift+F5 &&
  wait_until 8 title 'Source V2 Ready' || fail 'Shift+F5 did not render the new body.'
expected+=$'\nsource-200-v2-no-validator'
steady "$expected" 'Source V2 Ready' ||
  fail 'Shift+F5 did not make exactly one unvalidated GET for the fresh response.'

phase='keep independent web and native address editors'
press ctrl+Tab && wait_until 8 title 'Other Edited' &&
  click_page 110 45 && press shift+F5 && wait_until 8 title 'Other EditorShiftF5' &&
  press k && wait_until 8 title 'Other DraftRetained' &&
  steady "$expected" 'Other DraftRetained' && press ctrl+shift+Tab &&
  wait_until 8 title 'Source V2 Ready' ||
  fail 'The independent tab lost its unsent draft or was reloaded.'
address "$base/draft" && press shift+F5 && steady "$expected" 'Source V2 Ready' &&
  press Return && wait_until 8 title 'Draft Ready' ||
  fail 'Shift+F5 stole the native address edit or fetched its unsent value.'
expected+=$'\ndraft'
steady "$expected" 'Draft Ready' && owned_visible_count 1 ||
  fail 'Expected exact requests and one original window.'

# The fixture is GET-only. Repost protection is preserved by the pinned CEF
# API, but no POST/request replay or dialog interaction is tested here.
phase='normal close'
stopped() { ! kill -0 "$browser_pid" 2>/dev/null; }
press alt+F4 && wait_until 12 stopped && wait "$browser_pid" &&
  ! exists "$window" && requests_are "$expected" || fail 'Closure changed the request ledger.'
browser_pid=''
echo 'Native F5 revalidated the old ETag; Shift+F5 got a fresh body, without touching another tab or either editor.'
