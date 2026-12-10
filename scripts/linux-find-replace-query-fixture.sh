#!/usr/bin/env bash
# Physical repeated Find commands on a native Find field in private Xvfb.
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
[[ -r "$wm_helper" && -x "$preview" && -r "$here/linux-chrome-colors.py" && -f "$runtime/resources.pak" && -d "$runtime/locales" ]] ||
  fail 'Required fixture helpers or pinned CEF resources are missing.'
for tool in python3 xdotool timeout openbox setsid ps; do
  command -v "$tool" >/dev/null || fail "Missing fixture dependency: $tool."
done
openbox_bin="$(type -P openbox)"
scratch="$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-find-replace.XXXXXX")"
fixture_pid='' wm_pid='' wm_owner_pid='' browser_pid='' browser_group=''
phase='startup'
held_find_enter=''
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
  if [[ -n "$held_find_enter" ]] && declare -F owned_focus >/dev/null && owned_focus; then
    timeout 2 xdotool keyup Return Shift_L >/dev/null 2>&1 || true
  fi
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
    printf 'Owned Find replacement fixture stopped: stage=%s\n' "$phase" >&2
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
icon = (
    '<link rel="icon" type="image/png" href="data:image/png;base64,'
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGMQX1MJAAIaAT1uGF9hAAAAAElFTkSuQmCC">'
)
def step_page(label, word):
    return (
        '<!doctype html><title>Find Step ' + label + '</title>' + icon +
        '<style>html{background:#17ac79}'
        'body{margin:0;font:32px/56px sans-serif;color:#101010}'
        'p{box-sizing:border-box;height:56px;margin:0;padding-left:24px}'
        'input{margin:10px 0 0 24px;padding:5px;font-size:20px}</style>' +
        ('<p>' + word + '</p>') * 3 + '<p>control</p>' +
        '<input aria-label="Fixture draft" autocomplete=off>' +
        '<script>const editor = document.querySelector("input"); let bodyPress = 0;'
        'let heldTitle = null;'
        'document.addEventListener("keydown", e => {'
        'if (e.isTrusted && e.target === document.body && e.key === "j")'
        'document.title = "Find Step ' + label + ' Body " + ++bodyPress;'
        'if (e.isTrusted && e.target === document.body && e.key === "Enter" && e.repeat && !heldTitle) {'
        'heldTitle = document.title; document.title = heldTitle + " Enter Repeat";'
        '}});'
        'document.addEventListener("keyup", e => {'
        'if (e.isTrusted && e.key === "Enter" && heldTitle) {'
        'document.title = heldTitle; heldTitle = null;'
        '}});'
        'editor.addEventListener("input", e => {'
        'if (e.isTrusted && editor.value === "qr")'
        'document.title = "Find Step ' + label + ' Draft";'
        '});</script>'
    )

