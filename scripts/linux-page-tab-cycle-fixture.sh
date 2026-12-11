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
routes = {"/a": "A", "/b": "B", "/c": "C", "/remote": "Remote", "/remote-peer": "Peer"}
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
  if (ownFocus && document.hasFocus() && e.key === "F8" && ("ROLE" !== "A" || editor.value === draft)) {
    e.preventDefault();
    mark("Toolbar keyboard arrived");
  }
  if (ownFocus && document.hasFocus() && e.key === "F9" && ("ROLE" !== "A" || editor.value === draft)) {
    e.preventDefault();
    const outline = getComputedStyle(page);
    const visibleOutline = e.target === page && page.matches(":focus-visible")
      && outline.outlineStyle !== "none" && parseFloat(outline.outlineWidth) > 0;
    mark(visibleOutline ? "Renderer outline active" : "Renderer focus only");
  }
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

# A title alone cannot establish that the focused Views control is a
# navigation button. Calibrate the known Home slot (not the editor) and
# insist on paired full native focus rails in the exact owned window.
toolbar_native() {
  at "$1" || return 1
  timeout -k 1s 5s python3 -IB - "$here" "$1" "$2" "$3" "${4:-}" <<'TOOLBAR'
import runpy
from pathlib import Path
import sys

here = Path(sys.argv[1])
window, width = map(int, sys.argv[2:4])
mode = sys.argv[4]
if width not in (320, 900):
    raise SystemExit("unsupported native toolbar sample")
frame = runpy.run_path(str(here / "linux-omnibox-surface-fixture.py"))["NativeFrame"]()
try:
    if frame.bounds(window) != (width, 620, 24):
        raise SystemExit("wrong client size")
    if mode == "draft":
        assert width == 900 and frame.draft(window)
    elif mode in ("wide-deck", "wide-signature"):
        assert width == 900
        if mode == "wide-signature":
            # Same known Concept toolbar rule used by the Page Info
            # fixture. The compared renderer signature starts below it.
            for left in (4, 256, width-21):
                if frame.capture(window, width, left, 82, 4, 1) != [[0xdadce0] * 4]:
                    raise SystemExit(f"exact 900px native toolbar rule missing at x={left}")
        samples = [(left, frame.capture(window, width, left, 83, 8, 525))
                   for left in (256, width-12)]
        green, outline = 0x1d7358, 0x101010
        # Exactly two possible full byte signatures. No row is ignored.
        # Disabling the strict-green mode requires the independent stock
        # renderer comparison in the caller, not paint eligibility alone.
        tops = {p for _, rows in samples for p in rows[0]}
        head = outline if mode == "wide-signature" and tops == {outline} else green
        failures = []
        for left, rows in samples:
            bad = [(x, y, f"{p:06x}") for y, row in enumerate(rows, 83)
                   for x, p in enumerate(row, left) if p != (head if y == 83 else green)]
            if bad:
                bad_rows = sorted({y for _, y, _ in bad})
                palette = sorted({rgb for _, _, rgb in bad})
                failures.append((left, len(bad), len(bad_rows),
                                 bad_rows[0], bad_rows[-1], palette[:8], bad[:8]))
        if failures:
            raise SystemExit("owned 900px full deck signature mismatch "
                             "(left, bad pixels, bad rows, first/last y, colors, sample X/Y/RGB): "
                             f"{failures}")
        if mode == "wide-signature":
            print("outline83" if head == outline else "green")
    elif mode == "menu-new-focus":
        # Stock New is the first command in the second native Menu row.
        # Use the same x=8..77 paired rails as the existing Page Info
        # focus proof, with the exact compact closed canvas edge here.
        base = int(sys.argv[5])
        assert width == 320 and base in (86, 87)
        top = base + 32
        colors = frame.capture(window, width, 7, top, 72, 38)
        blue = 0x0b57d0

        def entire(row, left, right):
            return (all(p == blue for p in row[left:right])
                    and row[left-1] != blue and row[right] != blue)

        if not all(entire(colors[row], left, right) for row, left, right in (
                (0, 4, 68), (1, 1, 71), (36, 1, 71), (37, 4, 68))):
            bands = [(top+y, [x for x, p in enumerate(row, 7) if p == blue])
                     for y, row in enumerate(colors) if blue in row]
            raise SystemExit(f"exact owned compact Menu New focus not painted: {bands}")
    elif mode == "focus":
        # The stock native toolbar has 8px insets; Home is fourth.
        left, span, top, height = (140, 38, 0, 58) if width == 320 else (116, 32, 37, 45)
        pixels = frame.capture(window, width, left-1, top, span+2, height)
        blue = 0x0b57d0

        def run(row, a, b):
            return (all(p == blue for p in row[a:b])
                    and row[a-1] != blue and row[b] != blue)

        uppers = [y for y in range(15)
                  if run(pixels[y], 4, span-2) and run(pixels[y+1], 1, span+1)]
        lowers = [y for y in range(29, height)
                  if run(pixels[y-1], 1, span+1) and run(pixels[y], 4, span-2)]
        if width == 320:
            # The owned 38px Home slot painted full inner rails at y=3
            # and y=46, with the matching top outer rail at y=2.
            # Require the complete symmetric outer lower rail at y=47;
            # the old crop ended at y=46 and could never witness it.
            focused = uppers == [2] and lowers == [47]
        else:
            focused = len(uppers) == len(lowers) == 1 and 30 <= lowers[0]-uppers[0] <= 42
        if not focused:
            bands = []
            for row_y, row in enumerate(pixels, start=top):
                start = None
                for x, color in enumerate([*row, -1], start=left-1):
                    if color == blue and start is None:
                        start = x
                    elif color != blue and start is not None:
                        bands.append((row_y, start, x-1))
                        start = None
            raise SystemExit(f"exact Home focus not painted: {width}px, "
                             f"upper/lower rows {uppers}/{lowers}, blue rails {bands}")
    else:
        raise SystemExit("unknown native toolbar sample")
finally:
    frame.close()
TOOLBAR
}
surface_closed() {
  if [[ "$2" == 320 ]]; then closed "$1"; else toolbar_native "$1" 900 wide-deck; fi
}
home_focus() {
  if [[ "$2" == 900 ]]; then
    # Stock Ctrl+L retires renderer focus first. This exact all-green
    # witness is separate from the post-selection renderer comparison.
    key "$1" ctrl+l && wait_for 8 surface_closed "$1" "$2" || return 1
  else
    wait_for 8 surface_closed "$1" "$2" && key "$1" ctrl+l || return 1
  fi
  key "$1" shift+Tab && wait_for 8 toolbar_native "$1" "$2" focus && at "$1"
}
declare -A wide_stock_deck=() wide_stock_focus=()
wide_deck_signature() {
  wide_deck=
  wide_deck=$(toolbar_native "$1" 900 wide-signature) &&
    at "$1" && [[ "$wide_deck" == green || "$wide_deck" == outline83 ]]
}
wide_renderer_signature() {
  if title "$1" "Cycle $2 Renderer outline active"; then
    wide_focus=outline
  elif title "$1" "Cycle $2 Renderer focus only"; then
    wide_focus=plain
  else
    return 1
  fi
  at "$1"
}
wide_same_stock_deck() {
  has_role "$1" "$2" && wide_deck_signature "$1" &&
    [[ "$wide_deck" == "${wide_stock_deck[$2]}" ]]
}
wide_same_stock_focus() {
  wide_renderer_signature "$1" "$2" &&
    [[ "$wide_focus" == "${wide_stock_focus[$2]}" ]]
}
capture_stock_wide() {
  local window=$1 source=$2 target=$3 chord=$4 restore before
  if [[ "$chord" == ctrl+Next ]]; then restore=ctrl+shift+Tab; else restore=ctrl+Tab; fi
  # This physical click lands in the page body, not the rail, the
  # address editor, or the synthetic form. j positively proves it.
  point "$window" 420 290 && key "$window" j &&
    expect_title "$window" "Cycle $source Focused" &&
    key "$window" "$chord" && wait_for 8 has_role "$window" "$target" ||
    fail "The unchanged renderer $chord did not select the owned $target reference."
  wait_for 8 wide_deck_signature "$window" ||
    fail "The stock 900px $target reference did not paint an exact full-deck signature."
  before=$wide_deck
  key "$window" F8 && expect_title "$window" "Cycle $target Toolbar keyboard arrived" &&
    key "$window" F9 && wait_for 8 wide_renderer_signature "$window" "$target" ||
    fail "The stock 900px $target reference did not attest renderer focus and its draft."
  if [[ "$before" == outline83 && "$wide_focus" != outline ]]; then
    fail "The stock $target dark top row has no independently witnessed renderer outline."
  fi
  wide_stock_deck[$target]=$before
  wide_stock_focus[$target]=$wide_focus
  wait_for 8 wide_same_stock_deck "$window" "$target" && requests_are "$baseline" ||
    fail "The stock $target focus proof changed its exact deck signature or request ledger."
  printf 'Stock 900px role %s: full %s deck, %s renderer focus.\n' "$target" "$before" "$wide_focus"
  # Restore only the source with the old native cycle shortcut. Do not
  # click, edit, navigate or reload the sampled target between routes.
  key "$window" "$restore" && wait_for 8 has_role "$window" "$source" &&
    requests_are "$baseline" ||
    fail "The stock comparison did not restore the exact owned $source tab."
}
toolbar_step() {
  local window=$1 width=$2 chord=$3 expected=$4 source=${5:-}
  if [[ "$width" == 900 ]]; then
    capture_stock_wide "$window" "$source" "$expected" "$chord"
  fi
  home_focus "$window" "$width" ||
    fail "Exact $width toolbar $chord did not establish owned Home focus."
  key "$window" "$chord" ||
    fail "Exact $width toolbar $chord could not deliver source keyboard input."
  wait_for 8 has_role "$window" "$expected" ||
    fail "Exact $width toolbar $chord did not select the owned $expected title."
  if [[ "$width" == 900 ]]; then
    wait_for 8 wide_same_stock_deck "$window" "$expected" ||
      fail "Selected $expected via 900 toolbar $chord, but the full deck did not match its stock reference."
  else
    wait_for 8 surface_closed "$window" "$width" ||
      fail "Selected the owned $expected title via $width toolbar $chord, but full deck paint did not settle."
  fi
  key "$window" F8 && expect_title "$window" "Cycle $expected Toolbar keyboard arrived" ||
    fail "Selected and painted owned $expected via $width toolbar $chord, but renderer key focus is unproven."
  if [[ "$width" == 900 ]]; then
    key "$window" F9 && wait_for 8 wide_same_stock_focus "$window" "$expected" &&
      wait_for 8 wide_same_stock_deck "$window" "$expected" ||
      fail "The owned $expected renderer focus and full deck did not match the stock 900px reference."
    # Keep the original completion receipt for later independent-window checks.
    key "$window" F8 && expect_title "$window" "Cycle $expected Toolbar keyboard arrived" ||
      fail "The owned $expected renderer lost its trusted focus or draft after the comparison."
  fi
  requests_are "$baseline" ||
    fail "Exact $width toolbar $chord changed the full request ledger."
}
find_visible() { deck "$1" && (( top >= $2 + 43 && top <= $2 + 70 )); }

