#!/usr/bin/env bash
# Ordinary Ubuntu CEF acceptance for adjacent live tabs at 320px.
set -euo pipefail
phase='startup'
fail() { printf 'Page-key tab cycling (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-page-tab-cycle.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
enter_phase() {
  phase=$1
  printf 'Page-key tab cycling phase: %s\n' "$phase"
}
tracked_job_active() {
  jobs -pr | grep -Fxq -- "$1" || jobs -ps | grep -Fxq -- "$1"
}
cleanup() {
  local rc=$? pid
  trap - EXIT
  printf 'Page-key tab cycling cleanup started after %s (exit %d).\n' "$phase" "$rc" >&2
  if (( rc )); then
    printf 'Page-key tab cycling failed at %s.\n' "$phase" >&2
    for log in requests paint.log browser.log wm.log; do
      [[ ! -f "$scratch/$log" ]] || tail -n 18 "$scratch/$log" >&2
    done
  fi
  for pid in "$browser" "$server" "$wm"; do
    [[ -n "$pid" ]] || continue
    if tracked_job_active "$pid"; then
      printf 'Page-key tab cycling cleanup: stopping owned job %s.\n' "$pid" >&2
      kill -TERM "$pid" 2>/dev/null || true
      # Noninteractive Bash may report a stopped job as running; either way
      # resume this tracked child so any pending TERM can take effect.
      kill -CONT "$pid" 2>/dev/null || true
      for _ in {1..20}; do
        if ! tracked_job_active "$pid"; then break; fi
        sleep 0.1
      done
      if tracked_job_active "$pid"; then
        kill -KILL "$pid" 2>/dev/null || true
        for _ in {1..10}; do
          if ! tracked_job_active "$pid"; then break; fi
          sleep 0.1
        done
      fi
    fi
    if tracked_job_active "$pid"; then
      printf 'Page-key tab cycling cleanup: owned job %s did not stop; not waiting indefinitely.\n' "$pid" >&2
      if (( rc == 0 )); then rc=1; fi
    else
      wait "$pid" 2>/dev/null || true
    fi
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
enter_phase 'start private window manager and loopback server'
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
routes = {"/a": "A", "/b": "B", "/c": "C", "/remote": "Remote"}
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
        html = """<!doctype html><meta charset=utf-8><title>Cycle ROLE Ready</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>
html{background:#1d7358}
main{position:fixed;inset:0}
input{position:fixed;left:42px;top:24px;width:115px;height:31px}
</style>
<main tabindex="0" aria-label="Disposable page"><input aria-label="Disposable editor"></main>
<script>
const page = document.querySelector("main");
const editor = document.querySelector("input");
const draft = "only tab A keeps this";
const mark = status => document.title = "Cycle ROLE " + status;
editor.addEventListener("input", e => {
  if (e.isTrusted && editor.value === draft) mark("Draft");
});
document.addEventListener("keydown", e => {
  if (!e.isTrusted || e.repeat || e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return;
  const ownFocus = e.target === document.activeElement;
  const editing = ownFocus && e.target === editor;
  const pageKey = ownFocus && (e.target === page || e.target === document.body);
  if (pageKey && e.key === "j") {
    e.preventDefault();
    mark("Focused");
  }
  if (pageKey && e.key === "PageDown") {
    e.preventDefault();
    mark("Bare Page Down delivered");
  }
  if (pageKey && e.key === "u") {
    e.preventDefault();
    mark("Arrived by physical key");
  }
  if (pageKey && e.key === "n" && editor.value === "") {
    e.preventDefault();
    mark("Empty editor in this tab");
  }
  if (pageKey && e.key === "v") {
    e.preventDefault();
    mark("Same page after shift move");
  }
  if (editing && (e.key === "k" || e.key === "m") && editor.value === draft) {
    e.preventDefault();
    mark(e.key === "k" ? "Draft retained" : "Reverse editor chord retained draft");
  }
});
</script>""".replace("ROLE", routes[route]).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(html)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    pending = root / ".port-stage"
    pending.write_text(str(server.server_port), encoding="ascii")
    pending.replace(root / "port")
    server.serve_forever()
SERVER
server=$!
wait_for 8 test -s "$scratch/port" || fail 'Missing disposable loopback server.'
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( 10#$port <= 65535 )) || fail 'Invalid loopback port.'
root="http://127.0.0.1:$port"
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light \
  "$here/run-linux-preview.sh" "$1" "$(dirname -- "$2")" "--start-url=$root/a" \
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
  at "$1" && out=$(timeout -k 1s 3s python3 "$here/linux-deck-paint.py" "$1" 320 one \
    2>"$scratch/paint.log") || return 1
  [[ "$out" =~ ^([0-9]{2,3})\ ([0-9]{3})$ ]] || return 1
  top=${BASH_REMATCH[1]}
  extent=${BASH_REMATCH[2]}
  (( top + extent == 620 ))
}
edge() { deck "$1" && (( top == $2 )); }
# The owned 320x620 paint probe has observed both closed edge rows.
# Keep exactly that pair, not a tolerance that could include open chrome.
closed() { deck "$1" && (( top == 86 || top == 87 )); }
open_tab() { key "$1" ctrl+t && wait_for 8 title "$1" Start && go "$1" "$2"; }
page_focus() {
  wait_for 8 closed "$1" && point "$1" 160 290 &&
    key "$1" j && expect_title "$1" "Cycle $2 Focused"
}
expect_title() {
  wait_for 8 title "$1" "$2" && at "$1" && return 0
  local actual
  actual=$(xdo getwindowname "$1" 2>/dev/null) || actual='unavailable'
  printf 'Expected synthetic title %s, got %s\n' "$2" "$actual" >&2
  return 1
}
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! tracked_job_active "$browser"; }

enter_phase 'create three real ordinary tabs at 320 pixels'
wait_for 25 find_title 'Cycle A Ready' || fail 'Missing the unique source client.'
first=$found
front "$first" && xdo windowsize "$first" 320 620 && wait_for 8 closed "$first" ||
  fail 'Could not measure the narrow real browser.'
open_tab "$first" b && wait_for 8 title "$first" 'Cycle B Ready' &&
  open_tab "$first" c && wait_for 8 title "$first" 'Cycle C Ready' ||
  fail 'Could not attach the second and third fixture pages.'

enter_phase 'open an unrelated ordinary window'
wait_for 8 closed "$first" || fail 'Missing the narrow closed deck before the menu.'
menu_base=$top
key "$first" alt+f && wait_for 8 edge "$first" "$((menu_base + 102))" &&
  point "$first" 64 "$((menu_base + 18))" && wait_for 12 find_title Start ||
  fail 'Could not open an independent native client.'
other=$found
[[ "$first" != "$other" ]] && go "$other" remote && wait_for 8 title "$other" 'Cycle Remote Ready' ||
  fail 'Could not navigate the independent client.'
baseline=$'/a\n/b\n/c\n/remote'
requests_are "$baseline" || fail 'The setup request ledger is not exact.'


has_role() {
  owned "$1" && [[ $(xdo getwindowname "$1" 2>/dev/null) == "Symul | Cycle $2 "* ]]
}
step() {
  key "$1" "$2" && wait_for 8 has_role "$1" "$3" &&
    wait_for 8 closed "$1" && requests_are "$baseline" ||
    fail "The owned window did not show expected tab $3 after $2, with the same exact request ledger."
}
focus_mark() {
  wait_for 8 closed "$1" && point "$1" 160 290 &&
    key "$1" "$2" && expect_title "$1" "$3"
}

enter_phase 'establish the current ordinary page and bare-key pass-through'
front "$first" && page_focus "$first" C && step "$first" ctrl+1 A &&
  page_focus "$first" A && key "$first" Next &&
  expect_title "$first" 'Cycle A Bare Page Down delivered' ||
  fail 'Bare Page Down did not reach the real focused webpage.'

enter_phase 'cycle forward and backward with both wrap boundaries'
step "$first" ctrl+Next B
key "$first" u && expect_title "$first" 'Cycle B Arrived by physical key' ||
  fail 'The selected page did not accept the next physical key without a focus click.'
step "$first" ctrl+Next C
step "$first" ctrl+Next A
step "$first" ctrl+Prior C
step "$first" ctrl+Prior B
step "$first" ctrl+Prior A

enter_phase 'one tab editor keeps its draft and other tab receives no draft'
page_focus "$first" A && point "$first" 86 "$((top + 40))" &&
  fill "$first" 'only tab A keeps this' && expect_title "$first" 'Cycle A Draft' &&
  key "$first" ctrl+Next && key "$first" k &&
  expect_title "$first" 'Cycle A Draft retained' &&
  key "$first" ctrl+Prior && key "$first" m &&
  expect_title "$first" 'Cycle A Reverse editor chord retained draft' ||
  fail 'A page-key chord escaped the editor or corrupted its draft.'
page_focus "$first" A || fail 'Could not return to the ordinary non-editor page.'
step "$first" ctrl+Next B
key "$first" n && expect_title "$first" 'Cycle B Empty editor in this tab' ||
  fail 'The other tab did not retain its own empty editor.'
step "$first" ctrl+Prior A
wait_for 8 closed "$first" && point "$first" 86 "$((top + 40))" &&
  key "$first" k && expect_title "$first" 'Cycle A Draft retained' &&
  requests_are "$baseline" ||
  fail 'The original document and its draft did not survive being deselected.'

enter_phase 'Shift changes order without changing selection or Ctrl+Tab'
page_focus "$first" A && key "$first" ctrl+shift+Next &&
  focus_mark "$first" v 'Cycle A Same page after shift move' ||
  fail 'The existing move chord selected another tab or lost its source document.'
# The shifted move made B/A/C; adjacent selection must now go A→C.
step "$first" ctrl+Next C
step "$first" ctrl+Tab B

enter_phase 'one tab is a no-op and the independent window stays isolated'
title "$other" 'Cycle Remote Ready' && front "$other" &&
  xdo windowsize "$other" 320 620 && page_focus "$other" Remote &&
  step "$other" ctrl+Next Remote && step "$other" ctrl+Prior Remote &&
  key "$other" u && expect_title "$other" 'Cycle Remote Arrived by physical key' &&
  title "$first" 'Cycle B Empty editor in this tab' && requests_are "$baseline" ||
  fail 'A chord changed the independent window or targeted another client.'

enter_phase 'normally close both owned windows'
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 12 browser_gone ||
  fail 'The two native windows did not close normally.'
wait "$browser"
browser=''
requests_are "$baseline" || fail 'Closing changed the exact request ledger.'
echo 'Native Ctrl+Page Up and Down cycled the focused window at 320px, wrapped both ways, kept editor drafts and window isolation, and made no new requests.'