routes = {
    "/step-primary": ("step-primary", step_page("Primary", "amber")),
    "/step-other": ("step-other", step_page("Other", "cedar")),
    "/other": ("other", '<title>Separate Find Fixture</title>' + icon),
    "/query": (
        "query",
        '<!doctype html><title>Find Replace Ready</title>' + icon +
        '<style>html{background:#17ac79}'
        'body{margin:0;font:32px/56px sans-serif;color:#101010}'
        'p{box-sizing:border-box;height:56px;margin:0;padding-left:24px}</style>'
        '<p>alpha</p><p>bravo</p><p>alpha</p><p>control</p>'
        '<script>addEventListener("keydown", e => {'
        'if (e.isTrusted && e.key === "j" && !e.altKey && !e.ctrlKey && !e.metaKey)'
        'document.title = "Find Replace Page Focus";'
        '});</script>'
    ),
    "/query-case": (
        "query-case",
        '<!doctype html><title>Find Case Replace Ready</title>' + icon +
        '<style>html{background:#17ac79}'
        'body{margin:0;font:32px/56px sans-serif;color:#101010}'
        'p{box-sizing:border-box;height:56px;margin:0;padding-left:24px}</style>'
        '<p>alpha</p><p>ALPHA</p><p>bravo</p><p>BRAVO</p>'
        '<script>addEventListener("keydown", e => {'
        'if (e.isTrusted && e.target === document.body && e.key === "j" && '
        '!e.altKey && !e.ctrlKey && !e.metaKey)'
        'document.title = "Find Case Replace Page Focus";'
        '});</script>'
    ),
}

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def send_error(self, code, message=None, explain=None):
        with (folder / "ledger").open("a") as ledger:
            ledger.write("rejected-request\n")
        super().send_error(code, message, explain)

    def do_GET(self):
        route = routes.get(self.path)
        if route is None or self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}":
            self.send_error(409)
            return
        label, document = route
        body = document.encode("ascii")
        with (folder / "ledger").open("a") as ledger:
            ledger.write(f"{label}\n")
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
phase='two-independent-tabs'
navigate() {
  local route="$1" title="$2"
  keys ctrl+l
  timeout 5 xdotool type --clearmodifiers "http://127.0.0.1:$port/$route"
  keys Return
  wait_title "$title"
}
navigate other 'Separate Find Fixture'
keys ctrl+t
wait_title Start
navigate query 'Find Replace Ready'
printf 'other\nquery\n' >"$scratch/expected"
cmp -s "$scratch/expected" "$scratch/ledger" || fail 'Initial exact two-tab ledger differs.'
verify_manager || fail 'Lost the owned Openbox manager before exercising Find.'
# Same physically addressed inert page region as the stock Find fixture.
owned_focus
timeout 5 xdotool mousemove --window "$window" 250 340 click 1

sample_find() {
  local sample
  sample="$(timeout 3 python3 "$here/linux-chrome-colors.py" "$window" find-case-metrics 2>"$scratch/probe.log")" ||
    return 1
  read -r top mask chrome <<<"$sample"
  [[ "$top" =~ ^[0-9]+$ && "$mask" =~ ^[0-9]+$ && "$chrome" =~ ^[0-9a-f]{12}$ ]]
}
origin=''
for _ in {1..45}; do
  owned_focus
  if sample_find && (( mask == 0 )); then origin="$top"; break; fi
  sleep 0.15
done
[[ -n "$origin" ]] || fail 'The owned unhighlighted page did not settle.'

wait_mask() {
  local want="$1" kind="$2" comparable="${3:-}" stable=0 previous='' current=''
  for _ in {1..60}; do
    owned_focus
    if sample_find && (( mask == want )) &&
      { { [[ "$kind" == open ]] && (( top >= origin + 18 )); } ||
        { [[ "$kind" == closed ]] && (( top == origin )); }; } &&
      { [[ -z "$comparable" ]] || [[ "$comparable" == "$chrome" ]]; }; then
      current="$top:$chrome"
      if [[ "$current" == "$previous" ]]; then stable=$((stable + 1))
      else stable=1; previous="$current"; fi
      (( stable >= 4 )) && return 0
    else
      stable=0
    fi
    sleep 0.15
  done
  fail "The synthetic Find paint did not reach mask $want ($kind)."
}

phase='physical-first-find'
keys ctrl+f
wait_mask 0 open
timeout 5 xdotool type --clearmodifiers 'alpha'
wait_mask 5 open
alpha_chrome="$chrome"
phase='physical-second-find'
keys ctrl+f
# Both alpha rows and the right-side mode/status/control paint remain.
wait_mask 5 open "$alpha_chrome"
wait_title 'Find Replace Ready'
cmp -s "$scratch/expected" "$scratch/ledger"
phase='type-replacement-without-refocus'
# No click, Ctrl+A, caret movement, focus repair or new tab: this must
# replace alpha with bravo to highlight only the second painted row.
timeout 5 xdotool type --clearmodifiers 'bravo'
wait_mask 2 open
wait_title 'Find Replace Ready'
cmp -s "$scratch/expected" "$scratch/ledger"
phase='escape-focus-and-tab-isolation'
keys Escape
wait_mask 0 closed
keys j
wait_title 'Find Replace Page Focus'
keys ctrl+1
wait_title 'Separate Find Fixture'
keys ctrl+2
wait_title 'Find Replace Page Focus'
wait_mask 0 closed
cmp -s "$scratch/expected" "$scratch/ledger"

