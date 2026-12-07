#!/usr/bin/env bash
# Dedicated manual Home option acceptance on the ordinary product in private Xvfb.
set -euo pipefail
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -f "$2" ]] ||
  fail 'Pass the ordinary Symul executable and pinned libcef.so.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} && "$UID" != 0 ]] ||
  fail 'Use an authenticated private Xvfb display as a non-root user.'
for tool in python3 xdotool timeout openbox; do command -v "$tool" >/dev/null; done
dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-home.XXXXXX")
export TMPDIR="$scratch"
browser='' server='' wm=''
cleanup() {
  local status=$? pid
  trap - EXIT
  for pid in "$browser" "$server" "$wm"; do
    [[ -n "$pid" ]] || continue
    if jobs -pr | grep -Fxq -- "$pid"; then kill "$pid" 2>/dev/null || true; fi
    for _ in {1..25}; do
      if ! jobs -pr | grep -Fxq -- "$pid"; then break; fi
      sleep 0.1
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
    wait "$pid" 2>/dev/null || true
  done
  if (( status )); then
    printf 'Manual Home fixture failed: %s\n' "$phase" >&2
    for log in requests wm.log wm-check.log; do
      [[ ! -f "$scratch/$log" ]] || tail -n 30 "$scratch/$log" >&2
    done
  fi
  rm -rf -- "$scratch"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
phase='isolated openbox/startup'
wait_for() {
  local end=$((SECONDS + $1)); shift
  while (( SECONDS < end )); do
    if "$@"; then return 0; fi
    sleep 0.15
  done
  return 1
}
xdo() { timeout -k 1s 3s xdotool "$@"; }
env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 3s 300s python3 \
  "$dir/linux-offline-x11-ready.py" start "$scratch/wm" "$(type -P openbox)" >"$scratch/wm.log" 2>&1 &
wm=$!
owns_wm() {
  local pid
  [[ -s "$scratch/wm" ]] && kill -0 "$wm" 2>/dev/null || return 1
  pid=$(cat -- "$scratch/wm") || return 1
  [[ "$pid" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 1s 2s python3 \
    "$dir/linux-offline-x11-ready.py" verify "$pid" >"$scratch/wm-check.log" 2>&1
}
wait_for 25 owns_wm
: >"$scratch/requests"
python3 -u - "$scratch" <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

scratch = Path(sys.argv[1])
routes = {
    "/primary": ("primary", "Primary Ready"),
    "/secondary": ("secondary", "Secondary Ready"),
    "/seed": ("seed", "Seed Ready"),
    "/manual?probe=symul_home_marker_q8r7": ("home", "Configured Home Ready"),
}

class Page(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        route = routes.get(self.path)
        with (scratch / "requests").open("a", encoding="ascii") as log:
            print(route[0] if route else "unexpected", file=log)
        if not route:
            self.send_error(404)
            return
        document = f'''<!doctype html><meta charset=utf-8><title>{route[1]}</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html{{background:#1d7358;color:white}}</style><h1>{route[1]}</h1>'''
        if route[0] == "seed":
            document += """<script>
addEventListener("keydown", event => {
  if (event.isTrusted && event.key === "v" && !event.repeat
      && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey) {
    document.title = "Seed Page Focused";
  }
});
</script>"""
        data = document.encode("ascii")
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

with ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
    (scratch / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
server=$!
wait_for 8 test -s "$scratch/port"
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 ))
origin="http://127.0.0.1:$port"
runtime=$(dirname -- "$2")
launch="$dir/run-linux-preview.sh"
bin=$1
home="--home-url=$origin/manual?probe=symul_home_marker_q8r7"
invalid="--home-url=http://user:synthetic_pass_d9k1@127.0.0.1:$port/manual"
phase='malformed Home fails generically before a window or request'
status=0
env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 1s 12s \
  "$launch" "$bin" "$runtime" "$invalid" >"$scratch/rejected.log" 2>&1 || status=$?
[[ "$status" == 1 ]] || fail 'Expected the invalid Home launch to exit with ordinary failure.'
grep -Fq 'Home requires a full HTTP or HTTPS address without credentials.' "$scratch/rejected.log"
[[ ! -s "$scratch/requests" ]]

start_browser() {
  local log=$1
  shift
  env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CHROME_THEME=light \
    "$launch" "$bin" "$runtime" "$@" >"$scratch/$log" 2>&1 &
  browser=$!
}
owned() { [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser" ]]; }
find_title() {
  local -a found
  mapfile -t found < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" 2>/dev/null || true)
  [[ ${#found[@]} == 1 && ${found[0]} =~ ^[1-9][0-9]*$ ]] && owned "${found[0]}" || return 1
  found_window=${found[0]}
}
has_title() { owned "$1" && [[ $(xdo getwindowname "$1" 2>/dev/null) == "Symul | $2" ]]; }
at() { owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]]; }
foreground() { owns_wm && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
key() { at "$1" && xdo key --clearmodifiers "$2"; }
point() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1" && xdo click 1; }
go() {
  foreground "$1" && key "$1" ctrl+l && key "$1" ctrl+a &&
    xdo type --clearmodifiers "$origin/$2" && key "$1" Return
}
deck_geometry() {
  local width="${2:-320}"
  local -a rail=()
  owned "$1" || return 1
  case "$width" in
    320) ;;
    1000) rail=(--concept-rail) ;;
    *) return 1 ;;
  esac
  timeout -k 1s 2s python3 "$dir/linux-deck-paint.py" "$1" "$width" one "${rail[@]}" 2>/dev/null
}
view_top() {
  local result
  result=$(deck_geometry "$1") || return 1
  [[ "$result" =~ ^([0-9]{2,3})\ [0-9]{2,4}$ ]] || return 1
  printf '%s\n' "${BASH_REMATCH[1]}"
}
capture_wide_seed() {
  local result
  result=$(deck_geometry "$1" 1000) || return 1
  [[ "$result" =~ ^([0-9]{2,3})\ ([0-9]{2,4})$ ]] || return 1
  seed_top="${BASH_REMATCH[1]}"
  seed_height="${BASH_REMATCH[2]}"
}
record_closed() { closed_top=$(view_top "$1"); }
menu_painted() {
  open_top=$(view_top "$1") && (( open_top - closed_top >= 98 && open_top - closed_top <= 106 ))
}
new_window() {
  foreground "$1" && xdo windowsize "$1" 320 620 &&
    wait_for 8 record_closed "$1" && key "$1" alt+f && wait_for 8 menu_painted "$1" &&
    point "$1" 64 "$((open_top - 84))"
}
requests_are() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
home_count() { [[ $(grep -c '^home$' "$scratch/requests" || true) == "$1" ]]; }
gone() { ! xdo getwindowgeometry "$1" >/dev/null 2>&1; }
close_window() { foreground "$1" && key "$1" alt+F4 && wait_for 10 gone "$1"; }
reaped() { ! jobs -pr | grep -Fxq -- "$browser"; }
wait_normal_exit() { wait_for 12 reaped && wait "$browser" && browser=''; }
home_click() {
  # Existing 38px compact actions, 6px gaps and 8px native left inset.
  foreground "$1" && xdo windowsize "$1" 320 620 || return 1
  local end=$((SECONDS + 7)) width=''
  while (( SECONDS < end )); do
    width=$(xdo getwindowgeometry --shell "$1" | sed -n 's/^WIDTH=//p')
    [[ "$width" == 320 ]] && break
    sleep 0.15
  done
  [[ "$width" == 320 ]] && wait_for 8 record_closed "$1" || return 1
  local first=$closed_top
  wait_for 8 record_closed "$1" && [[ "$closed_top" == "$first" ]] &&
    point "$1" 159 23
}

phase='Home option only: foreground Start and new tab do not fetch'
start_browser primary.log "$home"
wait_for 25 find_title Start
primary=$found_window
foreground "$primary" && key "$primary" ctrl+t
sleep 0.5
has_title "$primary" Start && [[ ! -s "$scratch/requests" ]]
go "$primary" primary && wait_for 10 has_title "$primary" 'Primary Ready'
requests_are primary

phase='physical New window and its own Home remain offline'
new_window "$primary"
wait_for 12 find_title Start
secondary=$found_window
[[ "$primary" != "$secondary" ]] && has_title "$primary" 'Primary Ready'
requests_are primary
go "$secondary" secondary && wait_for 10 has_title "$secondary" 'Secondary Ready'
home_click "$secondary" && wait_for 12 has_title "$secondary" Start
has_title "$primary" 'Primary Ready' && requests_are $'primary\nsecondary'

phase='manual Home fetches only in the primary and keeps its native history'
home_click "$primary" && wait_for 12 has_title "$primary" 'Configured Home Ready'
has_title "$secondary" Start && requests_are $'primary\nsecondary\nhome'
home_click "$primary"
sleep 0.75
has_title "$primary" 'Configured Home Ready' && home_count 1
point "$primary" 150 280
key "$primary" alt+Left
wait_for 12 has_title "$primary" 'Primary Ready'
home_count 1
close_window "$secondary" && has_title "$primary" 'Primary Ready'
close_window "$primary" && wait_normal_exit

phase='both flags: one seed request initially, manual guarded shortcut later'
: >"$scratch/requests"
start_browser both.log "--start-url=$origin/seed" "$home"
wait_for 25 find_title 'Seed Ready'
primary=$found_window
foreground "$primary"
requests_are seed
phase='both flags: measured wide seed deck and real page focus'
# The wide deck helper proves both painted edges, the 168px rail boundary,
# and full deck paint before we target an interior non-editable point.
xdo windowsize "$primary" 1000 620 &&
  wait_for 8 capture_wide_seed "$primary" &&
  point "$primary" "$((168 + 150))" "$((seed_top + seed_height / 2))" &&
  key "$primary" v && wait_for 8 has_title "$primary" 'Seed Page Focused' ||
  fail 'The owned wide seed page did not receive a real focus key.'
requests_are seed
phase='both flags: guarded Alt+Home from the focused seed page'
key "$primary" alt+Home
wait_for 12 has_title "$primary" 'Configured Home Ready'
requests_are $'seed\nhome'
close_window "$primary" && wait_normal_exit

phase='redaction in the observed launcher/application stdout and stderr'
if grep -Fq -e 'symul_home_marker_q8r7' -e 'synthetic_pass_d9k1' -e "$origin/manual" \
  "$scratch/rejected.log" "$scratch/primary.log" "$scratch/both.log"; then
  fail 'Unexpected raw Home value in the observed product or wrapper output.'
fi
echo 'Manual primary Home, offline secondary Home, independent startup and observed log redaction verified.'
