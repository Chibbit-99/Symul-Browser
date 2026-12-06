#!/usr/bin/env bash
# Ordinary Ubuntu CEF acceptance for selecting the last live tab at 320px.
set -euo pipefail
phase='startup'
fail() { printf 'Last live tab (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} ]] ||
  fail 'Use private authenticated Xvfb as a non-root user.'
for tool in python3 xdotool openbox timeout; do command -v "$tool" >/dev/null; done
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-last-live-tab.XXXXXX")
export TMPDIR="$scratch"
wm='' server='' browser=''
cleanup() {
  local rc=$? pid
  trap - EXIT
  if (( rc )); then
    printf 'Last live tab failed at %s.\n' "$phase" >&2
    for log in requests paint.log browser.log wm.log; do
      [[ ! -f "$scratch/$log" ]] || tail -n 18 "$scratch/$log" >&2
    done
  fi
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
        html = """<!doctype html><meta charset=utf-8><title>Last ROLE Ready</title>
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
const draft = "stay on this page";
const mark = status => document.title = "Last ROLE " + status;
editor.addEventListener("input", e => {
  if (e.isTrusted && editor.value === draft) mark("Draft");
});
page.addEventListener("keydown", e => {
  if (!e.isTrusted || e.repeat || e.altKey || e.metaKey) return;
  const pageKey = document.activeElement === page && e.target === page;
  const editing = document.activeElement === editor && e.target === editor;
  const witness = { j: "Focused", v: "Before move", u: "After move" }[e.key];
  if (pageKey && !e.ctrlKey && !e.shiftKey && witness) {
    e.preventDefault();
    mark(witness);
  }
  if (pageKey && e.ctrlKey && e.shiftKey && e.code === "Digit9") {
    e.preventDefault();
    mark("Modifiers passed through");
  }
  if (editing && !e.ctrlKey && !e.shiftKey && e.key === "k" && editor.value === draft) {
    e.preventDefault();
    mark("Draft retained");
  }
});
</script>""".replace("ROLE", routes[route]).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(html)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (root / "port").write_text(str(server.server_port), encoding="ascii")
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
    key "$1" j && expect_title "$1" "Last $2 Focused"
}
expect_title() {
  wait_for 8 title "$1" "$2" && at "$1" && return 0
  local actual
  actual=$(xdo getwindowname "$1" 2>/dev/null) || actual='unavailable'
  printf 'Expected synthetic title %s, got %s\n' "$2" "$actual" >&2
  return 1
}
refocus_c() {
  front "$1" || fail 'The exact browser client could not be foregrounded.'
  wait_for 8 closed "$1" ||
    fail "The closed 320x620 deck did not paint at 86 or 87 (last top/extent: ${top:-none}/${extent:-none})."
  # Use the same central page-body coordinate as the stock reorder smoke.
  point "$1" 160 290 || fail 'The physical page body click could not be sent.'
  key "$1" "$2" || fail 'The trusted page-focus witness key could not be sent.'
  expect_title "$1" "$3" || fail 'Page C did not acknowledge the new trusted key.'
}
single_end() { key "$1" ctrl+9 && at "$1" && title "$1" "$2"; }
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
browser_gone() { ! jobs -pr | grep -Fxq -- "$browser"; }

phase='create three real ordinary tabs at 320 pixels'
wait_for 25 find_title 'Last A Ready' || fail 'Missing the unique source client.'
first=$found
front "$first" && xdo windowsize "$first" 320 620 && wait_for 8 closed "$first" ||
  fail 'Could not measure the narrow real browser.'
base=$top
open_tab "$first" b && wait_for 8 title "$first" 'Last B Ready' &&
  open_tab "$first" c && wait_for 8 title "$first" 'Last C Ready' ||
  fail 'Could not attach the second and third fixture pages.'

phase='open an unrelated ordinary window'
wait_for 8 closed "$first" || fail 'Missing the narrow closed deck before the menu.'
menu_base=$top
key "$first" alt+f && wait_for 8 edge "$first" "$((menu_base + 102))" &&
  point "$first" 64 "$((menu_base + 18))" && wait_for 12 find_title Start ||
  fail 'Could not open an independent native client.'
other=$found
[[ "$first" != "$other" ]] && go "$other" remote && wait_for 8 title "$other" 'Last Remote Ready' ||
  fail 'Could not navigate the independent client.'
baseline=$'/a\n/b\n/c\n/remote'
requests_are "$baseline" || fail 'The setup request ledger is not exact.'

phase='physical Ctrl+9 resolves the true last tab, not a ninth slot'
front "$first" && page_focus "$first" C &&
  key "$first" ctrl+1 && wait_for 8 title "$first" 'Last A Ready' &&
  page_focus "$first" A && key "$first" ctrl+9 &&
  wait_for 8 title "$first" 'Last C Focused' && at "$first" && requests_are "$baseline" ||
  fail 'The first physical chord did not select the last existing renderer in the same window.'

phase='prove a fresh page C focus before the physical reorder'
refocus_c "$first" v 'Last C Before move'
key "$first" ctrl+shift+Prior || fail 'The physical move chord could not be sent.'

phase='re-establish page C focus after the physical reorder'
# Reordering must retain the selected tab, but does not promise an
# uninterrupted web DOM focus chain. Reacquire and observe the same page.
refocus_c "$first" u 'Last C After move'

phase='ordinary cycling independently proves the new tab order'
# A/B/C before the move must become A/C/B, so cycling from C must
# reach B before A. A one-step wrap straight to A is not a reorder.
key "$first" ctrl+Tab && expect_title "$first" 'Last B Ready' &&
  key "$first" ctrl+Tab && expect_title "$first" 'Last A Focused' &&
  requests_are "$baseline" ||
  fail 'The stock cycle did not observe C, B, A after the move.'

phase='Ctrl+9 selects the independently proven new last tab'
page_focus "$first" A && key "$first" ctrl+9 &&
  expect_title "$first" 'Last B Ready' && requests_are "$baseline" ||
  fail 'Ctrl+9 did not select B after the stock cycle proved the new order.'

phase='already last, modified chord, editors and independent tab remain unchanged'
page_focus "$first" B && single_end "$first" 'Last B Focused' &&
  key "$first" ctrl+1 && wait_for 8 title "$first" 'Last A Focused' &&
  page_focus "$first" A && key "$first" ctrl+shift+9 &&
  wait_for 8 title "$first" 'Last A Modifiers passed through' &&
  point "$first" 86 "$((base + 40))" && fill "$first" 'stay on this page' &&
  wait_for 8 title "$first" 'Last A Draft' && key "$first" ctrl+9 && key "$first" k &&
  wait_for 8 title "$first" 'Last A Draft retained' && requests_are "$baseline" ||
  fail 'A guarded chord selected a tab or discarded the focused editor draft.'
front "$other" && xdo windowsize "$other" 320 620 && wait_for 8 closed "$other" ||
  fail 'Could not qualify the independent narrow client.'
page_focus "$other" Remote && single_end "$other" 'Last Remote Focused' &&
  title "$first" 'Last A Draft retained' && requests_are "$baseline" ||
  fail 'One-window tab targeting changed the other window or requested a page.'

phase='normally close both owned windows'
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 12 browser_gone ||
  fail 'The two native windows did not close normally.'
wait "$browser"
browser=''
echo 'Native Ctrl+9 selected the last live tab at 320px before and after reorder; an exact request ledger, page editor draft and independent window were unchanged.'
