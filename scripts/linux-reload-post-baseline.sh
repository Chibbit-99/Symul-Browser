#!/usr/bin/env bash
# Pinned ordinary Reload with one direct 200 POST, on private Xvfb.
set -euo pipefail

fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -f "$2" ]] ||
  fail 'Pass the absolute ordinary browser executable and pinned libcef.so paths.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ &&
  -n ${XAUTHORITY:-} && "$UID" != 0 ]] || fail 'Use a private authenticated non-root Xvfb display.'
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
wm_helper="$script_dir/linux-offline-x11-ready.py"
deck_helper="$script_dir/linux-deck-paint.py"
preview="$script_dir/run-linux-preview.sh"
[[ -r "$wm_helper" && -r "$deck_helper" && -x "$preview" ]] ||
  fail 'The product fixture needs the existing private Xvfb, paint, and preview helpers.'
for tool in python3 xdotool timeout openbox; do
  command -v "$tool" >/dev/null || fail "Missing fixture dependency: $tool."
done
openbox_bin=$(type -P openbox)
browser_bin=$1
runtime=$(dirname -- "$2")
[[ -f "$runtime/resources.pak" && -d "$runtime/locales" ]] ||
  fail 'The pinned CEF runtime is incomplete.'
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-reload-post.XXXXXX")
export TMPDIR="$scratch"
browser_pid='' fixture_pid='' wm_pid=''
phase='startup'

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
    printf 'POST reload guard stopped: stage=%s\n' "$phase" >&2
    [[ ! -r "$scratch/requests" ]] || cat "$scratch/requests" >&2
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
discover() {
  local -a matches
  mapfile -t matches < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name "^Symul \\| $1$" 2>/dev/null || true
  )
  [[ ${#matches[@]} == 1 && ${matches[0]} =~ ^[1-9][0-9]*$ ]] || return 1
  visible_owned "${matches[0]}" "$1" || return 1
  printf '%s\n' "${matches[0]}"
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


: >"$scratch/requests"
python3 -u - "$scratch" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock
import sys

directory = Path(sys.argv[1])
lock = Lock()
ledger = []
page = """<!doctype html><html><meta charset=utf-8>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>
html{background:#1d7358}
main{position:fixed;inset:0}
button,a{position:fixed;left:32px;top:32px;width:245px;height:44px;
  box-sizing:border-box;border:0;color:white;padding:0 0 0 60px;text-align:left;
  font:16px/44px sans-serif}
button{background:#af430f} a{background:#184b96}
#focus-patch{position:fixed;left:390px;top:96px;width:80px;height:48px;
  background:#126574;pointer-events:none}
</style>
"""


def record(role):
    with lock:
        if len(ledger) >= 10:
            return False
        ledger.append(role)
        tmp = directory / "requests-next"
        tmp.write_text("".join(entry + "\n" for entry in ledger), encoding="ascii")
        tmp.replace(directory / "requests")
        return True


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, html):
        raw = (page + html).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def own_host(self):
        return self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"

    def do_GET(self):
        if self.own_host() and self.path == "/form" and record("get-form"):
            self.reply('<title>POST guard Form</title>'
                       '<form method="post" action="/commit">'
                       '<button type="submit" name="fixture" value="inert">Submit synthetic form</button>'
                       '</form>')
        elif self.own_host() and self.path == "/after" and record("get-after"):
            self.reply('<title>POST guard Recovery</title>')
        else:
            record("unexpected")
            self.send_error(409)

    def do_POST(self):
        # Record all POST attempts before inspecting any body. Expected bodies
        # are a fixed tiny synthetic value, never printed or retained.
        if not (self.own_host() and self.path == "/commit" and record("post-commit")):
            record("unexpected")
            self.send_error(409)
            return
        value = b"fixture=inert"
        if (self.headers.get("Content-Type") != "application/x-www-form-urlencoded"
                or self.headers.get("Content-Length") != str(len(value))):
            record("unexpected")
            self.send_error(409)
            return
        self.connection.settimeout(2)
        if self.rfile.read(len(value)) != value:
            record("unexpected")
            self.send_error(409)
            return
        # Direct HTTP 200: neither a redirect nor a document that can submit
        # anything itself. The unrelated GET is a plain explicit user link.
        self.reply("""<title>POST guard Committed</title>
<main tabindex="0" aria-label="Synthetic committed page">
<a href="/after">Open independent page</a>
<span aria-hidden="true" id="focus-patch"></span>
</main>
<script>
const target = document.querySelector("main");
const receipts = {j:"Before", k:"Toolbar", l:"CtrlR", m:"F5"};
target.addEventListener("keydown", event => {
    if (event.isTrusted && !event.repeat && event.target === target &&
        document.activeElement === target && !event.ctrlKey && !event.shiftKey &&
        !event.altKey && !event.metaKey && Object.hasOwn(receipts, event.key)) {
        document.title = "POST guard " + receipts[event.key];
    }
});
</script>""")


with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (directory / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture_pid=$!
wait_until 8 test -s "$scratch/port" || fail 'The owned loopback fixture did not start.'
port=$(cat "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) || fail 'Invalid fixture port.'

phase='open ordinary pinned CEF with a harmless form'
colors="$script_dir/linux-chrome-colors.py"
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$browser_bin" "$runtime" >/dev/null ||
  fail 'The pinned preview runtime did not pass its check.'
verify_window_manager || fail 'The isolated window manager changed.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD SYMUL_CHROME_THEME=light "$preview" "$browser_bin" "$runtime" \
  "--start-url=http://127.0.0.1:$port/form" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
find_form() { window=$(discover 'POST guard Form'); }
wait_until 25 find_form && owned_visible_count 1 && foreground "$window" &&
  xdo windowsize "$window" 1000 620 || fail 'Missing the exact owned wide window.'

raw_focus() {
  [[ $(xdo getwindowpid "$window") == "$browser_pid" &&
    $(xdo getactivewindow) == "$window" && $(xdo getwindowfocus -f) == "$window" ]] &&
    owned_visible_count 1
}

# Report fixed classifications for this fixture's original XID only.
# This function never sends input, changes focus or initiates navigation.
post_guard_snapshot() {
  local reason="$1" owner=unknown active=no focused=no ledger=changed
  local caption class=other geometry=unavailable
  if [[ -n ${committed:-} ]] && exact_requests "$committed"; then ledger=exact; fi
  if [[ "${window:-}" =~ ^[1-9][0-9]{0,9}$ && $(xdo getwindowpid "$window" 2>/dev/null) == "$browser_pid" ]]; then
    owner=matched
    [[ $(xdo getactivewindow 2>/dev/null) != "$window" ]] || active=yes
    [[ $(xdo getwindowfocus -f 2>/dev/null) != "$window" ]] || focused=yes
    caption=$(xdo getwindowname "$window" 2>/dev/null) || caption=
    case "$caption" in
      'Symul | POST guard Form') class=form ;;
      'Symul | POST guard Committed') class=committed ;;
      'Symul | POST guard Before') class=before ;;
      'Symul | POST guard Toolbar') class=toolbar ;;
      'Symul | POST guard CtrlR') class=ctrl-r ;;
      'Symul | POST guard F5') class=f5 ;;
      'Symul | POST guard Recovery') class=recovery ;;
    esac
    geometry=$(LC_ALL=C timeout -k 1s 2s xwininfo -id "$window" 2>/dev/null | awk '
      /^[[:space:]]*Width:/ { w = $NF }
      /^[[:space:]]*Height:/ { h = $NF }
      /Map State:/ { m = $NF }
      END {
        if (w > 0 && w <= 32768 && h > 0 && h <= 32768 &&
            m ~ /^Is(Viewable|Unmapped|Unviewable)$/)
          printf "%dx%d/%s\n", w, h, m
        else print "unavailable"
      }') || geometry=unavailable
  fi
  printf 'POST_GUARD_OBSERVATION cause=%s owner=%s active=%s raw_focus=%s title=%s geometry=%s ledger=%s\n' \
    "$reason" "$owner" "$active" "$focused" "$class" "$geometry" "$ledger" >&2
}
post_deck_failure() {
  local readout="$scratch/deck-observation" detail=unclassified
  if [[ -r "$readout" ]]; then
    if grep -Fxq 'fixture window geometry is not settled at the requested 24-bit width' "$readout"; then
      detail=client-geometry
    elif grep -Fxq 'the same native web fixture is not painted at both viewport edges' "$readout"; then
      detail=viewport-edges
    elif grep -Fxq 'fixture paint does not meet the exact native rail boundary' "$readout"; then
      detail=rail-boundary
    elif grep -Fxq 'the web fixture does not fill the entire expected viewport' "$readout"; then
      detail=viewport-coverage
    fi
  fi
  printf 'POST_GUARD_OBSERVATION deck_detail=%s\n' "$detail" >&2
}