# The earlier Shift move made B/A/C; the new route must use precisely
# that same logical order and settle actual focus in the selected page.
for width in 320 900; do
  enter_phase "native toolbar cycling and untouched modifiers at $width pixels"
  front "$first" && xdo windowsize "$first" "$width" 620 &&
    wait_for 8 has_role "$first" B || fail 'Missing the exact starting tab before toolbar cycling.'
  home_focus "$first" "$width" ||
    fail 'Missing the owned Home button focus before the modifier checks.'
  key "$first" Next && key "$first" ctrl+shift+Next &&
    wait_for 8 toolbar_native "$first" "$width" focus && has_role "$first" B &&
    requests_are "$baseline" ||
    fail 'Bare or modified Page key disturbed the native Home control or page.'
  toolbar_step "$first" "$width" ctrl+Next A B
  toolbar_step "$first" "$width" ctrl+Prior B A
  toolbar_step "$first" "$width" ctrl+Prior C B
  toolbar_step "$first" "$width" ctrl+Next B C
done

enter_phase 'focused native address keeps its draft and does not switch tabs'
key "$first" ctrl+l && key "$first" ctrl+a && fill "$first" 'Paint Draft' &&
  wait_for 8 toolbar_native "$first" 900 draft &&
  key "$first" ctrl+Next && key "$first" ctrl+Prior &&
  wait_for 8 toolbar_native "$first" 900 draft && has_role "$first" B &&
  requests_are "$baseline" && key "$first" Escape ||
  fail 'A native address draft was lost, submitted, or used to switch tabs.'

