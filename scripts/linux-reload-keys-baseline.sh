#!/usr/bin/env bash
# Baseline key routing on an ordinary browser in a private Xvfb display.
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
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-reload-keys-baseline.XXXXXX")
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
    printf 'Reload key baseline stopped: stage=%s\n' "$phase" >&2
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
printf '0\n' >"$scratch/count"
python3 -u - "$scratch" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
from threading import Lock

directory = Path(sys.argv[1])
lock = Lock()
visits = 0
request_roles = []


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        global visits
        allowed = (
            self.path == "/source"
            and self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        )
        with lock:
            if len(request_roles) >= 8:
                self.send_error(409)
                return
            request_roles.append("source" if allowed else "unexpected")
            tmp = directory / "requests-next"
            tmp.write_text("".join(role + "\n" for role in request_roles), encoding="ascii")
            tmp.replace(directory / "requests")
            if allowed:
                visits += 1
                next_count = directory / "count-next"
                next_count.write_text(f"{visits}\n", encoding="ascii")
                next_count.replace(directory / "count")
                generation = visits
        if not allowed:
            self.send_error(409)
            return
        html = """<!doctype html><meta charset=utf-8>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<title>Reload baseline GGEN Ready</title>
<style>html{background:#1d7358} main{position:fixed;inset:0}</style>
<main tabindex="0" aria-label="Synthetic browser key target"></main>
<script>
const target = document.querySelector("main");
const gen = "Reload baseline GGEN ";
target.addEventListener("keydown", event => {
  if (!event.isTrusted || event.repeat || document.activeElement !== target) return;
  if (event.altKey || event.metaKey || event.shiftKey) return;
  if (!event.ctrlKey && event.key === "j") document.title = gen + "Focused";
  if (event.ctrlKey && event.key.toLowerCase() === "r") document.title = gen + "CtrlR";
  if (!event.ctrlKey && event.key === "F5") document.title = gen + "F5";
});
</script>""".replace("GEN", str(generation))
        raw = html.encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-cache, no-store, must-revalidate")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)


with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (directory / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture_pid=$!
wait_until 8 test -s "$scratch/port" || fail 'The synthetic loopback listener did not start.'
port=$(cat "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) || fail 'Invalid fixture port.'

phase='open ordinary source'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$browser_bin" "$runtime" >/dev/null ||
  fail 'The pinned runtime did not pass its preview check.'
verify_window_manager || fail 'The isolated window manager changed.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" "$browser_bin" "$runtime" \
  "--start-url=http://127.0.0.1:$port/source" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
find_source() { window=$(discover 'Reload baseline G1 Ready'); }
wait_until 25 find_source && owned_visible_count 1 ||
  fail 'The pinned ordinary browser did not expose its one source window.'
foreground "$window" && xdo windowsize "$window" 1000 620 ||
  fail 'Could not set the known wide browser dimensions.'

exact_input_owner() {
  [[ $(xdo getwindowpid "$window") == "$browser_pid" &&
    $(xdo getactivewindow) == "$window" && $(xdo getwindowfocus -f) == "$window" ]]
}
deck_ready() {
  local sample
  sample=$(timeout -k 1s 3s python3 "$deck_helper" "$window" 1000 one 2>/dev/null) || return 1
  [[ "$sample" =~ ^([0-9]{2,3})\ [0-9]{3}$ ]] || return 1
  page_top="${BASH_REMATCH[1]}"
}
title() { visible_owned "$window" "Reload baseline G$1 $2"; }
exact_requests() {
  local expected=$1
  [[ $(cat "$scratch/count") == "$expected" ]] &&
    awk -v expected="$expected" '
      $0 != "source" { bad=1 }
      END { exit (bad || NR != expected) }' "$scratch/requests"
}
focus_source() {
  local generation=$1
  exact_input_owner && wait_until 7 deck_ready &&
    xdo mousemove --window "$window" 240 "$((page_top + 50))" &&
    exact_input_owner && xdo click 1 && xdo key --clearmodifiers j &&
    wait_until 7 title "$generation" Focused && exact_requests "$generation"
}

# A key may demonstrably reload before page JS sees it, demonstrably
# reach the page without reloading, or be inconclusive. Never interpret a
# missing DOM marker alone as interception or lack of functionality.
run_key() {
  local generation=$1 key=$2 tag=$3 current
  local next=$((generation + 1))
  local deadline
  local seen_at=-1
  focus_source "$generation" && exact_input_owner && xdo key --clearmodifiers "$key" ||
    fail "Could not send actual $tag on the trusted focused source."
  deadline=$((SECONDS + 9))
  while (( SECONDS < deadline )); do
    exact_input_owner || fail "The source window lost input during $tag."
    current=$(cat "$scratch/count")
    [[ "$current" == "$generation" || "$current" == "$next" ]] ||
      fail "An extra document request followed $tag."
    if exact_requests "$next" && title "$next" Ready; then
      end_generation=$next
      printf 'BASELINE_%s=RELOADED\n' "$tag"
      return 0
    fi
    if exact_requests "$generation" && title "$generation" "$tag"; then
      if (( seen_at == -1 )); then seen_at=$SECONDS; fi
      if (( SECONDS - seen_at >= 2 )); then
        end_generation=$generation
        printf 'BASELINE_%s=TRUSTED_PAGE_KEY_NO_RELOAD\n' "$tag"
        return 0
      fi
    else
      seen_at=-1
    fi
    sleep 0.15
  done
  fail "No definitive trusted page-key or reload receipt for $tag."
}

phase='classify Ctrl+R on unchanged browser'
run_key 1 ctrl+r CtrlR
phase='classify F5 independently'
run_key "$end_generation" F5 F5

phase='positive physical ordinary toolbar Reload'
generation=$end_generation
next=$((generation + 1))
wait_until 7 deck_ready && exact_input_owner && (( page_top >= 70 )) &&
  xdo mousemove --window "$window" 210 23 && exact_input_owner &&
  xdo click 1 && wait_until 9 title "$next" Ready && exact_requests "$next" ||
  fail 'The stock native Reload button did not issue exactly one fresh source GET.'
echo 'BASELINE_TOOLBAR_RELOAD=ONE_NEW_GET'

phase='normal close without any other requests'
browser_exited() { ! kill -0 "$browser_pid" 2>/dev/null; }
exact_input_owner && xdo key --clearmodifiers alt+F4 &&
  wait_until 12 browser_exited && wait "$browser_pid" &&
  ! exists "$window" && exact_requests "$next" || fail 'Normal owned close changed the request ledger.'
browser_pid=''
