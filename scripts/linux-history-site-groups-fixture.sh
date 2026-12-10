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
scratch="$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-history-sites.XXXXXX")"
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
    printf 'Owned History sites fixture stopped: stage=%s\n' "$phase" >&2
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
from threading import Thread
import sys

folder = Path(sys.argv[1])
names = ("Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot", "Golf", "Current", "Hotel", "India")
routes = {f"/pager/{i}": (i, name) for i, name in enumerate(names, 1)}
extra_hosts = {9: "127.0.0.2", 10: "127.0.0.3"}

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
        host = extra_hosts.get(number, "127.0.0.1" if number % 2 else "localhost")
        bind_host = "127.0.0.1" if host == "localhost" else host
        if (self.server.server_address[0] != bind_host
                or self.headers.get("Host") != f"{host}:{self.server.server_port}"):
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
        )
        if name == "Current":
            body += ('<script>addEventListener("keydown", e => {'
                     'if (e.isTrusted && e.key === "j" && !e.altKey && !e.ctrlKey && !e.metaKey)'
                     'document.title = "Pager Page Focus";'
                     '});</script>')
        body = body.encode("ascii")
        with (folder / "ledger").open("a") as ledger:
            ledger.write(f"{number}:{host}\n")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as http, \
     ThreadingHTTPServer(("127.0.0.2", http.server_port), Fixture) as first, \
     ThreadingHTTPServer(("127.0.0.3", http.server_port), Fixture) as second:
    for listener in (first, second):
        Thread(target=listener.serve_forever, daemon=True).start()
    pending = folder / ".port-stage"
    pending.write_text(str(http.server_port), encoding="ascii")
    pending.replace(folder / "port")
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
phase='ten-loopback-visits'
names=(Alpha Bravo Charlie Delta Echo Foxtrot Golf Current Hotel India)
# Visit the two explicitly bound extra loopback sites first. The original
# pair retains its record counts and order, but the group list has two pages.
for i in 9 10 {1..8}; do
  name="${names[i-1]}"
  case "$i" in
    9) host=127.0.0.2 ;;
    10) host=127.0.0.3 ;;
    *) if (( i % 2 )); then host=127.0.0.1; else host=localhost; fi ;;
  esac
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
history_origin="$(timeout 3 python3 "$here/linux-history-text.py" "$window" edge)"
[[ "$history_origin" =~ ^[0-9]+$ ]] && (( history_origin >= 40 && history_origin <= 126 )) ||
  fail 'The measured closed viewport did not bound the History header.'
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
  local phase="$1"
  # The existing read-only X11 helper only samples this owned XID and the
  # mutually verified green page edges. Reuse its exact normalization, add
  # fixture-specific expected rows and crop the status before Prev/Next.
  python3 - "$here/linux-history-text.py" "$window" "$phase" "$history_origin" <<'PY'
import importlib.util
import os
import re
import sys

def exact_row(observed, wanted):
    # The OCR helper removes punctuation, so a dotted loopback prefix can
    # arrive as four octets or a joined token. Accept only those boundaries
    # for the specific expected host; all text after the host stays exact.
    host, separator, _ = wanted.partition(" ")
    if separator and re.fullmatch(r"12700[1-4]", host):
        observed = re.sub(rf"^127 *0 *0 *{host[-1]}(?= )", host, observed, count=1)
    return observed == wanted

path, xid, phase, header_top = sys.argv[1:]
spec = importlib.util.spec_from_file_location("fixture_pixels", path)
sample = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sample)
expected = {
    "order": ("127001 trail golf", "localhost trail foxtrot", "127001 trail echo", "9 earlier pages 1 3"),
    "groups": ("127001 4 pages", "localhost 3 pages", "127003 1 page", "sites found 4 1 2"),
    "groups-second": ("127002 1 page", "sites found 4 2 2"),
    "earliest-site": ("trail hotel", "1 earlier page"),
    "earliest-site-filter": ("trail hotel", "1 match"),
    "local": ("trail foxtrot", "trail delta", "trail bravo", "3 earlier pages"),
    "bravo": ("trail bravo", "1 match"),
    "numeric": ("trail golf", "trail echo", "trail charlie", "4 earlier pages 1 2"),
    "numeric-last": ("trail alpha", "4 earlier pages 2 2"),
}[phase]
edge = sample.sample_fixture(int(xid), None, 0)
rows = sample.sample_fixture(int(xid), edge, len(expected))
env = dict(os.environ, OMP_THREAD_LIMIT="1")
# Before the panel opened, the synthetic page edge marked the header's
# top. Crop off the All sites/Done controls to read only the owned label.
header = sample.sample_fixture(int(xid), int(header_top) + sample.CONTROL_HEIGHT, 1)[0]
header = [row[:136] + [row[135]] * (len(row) - 136) for row in header]
expected_header = {
    "local": "localhost", "bravo": "localhost",
    "numeric": "127001",
    "numeric-last": "127001",
    "earliest-site": "127002", "earliest-site-filter": "127002",
}.get(phase, "thistabshistory")
observed_header = sample.optical_line(header, env).replace(" ", "")
if observed_header != expected_header:
    raise SystemExit(
        f"Owned History {phase} heading: expected {expected_header!r}, "
        f"observed {observed_header[:100]!r}."
    )