scope_observation() {
  local window=$1 expected=$2 actual
  actual=$(xdo getwindowname "$window" 2>/dev/null) || actual=unavailable
  if deck "$window"; then
    printf 'Owned scope witness: title=%s expected edge=%s actual edge=%s\n' \
      "$actual" "$expected" "$top" >&2
  else
    printf 'Owned scope witness: title=%s expected edge=%s exact deck unavailable\n' \
      "$actual" "$expected" >&2
  fi
}

enter_phase 'native compact focus calibrates the stock Menu edge'
xdo windowsize "$first" 320 620 && wait_for 8 closed "$first" || fail 'Missing the narrow document.'
page_focused_base=$top
# Menu sends focus to New; measure from an already-native focused control,
# so the renderer focus outline cannot add a page-colour row to only one side
# of the height comparison. Home focus is positively proved by the same
# exact paired rails as the earlier shortcut tests, without pressing Home.
home_focus "$first" 320 && wait_for 8 closed "$first" &&
  title "$first" 'Cycle B Toolbar keyboard arrived' &&
  requests_are "$baseline" || fail 'Native compact calibration changed its page or requests.'
menu_base=$top
printf 'Compact deck edge before/after native Home focus: %s/%s\n' "$page_focused_base" "$menu_base"
menu_edge=$((menu_base + 102))