guarded_focus() {
  if ! raw_focus; then
    post_guard_snapshot focus
    fail 'POST_GUARD_INPUT_BLOCKED_OR_FOCUS_LOST; no confirmation attempted.'
  fi
}
title() { visible_owned "$window" "POST guard $1"; }
exact_requests() { printf '%s\n' "$1" | cmp -s - "$scratch/requests"; }
deck_ready() {
  local text stderr=/dev/null
  if [[ ${1:-} == observation ]]; then stderr="$scratch/deck-observation"; fi
  text=$(timeout -k 1s 3s python3 "$deck_helper" "$window" 1000 one --concept-rail 2>"$stderr") || return 1
  [[ "$text" =~ ^([0-9]{2,3})\ ([0-9]{3})$ ]] || return 1
  page_top="${BASH_REMATCH[1]}"
  page_height="${BASH_REMATCH[2]}"
  page_left=168  # Qualified by the actual adjacent rail/deck paint above.
}
press() { guarded_focus && xdo key --clearmodifiers "$1"; }
click() {
  guarded_focus && xdo mousemove --window "$window" "$1" "$2" &&
    guarded_focus && xdo click 1
}

# Only sample the exact intended click target, inside the known disposable
# content and on the owned XID. No screenshot is saved and no other window,
# arbitrary page or modal is sampled.
painted_target() {
  local x_pos=$1 y_pos=$2 color=$3
  guarded_focus &&
    timeout -k 1s 3s python3 - "$window" "$x_pos" "$y_pos" "$color" <<'PY'
import ctypes as c
import sys

window, x_pos, y_pos = map(int, sys.argv[1:4])
color = int(sys.argv[4], 16)
if not 80 <= y_pos <= 270 or (x_pos, color) not in (
    (168 + 60, 0xAF430F), (168 + 60, 0x184B96), (168 + 430, 0x126574)
):
    raise SystemExit("invalid fixture paint coordinates")
x = c.CDLL("libX11.so.6")
p, xid, i = c.c_void_p, c.c_ulong, c.c_int
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], p
x.XCloseDisplay.argtypes = [p]
x.XGetInputFocus.argtypes = [p, c.POINTER(xid), c.POINTER(i)]
x.XDefaultRootWindow.argtypes, x.XDefaultRootWindow.restype = [p], xid
x.XQueryPointer.argtypes = [p, xid, c.POINTER(xid), c.POINTER(xid),
                           c.POINTER(i), c.POINTER(i), c.POINTER(i), c.POINTER(i),
                           c.POINTER(c.c_uint)]