for i, (rgb, phrase) in enumerate(zip(rows, expected, strict=True)):
    if i == len(rows)-1:
        # Status begins near x8; both fixed 54px pager controls follow x196.
        rgb = [row[:176] + [row[175]] * (len(row) - 176) for row in rgb]
    observed = sample.optical_line(rgb, env)
    if not exact_row(observed, phrase):
        raise SystemExit(
            f"Owned History sites {phase}, edge {edge}, slot {i+1}: "
            f"expected {phrase!r}, observed {observed[:100]!r}."
        )
print(edge)
PY
}
wait_view() {
  local expected_view="$1" previous='' sample=''
  phase="history-$expected_view"
  for _ in {1..32}; do
    owned_focus
    if sample="$(view "$expected_view" 2>"$scratch/probe.log")" && [[ "$sample" =~ ^[0-9]+$ ]]; then
      if [[ "$previous" == "$sample" ]]; then
        history_edge="$sample"
        return 0
      fi
      previous="$sample"
    else
      previous=''
    fi
    sleep 0.15
  done
  cat "$scratch/probe.log" >&2
  return 1
}
click_owned() {
  owned_focus && timeout 5 xdotool mousemove --window "$window" "$1" "$2" &&
    owned_focus && timeout 5 xdotool click 1
}
# PANEL has 8px insets; flexible heading, 78px mode, 58px Done, two
# 6px gaps. Existing exact page edge and fixed 24px rows bound clicks.
wait_view order
(( history_edge > history_origin + 120 )) || fail 'The full chronological History panel did not paint.'
click_mode() {
  click_owned 209 "$((history_origin + 16))"
}
click_mode
wait_view groups
# The legend is the last row, followed by panel inset. Read the actual
# second painted group with exact OCR before targeting its bounded row.
click_owned 90 "$((history_edge - 68))"
wait_view local
cmp -s "$scratch/expected" "$scratch/ledger"
# The focused All sites button is followed by Done, then the same filter.
keys Tab Tab
timeout 5 xdotool type --clearmodifiers 'Bravo'
wait_view bravo
keys ctrl+a BackSpace
wait_view local
click_mode
wait_view groups
# Native forward traversal is mode -> Done -> filter -> first group.
keys Tab Tab Tab space
wait_view numeric
keys Tab Tab Next
wait_view numeric-last
keys Prior
wait_view numeric
click_mode
wait_view groups
# Page Down on the exact filter keeps it focused. Open the sole visible
# site group with a pointer; All sites must return to that exact page.
keys Tab Tab Next
wait_view groups-second
click_owned 90 "$((history_edge - 42))"
wait_view earliest-site
click_mode
wait_view groups-second
# The mode button is focused; reach the same group via native Tab + Space.
keys Tab Tab Tab space
wait_view earliest-site
keys Tab Tab
timeout 5 xdotool type --clearmodifiers 'Hotel'
wait_view earliest-site-filter
keys ctrl+a BackSpace
wait_view earliest-site
# Even after restoring the same final query, a real edit resets the group
# cursor. Neither the list action nor the edits may fetch a page.
click_mode
wait_view groups
click_mode
wait_view order
wait_title 'Pager Current'
cmp -s "$scratch/expected" "$scratch/ledger"
# Escape restores the existing Menu trigger, not a fake web focus receipt.
keys Escape
# Prove the real focus with Space and open History again: default is
# chronological even after the earlier group drilldown and filter.
keys space
menu_edge=''
for _ in {1..50}; do
  owned_focus
  if read -r edge light dark <<<"$(metrics 2>/dev/null)"; then
    if (( edge >= closed + 54 && light >= 60 )); then menu_edge="$edge"; break; fi
  fi
  sleep 0.15
done
[[ -n "$menu_edge" ]] || fail 'Escape did not restore the native Menu trigger.'
click_owned 175 "$((menu_edge - 18))"
xdotool mousemove --window "$window" 20 410
wait_view order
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
# An ordinary physical click on the retained page, then a trusted key.
click_owned 224 "$((closed + 164))"
keys j
wait_title 'Pager Page Focus'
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
echo 'History By site at 320px: exact ordered groups/counts, pointer and keyboard drilldown, existing filter/pager, chronological reset and restored page input without a request.'
echo 'All sites restored the second group page after drilldown, and a real filter edit reset it even after the original query was restored.'
