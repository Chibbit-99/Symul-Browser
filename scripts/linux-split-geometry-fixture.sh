#!/usr/bin/env bash
# Isolated test binary with fixed synthetic views; no product split mode.
set -euo pipefail
[[ ( $# == 2 || ( $# == 3 && ( "$3" == pointer || "$3" == exact-deck || "$3" == exact-deck-boundary ) ) ) && -x "$1" && "$2" == /*/libcef.so && -f "$2" && -n "$DISPLAY" ]]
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
openbox --sm-disable >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!
python3 -u - "$scratch/fixture.port" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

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
            f'<style>html{{background:{color}}}i{{position:fixed;left:22px;top:80px;width:18px;height:18px}}</style>'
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
  exact-deck) mode_env=(SYMUL_TEST_SPLIT_DECK_CONSTRAINTS=1) ;;
  exact-deck-boundary) mode_env=(SYMUL_TEST_SPLIT_DECK_CONSTRAINTS=boundary) ;;
  "") ;;
  *) exit 2 ;;
esac
env "${mode_env[@]}" SYMUL_TEST_SPLIT_LOOPBACK_PORT="$port" LD_PRELOAD="$2" "$1" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
window=''
for _ in {1..100}; do
  window="$(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Start$' 2>/dev/null | head -n 1 || true)"
  [[ -n "$window" ]] && break
  sleep 0.20
done
[[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
timeout 5 xdotool windowactivate --sync "$window"
fixture_title() {
  for _ in {1..80}; do
    [[ "$(xdotool getwindowname "$window")" == "Symul | $1" ]] && return 0
    sleep 0.15
  done
  echo 'A split test fixture page did not reach its paint-ready title.' >&2
  return 1
}
navigate() {
  xdotool key --clearmodifiers ctrl+l ctrl+a
  xdotool type --clearmodifiers "$1"
  xdotool key --clearmodifiers Return
  fixture_title "$2"
}
navigate "http://127.0.0.1:$port/symul-split-fixture-a" 'Split Geometry A'
xdotool key --clearmodifiers ctrl+t
fixture_title 'Start'
navigate "http://127.0.0.1:$port/symul-split-fixture-b" 'Split Geometry B'
xdotool key --clearmodifiers ctrl+Tab
fixture_title 'Split Geometry A'
count_fixture_requests() {
  for suffix in a b; do
    [[ "$(grep -cF "\"GET /symul-split-fixture-$suffix HTTP/" "$scratch/fixture.log")" == 1 ]] || return 1
  done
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
gate_paint() {
  local width="$1" left="$2" right="$3" sample="" prior="" stable=0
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
}
fixture_lane="${3:-}"
gate_index=0
apply_gate() {
  local width="$1" left="$2" right="$3" client measured="" edge="" marker="" paired=false
  gate_index=$((gate_index + 1))
  client="$(split_client_width "$width")" || return 1
  [[ "$(xdotool getactivewindow)" == "$window" ]]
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
  if [[ "${fixture_lane:-}" == exact-deck-boundary ]] && (( gate_index >= 4 && gate_index <= 6 )); then
    if (( right > 0 )); then paired=true; fi
    marker="Split boundary settled before Apply: width=$width paired=$paired early below-gate layouts="
    for _ in {1..40}; do
      if grep -Fq "$marker" "$scratch/browser.log"; then break; fi
      sleep 0.15
    done
    grep -F "$marker" "$scratch/browser.log"
    gate_paint "$width" "$left" "$right"
    count_fixture_requests
    printf 'Exact owner painted %spx before Apply; ledger unchanged.\n' "$width"
  fi
  # This 30px fixture-only button is directly above the existing deck.
  xdotool mousemove --window "$window" "$((client / 2))" "$((edge - 15))" click 1
  gate_paint "$width" "$left" "$right"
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
if [[ "${3:-}" == pointer ]]; then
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
timeout 5 xdotool windowactivate --sync "$window" key alt+F4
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
if [[ "$fixture_lane" == exact-deck || "$fixture_lane" == exact-deck-boundary ]]; then
  grep -Fx 'Split constraint calibration: preferences=[1000, 748] Box rect widths=[622, 8, 370]' "$scratch/browser.log"
  grep -E '^Split constraint experiment: wrong paired layouts=false, both visible below gate=[0-9]+; diagnostic only, no atomic runtime suspension claim\.$' "$scratch/browser.log"
  echo 'Single-writer diagnostic completed; not product split or resize ownership acceptance.'
else
  echo 'Dedicated Ubuntu CEF split geometry verified widths, no remounts or extra requests, and normal exit.'
fi