x.XGetImage.argtypes, x.XGetImage.restype = [p, xid, i, i, c.c_uint, c.c_uint, xid, i], p
x.XGetPixel.argtypes, x.XGetPixel.restype = [p, i, i], xid
x.XDestroyImage.argtypes = [p]
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("private X11 display unavailable")
try:
    focused, revert = xid(), i()
    if not x.XGetInputFocus(display, c.byref(focused), c.byref(revert)) or focused.value != window:
        raise SystemExit("unexpected native input owner")
    # Recheck actual topmost pointer ancestry after the physical move.
    # The target client must be the leaf, not merely somewhere behind it.
    current = x.XDefaultRootWindow(display)
    for _ in range(8):
        root, child = xid(), xid()
        rx, ry, wx, wy, mask = i(), i(), i(), i(), c.c_uint()
        if not x.XQueryPointer(display, current, c.byref(root), c.byref(child),
                               c.byref(rx), c.byref(ry), c.byref(wx), c.byref(wy),
                               c.byref(mask)):
            raise SystemExit("fixture pointer is not observable")
        if current == window:
            if child.value or (wx.value, wy.value) != (x_pos, y_pos):
                raise SystemExit("an unconfirmed view covers the painted target")
            break
        if not child.value or child.value == current:
            raise SystemExit("the fixture client is not at the pointer")
        current = child.value
    else:
        raise SystemExit("fixture pointer ancestry exceeds its bound")
    image = x.XGetImage(display, window, x_pos - 2, y_pos - 2, 5, 5, xid(-1), 2)
    if not image:
        raise SystemExit("synthetic target paint unavailable")
    try:
        if any(x.XGetPixel(image, a, b) & 0xFFFFFF != color
               for a in range(5) for b in range(5)):
            raise SystemExit("unconfirmed synthetic target paint")
    finally:
        x.XDestroyImage(image)
