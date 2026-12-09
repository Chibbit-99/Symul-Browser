#!/usr/bin/env bash
# Test-only Ubuntu CEF check: open-tab suggestions lose their highlight on
# plain Left/Right, disappear when the native Menu opens, and stay hidden
# when it closes. Also records Ctrl+F behavior with address focus. Run inside
# a private Xvfb display; no external site or existing profile is used.
set -euo pipefail
if [[ $# != 2 || ! -x "${1:-}" || "${2:-}" != /*/libcef.so || ! -f "${2:-}" || -z "${DISPLAY:-}" ]]; then
  echo "Requires a built Symul binary, an absolute libcef.so path, and an X11 DISPLAY." >&2
  exit 2
fi
command -v tesseract >/dev/null || { echo 'Needs the local synthetic Menu label OCR tool.' >&2; exit 2; }
scratch="$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-dismissal.XXXXXX")"
browser_pid='' fixture_pid='' wm_pid='' last_state='not sampled'
report() {
  printf '%s\n' "$1"
  if [[ -n "${GITHUB_ACTIONS:-}" ]]; then printf '::notice title=%s::%s\n' "suggestion-dismissal" "$1"; fi
}
cleanup() {
  local result=$?
  trap - EXIT
  for pid in "$browser_pid" "$fixture_pid" "$wm_pid"; do
    if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
  done
  if (( result != 0 )); then
    printf 'Last suggestion/menu paint: %s\n' "$last_state" >&2
    if [[ -n "${GITHUB_ACTIONS:-}" ]]; then
      printf '::error title=suggestion-dismissal::Failed; last paint: %s\n' "$last_state"
    fi
    for log in browser.log fixture.log window-manager.log; do
      [[ ! -f "$scratch/$log" ]] || tail -n 40 "$scratch/$log" >&2
    done
  fi
  rm -rf -- "$scratch"
  exit "$result"
}
trap cleanup EXIT
export TMPDIR="$scratch"
openbox --sm-disable >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!

python3 -u - "$scratch/fixture.port" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

STYLE = b"<style>html{background:#17ac79}</style>"
PAGES = {
    "/symul-omni-alpha": b"Omni Alpha Ready",
    "/symul-omni-bravo": b"Omni Bravo Ready",
    "/symul-omni-charlie": b"Omni Charlie Ready",
    "/symul-omni-": b"Omni Raw Submitted",
}

class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        title = PAGES.get(self.path)
        status = 200
        if title is None:
            # Record any unexpected address instead of failing the request.
            status, title = 404, b"Omni Unexpected Address"
        body = b"<!doctype html><title>" + title + b"</title>" + STYLE
        self.send_response(status)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    Path(sys.argv[1]).write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture_pid=$!
for _ in {1..100}; do
  [[ -s "$scratch/fixture.port" ]] && break
  kill -0 "$fixture_pid"
  sleep 0.05
done
port="$(cat "$scratch/fixture.port")"
[[ "$port" =~ ^[0-9]+$ ]]

env SYMUL_CHROME_THEME=light LD_PRELOAD="$2" "$1" "--start-url=http://127.0.0.1:$port/symul-omni-alpha" \
  >"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Omni Alpha Ready$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.25
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 1000 620

title_now() { xdotool getwindowname "$window" 2>/dev/null || true; }
wait_title() {
  for _ in {1..60}; do
    [[ "$(title_now)" == "Symul | $1" ]] && return 0
    sleep 0.25
  done
  printf 'Expected window title %s; saw %s.\n' "$1" "$(title_now)" >&2
  return 1
}
still_title() {
  [[ "$(title_now)" == "Symul | $1" ]] || {
    printf 'The active tab changed: expected %s, saw %s.\n' "$1" "$(title_now)" >&2
    exit 1
  }
}
host_navigate() {
  xdotool key --clearmodifiers ctrl+l ctrl+a
  xdotool type --clearmodifiers "$1"
  xdotool key --clearmodifiers Return
}
all_requests() { grep -cF '"GET /' "$scratch/fixture.log" || true; }
# Every fixture request, including favicons, once late page requests settle.
settled_requests() {
  local previous='' current
  for _ in {1..20}; do
    current="$(all_requests)"
    [[ "$current" == "$previous" ]] && { printf '%s\n' "$current"; return 0; }
    previous="$current"
    sleep 0.5
  done
  echo 'Fixture requests did not settle.' >&2
  return 1
}
expect_requests() {
  local count
  count="$(all_requests)"
  [[ "$count" == "$1" ]] || {
    printf 'Unexpected fixture requests: expected %s, saw %s.\n' "$1" "$count" >&2
    exit 1
  }
}

# One X11 sample of the band between the toolbar and the green web page.
# Prints: page_top list_rows canvas_rows highlighted map=...
#   list rows   = longest run of full-width light suggestion-row lines
#   menu height = full native Menu height only after both captions match
#   page_top    = first sustained green row after the separate native rail
band_state() {
  [[ "$(xdotool getwindowpid "$window" 2>/dev/null)" == "$browser_pid" &&
     "$(xdotool getactivewindow)" == "$window" ]] || return 1
  python3 - "$window" <<'PY'
import ctypes
import os
import re
import subprocess
import sys

window = int(sys.argv[1])
if not os.environ.get("DISPLAY"):
    raise SystemExit("needs the dedicated Xvfb display")
x = ctypes.CDLL("libX11.so.6")
pointer, xid, integer, unsigned = ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [ctypes.c_char_p], pointer
x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [pointer], integer
x.XGetGeometry.argtypes = [
    pointer, xid, ctypes.POINTER(xid), ctypes.POINTER(integer), ctypes.POINTER(integer),
    ctypes.POINTER(unsigned), ctypes.POINTER(unsigned), ctypes.POINTER(unsigned),
    ctypes.POINTER(unsigned),
]
x.XGetGeometry.restype = integer
x.XGetImage.argtypes = [pointer, xid, integer, integer, unsigned, unsigned, xid, integer]
x.XGetImage.restype = pointer
x.XGetPixel.argtypes, x.XGetPixel.restype = [pointer, integer, integer], xid
x.XDestroyImage.argtypes, x.XDestroyImage.restype = [pointer], integer

ROW, SELECTED, RAIL_COLOR, PAGE = 0xFFFFFF, 0xE7DEF4, 0xDEE1E6, 0x17AC79
TOP, LEFT, RAIL, MENU_HEIGHT = 83, 12, 252, 102


def menu_label(pixel, box, expected):
    # OCR only an inset of a known native Menu control, not the web page.
    left, top, width, height = box
    gray = []
    for y in range(top, top + height):
        row = [pixel(x, y) for x in range(left, left + width)]
        gray.append([(77*(p >> 16) + 150*((p >> 8) & 255) + 29*(p & 255)) >> 8 for p in row])
    levels = sorted(p for row in gray for p in row)
    dark, light = levels[len(levels) // 200], levels[len(levels) * 3 // 4]
    if light - dark < 35:
        return False
    scale, margin = 4, 12
    stride = width * scale + 2 * margin
    blank = b"\xff" * margin
    rows = []
    for row in gray:
        values = b"".join(bytes([max(0, min(255, (p-dark)*255//(light-dark)))]) * scale
                          for p in row)
        rows.extend([blank + values + blank] * scale)
    border = b"\xff" * (stride * margin)
    header = f"P5\n{stride} {len(rows) + 2*margin}\n255\n".encode("ascii")
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7", "--dpi", "300"],
        input=header + border + b"".join(rows) + border, capture_output=True,
        timeout=2, check=True, env=dict(os.environ, OMP_THREAD_LIMIT="1"),
    )
    return re.sub(r"[^a-z]", "", result.stdout.decode("ascii", "ignore").lower()) == expected


def measure_wide(pixel, width, bottom):
    if (not all(pixel(x, y) == RAIL_COLOR for x in range(2, 8) for y in range(8, 20))
            or not all(pixel(x, y) == ROW for x in range(2, 8) for y in range(44, 56))):
        raise SystemExit("the exact wide titlebar and toolbar have not painted")

    def green(y):
        if not all(pixel(x, y) == PAGE
                   for x in (*range(RAIL + 4, RAIL + 12), *range(width - 12, width - 4))):
            return False
        row = [pixel(x, y) for x in range(RAIL + 4, width - 4, 2)]
        return row.count(PAGE) >= 0.9 * len(row)

    page = next((y for y in range(TOP, bottom - 9)
                 if all(green(n) for n in range(y, y + 10))), None)
    if page is None or not all(pixel(x, y) == RAIL_COLOR
                               for x in range(4, 8) for y in range(page, page + 10)):
        raise SystemExit("the green fixture page and separate native rail have not painted")
    menu = 0
    # The existing three Menu rows take 33 + 36 + 33 px. The last row
    # contains these two controls even if a suggestion strip precedes it.
    if (page >= TOP + MENU_HEIGHT
            and menu_label(pixel, (142, page - 31, 66, 26), "history")
            and menu_label(pixel, (223, page - 31, 64, 26), "closetab")):
        menu = MENU_HEIGHT
    rows = []
    for y in range(TOP, page - menu):
        row = [pixel(x, y) for x in range(LEFT, width - LEFT, 2)]
        if row.count(ROW) >= 0.55 * len(row):
            rows.append("W")
        elif row.count(SELECTED) >= 0.55 * len(row):
            rows.append("S")
        else:
            rows.append("-")
    return page, menu, rows


display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("could not open the dedicated display")
try:
    root, left, top = xid(), integer(), integer()
    width, height, border, depth = unsigned(), unsigned(), unsigned(), unsigned()
    if not x.XGetGeometry(display, window, ctypes.byref(root), ctypes.byref(left),
                          ctypes.byref(top), ctypes.byref(width), ctypes.byref(height),
                          ctypes.byref(border), ctypes.byref(depth)):
        raise SystemExit("could not measure the owned Symul window")
    if (width.value, height.value, depth.value) != (1000, 620, 24):
        raise SystemExit("the exact owned 1000x620 wide client has not settled")
    tall = min(height.value - 8, TOP + 420)
    image = x.XGetImage(display, window, 0, 0, width.value, tall, xid(-1), 2)
    if not image:
        raise SystemExit("could not read the owned Symul window")
    try:
        page_top, menu_height, above = measure_wide(
            lambda col, row: x.XGetPixel(image, col, row) & 0xFFFFFF,
            width.value, tall,
        )
    finally:
        x.XDestroyImage(image)
finally:
    x.XCloseDisplay(display)

longest, run, highlighted, best = 0, 0, 0, (0, 0)
for index, kind in enumerate(above + ["-"]):
    if kind in "WS":
        run += 1
        continue
    if run > longest:
        longest, best = run, (index - run, index)
    run = 0
highlighted = above[best[0]:best[1]].count("S")
runs, previous, count = [], None, 0
for kind in above + [None]:
    if kind == previous:
        count += 1
        continue
    if previous is not None:
        runs.append(f"{count}{previous}")
    previous, count = kind, 1
print(page_top, longest, menu_height, highlighted, "map=" + ",".join(runs[:30]))
PY
}

state_page=0 state_list=0 state_canvas=0 state_highlighted=0
sample() {
  local line map
  line="$(band_state 2>&1)" || { last_state="$line"; return 1; }
  last_state="$line"
  read -r state_page state_list state_canvas state_highlighted map <<<"$line"
  [[ "$state_page" =~ ^[0-9]+$ ]]
}
# Wait until a named condition holds on two consecutive samples.
wait_state() {
  local condition="$1" stable=0
  for _ in {1..50}; do
    if sample && "$condition"; then
      stable=$((stable + 1))
      (( stable >= 2 )) && return 0
    else
      stable=0
    fi
    sleep 0.15
  done
  printf 'Suggestion/menu paint did not reach %s: %s\n' "$condition" "$last_state" >&2
  return 1
}
# Retain the original maximum paint residue and two-row length bounds.
list_hidden() { (( state_list <= 12 )); }
two_rows() { (( state_list >= 56 && state_list <= 68 )); }
menu_closed() { (( state_canvas == 0 )); }
menu_open() { (( state_canvas == 102 )); }
settled_closed() { list_hidden && menu_closed; }
closed_with_two_rows() { two_rows && menu_closed; }
menu_open_and_list_hidden() { list_hidden && menu_open; }
menu_closed_and_list_hidden() { list_hidden && menu_closed && (( state_page <= base_page + 6 )); }

xdotool key --clearmodifiers ctrl+t
wait_title 'Start'
host_navigate "http://127.0.0.1:$port/symul-omni-bravo"
wait_title 'Omni Bravo Ready'
xdotool key --clearmodifiers ctrl+t
wait_title 'Start'
host_navigate "http://127.0.0.1:$port/symul-omni-charlie"
wait_title 'Omni Charlie Ready'
# Keep the pointer over the page so no suggestion row or Menu item is hovered.
xdotool mousemove --window "$window" 500 380
# Baseline: suggestions hidden, Menu closed, focus on the page.
base_canvas=-1000
for _ in {1..50}; do
  if sample && list_hidden; then
    previous_canvas="$state_canvas"
    sleep 0.3
    if sample && list_hidden && [[ "$state_canvas" == "$previous_canvas" ]]; then
      break
    fi
  fi
  sleep 0.15
done
list_hidden
base_canvas="$state_canvas" base_page="$state_page"
(( base_canvas == 0 && base_page == 83 )) || {
  printf 'The closed native rail or page did not paint as expected: %s\n' "$last_state" >&2
  exit 1
}
report "Baseline: page_top=$base_page native Menu lines=$base_canvas."

# 1. Alt+F with suggestions open opens the Menu and hides the suggestions.
quiet="$(settled_requests)"
xdotool key --clearmodifiers ctrl+l
xdotool type --clearmodifiers 'omni'
wait_state closed_with_two_rows
list_page="$state_page"
xdotool key --clearmodifiers alt+f
wait_state menu_open_and_list_hidden
report "Alt+F opened the Menu and hid the suggestions: $last_state"
still_title 'Omni Charlie Ready'
expect_requests "$quiet"

# 2. Escape closes the Menu; the suggestions stay hidden afterwards.
xdotool key --clearmodifiers Escape
wait_state menu_closed_and_list_hidden
for _ in {1..10}; do
  sleep 0.2
  sample
  menu_closed_and_list_hidden || {
    printf 'Suggestions or the Menu reappeared after Escape: %s\n' "$last_state" >&2
    exit 1
  }
done
report "Escape closed the Menu and the suggestions stayed hidden for 2 s: $last_state"
still_title 'Omni Charlie Ready'
expect_requests "$quiet"

# 3. Record the current Ctrl+F behavior while the address field has focus.
# Only observations are made here; nothing about the behavior is asserted.
raw="http://127.0.0.1:$port/symul-omni-"
xdotool key --clearmodifiers ctrl+l
xdotool type --clearmodifiers "$raw"
wait_state closed_with_two_rows
before_page="$state_page" before_list="$state_list"
xdotool key --clearmodifiers ctrl+f
sleep 1.5
sample
after_page="$state_page" after_list="$state_list"
if (( after_list >= 56 )); then list_after='still visible'; else list_after='hidden'; fi
if (( after_page - after_list >= before_page - before_list + 20 )); then
  bar_after='a new bar appeared above the page (Find bar likely opened)'
else
  bar_after='no new bar appeared above the page (Find bar did not open)'
fi
title_after="$(title_now)"
requests_after="$(all_requests)"
report "Ctrl+F with the address field focused: suggestions $list_after; $bar_after; title '${title_after#Symul | }'; fixture requests $quiet -> $requests_after. Paint: $last_state"
# Is the typed address intact? Hide any list, then submit with no highlight.
if (( after_list >= 56 )); then
  xdotool key --clearmodifiers Escape
  sleep 0.5
fi
xdotool key --clearmodifiers Return
submitted='(no title change within 8 s)'
for _ in {1..32}; do
  current="$(title_now)"
  if [[ "$current" != 'Symul | Omni Charlie Ready' ]]; then
    sleep 0.5
    submitted="${current#Symul | }"
    break
  fi
  sleep 0.25
done
raw_hits="$(grep -cF '"GET /symul-omni- HTTP/' "$scratch/fixture.log" || true)"
unexpected_hits="$(grep -cE '"GET /symul-omni-[^ ]* HTTP/[0-9.]+" 404' "$scratch/fixture.log" || true)"
report "After Ctrl+F, Escape then Enter submitted: '$submitted' (raw address requests: $raw_hits, unexpected addresses: $unexpected_hits)."

# 4. Establish a known owner after the advisory, without assuming its result.
caret_input() {
  [[ "$(xdotool getwindowpid "$window")" == "$browser_pid" &&
     "$(xdotool getactivewindow)" == "$window" ]] || {
    printf 'Caret fixture lost its exact foreground browser window.\n' >&2
    return 1
  }
  xdotool "$@"
}
caret_key() { caret_input key --clearmodifiers "$@"; }
two_rows_unhighlighted() { closed_with_two_rows && (( state_highlighted <= 2 )); }
two_rows_highlighted() {
  closed_with_two_rows && (( state_highlighted >= 22 && state_highlighted <= 30 ))
}
# A favicon is not a navigation. Before Enter even favicon requests are forbidden.
navigation_requests() {
  awk '/"GET \// && ! /"GET \/favicon\.ico HTTP\// { ++n } END { print n+0 }' "$scratch/fixture.log"
}
raw_requests() { grep -cF '"GET /symul-omni- HTTP/' "$scratch/fixture.log" || true; }

timeout 5 xdotool windowactivate --sync "$window"
caret_key ctrl+l ctrl+a
caret_input type --clearmodifiers "http://127.0.0.1:$port/symul-omni-charlie"
caret_key Return
wait_title 'Omni Charlie Ready'
wait_state settled_closed
caret_quiet="$(settled_requests)"
caret_navigations="$(navigation_requests)"
caret_raw="$(raw_requests)"

caret_key ctrl+l ctrl+a
caret_input type --clearmodifiers "$raw"
wait_state two_rows_unhighlighted
caret_key Down
wait_state two_rows_highlighted
caret_key shift+Left
wait_state two_rows_highlighted
caret_key shift+Right
wait_state two_rows_highlighted
caret_key Left
wait_state two_rows_unhighlighted
# This replaces the trailing dash only if the plain Left moved the caret.
caret_key shift+Right
caret_input type --clearmodifiers -- '-'
wait_state two_rows_unhighlighted

caret_key Left
caret_key Up
wait_state two_rows_highlighted
caret_key Right
wait_state two_rows_unhighlighted
# This also replaces the trailing dash only if the plain Right moved the caret.
caret_key shift+Left
caret_input type --clearmodifiers -- '-'
wait_state two_rows_unhighlighted
still_title 'Omni Charlie Ready'
expect_requests "$caret_quiet"

caret_key Return
wait_title 'Omni Raw Submitted'
wait_state settled_closed
settled_requests >/dev/null
still_title 'Omni Raw Submitted'
[[ "$(raw_requests)" == "$((caret_raw + 1))" &&
   "$(navigation_requests)" == "$((caret_navigations + 1))" ]] || {
  printf 'Enter did not issue exactly one navigation to the original typed URL.\n' >&2
  exit 1
}
report 'Plain Left and Right cleared the highlight and moved the caret; modified arrows did not clear it. Only Enter loaded the exact draft.'

timeout 5 xdotool windowactivate --sync "$window" key alt+F4
for _ in {1..80}; do
  kill -0 "$browser_pid" 2>/dev/null || break
  sleep 0.25
done
if kill -0 "$browser_pid" 2>/dev/null; then echo 'Symul did not close normally.' >&2; exit 1; fi
wait "$browser_pid"
browser_pid=''
report 'Suggestion dismissal check finished: Alt+F hides suggestions; Escape closes the Menu without reopening them.'
