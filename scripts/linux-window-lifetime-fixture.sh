#!/usr/bin/env bash
# Dedicated two-window CEF test. Run inside a private Xvfb display.
set -euo pipefail

fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -f "$2" ]] ||
  fail 'Pass the absolute dedicated test executable and pinned libcef.so paths.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ &&
  -n ${XAUTHORITY:-} && "$UID" != 0 ]] || fail 'Use a private authenticated non-root Xvfb display.'
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
wm_helper="$script_dir/linux-offline-x11-ready.py"
[[ -r "$wm_helper" ]] || fail 'The owned Xvfb/Openbox readiness helper is missing.'
for tool in python3 xdotool xprop xwininfo timeout openbox; do
  command -v "$tool" >/dev/null || fail "Missing fixture dependency: $tool."
done
openbox_bin=$(type -P openbox)
fixture_bin=$1
runtime=$(dirname -- "$2")
[[ -f "$runtime/resources.pak" && -d "$runtime/locales" ]] ||
  fail 'The pinned CEF runtime is incomplete.'
runtime_lib=$2
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-multiwindow.XXXXXX")
export TMPDIR="$scratch"
browser_pid='' fixture_pid='' wm_pid=''
phase='startup'
order=''

stop_child() {
  local pid=$1
  [[ -n "$pid" ]] || return 0
  if jobs -pr | grep -Fxq -- "$pid"; then
    kill "$pid" 2>/dev/null || true
    for _ in {1..30}; do
      if ! jobs -pr | grep -Fxq -- "$pid"; then break; fi
      sleep 0.10
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
  fi
  wait "$pid" 2>/dev/null || true
}