enter_phase 'stock Menu opens before the blocked page chord'
key "$first" alt+f || fail 'No physical Menu gesture reached the owned window.'
wait_for 8 edge "$first" "$menu_edge" || {
  scope_observation "$first" "$menu_edge"
  fail 'The stock Menu did not reach its exact edge before Ctrl+PageDown.'
}
title "$first" 'Cycle B Toolbar keyboard arrived' ||
  fail 'The stock Menu setup changed the selected B tab before Ctrl+PageDown.'
wait_for 8 toolbar_native "$first" 320 menu-new-focus "$menu_base" &&
  edge "$first" "$menu_edge" ||
  fail 'The stock Menu did not show its exact native New focus before the chord.'

enter_phase 'owned Menu and selected B remain unchanged after Ctrl+PageDown'
key "$first" ctrl+Next || fail 'No physical PageDown chord reached the owned Menu.'
title "$first" 'Cycle B Toolbar keyboard arrived' ||
  fail 'Ctrl+PageDown from the Menu changed the selected B tab.'
wait_for 8 edge "$first" "$menu_edge" || {
  scope_observation "$first" "$menu_edge"
  fail 'The existing Menu did not retain its exact edge after Ctrl+PageDown.'
}
wait_for 8 toolbar_native "$first" 320 menu-new-focus "$menu_base" &&
  edge "$first" "$menu_edge" ||
  fail 'Ctrl+PageDown changed the native Menu New focus or exact edge.'
title "$first" 'Cycle B Toolbar keyboard arrived' && requests_are "$baseline" ||
  fail 'The Menu focus test changed B or the exact request ledger.'
key "$first" Escape && wait_for 8 closed "$first" ||
  fail 'The exact retained Menu did not close on its distinct Escape.'

enter_phase 'owned Find and selected B remain unchanged after Ctrl+PageUp'
find_base=$top
key "$first" ctrl+f && wait_for 8 find_visible "$first" "$find_base" ||
  fail 'The existing Find panel did not appear.'
find_edge=$top
key "$first" ctrl+Prior || fail 'No physical PageUp chord reached the owned Find.'
title "$first" 'Cycle B Toolbar keyboard arrived' ||
  fail 'Ctrl+PageUp from Find changed the selected B tab.'
wait_for 8 edge "$first" "$find_edge" || {
  scope_observation "$first" "$find_edge"
  fail 'The existing Find panel did not retain its exact edge after Ctrl+PageUp.'
}
title "$first" 'Cycle B Toolbar keyboard arrived' && requests_are "$baseline" &&
  key "$first" Escape && wait_for 8 closed "$first" ||
  fail 'Find changed the B tab or ledger, or did not close on its distinct Escape.'

enter_phase 'the second owned toolbar cycles only its own two tabs'
front "$other" && wait_for 8 closed "$other" && open_tab "$other" remote-peer &&
  expect_title "$other" 'Cycle Peer Ready' || fail 'Could not establish the exact second-window peer.'
baseline+=$'\n/remote-peer'
requests_are "$baseline" && title "$first" 'Cycle B Toolbar keyboard arrived' ||
  fail 'The independent setup changed the primary document or requests.'
toolbar_step "$other" 320 ctrl+Next Remote
title "$first" 'Cycle B Toolbar keyboard arrived' || fail 'Other Next changed the primary tab.'
toolbar_step "$other" 320 ctrl+Prior Peer
title "$first" 'Cycle B Toolbar keyboard arrived' || fail 'Other Previous changed the primary tab.'

enter_phase 'normally close both owned windows'
front "$other" && key "$other" alt+F4 && wait_for 8 gone "$other" &&
  front "$first" && key "$first" alt+F4 && wait_for 12 browser_gone ||
  fail 'The two native windows did not close normally.'
wait "$browser"
browser=''
requests_are "$baseline" || fail 'Closing changed the exact request ledger.'
echo 'Native Ctrl+Page Up and Down cycled from owned pages and 320/900 navigation buttons; directions, wrap, editable drafts, Find, Menu, two windows and exact requests retained.'