phase='physical-match-case-replacement'
navigate query-case 'Find Case Replace Ready'
printf 'query-case\n' >>"$scratch/expected"
wait_mask 0 closed
owned_focus
timeout 5 xdotool mousemove --window "$window" 250 340 click 1
keys ctrl+shift+f
wait_mask 0 open
owned_focus && timeout 5 xdotool type --clearmodifiers 'alpha'
wait_mask 1 open
case_chrome="$chrome"
keys ctrl+shift+f
wait_mask 1 open "$case_chrome"
# No click, Ctrl+A, refocus or caret repair. The real shortcut must have
# selected alpha so typing bravo matches only the lowercase third row.
owned_focus && timeout 5 xdotool type --clearmodifiers 'bravo'
wait_mask 4 open
wait_title 'Find Case Replace Ready'
cmp -s "$scratch/expected" "$scratch/ledger"

phase='physical-mode-change-preserves-the-replaced-query'
keys ctrl+f
wait_mask 12 open
keys ctrl+shift+f
wait_mask 4 open
keys Escape
wait_mask 0 closed
keys j
wait_title 'Find Case Replace Page Focus'
cmp -s "$scratch/expected" "$scratch/ledger"

phase='physical-find-step-setup'
primary="$window"
click_owned() { owned_focus && timeout 5 xdotool mousemove --window "$window" "$1" "$2" click 1; }
activate_owned() {
  verify_manager && [[ "$(xdotool getwindowpid "$window")" == "$browser_pid" ]] &&
    timeout 5 xdotool windowactivate --sync "$window" && owned_focus
}
wide_client() {
  owned_focus
  timeout 5 xdotool windowsize "$window" 900 590
  for _ in {1..40}; do
    owned_focus
    [[ "$(width_now)" == 900 ]] && return 0
    sleep 0.10
  done
  fail 'The exact 900px owned Find fixture client did not settle.'
}
step_sample() {
  local sample
  sample="$(timeout 3 python3 "$here/linux-chrome-colors.py" "$window" find-metrics --concept-rail 2>"$scratch/probe.log")" ||
    return 1
  read -r top painted marker control details <<<"$sample"
  [[ "$top" =~ ^[0-9]{2,3}$ && "$painted" =~ ^[0-3]$ && "$marker" =~ ^[0-3]$ &&
     "$control" =~ ^[01]$ && -n "$details" ]]
}
step_ready() {
  local want="$1" stable=0 previous="" current=""
  local sampled=0 last_observed='none'
  for _ in {1..60}; do
    owned_focus
    if step_sample; then
      sampled=$((sampled + 1))
      last_observed="$top/$painted/$marker/$control"
      if (( painted == 3 && control == 0 && top >= base_top + 18 )) &&
        { [[ "$want" == any ]] || [[ "$want" == "$marker" ]]; }; then
        current="$top:$marker:$details"
        if [[ "$current" == "$previous" ]]; then stable=$((stable + 1))
        else stable=1; previous="$current"; fi
        (( stable >= 4 )) && return 0
      else
        stable=0
      fi
    else
      stable=0
    fi
    sleep 0.15
  done
  fail "Find marker expected=$want, samples=$sampled, last(top/rows/marker/control)=$last_observed"
}
find_closed_baseline() {
  local ready=''
  for _ in {1..60}; do
    owned_focus
    if step_sample && (( painted == 0 && marker == 0 && control == 0 )); then
      base_top="$top"
      ready=yes
      break
    fi
    sleep 0.15
  done
  [[ "$ready" == yes ]] || fail 'The owned unhighlighted three-row fixture did not settle.'
}
prime_step() {
  local word="$1"
  owned_focus && timeout 5 xdotool type --clearmodifiers "$word"
  step_ready any
  # Use already-verified stock Enter to advance the selected row before F3.
  local stock_next=$((marker % 3 + 1))
  keys Return
  step_ready "$stock_next"
}
start_step() {
  find_closed_baseline
  keys ctrl+f
  prime_step "$1"
}
sample_quiet() {
  local info right_top right_mask
  step_sample && (( painted == 0 && marker == 0 && control == 0 )) || return 1
  info="$(timeout 3 python3 "$here/linux-chrome-colors.py" "$window" find-case-metrics --concept-rail 2>"$scratch/probe.log")" ||
    return 1
  read -r right_top right_mask quiet_chrome <<<"$info"
  [[ "$right_top" == "$top" && "$right_mask" == 0 && "$quiet_chrome" =~ ^[0-9a-f]{12}$ ]]
}
expect_quiet() {
  local kind="$1" wanted="${2:-}" previous='' stable=0
  for _ in {1..60}; do
    owned_focus
    if sample_quiet &&
       { { [[ "$kind" == open ]] && (( top >= base_top + 18 )); } ||
         { [[ "$kind" == closed ]] && (( top == base_top )); }; } &&
       { [[ -z "$wanted" ]] || [[ "$quiet_chrome" == "$wanted" ]]; }; then
      if [[ "$quiet_chrome" == "$previous" ]]; then
        stable=$((stable + 1))
      else
        stable=1
        previous="$quiet_chrome"
      fi
      if (( stable >= 4 )); then
        cmp -s "$scratch/expected" "$scratch/ledger" || fail 'A Find key changed the request ledger.'
        return 0
      fi
    else
      previous=''
      stable=0
    fi
    sleep 0.15
  done
  fail "Find paint or controls changed unexpectedly ($kind)."
}
painted_no_matches() {
  # Read only the owned wide fixture's right side of the Find row, never the
  # page. Distinguish a completed zero-result query from a pending spinner.
  timeout -k 1s 4s python3 - "$window" "$top" <<'STATUS'
import ctypes as c
import re
import subprocess
import sys

window, page_top = map(int, sys.argv[1:])
left, top, width, height, zoom = 700, page_top - 34, 192, 33, 4
x = c.CDLL("libX11.so.6")
ptr, wid, ii, uu = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetImage.argtypes, x.XGetImage.restype = [ptr, wid, ii, ii, uu, uu, wid, ii], ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ii, ii], wid
x.XDestroyImage.argtypes = [ptr]
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("no private X display")
image = x.XGetImage(display, window, left, top, width, height, wid(-1), 2)
try:
    if not image:
        raise SystemExit("no owned Find status image")
    pixels = bytearray()
    for v in range(height):
        row = [x.XGetPixel(image, u, v) for u in range(width)]
        scan = bytes(n for p in row for n in (((p >> 16) & 255, (p >> 8) & 255, p & 255) * zoom))
        pixels.extend(scan * zoom)