finally:
    x.XCloseDisplay(display)
PY
}
click_painted() {
  local x_pos=$1 y_pos=$2 color=$3
  guarded_focus && xdo mousemove --window "$window" "$x_pos" "$y_pos" &&
    wait_until 8 painted_target "$x_pos" "$y_pos" "$color" && guarded_focus &&
    xdo click 1
}
button_sample() {
  guarded_focus && timeout -k 1s 3s python3 "$colors" "$window" load-button --concept-rail
}
stable_reload_button() { [[ $(button_sample) == "$ready_reload" ]]; }
before_submission='get-form'
committed=$'get-form\npost-commit'

phase='physically submit exactly one direct 200 POST'
wait_until 8 deck_ready && click "$((page_left + 400))" "$((page_top + 100))" ||
  fail 'The source viewport was not ready.'
ready_reload=$(button_sample)
[[ -n "$ready_reload" ]] && exact_requests "$before_submission" && title Form &&
  click_painted "$((page_left + 60))" "$((page_top + 42))" af430f &&
  wait_until 8 title Committed && exact_requests "$committed" &&
  wait_until 8 deck_ready && click_painted "$((page_left + 430))" "$((page_top + 120))" 126574 &&
  press j && wait_until 8 title Before && wait_until 8 stable_reload_button ||
  fail 'Could not prove a single committed POST and the ordinary Reload presentation.'
committed_page_top=$page_top
committed_page_height=$page_height

# The original query must still identify the single, raw-focused X11 client.
# No ownership, document, geometry or network fault may be retried as paint.
guard_committed_frame() {
  local expected_title=$1 geometry
  guarded_focus
  if ! exact_requests "$committed" || ! title "$expected_title"; then
    post_guard_snapshot committed-frame
    fail 'The action changed the committed document or exact request ledger.'
  fi
  geometry=$(xdo getwindowgeometry --shell "$window") ||
    fail 'The original committed client geometry is unavailable.'
  if ! grep -Fxq 'WIDTH=1000' <<<"$geometry" || ! grep -Fxq 'HEIGHT=620' <<<"$geometry"; then
    post_guard_snapshot committed-geometry
    fail 'The action changed the original committed client geometry.'
  fi
}

