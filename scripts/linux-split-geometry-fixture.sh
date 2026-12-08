#!/usr/bin/env bash
# Isolated test binary with fixed synthetic views; no product split mode.
set -euo pipefail
[[ $# == 2 || ( $# == 3 && -n "$3" ) ]]
[[ -x "$1" && "$2" == /*/libcef.so && -f "$2" && -n "$DISPLAY" ]]
native_mode=''
case "${3:-}" in
  ''|pointer) ;;
  native-leading-first) native_mode=leading-first ;;
  native-trailing-first) native_mode=trailing-first ;;
  *) exit 2 ;;
esac
if [[ -n "$native_mode" ]]; then
  [[ $EUID != 0 && -r "${XAUTHORITY:-}" ]]
  for tool in python3 openbox Xvfb xdotool timeout; do command -v "$tool" >/dev/null; done
# Attest the exact private Xvfb before starting an X11 client or injecting input.
refuse_display() { printf 'Native split geometry requires its own authenticated, non-listening Xvfb.\n' >&2; exit 1; }
env -u LD_PRELOAD -u LD_LIBRARY_PATH python3 - "$(type -P Xvfb)" <<'DISPLAY_CHECK' || refuse_display
import os
from pathlib import Path
import re
import sys


def proc(pid):
    return Path("/proc") / str(pid)


def cmdline(pid):
    root = proc(pid)
    if root.stat().st_uid != os.geteuid():
        return []
    return root.joinpath("cmdline").read_bytes().rstrip(b"\0").split(b"\0")


def parent(pid):
    # comm is parenthesized and may itself contain spaces or parentheses.
    return int(proc(pid).joinpath("stat").read_text().rsplit(")", 1)[1].split()[1])


def private_xvfb():
    display = os.environ.get("DISPLAY", "")
    if not re.fullmatch(r":[0-9]{1,6}(?:\.0)?", display):
        return False
    auth = Path(os.environ["XAUTHORITY"]).resolve(strict=True)
    if auth.stat().st_uid != os.geteuid() or not auth.is_file():
        return False
    auth_private = (auth.stat().st_mode & 0o077) == 0
    auth_parent = auth.parent.stat()
    if not auth_private and (auth_parent.st_uid != os.geteuid() or auth_parent.st_mode & 0o077):
        return False
    server = Path(sys.argv[1]).resolve(strict=True)
    server_display = display.split(".")[0].encode("ascii")
    pid = os.getppid()
    for _ in range(5):
        if pid <= 1:
            return False
        argv = cmdline(pid)
        if not argv:
            return False
        if any(Path(os.fsdecode(v)).name == "xvfb-run" for v in argv[:2]):
            matches = []
            for child in (proc(pid) / "task" / str(pid) / "children").read_text().split():
                try:
                    child_pid = int(child)
                    args = cmdline(child_pid)
                    if not args or Path(os.fsdecode(args[0])).name != "Xvfb":
                        continue
                    if (len(args) < 2 or args[1] != server_display or b"-listen" in args
                            or b"-ac" in args or parent(child_pid) != pid
                            or (proc(child_pid) / "exe").resolve(strict=True) != server):
                        continue
                    if not any(a == b"-nolisten" and b == b"tcp" for a, b in zip(args, args[1:])):
                        continue
                    paths = [Path(os.fsdecode(b)).resolve(strict=True)
                             for a, b in zip(args, args[1:]) if a == b"-auth"]
                    if paths == [auth]:
                        matches.append(child_pid)
                except (FileNotFoundError, ProcessLookupError):
                    continue
            return len(matches) == 1
        pid = parent(pid)
    return False


try:
    verified = os.geteuid() != 0 and private_xvfb()
except (OSError, ValueError, IndexError, KeyError):
    verified = False
if not verified:
    raise SystemExit(1)
DISPLAY_CHECK
fi
scratch="$(mktemp -d)"
browser_pid=''
fixture_pid=''
wm_pid=''
cleanup() {
  local result=$?
  trap - EXIT
  for pid in "$browser_pid" "$fixture_pid" "$wm_pid"; do
    if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
  done
  if (( result != 0 )); then
    [[ ! -f "$scratch/browser.log" ]] || tail -n 50 "$scratch/browser.log" >&2
    [[ ! -f "$scratch/fixture.log" ]] || tail -n 25 "$scratch/fixture.log" >&2
  fi
  rm -rf -- "$scratch"
  exit "$result"
}
trap cleanup EXIT
export TMPDIR="$scratch"
if [[ -n "$native_mode" ]]; then
  wm_probe="$(dirname "$0")/linux-offline-x11-ready.py"
  env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 3s 300s python3 \
    "$wm_probe" start "$scratch/openbox.pid" "$(type -P openbox)" >"$scratch/window-manager.log" 2>&1 &
  wm_pid=$!
  native_wm_ready() {
    local pid
    [[ -s "$scratch/openbox.pid" ]] && read -r pid <"$scratch/openbox.pid" &&
      [[ "$pid" =~ ^[1-9][0-9]*$ ]] &&
      timeout -k 1s 3s python3 "$wm_probe" verify "$pid" >/dev/null 2>&1
  }
  for _ in {1..100}; do native_wm_ready && break; sleep 0.15; done
  native_wm_ready
else
  openbox --sm-disable >"$scratch/window-manager.log" 2>&1 &
  wm_pid=$!
fi
python3 -u - "$scratch/fixture.port" "$native_mode" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

NATIVE = bool(sys.argv[2])
ICON = '<link rel="icon" href="data:,">' if NATIVE else ''

PAGES = {
    "/symul-split-fixture-a": ("Split Geometry A", "#1d7358"),
    "/symul-split-fixture-b": ("Split Geometry B", "#29689d"),
}

class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        page = PAGES.get(self.path)
        if page is None:
            self.send_error(404)
            return
        title, color = page
        marker, key = ("#f9d65c", "j") if title.endswith(" A") else ("#ef72a7", "k")
        body = (
            '<!doctype html><meta charset=utf-8><title>Fixture loading</title>'
            f'{ICON}<style>html{{background:{color}}}i{{position:fixed;left:22px;top:80px;width:18px;height:18px}}</style>'
            '<i id="marker"></i><script>addEventListener("load",()=>requestAnimationFrame(()=>'
            f'document.title={title!r}));addEventListener("keydown",e=>{{'
            f'if(e.isTrusted&&e.key==={key!r}&&!e.ctrlKey&&!e.shiftKey&&!e.altKey&&!e.metaKey)'
            f'document.getElementById("marker").style.backgroundColor={marker!r};}});</script>'
        ).encode("ascii")
        self.send_response(200)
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
for _ in {1..80}; do
  [[ -s "$scratch/fixture.port" ]] && break
  sleep 0.15
done
port="$(cat "$scratch/fixture.port")"
[[ "$port" =~ ^[0-9]+$ ]]
mode_env=()
case "${3:-}" in
  pointer) mode_env=(SYMUL_TEST_SPLIT_POINTER=1) ;;
  native-*) mode_env=(SYMUL_TEST_SPLIT_NATIVE_GEOMETRY="$native_mode") ;;
  "") ;;
  *) exit 2 ;;
esac
env "${mode_env[@]}" SYMUL_TEST_SPLIT_LOOPBACK_PORT="$port" LD_PRELOAD="$2" "$1" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  if [[ -n "$native_mode" ]]; then
    mapfile -t matches < <(timeout 5 xdotool search --all --onlyvisible --pid "$browser_pid" \
      --name '^Symul \| Start$' 2>/dev/null || true)
    (( ${#matches[@]} <= 1 )) || exit 1
    window="${matches[0]:-}"
  else
    window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Start$' 2>/dev/null | head -n 1 || true)"
  fi
  [[ -n "$window" ]] && break
  sleep 0.20
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"
exact_native_input() {
  [[ -z "$native_mode" ]] || {
    native_wm_ready &&
      kill -0 "$browser_pid" 2>/dev/null &&
      [[ "$(timeout 5 xdotool getwindowpid "$window" 2>/dev/null)" == "$browser_pid" &&
         "$(timeout 5 xdotool getactivewindow 2>/dev/null)" == "$window" &&
         "$(timeout 5 xdotool getwindowfocus -f 2>/dev/null)" == "$window" ]]
  }
}
fixture_title() {
  for _ in {1..80}; do
    [[ "$(xdotool getwindowname "$window")" == "Symul | $1" ]] && return 0
    sleep 0.15
  done
  echo 'A split test fixture page did not reach its paint-ready title.' >&2
  return 1
}
navigate() {
  exact_native_input || return 1
  xdotool key --clearmodifiers ctrl+l ctrl+a || return 1
  exact_native_input || return 1
  xdotool type --clearmodifiers "$1" || return 1
  exact_native_input || return 1
  xdotool key --clearmodifiers Return || return 1
  fixture_title "$2"
}
navigate "http://127.0.0.1:$port/symul-split-fixture-a" 'Split Geometry A'
exact_native_input || exit 1
xdotool key --clearmodifiers ctrl+t || exit 1
fixture_title 'Start'
navigate "http://127.0.0.1:$port/symul-split-fixture-b" 'Split Geometry B'
exact_native_input || exit 1
xdotool key --clearmodifiers ctrl+Tab || exit 1
fixture_title 'Split Geometry A'
count_fixture_requests() {
  for suffix in a b; do
    [[ "$(grep -cF "\"GET /symul-split-fixture-$suffix HTTP/" "$scratch/fixture.log")" == 1 ]] || return 1
  done
  if [[ -n "$native_mode" ]]; then
    [[ "$(grep -cF '\"GET ' "$scratch/fixture.log")" == 2 ]] || return 1
  fi
}
count_fixture_requests
probe="$(dirname "$0")/linux-split-geometry-paint.py"
# Contract: keep the native deck widths, not the old pre-rail client widths.
split_rail=252
split_client_width() {
  case "$1" in
    1000|920) printf '%s\n' "$(($1 + split_rail))" ;;
    489|488|487|320) printf '%s\n' "$1" ;;
    *) return 1 ;;
  esac
}
apply_gate() {
  local width="$1" left="$2" right="$3" client measured="" edge="" sample="" prior="" stable=0
  client="$(split_client_width "$width")" || return 1
  [[ "$(xdotool getactivewindow)" == "$window" ]]
  exact_native_input || return 1
  xdotool windowsize "$window" "$client" 650
  for _ in {1..40}; do
    measured="$(xdotool getwindowgeometry --shell "$window" | awk -F= '$1=="WIDTH"{print $2}')"
    [[ "$measured" == "$client" ]] && break
    sleep 0.15
  done
  [[ "$measured" == "$client" ]] || return 1
  for _ in {1..40}; do
    edge="$(python3 "$probe" "$window" edge 2>"$scratch/paint.log")" && break
    sleep 0.15
  done
  [[ "$edge" =~ ^[0-9]+$ ]] || { cat "$scratch/paint.log" >&2; return 1; }
  # This 30px fixture-only button is directly above the existing deck.
  if [[ -n "$native_mode" ]]; then
    exact_native_input || return 1
    xdotool mousemove --window "$window" "$((client / 2))" "$((edge - 15))" || return 1
    exact_native_input || return 1
    xdotool click 1 || return 1
  else
    xdotool mousemove --window "$window" "$((client / 2))" "$((edge - 15))" click 1
  fi
  for _ in {1..40}; do
    if sample="$(python3 "$probe" "$window" "$width" "$left" "$right" 2>"$scratch/paint.log")"; then
      if [[ "$sample" == "$prior" ]]; then stable=$((stable + 1))
      else stable=1; prior="$sample"; fi
      if (( stable >= 3 )); then break; fi
    else stable=0; fi
    sleep 0.15
  done
  if (( stable < 3 )); then
    cat "$scratch/paint.log" >&2
    printf 'Synthetic split partition failed at %s pixels.\n' "$width" >&2
    return 1
  fi
  count_fixture_requests
  printf 'Verified synthetic native split color partition at %s pixels.\n' "$width"
}
apply_gate 1000 496 496
apply_gate 489 241 240
apply_gate 488 240 240
apply_gate 487 487 0
apply_gate 320 320 0
apply_gate 488 240 240
apply_gate 1000 496 496
edge="$(python3 "$probe" "$window" edge)"
[[ "$edge" =~ ^[0-9]+$ ]]
wide_client="$(split_client_width 1000)"
wait_split_log() {
  for _ in {1..60}; do
    if grep -xFq -- "$1" "$scratch/browser.log"; then return 0; fi
    kill -0 "$browser_pid" 2>/dev/null
    sleep 0.15
  done
  printf 'Expected split phase was not reached: %s\n' "$1" >&2
  return 1
}
marker_probe="$(dirname "$0")/linux-split-focus-marker.py"
wait_markers() {
  local phase="$1"
  for _ in {1..35}; do
    if python3 "$marker_probe" "$window" "$edge" "$phase" 2>"$scratch/focus-marker.log"; then return 0; fi
    sleep 0.15
  done
  cat "$scratch/focus-marker.log" >&2
  return 1
}
if [[ -n "$native_mode" ]]; then
  native_apply() {
    local row mode="${1:-edge}"
    exact_native_input || return 1
    row="$(timeout 5 python3 "$probe" "$window" "$mode")" || return 1
    [[ "$row" =~ ^[0-9]+$ ]] || return 1
    exact_native_input || return 1
    timeout 5 xdotool mousemove --window "$window" "$((wide_client / 2))" "$((row - 15))" || return 1
    exact_native_input || return 1
    timeout 5 xdotool click 1 || return 1
  }
  native_apply
  wait_split_log 'Split native geometry: pair exited without a browser remount.'
  timeout 5 python3 "$probe" "$window" 1000 1000 0 >/dev/null
  count_fixture_requests
  if [[ "$native_mode" == trailing-first ]]; then
    exact_native_input || exit 1
    timeout 5 xdotool key --clearmodifiers ctrl+Tab || exit 1
    fixture_title 'Split Geometry B'
    survivor='Split Geometry A'
  else
    survivor='Split Geometry B'
  fi
  exact_native_input || exit 1
  timeout 5 xdotool key --clearmodifiers ctrl+w || exit 1
  fixture_title "$survivor"
  if [[ "$native_mode" == leading-first ]]; then native_apply edge-blue; else native_apply; fi
  wait_split_log 'Split native geometry: exact original survivor remained mounted.'
  count_fixture_requests
elif [[ "${3:-}" == pointer ]]; then
  wait_markers initial
  xdotool mousemove --window "$window" "$((wide_client / 2))" "$((edge - 15))" click 1
  wait_split_log 'Split pointer: unrelated native peer focus left the toolbar on the left.'
  xdotool key --clearmodifiers ctrl+l
  wait_split_log 'Split pointer: native chrome action fenced while peer focus was unrelated.'
  xdotool mousemove --window "$window" "$((wide_client / 2))" "$((edge - 15))" click 1
  wait_split_log 'Split pointer: left native owner restored for physical click.'
  xdotool mousemove --window "$window" "$((split_rail + 752))" "$((edge + 130))" mousedown 1
  if ! wait_split_log 'Split pointer: down witnessed while toolbar still belongs to the left.'; then
    xdotool mouseup 1
    exit 1
  fi
  xdotool mouseup 1
  wait_split_log 'Split pointer: matched release projected the right native toolbar.'
  xdotool key --clearmodifiers ctrl+l
  wait_split_log 'Split pointer: ordinary address action targeted the right owner.'
  xdotool key --clearmodifiers Escape
  wait_split_log 'Split pointer: native focus returned from address to right.'
  xdotool key --clearmodifiers k
  wait_split_log 'Split pointer: native key reached the confirmed right owner.'
  wait_markers right
  echo 'Dedicated Ubuntu CEF split pointer fixture verified one physical release, toolbar focus and the right-pane key.'
else
  # A new physical Apply begins the fixture-only stale/cancelled/rearm phase.
  xdotool mousemove --window "$window" "$((wide_client / 2))" "$((edge - 15))" click 1
  wait_split_log 'Split focus: cancelled barrier rejected without reveal.'
  wait_split_log 'Split focus: posted legacy focus verified before reveal.'
  python3 "$probe" "$window" 1000 496 496 >/dev/null
  edge="$(python3 "$probe" "$window" edge)"
  wait_markers initial
  xdotool mousemove --window "$window" "$((split_rail + 752))" "$((edge + 130))" click 1
  wait_split_log 'Split focus: right native owner witnessed.'
  xdotool key --clearmodifiers k
  wait_split_log 'Split focus: nonowner native focus blocked.'
  wait_markers right
  xdotool mousemove --window "$window" "$((split_rail + 248))" "$((edge + 130))" click 1
  wait_split_log 'Split focus: left native owner witnessed again.'
  xdotool key --clearmodifiers j
  wait_split_log 'Split focus: ordered native owner key path verified.'
  wait_markers both
  echo 'Dedicated Ubuntu CEF split focus verified physical ownership, stale-barrier rejection and trusted keys in both test panes.'
fi
count_fixture_requests
if [[ -n "$native_mode" ]]; then
  exact_native_input || exit 1
  timeout 5 xdotool key --clearmodifiers alt+F4 || exit 1
else
  timeout 5 xdotool windowactivate --sync "$window" key alt+F4
fi
for _ in {1..80}; do
  if ! kill -0 "$browser_pid" 2>/dev/null; then break; fi
  sleep 0.15
done
if kill -0 "$browser_pid" 2>/dev/null; then
  echo 'Split geometry fixture did not close normally.' >&2
  exit 1
fi
wait "$browser_pid"
browser_pid=''
[[ "$(grep -xcF 'Symul native split geometry verified after normal close.' "$scratch/browser.log")" == 1 ]]
count_fixture_requests
if [[ -n "$native_mode" ]]; then
  printf 'Native split geometry with production-default sizing and close order %s verified.\n' "$native_mode"
else
  echo 'Dedicated Ubuntu CEF split geometry verified widths, no remounts or extra requests, and normal exit.'
fi