cleanup() {
  local status=$?
  trap - EXIT
  stop_child "$browser_pid"
  stop_child "$fixture_pid"
  stop_child "$wm_pid"
  if (( status != 0 )); then
    printf 'Multiwindow fixture stopped: first=%s stage=%s\n' "${order:-none}" "$phase" >&2
    if [[ -n "$order" && -f "$scratch/$order/browser.log" ]]; then
      grep -xE 'Symul multiwindow fixture: (both installed|requested first owner drained|both drained and CEF returned)|Symul multiwindow fixture did not verify\.' \
        "$scratch/$order/browser.log" >&2 || true
    fi
    if [[ -n "$order" && -f "$scratch/$order/requests" ]]; then
      cat "$scratch/$order/requests" >&2
    fi
  fi
  rm -rf -- "$scratch"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

wait_until() {
  local timeout_secs=$1
  shift
  local deadline=$((SECONDS + timeout_secs))
  while (( SECONDS < deadline )); do
    if "$@"; then return 0; fi
    sleep 0.15
  done
  return 1
}

xdo() { timeout -k 1s 3s xdotool "$@"; }
marker() {
  [[ $(grep -xcF -- "$1" "$case_dir/browser.log" || true) == 1 ]]
}
exists() { xdo getwindowgeometry "$1" >/dev/null 2>&1; }
visible_owned() {
  local window=$1 name=$2
  local -a matches
  mapfile -t matches < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name "^Symul \\| $name$" 2>/dev/null || true
  )
  [[ ${#matches[@]} == 1 && ${matches[0]} == "$window" &&
    $(xdo getwindowpid "$window" 2>/dev/null) == "$browser_pid" ]]
}
read_windows() {
  local -a p s
  mapfile -t p < <(xdo search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Multiwindow Primary Ready$' 2>/dev/null || true)
  mapfile -t s < <(xdo search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Multiwindow Secondary Ready$' 2>/dev/null || true)
  [[ ${#p[@]} == 1 && ${#s[@]} == 1 && ${p[0]} =~ ^[1-9][0-9]*$ &&
    ${s[0]} =~ ^[1-9][0-9]*$ && ${p[0]} != "${s[0]}" ]] || return 1
  primary_window=${p[0]} secondary_window=${s[0]}
  visible_owned "$primary_window" 'Multiwindow Primary Ready' &&
    visible_owned "$secondary_window" 'Multiwindow Secondary Ready'
}


# Openbox's managed-client list excludes CEF's other X11 windows. Require an
# otherwise empty private display, two different clients, and the original PID
# and native map state on both. Titles are *not* used to bless a candidate here.
read_fixture_pair() {
  local list a b rect_a rect_b
  local pattern='^_NET_CLIENT_LIST\(WINDOW\): window id # (0x[[:xdigit:]]{1,8}),[[:space:]]*(0x[[:xdigit:]]{1,8})$'
  kill -0 "$browser_pid" 2>/dev/null &&
    list=$(LC_ALL=C timeout -k 1s 2s xprop -root _NET_CLIENT_LIST 2>/dev/null) &&
    [[ "$list" =~ $pattern ]] || return 1
  a=$((BASH_REMATCH[1]))
  b=$((BASH_REMATCH[2]))
  (( a > 0 && b > 0 && a != b )) || return 1
  rect_a=$(mapped_fixture_rect "$a") && rect_b=$(mapped_fixture_rect "$b") || return 1
  printf '%s %s %s %s\n' "$a" "$b" "$rect_a" "$rect_b"
}

mapped_fixture_rect() {
  local wid="$1"
  [[ $(xdo getwindowpid "$wid" 2>/dev/null) == "$browser_pid" ]] || return 1
  LC_ALL=C timeout -k 1s 2s xwininfo -id "$wid" 2>/dev/null | awk '
    /Absolute upper-left X:/ { x = $NF }
    /Absolute upper-left Y:/ { y = $NF }
    /^[[:space:]]*Width:/ { w = $NF }
    /^[[:space:]]*Height:/ { h = $NF }
    /Map State:/ { m = $NF }
    END {
      if (x !~ /^[0-9]+$/ || y !~ /^[0-9]+$/ || w !~ /^[0-9]+$/ || h !~ /^[0-9]+$/ ||
          x > 32768 || y > 32768 || w <= 0 || w > 32768 || h <= 0 || h > 32768 ||
          m != "IsViewable") exit 1
      printf "%d %d %d %d\n", x, y, w, h
    }'
}

capture_fixture_pair() { pair_candidate=$(read_fixture_pair); }

rects_disjoint() {
  (( $1 + $3 <= $5 || $5 + $7 <= $1 || $2 + $4 <= $6 || $6 + $8 <= $2 ))
}

rect_pair_on_screen() {
  (( $1 + $3 <= $9 && $5 + $7 <= $9 && $2 + $4 <= ${10} && $6 + $8 <= ${10} ))
}

# placement_sample and previous_pair are local to the enclosing placement
# operation. A re-map, size change, or unstable/overlapping sample never counts.
observe_stable_placement() {
  local sample a b ax ay aw ah bx by bw bh
  if ! sample=$(read_fixture_pair); then
    previous_pair=
    return 1
  fi
  read -r a b ax ay aw ah bx by bw bh <<<"$sample"
  if [[ "$a $b $aw $ah $bw $bh" != "$expected_clients" ]] ||
    ! rect_pair_on_screen "$ax" "$ay" "$aw" "$ah" "$bx" "$by" "$bw" "$bh" "$screen_w" "$screen_h" ||
    ! rects_disjoint "$ax" "$ay" "$aw" "$ah" "$bx" "$by" "$bw" "$bh"; then
    previous_pair=
    return 1
  fi
  if [[ "$sample" != "$previous_pair" ]]; then
    previous_pair=$sample
    return 1
  fi
  placement_sample=$sample
}

place_fixture_pair() {
  local pair_candidate previous_pair= placement_sample display screen_w screen_h
  local a b ax ay aw ah bx by bw bh actual expected_clients dest moved=no
  wait_until 10 capture_fixture_pair || return 1
  read -r a b ax ay aw ah bx by bw bh <<<"$pair_candidate"
  expected_clients="$a $b $aw $ah $bw $bh"
  display=$(xdo getdisplaygeometry 2>/dev/null) &&
    [[ "$display" =~ ^([1-9][0-9]{0,4})\ ([1-9][0-9]{0,4})$ ]] || return 1
  screen_w=${BASH_REMATCH[1]} screen_h=${BASH_REMATCH[2]}
  rect_pair_on_screen "$ax" "$ay" "$aw" "$ah" "$bx" "$by" "$bw" "$bh" "$screen_w" "$screen_h" || return 1
  if ! rects_disjoint "$ax" "$ay" "$aw" "$ah" "$bx" "$by" "$bw" "$bh"; then
    dest=$((ax + aw + 64))
    if (( dest + bw + 32 > screen_w )); then dest=$((ax - bw - 64)); fi
    (( dest >= 32 && dest + bw + 32 <= screen_w )) || return 1
    # Recheck WM ownership, native identities, and the exact ledger before the
    # sole configure request. No activation, title change, or input is sent.
    verify_window_manager && requests_are $'primary\nsecondary' &&
      actual=$(read_fixture_pair) && [[ "$actual" == "$pair_candidate" ]] &&
      xdo windowmove "$b" "$dest" "$by" || return 1
    moved=yes
  fi
  wait_until 10 observe_stable_placement || return 1
  placed_pair=$placement_sample
  placed_first=$a placed_second=$b
  printf 'MULTIWINDOW_LAYOUT settled=disjoint moved=%s\n' "$moved"
}

# Snapshot only owned candidates, without activating them or accepting any
# different title. IsViewable is map state, not lack of overlap.
report_startup_discovery() {
  local active focused wid caption class geometry gx gy gw gh mapped inspected=0 overlap=unclassified
  local -a candidates=() left=() top=() width=() height=()
  active=$(xdo getactivewindow 2>/dev/null) || active=
  focused=$(xdo getwindowfocus -f 2>/dev/null) || focused=
  # Search options must precede the pattern. Shell output explicitly reports
  # an empty search with success. Parse its format, never evaluate it.
  local result payload rc
  if result=$(xdo search --all --pid "$browser_pid" --limit 5 --shell --name '.*' \
      2>"$scratch/discovery-search.err"); then
    if [[ -s "$scratch/discovery-search.err" || "$result" != 'WINDOWS=('*')' ]]; then
      printf 'MULTIWINDOW_DISCOVERY search=invalid-result\n' >&2
      return 0
    fi
  else
    rc=$?
    printf 'MULTIWINDOW_DISCOVERY search=failed status=%d\n' "$rc" >&2
    return 0
  fi
  payload=${result#'WINDOWS=('}
  payload=${payload%')'}
  payload=${payload//$'\n'/ }
  IFS=$' \t' read -r -a candidates <<<"$payload"
  for wid in "${candidates[@]}"; do
    if [[ ! "$wid" =~ ^[1-9][0-9]{0,9}$ ]]; then
      printf 'MULTIWINDOW_DISCOVERY search=invalid-result\n' >&2
      return 0
    fi
  done
  if (( ${#candidates[@]} > 5 )); then
    printf 'MULTIWINDOW_DISCOVERY search=invalid-result\n' >&2
    return 0
  fi
  if (( ${#candidates[@]} == 0 )); then
    printf 'MULTIWINDOW_DISCOVERY search=empty\n' >&2
  else
    printf 'MULTIWINDOW_DISCOVERY search=ok\n' >&2
  fi
  printf 'MULTIWINDOW_DISCOVERY candidates_capped=%d\n' "${#candidates[@]}" >&2
  for wid in "${candidates[@]:0:4}"; do
    [[ "$wid" =~ ^[1-9][0-9]{0,9}$ ]] || continue
    [[ $(xdo getwindowpid "$wid" 2>/dev/null) == "$browser_pid" ]] || continue
    caption=$(xdo getwindowname "$wid" 2>/dev/null) || caption=
    case "$caption" in
      'Symul | Multiwindow Primary Ready') class=primary-ready ;;
      'Symul | Multiwindow Secondary Ready') class=secondary-ready ;;
      'Symul | Multiwindow Loading') class=loading ;;
      'Symul') class=shell ;;
      *) class=other ;;
    esac
    inspected=$((inspected + 1))
    local is_active=no has_focus=no
    [[ "$wid" != "$active" ]] || is_active=yes
    [[ "$wid" != "$focused" ]] || has_focus=yes
    geometry=$(LC_ALL=C timeout -k 1s 2s xwininfo -id "$wid" 2>/dev/null | awk '
      /Absolute upper-left X:/ { x = $NF }
      /Absolute upper-left Y:/ { y = $NF }
      /^[[:space:]]*Width:/ { w = $NF }
      /^[[:space:]]*Height:/ { h = $NF }
      /Map State:/ { m = $NF }
      END {
        if (x ~ /^-?[0-9]+$/ && y ~ /^-?[0-9]+$/ &&
            w > 0 && w <= 32768 && h > 0 && h <= 32768 &&
            m ~ /^Is(Viewable|Unmapped|Unviewable)$/)
          printf "%d %d %d %d %s\n", x, y, w, h, m
      }') || geometry=
    if [[ -n "$geometry" ]]; then
      read -r gx gy gw gh mapped <<<"$geometry"
      printf 'MULTIWINDOW_DISCOVERY title=%s active=%s raw_focus=%s map=%s x=%s y=%s width=%s height=%s\n' \
        "$class" "$is_active" "$has_focus" "$mapped" "$gx" "$gy" "$gw" "$gh" >&2
      if [[ "$mapped" == IsViewable ]]; then
        left+=("$gx") top+=("$gy") width+=("$gw") height+=("$gh")
      fi
    else
      printf 'MULTIWINDOW_DISCOVERY title=%s active=%s raw_focus=%s map=unavailable\n' \
        "$class" "$is_active" "$has_focus" >&2
    fi
  done
  if (( ${#candidates[@]} == 2 && inspected == 2 && ${#left[@]} == 2 )); then
    overlap=no
    if (( left[0] < left[1] + width[1] && left[1] < left[0] + width[0] &&
          top[0] < top[1] + height[1] && top[1] < top[0] + height[0] )); then
      overlap=yes
    fi
  fi
  printf 'MULTIWINDOW_DISCOVERY positively_owned=%d client_overlap=%s\n' "$inspected" "$overlap" >&2
}

foreground() {
  [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser_pid" ]] &&
    xdo windowactivate --sync "$1" &&
    [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]]
}
owned_visible_count() {
  kill -0 "$browser_pid" 2>/dev/null || return 1
  local -a matches
  mapfile -t matches < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name '^Symul( \| .*)?$' 2>/dev/null || true
  )
  [[ ${#matches[@]} == "$1" ]]
}
guarded_key() {
  local active focused
  [[ $(xdo getwindowpid "$1" 2>/dev/null) == "$browser_pid" ]] || return 1
  active=$(xdo getactivewindow) && focused=$(xdo getwindowfocus) || return 1
  # Mismatched native destinations are never corrected by activating or by
  # sending direct-to-window events. Distinguish rejection from tool failure.
  if [[ "$active" != "$1" || "$focused" != "$1" ]]; then return 42; fi
  xdo key --clearmodifiers "$2"
}
focus_page() {
  # Keep the same page-local click in compact and wide owned clients.
  local width page_x=240
  foreground "$1" || return 1
  width=$(xdo getwindowgeometry --shell "$1" | awk -F= '$1=="WIDTH"{print $2}') &&
    [[ "$width" =~ ^[0-9]{3,4}$ ]] || return 1
  if (( width >= 720 )); then page_x=324; fi
  (( page_x < width )) &&
    xdo mousemove --window "$1" "$page_x" 220 click 1 &&
    [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]]
}
input_on_page() {
  focus_page "$1" && guarded_key "$1" "$2"
}
requests_are() {
  local expected=$1
  printf '%s\n' "$expected" | cmp -s - "$case_dir/requests"
}

wm_ready="$scratch/window-manager.ready"
env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout -k 3s 360s \
  python3 "$wm_helper" start "$wm_ready" "$openbox_bin" >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!
verify_window_manager() {
  local owner
  kill -0 "$wm_pid" 2>/dev/null && [[ -s "$wm_ready" ]] || return 1
  owner=$(cat -- "$wm_ready")
  [[ "$owner" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout -k 1s 2s \
    python3 "$wm_helper" verify "$owner" >"$scratch/window-manager-verify.log" 2>&1
}
wait_until 27 verify_window_manager ||
  fail 'The owned Openbox did not establish its X11 selection and EWMH activation.'

for order in primary secondary; do
  phase='start loopback'
  case_dir="$scratch/$order"
  mkdir -- "$case_dir"
  : >"$case_dir/requests"
  python3 -u - "$case_dir" >"$case_dir/server.log" 2>&1 <<'PY' &
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
from threading import Lock

directory = Path(sys.argv[1])
pages = {
    "/symul-multiwindow-primary": ("primary", "Primary"),
    "/symul-multiwindow-secondary": ("secondary", "Secondary"),
    "/symul-multiwindow-survivor": ("survivor", "Survivor"),
}
lock = Lock()
seen = []


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        entry = pages.get(self.path)
        if not entry or self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}":
            with lock:
                self.record("unexpected")
            self.send_error(409)
            return
        tag, role = entry
        with lock:
            self.record(tag)
        html = """
<!doctype html><meta charset=utf-8><title>Multiwindow Loading</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html{background:#20435b;color:white}body{font:22px sans-serif}</style>
<h1>Disposable native multiwindow fixture</h1>
<script>
const prefix = "Multiwindow " + ROLE + " ";
let armed = false;
let routingKeys = 0;
addEventListener("load", () => requestAnimationFrame(() => {
  document.title = prefix + "Ready";
}), {once: true});
addEventListener("keydown", (event) => {
  if (!event.isTrusted || event.ctrlKey || event.shiftKey || event.altKey || event.metaKey) return;
  if (event.key === "r") {
    document.title = prefix + "Probe " + ++routingKeys;
  } else if (event.key === "q") {
    document.title = prefix + "Routing " + routingKeys;
  } else if (event.key === "j" && !armed && routingKeys === 0
      && document.title === prefix + "Routing 0") {
    armed = true;
    document.title = prefix + "Armed";
  } else if (event.key === "k" && armed && document.title === prefix + "Armed") {
    armed = false;
    document.title = prefix + "Retained";
  }
});
</script>
""".replace("ROLE", json.dumps(role)).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(html)))
        self.end_headers()
        self.wfile.write(html)

    def record(self, tag):
        if len(seen) == 4:
            return
        seen.append(tag)
        # The starts may race; canonicalize only the two known initial GETs,
        # preserving any duplicate, early navigation or unexpected request.
        observed = seen.copy()
        if observed[:2] == ["secondary", "primary"]:
            observed[:2] = ["primary", "secondary"]
        candidate = directory / "requests.next"
        candidate.write_text("".join(f"{event}\n" for event in observed), encoding="ascii")
        candidate.replace(directory / "requests")


with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    (directory / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
  fixture_pid=$!
  wait_until 8 test -s "$case_dir/port" || fail 'The synthetic loopback listener did not start.'
  port=$(cat -- "$case_dir/port")
  [[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) ||
    fail 'The synthetic loopback port is invalid.'

  phase='open both production hosts'
  verify_window_manager || fail 'The owned Openbox changed before CEF startup.'
  env -u LD_LIBRARY_PATH -u LD_PRELOAD SYMUL_CEF_RESOURCES="$runtime" \
    SYMUL_TEST_MULTIWINDOW_PORT="$port" SYMUL_TEST_MULTIWINDOW_FIRST_CLOSE="$order" \
    LD_PRELOAD="$runtime_lib" "$fixture_bin" >"$case_dir/browser.log" 2>&1 &
  browser_pid=$!
  wait_until 25 marker 'Symul multiwindow fixture: both installed' || fail 'Both native host receipts were not observed.'
  phase='settle two owned managed clients without overlapping'
  if ! wait_until 10 requests_are $'primary\nsecondary' || ! place_fixture_pair; then
    report_startup_discovery
    fail 'The original two owned CEF clients could not be placed and verified disjoint.'
  fi
  phase='read exact Ready titles on the original clients'
  if ! wait_until 25 read_windows; then
    report_startup_discovery
    fail 'Two distinct visible, owned CEF windows did not settle.'
  fi
  [[ ( "$primary_window" == "$placed_first" && "$secondary_window" == "$placed_second" ) ||
     ( "$secondary_window" == "$placed_first" && "$primary_window" == "$placed_second" ) ]] &&
    [[ $(read_fixture_pair) == "$placed_pair" ]] ||
    fail 'Ready titles did not appear on the same settled pair of original clients.'
  owned_visible_count 2 || fail 'The browser did not expose exactly two fixture hosts.'
  requests_are $'primary\nsecondary' || fail 'Expected only the exact two initial document GETs.'

  if [[ "$order" == primary ]]; then
    first_window=$primary_window survivor_window=$secondary_window
    first_name=Primary survivor_name=Secondary
  else
    first_window=$secondary_window survivor_window=$primary_window
    first_name=Secondary survivor_name=Primary
  fi

  phase='reject inactive keyboard target and calibrate actual receiver'
  focus_page "$first_window" || fail 'Could not establish the physical calibration focus.'
  if guarded_key "$survivor_window" r; then
    fail 'The harness sent a key despite a known wrong foreground owner.'
  else
    guard_status=$?
    [[ "$guard_status" == 42 ]] || fail 'The wrong-owner guard did not return its explicit rejection.'
  fi
  [[ $(xdo getactivewindow) == "$first_window" && $(xdo getwindowfocus) == "$first_window" ]] ||
    fail 'The rejected request unexpectedly changed foreground focus.'
  # Deliberately address the real foreground. This is not credited to the
  # requested inactive host; the actual receiver must make a trusted receipt.
  xdo key --clearmodifiers r || fail 'Could not send the physical calibration key.'
  wait_until 8 visible_owned "$first_window" "Multiwindow $first_name Probe 1" ||
    fail 'Exactly one physical calibration receipt did not reach the foreground owner.'
  input_on_page "$first_window" q &&
    wait_until 8 visible_owned "$first_window" "Multiwindow $first_name Routing 1" ||
    fail 'The foreground renderer did not acknowledge its cumulative receipt.'
  input_on_page "$survivor_window" q &&
    wait_until 8 visible_owned "$survivor_window" "Multiwindow $survivor_name Routing 0" ||
    fail 'The formerly inactive renderer did not freshly acknowledge zero calibration receipts.'
  visible_owned "$first_window" "Multiwindow $first_name Routing 1" &&
    requests_are $'primary\nsecondary' ||
    fail 'Paired routing confirmation changed the other window or navigated.'

  phase='arm original survivor document'
  input_on_page "$survivor_window" j || fail 'Could not send the trusted key to the original survivor.'
  wait_until 8 visible_owned "$survivor_window" "Multiwindow $survivor_name Armed" ||
    fail 'The original survivor document did not observe the trusted arm key.'

  phase='physically close first host'
  foreground "$first_window" || fail 'The requested first host does not have physical focus.'
  xdo key --clearmodifiers alt+F4 || fail 'Could not send the normal close gesture.'
  first_drained() {
    if exists "$first_window"; then return 1; fi
    marker 'Symul multiwindow fixture: requested first owner drained' &&
      owned_visible_count 1 &&
      visible_owned "$survivor_window" "Multiwindow $survivor_name Armed"
  }
  wait_until 12 first_drained || fail 'First host did not drain with exactly the original survivor still visible.'
  requests_are $'primary\nsecondary' || fail 'Closing the first host caused an extra document GET.'

  phase='verify previous document and navigate survivor'
  input_on_page "$survivor_window" k || fail 'Could not send the trusted key to the survivor after close.'
  wait_until 8 visible_owned "$survivor_window" "Multiwindow $survivor_name Retained" ||
    fail 'The in-memory arm state did not survive first-host closure.'
  requests_are $'primary\nsecondary' || fail 'Survivor had an extra document GET before explicit navigation.'
  foreground "$survivor_window" || fail 'The remaining host does not have physical focus.'
  xdo key --clearmodifiers ctrl+l ctrl+a &&
    xdo type --clearmodifiers "http://127.0.0.1:$port/symul-multiwindow-survivor" &&
    xdo key --clearmodifiers Return || fail 'Could not submit address in the survivor host.'
  wait_until 15 visible_owned "$survivor_window" 'Multiwindow Survivor Ready' ||
    fail 'The exact original survivor XID did not reach the new fixture title.'
  owned_visible_count 1 || fail 'Navigation created an unexpected native host.'
  requests_are $'primary\nsecondary\nsurvivor' || fail 'Expected one deliberate survivor navigation.'

  phase='physically close final host'
  foreground "$survivor_window" || fail 'Final host does not have physical focus.'
  xdo key --clearmodifiers alt+F4 || fail 'Could not send the final normal close gesture.'
  browser_stopped() { ! kill -0 "$browser_pid" 2>/dev/null; }
  wait_until 12 browser_stopped || fail 'The final native close did not stop the process.'
  wait "$browser_pid" || fail 'The fixture did not exit normally after final close.'
  browser_pid=''
  marker 'Symul multiwindow fixture: both drained and CEF returned' ||
    fail 'Authenticated final drain/CEF shutdown receipt missing.'
  xdo getdisplaygeometry >/dev/null || fail 'The X11 display disappeared before close could be checked.'
  if exists "$first_window" || exists "$survivor_window"; then
    fail 'An original X11 window remained after the final drain.'
  fi
  stop_child "$fixture_pid"
  fixture_pid=''
  requests_are $'primary\nsecondary\nsurvivor' || fail 'Final close changed the exact document GET sequence.'
  printf 'Native multiwindow fixture verified first=%s, guarded key routing and normal final close.\n' "$order"
done
