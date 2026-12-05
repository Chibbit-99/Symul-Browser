#!/usr/bin/env bash
# Ordinary Symul address Alt+Enter test. Use a private Xvfb display.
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
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-address-new-tab.XXXXXX")
export TMPDIR="$scratch"
browser_pid='' fixture_pid='' wm_pid='' key_probe_pid=''
phase='startup'
held=0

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
  if (( held )); then xdo keyup Return Shift_L Alt_L 2>/dev/null || true; fi
  stop_child "$key_probe_pid"
  stop_child "$browser_pid"
  stop_child "$fixture_pid"
  stop_child "$wm_pid"
  if (( status != 0 )); then
    printf 'Address new-tab fixture stopped: stage=%s\n' "$phase" >&2
    if [[ -r "$scratch/keys.log" ]]; then
      grep -E '^(XI2_(READY|CALIBRATED|SHIFTED_RETURN|ALT_RETURN_REPEAT|RETURN_UNMARKED|REPEAT_SHIFTED|REPEAT_WRONG_MODS|REPEAT_MASTER_RESTAMP|REPEAT_OTHER_SOURCE|REPEAT_OTHER_DEVICE)|CORE_REPEAT:(ON|OFF|UNKNOWN):(ON|OFF|UNKNOWN))$' "$scratch/keys.log" >&2 || true
    fi
    if [[ -r "$scratch/keys.err" ]]; then
      grep -E '^(DISPLAY_OPEN_FAILED|XI_EXTENSION_UNAVAILABLE|XI2_UNAVAILABLE|XI2_SELECTION_FAILED|XI2_FOCUS_CHANGED|FIXTURE_KEYMAP_UNAVAILABLE|XI2_COOKIE_UNAVAILABLE|XI2_UNEXPECTED_TARGET)$' "$scratch/keys.err" >&2 || true
    fi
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


python3 -u - "$scratch" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
from threading import Lock

directory = Path(sys.argv[1])
pages = {"/source": "Source", "/new": "Destination", "/plain": "Plain Enter"}
lock = Lock()
seen = []


def record(tag):
    with lock:
        if len(seen) >= 5:
            return
        seen.append(tag)
        staged = directory / "requests.next"
        staged.write_text("\n".join(seen) + "\n", encoding="ascii")
        staged.replace(directory / "requests")


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        role = pages.get(self.path)
        if not role or self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}":
            record("unexpected")
            self.send_error(409)
            return
        record(self.path[1:])
        html = """<!doctype html><meta charset=utf-8>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html{background:#1d7358;color:white}
textarea{position:fixed;left:20px;right:20px;top:32px;height:44px;font:18px sans-serif}</style>
<title>Address fixture TITLE</title>
""".replace("TITLE", role)
        if role == "Source":
            html += """
<textarea aria-label="Disposable page draft"></textarea>
<script>
const editor = document.querySelector("textarea");
const draft = "retained synthetic draft";
editor.addEventListener("input", event => {
  if (event.isTrusted && editor.value === draft) document.title = "Address fixture Source edited";
});
editor.addEventListener("keydown", event => {
  if (!event.isTrusted || document.activeElement !== editor || editor.value !== draft) return;
  if (event.altKey && event.key === "Enter") {
    event.preventDefault();
    document.title = "Address fixture Source page chord";
  } else if (!event.altKey && event.key === "k") {
    event.preventDefault();
    document.title = "Address fixture Source retained";
  }
});
</script>
"""
        content = html.encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)


with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    (directory / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture_pid=$!
case_dir="$scratch"
: >"$scratch/requests"
wait_until 8 test -s "$scratch/port" || fail 'The synthetic loopback listener did not start.'
port="$(cat -- "$scratch/port")"
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) ||
  fail 'The synthetic loopback port is invalid.'

phase='open exact ordinary CEF source'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$browser_bin" "$runtime" >/dev/null ||
  fail 'Pinned CEF runtime does not pass the preview check.'
verify_window_manager || fail 'The owned Openbox changed before CEF startup.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" "$browser_bin" "$runtime" \
  "--start-url=http://127.0.0.1:$port/source" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
find_source() { window="$(discover 'Address fixture Source')"; }
wait_until 25 find_source && owned_visible_count 1 && requests_are source ||
  fail 'Expected exactly one owned ordinary window at the source.'
foreground "$window" && xdo windowsize "$window" 320 620 ||
  fail 'Could not open the compact source viewport.'