finally:
    if image:
        x.XDestroyImage(image)
    x.XCloseDisplay(display)
ppm = f"P6\n{width * zoom} {height * zoom}\n255\n".encode("ascii") + pixels
ocr = subprocess.run(["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7"],
                     input=ppm, capture_output=True, timeout=2, check=True).stdout.decode()
if not re.search(r"\bno\s+matches\b", ocr, re.I):
    raise SystemExit("no settled No matches caption in the owned Find row")
STATUS
}
expect_zero_matches() {
  for _ in {1..20}; do
    owned_focus
    if sample_quiet && (( top >= base_top + 18 )) &&
       painted_no_matches 2>"$scratch/find-status.log"; then
      expect_quiet open "$quiet_chrome"
      return 0
    fi
    sleep 0.15
  done
  fail 'Did not observe a completed zero-result query in the owned Find field.'
}
wide_client
navigate step-primary 'Find Step Primary'
printf 'other\nquery\nquery-case\nstep-primary\n' >"$scratch/expected"
click_owned 565 377
keys j
wait_title 'Find Step Primary Body 1'
phase='physical-find-keys-closed'
find_closed_baseline
expect_quiet closed
closed_chrome="$quiet_chrome"
keys F3
expect_quiet closed "$closed_chrome"
keys shift+F3
expect_quiet closed "$closed_chrome"
keys ctrl+g
expect_quiet closed "$closed_chrome"
keys ctrl+shift+g
expect_quiet closed "$closed_chrome"
keys j
wait_title 'Find Step Primary Body 2'
phase='calibrate-physical-enter-repeat-on-the-owned-web-body'
held_find_enter=yes
owned_focus && timeout 5 xdotool keydown Return
wait_title 'Find Step Primary Body 2 Enter Repeat'
owned_focus && timeout 5 xdotool keyup Return
held_find_enter=''
wait_title 'Find Step Primary Body 2'
keys ctrl+n