settled_committed_deck() {
  local previous_title=$1 deadline=$((SECONDS + 3)) adjacent=0
  while (( SECONDS < deadline )); do
    guard_committed_frame "$previous_title"
    if deck_ready observation; then
      guard_committed_frame "$previous_title"
      if [[ "$page_top" != "$committed_page_top" || "$page_height" != "$committed_page_height" ]]; then
        post_guard_snapshot deck-geometry
        fail 'The painted committed viewport moved.'
      fi
      if (( adjacent == 1 )); then return 0; fi
      adjacent=1
    else
      guard_committed_frame "$previous_title"
      adjacent=0
      # Only the exact x167/x168 seam read can settle. No crop, boundary,
      # ownership, focus, gesture or request criteria are changed.
      if [[ $(<"$scratch/deck-observation") != 'fixture paint does not meet the exact native rail boundary' ]]; then
        return 1
      fi
    fi
    sleep 0.12
  done
  return 1
}

# Temporary native seam diagnosis only. Scan two bounded strips in the
# exact fixture XID; never report pixels, text, arbitrary colors or captures.
post_rail_trace() {
  local label=$1 previous_title=$2
  [[ "$label" == before-toolbar || "$label" == after-toolbar ]] ||
    fail 'Unrecognized POST rail diagnostic phase.'
  guard_committed_frame "$previous_title"
  if ! timeout -k 1s 3s python3 - "$window" "$committed_page_top" "$label" <<'PY'
import ctypes as c
import sys

xid_value, edge = map(int, sys.argv[1:3])
phase = sys.argv[3]
if not 38 <= edge <= 210 or phase not in ("before-toolbar", "after-toolbar"):
    raise SystemExit("invalid POST seam bounds")
x = c.CDLL("libX11.so.6")
p, wid, i, u = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], p
x.XCloseDisplay.argtypes = [p]
x.XGetInputFocus.argtypes = [p, c.POINTER(wid), c.POINTER(i)]
x.XGetGeometry.argtypes = [
    p, wid, c.POINTER(wid), c.POINTER(i), c.POINTER(i),
    c.POINTER(u), c.POINTER(u), c.POINTER(u), c.POINTER(u),
]
x.XQueryPointer.argtypes = [
    p, wid, c.POINTER(wid), c.POINTER(wid), c.POINTER(i), c.POINTER(i),
    c.POINTER(i), c.POINTER(i), c.POINTER(u),
]
x.XGetImage.argtypes, x.XGetImage.restype = [p, wid, i, i, u, u, wid, i], p
x.XGetPixel.argtypes, x.XGetPixel.restype = [p, i, i], wid
x.XDestroyImage.argtypes = [p]
display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("private POST display unavailable")
try:
    root, gx, gy, w, h, border, depth = wid(), i(), i(), u(), u(), u(), u()
    if (not x.XGetGeometry(display, xid_value,
                           *(c.byref(v) for v in (root, gx, gy, w, h, border, depth)))
            or (w.value, h.value, depth.value) != (1000, 620, 24)):
        raise SystemExit("the exact POST client geometry changed")

    def same_focus():
        focused, revert = wid(), i()
        return (x.XGetInputFocus(display, c.byref(focused), c.byref(revert))
                and focused.value == xid_value)

    if not same_focus():
        raise SystemExit("POST seam scan requires the original raw focus")
    child, rx, ry, wx, wy, mask = wid(), i(), i(), i(), i(), u()
    pointed = x.XQueryPointer(display, xid_value, c.byref(root), c.byref(child),
                              *(c.byref(v) for v in (rx, ry, wx, wy, mask)))
    target = "other"
    if pointed and child.value == 0:
        if (wx.value, wy.value) == (96, 59):
            target = "reload-hit"
        elif (wx.value, wy.value) == (598, edge + 120):
            target = "committed-focus-patch"
    columns = (4, 160, 164, 166, 167, 168, 169, 172)
    classes = {0xdee1e6: "L", 0x1f1f23: "D", 0x1d7358: "P",
               0x0b57d0: "F", 0xffffff: "W"}
    stripes = []
    for top in (edge + 12, h.value - 12):
        # Exact left reference and both sides of the seam on one X image.
        image = x.XGetImage(display, xid_value, 4, top, 169, 8, wid(-1), 2)
        if not image:
            raise SystemExit("owned POST seam paint unavailable")
        try:
            stripes.append(",".join(
                "".join(classes.get(x.XGetPixel(image, xx - 4, yy) & 0xffffff, "?")
                        for yy in range(8))
                for xx in columns
            ))
        finally:
            x.XDestroyImage(image)
    if not same_focus():
        raise SystemExit("POST seam scan lost the original raw focus")
    print(f"POST_RAIL_TRACE phase={phase} edge={edge} pointer={target} "
          f"columns=4,160,164,166,167,168,169,172 top={stripes[0]} bottom={stripes[1]} "
          "legend=L:light-rail,D:dark-rail,P:fixture-page,F:focus,W:white,?:other")