page_editor_pos() {
  local image
  image="$(timeout -k 1s 2s python3 "$deck_helper" "$window" 320 one 2>/dev/null)" || return 1
  [[ "$image" =~ ^([0-9]{2,3})\ [0-9]{2,4}$ ]] || return 1
  page_top="${BASH_REMATCH[1]}"
}
page_press() {
  foreground "$window" && wait_until 8 page_editor_pos &&
    xdo mousemove --window "$window" 160 "$((page_top + 52))" click 1 &&
    [[ "$(xdo getactivewindow)" == "$window" && "$(xdo getwindowfocus)" == "$window" ]]
}
typed_address() {
  foreground "$window" &&
    xdo key --clearmodifiers ctrl+l ctrl+a &&
    xdo type --clearmodifiers "$1"
}
assert_original() {
  visible_owned "$window" 'Address fixture Source page chord' &&
    owned_visible_count 1 && requests_are source
}

phase='distinct physical page editor does not invoke native shortcut'
page_press && xdo type --clearmodifiers 'retained synthetic draft' &&
  wait_until 8 visible_owned "$window" 'Address fixture Source edited' &&
  xdo key --clearmodifiers alt+Return &&
  wait_until 8 visible_owned "$window" 'Address fixture Source page chord' &&
  assert_original || fail 'The physical page editor did not keep the chord and original document.'
phase='credential rejection and exact held keyboard variant'
typed_address "http://synthetic:fixture@127.0.0.1:$port/rejected" &&
  xdo key --clearmodifiers alt+Return && assert_original ||
  fail 'Credential-bearing address changed the original or fetched a document.'
typed_address "http://127.0.0.1:$port/rejected" && assert_original ||
  fail 'Preparing a real repeat witness touched navigation.'
# Select delivered XI2 key presses on the exact fixture focus XID, not raw
# keys on the root. Chromium uses XI2; a second core xev client need not see
# those keys. The observer neither grabs nor sends input and reports only
# the three synthetic milestones, never keycodes or editor contents.
focus_xid="$(xdo getwindowfocus -f)"
[[ "$focus_xid" == "$window" && "$(xdo getactivewindow)" == "$window" ]] ||
  fail 'Cannot observe exact keyboard focus for the repeat check.'
timeout -k 1s 32s python3 -u - "$focus_xid" >"$scratch/keys.log" 2>"$scratch/keys.err" <<'PY' &
import ctypes as c
import sys

# Xlib.h XGenericEventCookie and XInput2.h XIDeviceEvent, through mods.
i, u, ul, p = c.c_int, c.c_uint, c.c_ulong, c.c_void_p
head = [("type", i), ("serial", ul), ("send_event", i), ("display", p),
        ("extension", i), ("evtype", i)]


class Cookie(c.Structure):
    _fields_ = head + [("cookie", u), ("data", p)]


class Event(c.Union):
    _fields_ = [("cookie", Cookie), ("padding", c.c_long * 24)]


class Mask(c.Structure):
    _fields_ = [("deviceid", i), ("mask_len", i), ("mask", p)]


class Buttons(c.Structure):
    _fields_ = [("mask_len", i), ("mask", p)]


class Valuators(c.Structure):
    _fields_ = [("mask_len", i), ("mask", p), ("values", p)]


class CoreKeyboardState(c.Structure):
    # Xlib.h XKeyboardState (the vector is unsigned for a bitwise read).
    _fields_ = [("key_click_percent", i), ("bell_percent", i),
                ("bell_pitch", u), ("bell_duration", u), ("led_mask", ul),
                ("global_auto_repeat", i), ("auto_repeats", c.c_ubyte * 32)]


class DeviceEvent(c.Structure):
    _fields_ = head + [
        ("time", ul), ("deviceid", i), ("sourceid", i), ("detail", i),
        ("root", ul), ("event", ul), ("child", ul), ("root_x", c.c_double),
        ("root_y", c.c_double), ("event_x", c.c_double), ("event_y", c.c_double),
        ("flags", i), ("buttons", Buttons), ("valuators", Valuators),
        ("mods", i * 4),
    ]


def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype, fn.argtypes = result, args
    return fn


def require(ok, message):
    if not ok:
        raise SystemExit(message)


x = c.CDLL("libX11.so.6")
xi = c.CDLL("libXi.so.6")
display = bind(x, "XOpenDisplay", p, c.c_char_p)(None)
require(display, "DISPLAY_OPEN_FAILED")
op, first_event, first_error = i(), i(), i()
pi = c.POINTER(i)
query = bind(x, "XQueryExtension", i, p, c.c_char_p, pi, pi, pi)
require(query(display, b"XInputExtension", c.byref(op), c.byref(first_event),
              c.byref(first_error)), "XI_EXTENSION_UNAVAILABLE")