phase='physical-find-step-second-owner'
second=''
for _ in {1..90}; do
  mapfile -t candidates < <(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Start$' 2>/dev/null || true)
  if (( ${#candidates[@]} == 1 )) && [[ "${candidates[0]}" != "$primary" ]]; then
    second="${candidates[0]}"
    break
  fi
  (( ${#candidates[@]} <= 1 )) || fail 'Ambiguous second normal owner for Find.'
  sleep 0.15
done
[[ "$second" =~ ^[1-9][0-9]*$ ]]
window="$second"
activate_owned
wide_client
navigate step-other 'Find Step Other'
click_owned 565 377
start_step cedar
other_base="$base_top"
other_marker="$marker"
printf 'other\nquery\nquery-case\nstep-primary\nstep-other\n' >"$scratch/expected"
cmp -s "$scratch/expected" "$scratch/ledger"

phase='physical-find-keys-blank'
window="$primary"
activate_owned
click_owned 565 377
find_closed_baseline
keys ctrl+f
expect_quiet open
blank_chrome="$quiet_chrome"
keys F3
expect_quiet open "$blank_chrome"
keys shift+F3
expect_quiet open "$blank_chrome"
keys ctrl+g
expect_quiet open "$blank_chrome"
keys ctrl+shift+g
expect_quiet open "$blank_chrome"

phase='physical-find-keys-zero-results'
owned_focus && timeout 5 xdotool type --clearmodifiers 'nevermatchfixture'
expect_zero_matches
zero_chrome="$quiet_chrome"
[[ "$zero_chrome" != "$blank_chrome" ]] || fail 'Blank and zero-result controls were not distinct.'
keys F3
expect_quiet open "$zero_chrome"
keys shift+F3
expect_quiet open "$zero_chrome"
keys ctrl+g
expect_quiet open "$zero_chrome"
keys ctrl+shift+g
expect_quiet open "$zero_chrome"

phase='physical-f3-from-the-exact-find-field'
# A matching replacement is the positive focus control for both no-op phases.
keys ctrl+a
prime_step amber
primary_base="$base_top"
first="$marker"
next=$((first % 3 + 1))
keys F3
step_ready "$next"

phase='physical-shift-f3-from-the-same-exact-find-field'
# Nothing has moved focus from the successful physical F3 above.
keys shift+F3
step_ready "$first"
phase='physical-modified-f3-is-inert-in-the-find-field'
keys ctrl+F3
step_ready "$first"
phase='physical-control-g-steps-the-same-focused-find-field'
keys ctrl+g
step_ready "$next"
keys ctrl+shift+g
step_ready "$first"
phase='stock-find-enter-keys-still-step'
keys Return
step_ready "$next"
keys shift+Return
step_ready "$first"

hold_find_enter() {
  local want="$1" shifted="$2"
  held_find_enter=yes
  owned_focus
  if [[ "$shifted" == yes ]]; then timeout 5 xdotool keydown Shift_L; fi
  timeout 5 xdotool keydown Return
  step_ready "$want"
  for _ in {1..10}; do
    owned_focus
    step_sample && [[ "$marker" == "$want" && "$painted" == 3 && "$control" == 0 ]] ||
      fail 'A held Enter moved beyond its one expected Find result.'
    sleep 0.12
  done
  owned_focus && timeout 5 xdotool keyup Return
  if [[ "$shifted" == yes ]]; then timeout 5 xdotool keyup Shift_L; fi
  held_find_enter=''
  step_ready "$want"
  cmp -s "$scratch/expected" "$scratch/ledger" || fail 'A held Find Enter changed the request ledger.'
}
phase='held-enter-steps-once-in-the-exact-focused-find-field'
hold_find_enter "$next" no
phase='held-shift-enter-steps-back-once-in-the-exact-focused-find-field'
hold_find_enter "$first" yes

phase='physical-find-keys-with-the-bar-open-and-the-web-body-focused'
click_owned 565 "$((top + 300))"
keys j
wait_title 'Find Step Primary Body 3'
keys F3
step_ready "$first"
keys shift+F3
step_ready "$first"
keys ctrl+g
step_ready "$first"
keys ctrl+shift+g
step_ready "$first"
keys j
wait_title 'Find Step Primary Body 4'
cmp -s "$scratch/expected" "$scratch/ledger"

phase='physical-find-keys-preserve-the-web-editor-draft'
# This is the separate synthetic editor, below all four measured 56px rows.
click_owned 278 "$((top + 250))"
keys q F3 shift+F3 ctrl+g ctrl+shift+g r
wait_title 'Find Step Primary Draft'
step_ready "$first"
cmp -s "$scratch/expected" "$scratch/ledger"

phase='physical-find-step-owner-independence'
window="$second"
activate_owned
base_top="$other_base"
step_ready "$other_marker"
# Explicitly click the actual wide Find field inside the known open panel.
# Its vertical midpoint is 17px above the green document; it starts at x8.
click_owned 92 "$((top - 17))"
keys F3
step_ready "$((other_marker % 3 + 1))"
keys shift+F3
step_ready "$other_marker"
# Leave this window on a different marker before checking the first owner's.
keys ctrl+g
step_ready "$((other_marker % 3 + 1))"
window="$primary"
activate_owned
base_top="$primary_base"
step_ready "$first"
cmp -s "$scratch/expected" "$scratch/ledger"
window="$second"
activate_owned
keys alt+F4
for _ in {1..60}; do
  ! xdotool getwindowpid "$second" >/dev/null 2>&1 && break
  sleep 0.10
done
! xdotool getwindowpid "$second" >/dev/null 2>&1
window="$primary"
activate_owned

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
echo 'Physical repeated Ctrl+F replaced alpha with bravo in one native Find field at 320 px.'
echo 'Physical repeated Ctrl+Shift+F replaced the match-case query; mode changes retained it and Escape restored page focus.'
echo 'Physical F3/Shift+F3 stepped exact live Find matches from each owned Find field at 900 px.'
echo 'Physical F3/Shift+F3 left closed, blank, zero-result and web-body Find states unchanged.'
echo 'Trusted X repeat was calibrated on the web body; held Return and Shift+Return each stepped only once in native Find.'
echo 'Physical Ctrl+G/Ctrl+Shift+G stepped only the exact focused Find field; independent owners and the exact request ledger were unchanged.'
