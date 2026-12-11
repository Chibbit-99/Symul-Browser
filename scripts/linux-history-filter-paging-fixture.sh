#!/usr/bin/env bash
# Inside a disposable Xvfb display: product binary and staged CEF preload path.
set -euo pipefail
set +m
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -f "$1" && -x "$1" && "$2" == /*/libcef.so && -f "$2" ]] ||
  fail 'Pass the absolute ordinary browser executable and pinned libcef.so paths.'
[[ "$UID" != 0 && ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ &&
  -n ${XAUTHORITY:-} && -f "$XAUTHORITY" && -r "$XAUTHORITY" && -s "$XAUTHORITY" ]] ||
  fail 'Use a private authenticated non-root Xvfb display.'
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
wm_helper="$here/linux-offline-x11-ready.py"
preview="$here/run-linux-preview.sh"
runtime="$(dirname -- "$2")"
[[ -r "$wm_helper" && -x "$preview" && -r "$here/linux-history-text.py" &&
   -r "$here/linux-chrome-colors.py" && -f "$runtime/resources.pak" && -d "$runtime/locales" ]] ||
  fail 'Required fixture helpers or pinned CEF resources are missing.'
for tool in python3 xdotool timeout openbox setsid ps tesseract; do
  command -v "$tool" >/dev/null || fail "Missing fixture dependency: $tool."
done
openbox_bin="$(type -P openbox)"
scratch="$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-history-pager.XXXXXX")"
fixture_pid='' wm_pid='' wm_owner_pid='' browser_pid='' browser_group=''
phase='startup'
export TMPDIR="$scratch"
export PYTHONDONTWRITEBYTECODE=1

stop_child() {
  local pid="$1"
  [[ -n "$pid" ]] || return 0
  if jobs -pr | grep -Fxq -- "$pid"; then
    kill "$pid" 2>/dev/null || true
    for _ in {1..40}; do
      jobs -pr | grep -Fxq -- "$pid" || break
      sleep 0.10
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
  fi
  wait "$pid" 2>/dev/null || true
}

cleanup() {
  local rc=$?
  trap - EXIT
  # Only the new, positively identified browser session we launched.
  if [[ -n "$browser_group" ]] && kill -0 -- "-$browser_group" 2>/dev/null; then
    kill -TERM -- "-$browser_group" 2>/dev/null || true
    for _ in {1..30}; do
      kill -0 -- "-$browser_group" 2>/dev/null || break
      sleep 0.10
    done
    if kill -0 -- "-$browser_group" 2>/dev/null; then
      kill -KILL -- "-$browser_group" 2>/dev/null || true
    fi
  fi
  stop_child "$browser_pid"
  stop_child "$fixture_pid"
  stop_child "$wm_pid"
  if (( rc != 0 )); then
    printf 'Owned History pager fixture stopped: stage=%s\n' "$phase" >&2
    for log in browser.log server.log wm.log wm-verify.log probe.log ledger; do
      if [[ -r "$scratch/$log" ]]; then
        printf '%s\n' "--- $log ---" >&2
        tail -n 60 "$scratch/$log" >&2 || true
      fi
    done
  fi
  rm -rf -- "$scratch"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

verify_manager() {
  [[ "$wm_owner_pid" =~ ^[1-9][0-9]{0,9}$ ]] && kill -0 "$wm_pid" 2>/dev/null &&
    env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout 2 python3 "$wm_helper" verify "$wm_owner_pid" \
      >"$scratch/wm-verify.log" 2>&1 &&
    kill -0 "$wm_pid" 2>/dev/null
}

# timeout owns the supervisor process group and bounds its cleanup grace.
env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout --kill-after=3 600 \
  python3 "$wm_helper" start "$scratch/wm.ready" "$openbox_bin" >"$scratch/wm.log" 2>&1 &
wm_pid=$!
deadline=$((SECONDS + 27))
wm_ready=0
while (( SECONDS < deadline )); do
  if [[ -s "$scratch/wm.ready" ]]; then
    wm_owner_pid="$(cat -- "$scratch/wm.ready")"
    if verify_manager; then wm_ready=1; break; fi
  fi
  kill -0 "$wm_pid" || fail 'Owned Openbox supervisor exited before readiness.'
  sleep 0.15
done
(( wm_ready == 1 )) || fail 'Owned Openbox did not establish authenticated Xvfb readiness.'

phase='loopback-start'
env -u LD_LIBRARY_PATH -u LD_PRELOAD python3 -u - "$scratch" >"$scratch/server.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

folder = Path(sys.argv[1])
names = ("Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot", "Golf", "Current")
routes = {f"/pager/{i}": (i, name) for i, name in enumerate(names, 1)}

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def send_error(self, code, message=None, explain=None):
        # Any unexpected path, Host, method, or malformed request is visible
        # in the exact ledger, without logging its input.
        with (folder / "ledger").open("a") as ledger:
            ledger.write("rejected-request\n")
        super().send_error(code, message, explain)

    def do_GET(self):
        route = routes.get(self.path)
        if route is None:
            self.send_error(409)
            return
        number, name = route
        host = "127.0.0.1" if number % 2 else "localhost"
        if self.headers.get("Host") != f"{host}:{self.server.server_port}":
            self.send_error(409)
            return
        title = f"Trail {name}" if name != "Current" else "Pager Current"
        body = (
            '<!doctype html><title>Pager Loading</title>'
            '<link rel="icon" type="image/png" href="data:image/png;base64,'
            'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGMQX1MJAAIaAT1uGF9hAAAAAElFTkSuQmCC">'
            '<style>html{background:#17ac79}</style>'
            '<script>addEventListener("load",()=>requestAnimationFrame('
            f'()=>document.title="{title}"));</script>'
        ).encode("ascii")
        with (folder / "ledger").open("a") as ledger:
            ledger.write(f"{number}:{host}\n")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as http:
    (folder / "port").write_text(str(http.server_port))
    http.serve_forever()
PY
fixture_pid=$!
for _ in {1..40}; do
  [[ -s "$scratch/port" ]] && break
  kill -0 "$fixture_pid"
  sleep 0.15
done
port="$(cat "$scratch/port")"
[[ "$port" =~ ^[0-9]{1,5}$ ]] && (( port >= 1024 && port <= 65535 ))

phase='native-start'
verify_manager || fail 'Lost the owned Openbox manager before launching the browser.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$1" "$runtime"   >"$scratch/browser.log" 2>&1
env -u LD_LIBRARY_PATH -u LD_PRELOAD SYMUL_CHROME_THEME=light   setsid -- "$preview" "$1" "$runtime" >>"$scratch/browser.log" 2>&1 &
browser_pid=$!
# Attest the new group before looking for a window so early CEF failures
# still clean up the exact launched group, not any unrelated process.
for _ in {1..30}; do
  if read -r browser_session launched_group <<<"$(ps -o sid=,pgid= -p "$browser_pid")" &&
    [[ "$browser_session" == "$browser_pid" && "$launched_group" == "$browser_pid" ]]; then
    browser_group="$launched_group"
    break
  fi
  kill -0 "$browser_pid" || fail 'The browser exited before its process group was ready.'
  sleep 0.10
done
[[ -n "$browser_group" ]] || fail 'The browser is not the fixture-owned process-group leader.'
window=''
for _ in {1..100}; do
  mapfile -t owners < <(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Start$' 2>/dev/null || true)
  if (( ${#owners[@]} == 1 )); then window="${owners[0]}"; break; fi
  if (( ${#owners[@]} > 1 )); then exit 1; fi
  kill -0 "$browser_pid"
  sleep 0.15
done
[[ "$window" =~ ^[1-9][0-9]*$ && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
verify_manager || fail 'Lost the owned Openbox manager before activating the window.'
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 320 590
width_now() { xdotool getwindowgeometry --shell "$window" | awk -F= '$1=="WIDTH"{print $2}'; }
for _ in {1..40}; do
  [[ "$(width_now)" == 320 ]] && break
  sleep 0.15
done
[[ "$(width_now)" == 320 ]]
owned_focus() {
  [[ "$(xdotool getwindowpid "$window")" == "$browser_pid" &&
     "$(xdotool getactivewindow)" == "$window" && "$(xdotool getwindowfocus)" == "$window" ]]
}
wait_title() {
  local title="$1"
  for _ in {1..70}; do
    owned_focus || return 1
    [[ "$(xdotool getwindowname "$window")" == "Symul | $title" ]] && return 0
    sleep 0.15
  done
  echo "Owned synthetic browser did not reach $title." >&2
  return 1
}
keys() { owned_focus && timeout 5 xdotool key --clearmodifiers "$@"; }
phase='eight-loopback-visits'
names=(Alpha Bravo Charlie Delta Echo Foxtrot Golf Current)
for i in {1..8}; do
  name="${names[i-1]}"
  if (( i % 2 )); then host=127.0.0.1; else host=localhost; fi
  keys ctrl+l
  timeout 5 xdotool type --clearmodifiers "http://$host:$port/pager/$i"
  keys Return
  if [[ "$name" == Current ]]; then wait_title 'Pager Current'; else wait_title "Trail $name"; fi
  printf '%d:%s\n' "$i" "$host" >>"$scratch/expected"
done
cmp -s "$scratch/expected" "$scratch/ledger"

phase='native-history-menu'
verify_manager || fail 'Lost the owned Openbox manager before opening History.'
metrics() { python3 "$here/linux-chrome-colors.py" "$window" menu-metrics; }
closed=''
baseline=''
for _ in {1..40}; do
  if metric="$(metrics 2>/dev/null)"; then
    if [[ "$metric" == "$baseline" ]]; then
      read -r closed light dark <<<"$metric"
      break
    fi
    baseline="$metric"
  else
    baseline=''
  fi
  sleep 0.15
done
[[ "$closed" =~ ^[0-9]+$ ]]
keys alt+f
menu_edge=''
for _ in {1..50}; do
  owned_focus
  if read -r edge light dark <<<"$(metrics 2>/dev/null)"; then
    if (( edge >= closed + 54 && light >= 60 )); then menu_edge="$edge"; break; fi
  fi
  sleep 0.15
done
[[ -n "$menu_edge" ]]
# Same measured History menu target as the existing stock 320px fixture.
owned_focus
timeout 5 xdotool mousemove --window "$window" 175 "$((menu_edge - 18))" click 1
xdotool mousemove --window "$window" 20 410

view() {
  local phase="$1" width="${2:-320}" order_caption="${3:-}"
  # The existing read-only X11 helper only samples this owned XID and the
  # mutually verified green page edges. Reuse its exact normalization, add
  # fixture-specific expected rows and crop the status before Prev/Next.
  python3 - "$here/linux-history-text.py" "$here/linux-omnibox-surface-fixture.py" \
    "$window" "$phase" "$width" "$order_caption" "$closed" <<'PY'
import importlib.util
import os
import re
import runpy
import subprocess
import sys

path, native, xid, phase, width, order_caption, closed = sys.argv[1:]
xid, width, closed = int(xid), int(width), int(closed)
assert width in (320, 425, 456)
spec = importlib.util.spec_from_file_location("fixture_pixels", path)
sample = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sample)
sample.CLIENT_WIDTH = width
sample.RIGHT = width-8
expected = {
    "unfiltered": ("127001 trail golf", "localhost trail foxtrot", "127001 trail echo", "7 earlier pages 1 3"),
    "first": ("127001 trail golf", "localhost trail foxtrot", "127001 trail echo", "7 matches 1 3"),
    "second": ("localhost trail delta", "127001 trail charlie", "localhost trail bravo", "7 matches 2 3"),
    "third": ("127001 trail alpha", "7 matches 3 3"),
    "bravo": ("localhost trail bravo", "1 match"),
    "oldest-first": ("127001 trail alpha", "localhost trail bravo", "127001 trail charlie",
                     "7 earlier pages 1 3"),
    "oldest-next": ("localhost trail delta", "127001 trail echo", "localhost trail foxtrot",
                    "7 earlier pages 2 3"),
    "oldest-last": ("127001 trail golf", "7 earlier pages 3 3"),
}[phase]
edge = sample.sample_fixture(xid, None, 0)
rows = sample.sample_fixture(xid, edge, len(expected))
env = dict(os.environ, OMP_THREAD_LIMIT="1")
for i, (rgb, phrase) in enumerate(zip(rows, expected, strict=True)):
    if i == len(rows)-1:
        # Status begins near x8; both fixed 54px pager controls follow x196.
        rgb = [row[:176] + [row[175]] * (len(row) - 176) for row in rgb]
    observed = sample.optical_line(rgb, env)
    if observed != phrase:
        raise SystemExit(f"Owned pager phase {phase}, width {width}, slot {i+1}: "
                         f"expected {phrase!r}, observed {observed[:80]!r}.")
if order_caption:
    assert width == 456 and len(expected) == 4
    frame = runpy.run_path(native)["NativeFrame"]()
    try:
        assert frame.bounds(xid) == (456, 590, 24)
        # The stock editor determines filter-row height and stretches
        # the button. Bound the entire row between the fixed 24px header
        # plus 2px gap and the gap above the four already witnessed rows.
        # Do not sample only the bottom 24px of this stock editor.
        x, y = width-108, closed+26
        bottom = edge-26*len(expected)
        height = bottom-y
        assert 85 <= closed <= 88 and 24 <= height <= 44, (closed, edge, y, bottom)
        raw = frame.capture(xid, width, x, y, 100, height)
        grays = [[(77*(p >> 16) + 150*((p >> 8)&255) + 29*(p&255)) >> 8
                  for p in row] for row in raw]
        # Exclude CEF's saturated blue focus paint. The complete dark
        # caption must lie strictly inside its own slot before OCR.
        ink = [(col, row) for row, span in enumerate(raw) for col, p in enumerate(span)
               if max(p >> 16, (p >> 8)&255, p&255) < 160]
        assert len(ink) >= 12, ("missing dark order caption", x, y, height)
        left, top = min(a for a, _ in ink), min(b for _, b in ink)
        right, last = max(a for a, _ in ink), max(b for _, b in ink)
        assert 1 < left < right < 98 and 1 < top < last < height-2, (
            "order caption clipped", x, y, height, (left, top, right, last))
        scale, pad = 4, 16
        span = (right-left+1)*scale+2*pad
        border = b"\xff"*pad
        raster = [b"\xff"*span]*pad
        for row in grays[top:last+1]:
            values = b"".join(bytes([p])*scale for p in row[left:right+1])
            raster.extend([border + values + border]*scale)
        raster.extend([b"\xff"*span]*pad)
        pgm = f"P5\n{span} {len(raster)}\n255\n".encode("ascii") + b"".join(raster)
        out = subprocess.run(
            ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7", "--dpi", "300"],
            input=pgm, capture_output=True, check=True, timeout=2, env=env,
        )
        observed = " ".join(re.findall(r"[a-z0-9]+", out.stdout.decode("utf-8").casefold()))
        if observed != order_caption:
            raise SystemExit(f"Owned complete order slot ({x},{y}) 100x{height}, "
                             f"ink=({left},{top},{right},{last}), edge={edge}, "
                             f"expected {order_caption!r}, observed {observed[:80]!r}.")
        print(x+(left+right)//2, y+(top+last)//2)
    finally:
        frame.close()
PY
}
wait_view() {
  local expected_view="$1"
  phase="history-$expected_view"
  for _ in {1..24}; do
    owned_focus && [[ "$(xdotool getwindowname "$window")" == 'Symul | Pager Current' ]] ||
      return 1
    if order_point=$(view "$@" 2>"$scratch/probe.log"); then return 0; fi
    sleep 0.15
  done
  cat "$scratch/probe.log" >&2
  return 1
}
wait_view unfiltered
timeout 5 xdotool type --clearmodifiers 'Trail'
wait_view first
keys Next
wait_view second
# The field still holds Trail. Left and selecting/replacing the terminal l
# preserve page two and prove that ordinary caret editing was not swallowed.
keys Left
wait_view second
keys shift+Right
wait_view second
owned_focus
timeout 5 xdotool type --clearmodifiers 'l'
wait_view second
keys shift+Next
wait_view second
keys Next
wait_view third
keys Next
wait_view third
keys Prior
wait_view second
keys Prior
wait_view first
keys Prior
wait_view first
# A real edit starts over even if the matcher still finds the same seven
# results. A space must append to Trail, with the editor still focused.
keys Next
wait_view second
keys End
wait_view second
owned_focus
timeout 5 xdotool type --clearmodifiers ' '
wait_view first
owned_focus
timeout 5 xdotool type --clearmodifiers 'Bravo'
wait_view bravo
wait_title 'Pager Current'

# Preserve all compact assertions above. The same real filter retains focus
# across widening; this is the only Tab before the positive button outcome.
keys ctrl+a BackSpace
wait_view unfiltered
xdotool windowsize "$window" 456 590
wait_view unfiltered 456 'oldest first'
cmp -s "$scratch/expected" "$scratch/ledger"
keys Tab space
wait_view oldest-first 456 'newest first'
cmp -s "$scratch/expected" "$scratch/ledger"
keys shift+Tab Next
wait_view oldest-next 456
keys Next
wait_view oldest-last 456
keys Next
wait_view oldest-last 456
keys Prior Prior
wait_view oldest-first 456 'newest first'
[[ "$order_point" =~ ^[0-9]+\ [0-9]+$ ]]
read -r ox oy <<<"$order_point"
owned_focus && timeout 5 xdotool mousemove --window "$window" "$ox" "$oy" &&
  owned_focus && timeout 5 xdotool click 1
wait_view unfiltered 456 'oldest first'
# The pointer left the native toggle focused. Activate again, then shrink
# below the exact 426px fit while its focus is still live.
keys space
wait_view oldest-first 456 'newest first'
xdotool windowsize "$window" 425 590
wait_view unfiltered 425
owned_focus
timeout 5 xdotool type --clearmodifiers 'Bravo'
wait_view bravo 425
cmp -s "$scratch/expected" "$scratch/ledger"
xdotool windowsize "$window" 320 590
wait_view bravo
keys Escape
closed_again=''
for _ in {1..40}; do
  if read -r edge light dark <<<"$(metrics 2>/dev/null)" && (( edge <= closed + 7 )); then
    closed_again="$edge"
    break
  fi
  sleep 0.15
done
[[ -n "$closed_again" ]]
wait_title 'Pager Current'
cmp -s "$scratch/expected" "$scratch/ledger"
phase='normal-close'
verify_manager || fail 'Lost the owned Openbox manager before normal shutdown.'
keys alt+F4
for _ in {1..80}; do
  kill -0 "$browser_pid" 2>/dev/null || break
  sleep 0.15
done
! kill -0 "$browser_pid" 2>/dev/null
wait "$browser_pid"
browser_pid=''
for _ in {1..30}; do
  kill -0 -- "-$browser_group" 2>/dev/null || break
  sleep 0.10
done
if kill -0 -- "-$browser_group" 2>/dev/null; then fail 'The isolated browser group did not drain.'; fi
browser_group=''
cmp -s "$scratch/expected" "$scratch/ledger"
echo 'Physical History paging at 320px and exact 456px newest/oldest toggle, compact retirement, editor focus and eight unchanged requests.'