finally:
    x.XCloseDisplay(display)
PY
  then
    fail 'Could not inspect the exact owned POST seam.'
  fi
  guard_committed_frame "$previous_title"
}

# Fail closed if a dialog, foreign focus, untrusted command path, or any
# possible repost is observed. Never send Enter or any confirmation input.
witness_no_repost() {
  local previous_title=$1 marker=$2 key=$3
  if ! settled_committed_deck "$previous_title"; then
    post_deck_failure
    post_guard_snapshot deck
    if [[ "$marker" == Toolbar ]]; then
      post_rail_trace after-toolbar "$previous_title"
    fi
    fail 'Could not address the real committed content.'
  fi
  guard_committed_frame "$previous_title"
  if ! click_painted "$((page_left + 430))" "$((page_top + 120))" 126574; then
    post_guard_snapshot physical-target
    fail 'Could not address the real committed content.'
  fi
  guard_committed_frame "$previous_title"
  if ! press "$key"; then
    post_guard_snapshot physical-key
    fail 'Could not address the real committed content.'
  fi
  local deadline=$((SECONDS + 8)) stable=-1
  while (( SECONDS < deadline )); do
    guarded_focus
    exact_requests "$committed" || fail 'The action made an unexpected network request, possibly reposting.'
    if title "$marker" && stable_reload_button; then
      if (( stable < 0 )); then stable=$SECONDS; fi
      if (( SECONDS - stable >= 2 )); then return 0; fi
    else
      stable=-1
    fi
    sleep 0.12
  done
  fail 'POST_GUARD_NO_STABLE_DOCUMENT_RECEIPT; no dialog confirmation attempted.'
}

phase='native POST seam before toolbar Reload'
post_rail_trace before-toolbar Before
if ! deck_ready observation; then
  post_deck_failure
  post_guard_snapshot before-toolbar
  fail 'The exact committed seam was already unavailable before Reload.'
fi
guard_committed_frame Before
[[ "$page_top" == "$committed_page_top" && "$page_height" == "$committed_page_height" ]] ||
  fail 'The committed viewport moved before toolbar Reload.'

phase='normal native toolbar Reload on committed POST'
click 96 59 && witness_no_repost Before Toolbar k
phase='physical Ctrl+R on exact committed page'
press ctrl+r && witness_no_repost Toolbar CtrlR l
phase='physical F5 on exact committed page'
press F5 && witness_no_repost CtrlR F5 m

phase='explicit normal GET recovery, no dialog action'
guarded_focus && title F5 && exact_requests "$committed" && deck_ready &&
  click_painted "$((page_left + 60))" "$((page_top + 42))" 184b96 && wait_until 8 title Recovery &&
  exact_requests $'get-form\npost-commit\nget-after' ||
  fail 'The explicit unrelated GET did not recover without resubmission.'
wait_until 8 deck_ready && guarded_focus && press alt+F4 ||
  fail 'Could not request normal close after the verified recovery.'
finished() { ! kill -0 "$browser_pid" 2>/dev/null; }
wait_until 12 finished && wait "$browser_pid" && ! exists "$window" &&
  exact_requests $'get-form\npost-commit\nget-after' || fail 'Normal close altered the exact request ledger.'
browser_pid=''
echo 'Committed direct POST was never sent again by toolbar Reload, Ctrl+R, or F5; a later explicit GET recovered normally.'