major, minor = i(2), i(0)
version = bind(xi, "XIQueryVersion", i, p, pi, pi)
require(version(display, c.byref(major), c.byref(minor)) == 0 and major.value >= 2,
        "XI2_UNAVAILABLE")

window = int(sys.argv[1])
get_focus = bind(x, "XGetInputFocus", i, p, c.POINTER(ul), pi)


def focused():
    current, revert = ul(), i()
    return get_focus(display, c.byref(current), c.byref(revert)) and current.value == window


# XIAllMasterDevices: watch just the master event once (not slave duplicates).
key_press = 2  # XI_KeyPress
key_repeat = 1 << 16  # XIKeyRepeat
generic_event = 35  # GenericEvent
bits = c.c_ubyte(1 << key_press)
choice = Mask(1, 1, c.addressof(bits))
select = bind(xi, "XISelectEvents", i, p, ul, c.POINTER(Mask), i)
require(focused() and select(display, window, c.byref(choice), 1) == 0,
        "XI2_SELECTION_FAILED")
bind(x, "XSync", i, p, i)(display, 0)
require(focused(), "XI2_FOCUS_CHANGED")
to_keycode = bind(x, "XKeysymToKeycode", c.c_ubyte, p, ul)
shift = to_keycode(display, 0xFFE1)  # XK_Shift_L
enter = to_keycode(display, 0xFF0D)  # XK_Return
require(shift and enter and shift != enter, "FIXTURE_KEYMAP_UNAVAILABLE")
# This read-only core keyboard query diagnoses the global and Return bits.
# They are not a receipt of the originating XTEST slave's timer or any event.
controls = CoreKeyboardState()
get_controls = bind(x, "XGetKeyboardControl", i, p, c.POINTER(CoreKeyboardState))
if get_controls(display, c.byref(controls)):
    global_mode = {0: "OFF", 1: "ON"}.get(controls.global_auto_repeat, "UNKNOWN")
    return_mode = "ON" if controls.auto_repeats[enter // 8] & (1 << (enter % 8)) else "OFF"
    print(f"CORE_REPEAT:{global_mode}:{return_mode}")
else:
    print("CORE_REPEAT:UNKNOWN:UNKNOWN")
next_event = bind(x, "XNextEvent", i, p, c.POINTER(Event))
read_cookie = bind(x, "XGetEventData", i, p, c.POINTER(Cookie))
free_cookie = bind(x, "XFreeEventData", None, p, c.POINTER(Cookie))
event = Event()
print("XI2_READY")
calibrated = shifted = False
repeats = 0
source = None
reported = set()


def report_once(marker):
    if marker not in reported:
        reported.add(marker)
        print(marker)


def matches_held_alt_return(flags, effective, origin, device_id, source_id):
    master, initial_source = origin
    # XTEST's initial event reaches the master with the slave source ID.
    # The XKB server timer constructs its own event on that master and can
    # stamp its source ID with the master ID instead. No other source qualifies.
    return (bool(flags & key_repeat) and effective == 0x8 and device_id == master
            and source_id in (initial_source, master))


while repeats < 2:
    next_event(display, c.byref(event))
    cookie = event.cookie
    if (cookie.type != generic_event or cookie.extension != op.value or
            cookie.evtype != key_press or cookie.send_event):
        continue
    require(read_cookie(display, c.byref(cookie)) and cookie.data, "XI2_COOKIE_UNAVAILABLE")
    try:
        key = c.cast(cookie.data, c.POINTER(DeviceEvent)).contents
        require(key.event == window and focused(), "XI2_UNEXPECTED_TARGET")
        repeated = bool(key.flags & key_repeat)
        effective = key.mods[3]
        if not calibrated and key.detail == shift and not repeated and effective == 0:
            calibrated = True
            print("XI2_CALIBRATED")
        elif calibrated and key.detail == enter:
            if not shifted and not repeated and effective == 0x9:
                shifted = True
                source = (key.deviceid, key.sourceid)
                print("XI2_SHIFTED_RETURN")
            elif shifted:
                if not repeated:
                    report_once("XI2_RETURN_UNMARKED")
                else:
                    if effective == 0x9:
                        report_once("XI2_REPEAT_SHIFTED")
                    elif effective != 0x8:
                        report_once("XI2_REPEAT_WRONG_MODS")
                    if key.deviceid != source[0]:
                        report_once("XI2_REPEAT_OTHER_DEVICE")
                    elif key.sourceid != source[1]:
                        if key.sourceid == key.deviceid:
                            report_once("XI2_REPEAT_MASTER_RESTAMP")
                        else:
                            report_once("XI2_REPEAT_OTHER_SOURCE")
                    if matches_held_alt_return(key.flags, effective, source,
                                               key.deviceid, key.sourceid):
                        repeats += 1
                        print("XI2_ALT_RETURN_REPEAT")
    finally:
        free_cookie(display, c.byref(cookie))
PY
key_probe_pid=$!
xi_ready() { grep -Fxq XI2_READY "$scratch/keys.log"; }
wait_until 5 xi_ready || fail 'Owned XI2 key selection failed on the exact fixture XID.'
# A modifier alone cannot submit an address, and must actually be delivered
# to the same observed window before attempting the held Return.
observer_ready() { grep -Fxq XI2_CALIBRATED "$scratch/keys.log"; }
xdo key Shift_L && wait_until 5 observer_ready && assert_original ||
  fail 'The exact focused XID did not deliver the XI2 calibration key.'
shifted_seen() { grep -Fxq XI2_SHIFTED_RETURN "$scratch/keys.log"; }
alt_repeated() { [[ "$(grep -Fxc XI2_ALT_RETURN_REPEAT "$scratch/keys.log" || true)" == 2 ]]; }
held=1
xdo keydown Alt_L keydown Shift_L keydown Return &&
  wait_until 8 shifted_seen && assert_original ||
  fail 'A genuine Shift+Alt+Return press was not rejected in the owned editor.'
# No second Return keydown is sent. The only possible new Alt+Return presses
# are genuine X-server autorepeat of the same physical key still held.
xdo keyup Shift_L && wait_until 8 alt_repeated && assert_original ||
  fail 'Genuine held-key repeats were unavailable or changed the original document.'
xdo keyup Return keyup Alt_L || fail 'Could not release the fixture-only held keys.'
held=0
wait "$key_probe_pid" || fail 'The owned XI2 observer ended without the exact repeat receipt.'
key_probe_pid=''

phase='exact new tab and unchanged original history/document'
typed_address "http://127.0.0.1:$port/new" &&
  xdo key --clearmodifiers alt+Return &&
  wait_until 12 visible_owned "$window" 'Address fixture Destination' &&
  owned_visible_count 1 && requests_are $'source\nnew' ||
  fail 'One genuine native Alt+Enter did not open exactly one same-window destination.'
xdo key --clearmodifiers ctrl+shift+Tab &&
  wait_until 8 visible_owned "$window" 'Address fixture Source page chord' &&
  page_press && xdo key --clearmodifiers k &&
  wait_until 8 visible_owned "$window" 'Address fixture Source retained' &&
  requests_are $'source\nnew' ||
  fail 'The original document or its user draft did not survive the explicit new tab.'
xdo key --clearmodifiers ctrl+Tab &&
  wait_until 8 visible_owned "$window" 'Address fixture Destination' &&
  requests_are $'source\nnew' ||
  fail 'The destination was not reachable as the next live tab without a reload.'

phase='six-tab cap does not fall through to same-tab navigation'
for _ in {1..4}; do
  xdo key --clearmodifiers ctrl+t && wait_until 8 visible_owned "$window" Start ||
    fail 'Could not prepare exactly the four additional Start tabs.'
done
typed_address "http://127.0.0.1:$port/rejected" &&
  xdo key --clearmodifiers alt+Return &&
  visible_owned "$window" Start && owned_visible_count 1 && requests_are $'source\nnew' ||
  fail 'Cap rejection navigated the existing source or fetched a document.'
typed_address "http://127.0.0.1:$port/plain" &&
  xdo key --clearmodifiers Return &&
  wait_until 10 visible_owned "$window" 'Address fixture Plain Enter' &&
  requests_are $'source\nnew\nplain' ||
  fail 'Plain Enter did not remain the existing same-tab action.'

phase='normal WM close'
foreground "$window" && xdo key --clearmodifiers alt+F4 ||
  fail 'Could not request normal close.'
browser_stopped() { ! kill -0 "$browser_pid" 2>/dev/null; }
wait_until 12 browser_stopped && wait "$browser_pid" ||
  fail 'Normal product shutdown did not complete.'
browser_pid=''
xdo getdisplaygeometry >/dev/null || fail 'Xvfb disappeared before close verification.'
! exists "$window" || fail 'The original host still exists after normal shutdown.'
stop_child "$fixture_pid"
fixture_pid=''
requests_are $'source\nnew\nplain' || fail 'Unexpected request by shutdown.'
echo 'Native address Alt+Enter, exact repeat rejection, source retention, cap and plain Enter verified.'
