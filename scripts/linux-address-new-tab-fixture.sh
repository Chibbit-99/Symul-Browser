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
for tool in python3 xdotool timeout openbox tesseract; do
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
    if [[ -s "$scratch/image-paint.log" ]]; then tail -n 8 "$scratch/image-paint.log" >&2; fi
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
import base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import struct
import sys
from threading import Lock, Thread
import zlib

directory = Path(sys.argv[1])
pages = {
    "/source": "Source", "/new": "Destination", "/plain": "Plain Enter",
    "/image-owner": "Image Owner preparing", "/link-proof?mode=linked": "Linked Image Target",
}
STANDALONE = "/proof-native.png?mode=%2B"
LINKED = "/linked-evidence.png?source=1"
COLORS = ((0xE54153, 0xFCB42B), (0x47A2F0, 0x6DCA71))


def png(colors):
    def chunk(kind, data):
        crc = zlib.crc32(kind + data)
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", crc)
    width, height = 120, 80
    rows = b"".join(
        b"\0" + b"".join(p.to_bytes(3, "big") * (width // 2) for p in colors[y // (height // 2)])
        for y in range(height)
    )
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


images = {
    STANDALONE: png(COLORS),
    LINKED: png(((0x37CBD2, 0x37CBD2), (0x37CBD2, 0x37CBD2))),
}
data_image = base64.b64encode(png(((0xB357D7, 0xB357D7), (0xB357D7, 0xB357D7)))).decode()
lock = Lock()
seen = []


def record(tag):
    with lock:
        if len(seen) >= 14:
            return
        seen.append(tag)
        staged = directory / "requests.next"
        staged.write_text("\n".join(seen) + "\n", encoding="ascii")
        staged.replace(directory / "requests")


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        stock = self.server.stock_control
        role = pages.get(self.path)
        host = f"127.0.0.1:{self.server.server_port}"
        owned_host = self.headers.get_all("Host") == [host]
        source = self.headers.get_all("Referer")
        referer = ("same-png" if source == [f"http://{host}{STANDALONE}"] else
                   "image-owner" if source == [f"http://{host}/image-owner"] else
                   "absent" if source is None else "other")
        destination = self.headers.get_all("Sec-Fetch-Dest")
        dest = ("image" if destination == ["image"] else
                "document" if destination == ["document"] else
                "absent" if destination is None else "other")
        if owned_host and self.path == "/favicon.ico":
            if referer in ("same-png", "absent") and dest in ("image", "absent"):
                # This request still has to occur once in the exact top-level
                # PNG phase and match the independently typed control shape.
                origin = "stock" if stock else "menu"
                record(f"{origin}-favicon GET /favicon.ico referer={referer} dest={dest}")
                self.send_error(409)
                return
        known = self.path == STANDALONE if stock else (role or self.path in images)
        if not owned_host or not known:
            # Fixed categories only; no raw request path, Host or Referer.
            path = ("favicon-exact" if self.path == "/favicon.ico" else
                    "favicon-with-query" if self.path.startswith("/favicon.ico?") else "other")
            record(f"unexpected GET path={path} host={'exact' if owned_host else 'wrong'} "
                   f"referer={referer} dest={dest}")
            self.send_error(409)
            return
        record(("stock-png " if stock else "") + self.path[1:])
        if self.path in images:
            self.reply("image/png", images[self.path])
            return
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
        if role == "Image Owner preparing":
            # Admit the second image after the first has loaded, for one
            # ordered initial request ledger rather than a scheduler race.
            html += """
<style>
img {position:fixed;top:136px;width:120px;height:80px}
#single {left:84px} #linked {left:242px} #data {left:400px}
</style>
<img id="single" alt="synthetic ordinary image">
<a href="/link-proof?mode=linked"><img id="linked" alt="synthetic linked image"></a>
<img id="data" alt="synthetic inline image">
<script>
const single = document.getElementById("single"), linked = document.getElementById("linked");
const inline = document.getElementById("data");
let network = false, local = false;
function ready() {
  if (network && local) document.title = "Address fixture Image Owner";
}
linked.onload = () => { network = true; ready(); };
single.onload = () => { linked.src = "LINKED"; };
inline.onload = () => { local = true; ready(); };
single.src = "SINGLE";
inline.src = "data:image/png;base64,INLINE";
</script>
""".replace("LINKED", LINKED).replace("SINGLE", STANDALONE).replace("INLINE", data_image)
        elif role == "Linked Image Target":
            html += '<script>if (window.opener) document.title = "Unexpected opener";</script>'
        self.reply("text/html; charset=utf-8", html.encode("ascii"))

    def reply(self, mime, content):
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)


with (ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server,
      ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as stock_control):
    server.stock_control = False
    stock_control.stock_control = True
    Thread(target=stock_control.serve_forever, daemon=True).start()
    (directory / "stock-port").write_text(str(stock_control.server_port), encoding="ascii")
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
stock_port="$(cat -- "$scratch/stock-port")"
[[ "$stock_port" =~ ^[1-9][0-9]{0,4}$ && "$stock_port" != "$port" ]] && (( stock_port <= 65535 )) ||
  fail 'The independently bound synthetic stock-control port is invalid.'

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
requests_are $'source\nnew\nplain' || fail 'Unexpected request by address-fixture shutdown.'
echo 'Native address Alt+Enter, exact repeat rejection, source retention, cap and plain Enter verified.'

phase='fresh ordinary image owner and exact ordered resource requests'
env -u LD_LIBRARY_PATH -u LD_PRELOAD SYMUL_CHROME_THEME=light "$preview" "$browser_bin" "$runtime" \
  "--start-url=http://127.0.0.1:$port/image-owner" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
find_image_owner() { window=$(discover 'Address fixture Image Owner'); }
wait_until 25 find_image_owner && foreground "$window" && owned_visible_count 1 &&
  xdo windowsize "$window" 600 620 ||
  fail 'Could not prepare the exact owned ordinary image viewport.'

phase='exact owned native image popup validation'
timeout -k 2s 72s python3 -IB -u - "$script_dir" "$browser_pid" "$window" "$scratch/requests" \
  "$stock_port" "$scratch/image-requests-verified" 2>"$scratch/image-paint.log" <<'IMAGE'
import ctypes as c
import re
import runpy
import subprocess
import sys
import time
from pathlib import Path

scripts, pid, win, ledger = Path(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4])
stock_port, verified_ledger = int(sys.argv[5]), Path(sys.argv[6])
helpers = runpy.run_path(str(scripts / "linux-omnibox-surface-fixture.py"))
helpers["assert_private_display"]()
frame = helpers["NativeFrame"]()
xdo, owned, focused = helpers["xdo"], helpers["owned"], helpers["focused"]
x = frame.x
ptr, wid, integer, unsigned, long = c.c_void_p, c.c_ulong, c.c_int, c.c_uint, c.c_long


class Attributes(c.Structure):
    _fields_ = [
        *((field, integer) for field in ("x", "y", "width", "height", "border_width", "depth")),
        ("visual", ptr), ("root", wid),
        *((field, integer) for field in ("kind", "bit_gravity", "win_gravity", "backing_store")),
        ("backing_planes", wid), ("backing_pixel", wid), ("save_under", integer),
        ("colormap", wid), ("map_installed", integer), ("map_state", integer),
        ("all_events", long), ("your_events", long), ("do_not_propagate", long),
        ("override", integer), ("screen", ptr),
    ]


for name, args, result in (
    ("XDefaultRootWindow", [ptr], wid),
    ("XGetWindowAttributes", [ptr, wid, c.POINTER(Attributes)], integer),
    ("XQueryTree", [ptr, wid, c.POINTER(wid), c.POINTER(wid),
                    c.POINTER(c.POINTER(wid)), c.POINTER(unsigned)], integer),
    ("XTranslateCoordinates", [ptr, wid, wid, integer, integer,
                               c.POINTER(integer), c.POINTER(integer), c.POINTER(wid)], integer),
    ("XQueryPointer", [ptr, wid, c.POINTER(wid), c.POINTER(wid),
                       *([c.POINTER(integer)] * 4), c.POINTER(unsigned)], integer),
    ("XFree", [ptr], integer),
):
    fn = getattr(x, name)
    fn.argtypes, fn.restype = args, result

# Windows can disappear between a bounded tree read and XGetWindowAttributes.
# Ignore only Xlib's default printer here; every required call checks status.
ErrorHandler = c.CFUNCTYPE(integer, ptr, ptr)
error = ErrorHandler(lambda *_: 0)
x.XSetErrorHandler.argtypes = [ErrorHandler]
x.XSetErrorHandler.restype = ptr
x.XSetErrorHandler(error)
root = x.XDefaultRootWindow(frame.display)
expected = [
    "source", "new", "plain", "image-owner", "proof-native.png?mode=%2B",
    "linked-evidence.png?source=1",
]
source_title = "Address fixture Image Owner"


def until(description, predicate):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        value = predicate()
        if value:
            return value
        time.sleep(0.12)
    raise AssertionError(description)


def host_is_active():
    return owned(win, pid) and xdo("getactivewindow") == str(win)


def title(label):
    return host_is_active() and xdo("getwindowname", win) == f"Symul | {label}"


def traffic():
    observed = ledger.read_text("ascii").splitlines()
    assert observed == expected, f"unexpected exact fixture ledger: {observed!r}"
    return True


def wait_favicon(origin, image):
    # The favicon must be the only following request, on the exact origin
    # and after the exact PNG navigation. Never normalize unknown requests.
    expected.append(image)
    shape = re.compile(
        rf"{origin}-favicon (GET /favicon[.]ico referer=(?:same-png|absent) dest=(?:image|absent))"
    )

    def received():
        observed = ledger.read_text("ascii").splitlines()
        if observed == expected[:-1] or observed == expected:
            return None
        if len(observed) == len(expected) + 1 and observed[:-1] == expected:
            match = shape.fullmatch(observed[-1])
            if match:
                return match
        raise AssertionError(f"{origin} navigation made an unexpected exact request: {observed!r}")

    try:
        match = until(f"{origin} navigation did not request its one exact favicon", received)
    except AssertionError as error:
        observed = ledger.read_text("ascii").splitlines()
        raise AssertionError(f"{error}; exact fixture ledger: {observed!r}") from error
    expected.append(match[0])
    assert traffic()
    return match[1]


def children(parent):
    returned_root, owner = wid(), wid()
    items, length = c.POINTER(wid)(), unsigned()
    if not x.XQueryTree(frame.display, parent, c.byref(returned_root), c.byref(owner),
                        c.byref(items), c.byref(length)):
        return []
    try:
        assert length.value <= 128, "not a bounded private X11 tree"
        return list(items[:length.value]) if items else []
    finally:
        if items:
            x.XFree(items)


def screen_position(window, a=0, b=0):
    rx, ry, child = integer(), integer(), wid()
    if not x.XTranslateCoordinates(frame.display, window, root, a, b,
                                   c.byref(rx), c.byref(ry), c.byref(child)):
        return None
    return rx.value, ry.value


def pointer(window):
    rr, child = wid(), wid()
    rx, ry, px, py, mask = integer(), integer(), integer(), integer(), unsigned()
    assert x.XQueryPointer(frame.display, window, *(c.byref(a)
                           for a in (rr, child, rx, ry, px, py, mask)))
    return child.value, rx.value, ry.value, mask.value


def mapped_popups():
    result = {}
    # Aura's owned native menu can be a root child rather than a child of
    # the client. This authenticated private display has one browser+WM.
    for xid in set(children(root) + children(win)) - {win}:
        attr = Attributes()
        if not x.XGetWindowAttributes(frame.display, xid, c.byref(attr)):
            continue
        # The source host is exactly 24-bit; Aura may use the private
        # display's optional 32-bit visual for a translucent popup border.
        if attr.map_state != 2 or not attr.override or attr.depth not in (24, 32):
            continue
        if not 40 <= attr.width <= 420 or not 24 <= attr.height <= 420:
            continue
        position = screen_position(xid)
        if position:
            result[xid] = (*position, attr.width, attr.height)
    return result


def native_line(xid, width, height, expected_caption):
    # One complete first-row label, not an arbitrary lower matching line.
    # Independently recapture bounded top crops; every accepted OCR box
    # must lie strictly within the real native popup pixels.
    for top, rows, scale in ((1, 27, 3), (5, 27, 4), (9, 27, 3)):
        if top + rows >= height:
            continue
        left, span = 5, width - 10
        pixels = frame.capture(xid, width, left, top, span, rows)
        raw = bytearray()
        for row in pixels:
            scan = bytes(v for p in row
                         for v in (((p >> 16) & 255, (p >> 8) & 255, p & 255) * scale))
            raw.extend(scan * scale)
        out = subprocess.run(
            ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7", "tsv"],
            input=f"P6\n{span*scale} {rows*scale}\n255\n".encode() + raw,
            capture_output=True, check=True, timeout=2,
        )
        words = [a for line in out.stdout.decode().splitlines()
                 if len(a := line.split("\t")) == 12 and a[0] == "5" and a[11].strip()]
        found = " ".join(re.findall("[a-z0-9]+", " ".join(a[11] for a in words).lower()))
        boxes = [tuple(int(a[k]) for k in range(6, 10)) for a in words]
        if found == expected_caption and boxes and all(
            0 < a < a+w < span*scale and 0 < b < b+h < rows*scale
            for a, b, w, h in boxes
        ):
            a, b, w, h = boxes[0]
            return left + (a+w//2)//scale, top + (b+h//2)//scale
    print(f"popup={xid} bounds={width}x{height} expected first row={expected_caption!r}; "
          f"last observed={locals().get('found', '<none>')!r}", file=sys.stderr)
    return None


def menu(point, painted, label):
    assert focused(win, pid) and title(source_title) and traffic()
    px, py = point
    assert all(p == painted for row in frame.capture(win, 600, px-3, py-3, 6, 6)
               for p in row), "the right-click surface is not the exact synthetic source"
    xdo("mousemove", "--window", win, px, py)
    anchor = screen_position(win, px, py)
    assert anchor and pointer(root)[1:] == (*anchor, 0)
    previous = set(mapped_popups())
    xdo("click", 3)

    def witnessed():
        if not title(source_title):
            return None
        suitable = [
            (xid, rect) for xid, rect in mapped_popups().items()
            if xid not in previous and min(abs(rect[0]-anchor[0]), abs(rect[0]+rect[2]-anchor[0])) <= 32
            and abs(rect[1]-anchor[1]) <= 32
        ]
        if len(suitable) != 1:
            return None
        xid, rect = suitable[0]
        target = native_line(xid, rect[2], rect[3], label)
        return (xid, rect, target) if target else None

    receipt = until(f"owned native popup lacks complete first row {label!r}", witnessed)
    assert traffic()
    return receipt


def dismiss(receipt):
    assert host_is_active()
    xdo("key", "--clearmodifiers", "Escape")
    until("native popup did not close without navigating",
          lambda: focused(win, pid) and title(source_title) and receipt[0] not in mapped_popups())
    assert traffic()


def select(receipt):
    xid, rect, target = receipt
    assert host_is_active() and mapped_popups().get(xid) == rect and traffic()
    point = rect[0]+target[0], rect[1]+target[1]
    xdo("mousemove", *point)
    assert host_is_active() and mapped_popups().get(xid) == rect
    hit = root
    chain = []
    for _ in range(6):
        hit, sx, sy, mask = pointer(hit)
        assert (sx, sy, mask) == (*point, 0)
        if hit == 0:
            break
        chain.append(hit)
    assert xid in chain, "pointer did not land on the exact menu window"
    xdo("click", 1)


def image_painted(base):
    if not focused(win, pid):
        return False
    rows = frame.capture(win, 600, 0, base, 600, 620-base)
    colors = ((0xE54153, 0xFCB42B), (0x47A2F0, 0x6DCA71))
    hits = []
    for y in range(0, len(rows)-79):
        # Pin an entire exact four-color raster, not the tab title or one
        # sampled pixel. A scaled, wrong or partial image cannot satisfy it.
        for left in range(0, len(rows[y])-119):
            if rows[y][left] != colors[0][0]:
                continue
            top = [colors[0][0]]*60 + [colors[0][1]]*60
            bottom = [colors[1][0]]*60 + [colors[1][1]]*60
            if (rows[y][left:left+120] == top and rows[y+79][left:left+120] == bottom
                    and all(rows[y+i][left:left+120] == (top if i < 40 else bottom)
                            for i in range(80))):
                hits.append((left, y))
    # On the original HTML the identical 120x80 PNG is at x=84
    # alongside a cyan and a purple image. Do not count that paint.
    return (len(hits) == 1 and hits[0][0] != 84
            and rows[155][272] != 0x37CBD2 and rows[155][427] != 0xB357D7)


try:
    assert focused(win, pid) and title(source_title) and traffic()
    deck = runpy.run_path(str(scripts / "linux-deck-paint.py"))["viewport_top"]
    def page_base():
        if frame.bounds(win) != (600, 620, 24):
            return None
        return deck(frame.capture(win, 600, 4, 0, 8, 190),
                    frame.capture(win, 600, 588, 0, 8, 190), 0x1D7358)

    base = until("missing exact loaded 600px synthetic image deck", page_base)
    assert 70 <= base <= 96, f"unexpected classic chrome edge: {base}"
    single, linked, inline, blank = (112, base+155), (272, base+155), (427, base+155), (170, base+290)

    print("Native image context: independently calibrate a stock typed PNG on a fresh origin.")
    xdo("key", "--clearmodifiers", "ctrl+t")
    until("stock PNG control did not open an exact new Start tab",
          lambda: focused(win, pid) and title("Start"))
    assert traffic()
    xdo("key", "--clearmodifiers", "ctrl+l", "ctrl+a")
    xdo("type", "--clearmodifiers", f"http://127.0.0.1:{stock_port}/proof-native.png?mode=%2B")
    assert host_is_active() and title("Start") and traffic()
    xdo("key", "--clearmodifiers", "Return")
    stock_favicon = wait_favicon("stock", "stock-png proof-native.png?mode=%2B")
    until("the independent stock top-level PNG did not paint its exact raster",
          lambda: not title("Start") and image_painted(base))
    print(f"Native image context: independent stock receipt: {stock_favicon}")
    assert traffic()
    xdo("key", "--clearmodifiers", "ctrl+w")
    until("closing the stock PNG control did not restore the exact HTML image owner",
          lambda: focused(win, pid) and title(source_title))
    assert frame.pixel(win, 600, *single) == 0xE54153 and traffic()

    print("Native image context: verify the real standalone label and dismiss without a request.")
    dismiss(menu(single, 0xE54153, "open image in a new tab"))

    print("Native image context: inline-only and blank surfaces keep the first stock command.")
    dismiss(menu(inline, 0xB357D7, "back"))
    dismiss(menu(blank, 0x1D7358, "back"))

    print("Native image context: select the unchanged link menu on an actual linked PNG.")
    select(menu(linked, 0x37CBD2, "open link in a new tab"))
    until("stock linked image did not open its anchor in a new tab without an opener",
          lambda: focused(win, pid) and title("Address fixture Linked Image Target"))
    expected.append("link-proof?mode=linked")
    assert traffic()
    xdo("key", "--clearmodifiers", "ctrl+w")
    until("closing the stock new tab did not restore the exact mounted source",
          lambda: focused(win, pid) and title(source_title))
    assert traffic()

    print("Native image context: exact popup selection opens the full standalone PNG once.")
    select(menu(single, 0xE54153, "open image in a new tab"))
    menu_favicon = wait_favicon("menu", "proof-native.png?mode=%2B")
    assert menu_favicon == stock_favicon, (
        f"menu favicon was not the independently measured stock shape: "
        f"{menu_favicon!r} != {stock_favicon!r}"
    )
    until("the expected standalone raster never painted after the exact second image GET",
          lambda: not title(source_title) and image_painted(base))
    assert traffic()
    xdo("key", "--clearmodifiers", "ctrl+shift+Tab")
    until("the original image owner did not survive as a separate live tab",
          lambda: focused(win, pid) and title(source_title))
    assert frame.pixel(win, 600, *single) == 0xE54153 and traffic()

    print("Native image context: six-tab cap retains the standalone source and hides the action.")

    def original_images():
        return (focused(win, pid) and title(source_title)
                and frame.pixel(win, 600, *single) == 0xE54153
                and frame.pixel(win, 600, *linked) == 0x37CBD2
                and frame.pixel(win, 600, *inline) == 0xB357D7)

    # The fresh window uses the default End placement. Each Ctrl+T must
    # transition from the original document to a new last Start tab.
    # The window's Ctrl+Tab accelerator wraps from that tab to the first
    # regardless of editor focus; Ctrl+1 is a BrowserView shortcut instead.
    for opened in range(1, 5):
        assert original_images() and traffic()
        xdo("key", "--clearmodifiers", "ctrl+t")
        until(f"blank {opened}/4 did not reach the exact owned Start tab",
              lambda: focused(win, pid) and title("Start"))
        assert traffic()
        xdo("key", "--clearmodifiers", "ctrl+Tab")
        try:
            until(f"blank {opened}/4 did not wrap back to the original HTML image owner",
                  original_images)
        except AssertionError as error:
            observed = xdo("getwindowname", win) if host_is_active() else "not active"
            raise AssertionError(f"{error}; owned window title: {observed!r}") from error
        assert traffic()
        if opened == 3:
            # Five live tabs are still below the cap: positively witness the
            # identical command on the same source, without opening it.
            dismiss(menu(single, 0xE54153, "open image in a new tab"))
    dismiss(menu(single, 0xE54153, "back"))
    # Carry only the verified complete ledger into the normal-close gate.
    verified_ledger.write_text("\n".join(expected) + "\n", encoding="ascii")
    print("Native standalone images: one open plus same stock favicon; linked, inline, blank, cap and Escape verified.")
finally:
    frame.close()
IMAGE

phase='image fixture normal close and exact final request ledger'
foreground "$window" && xdo key --clearmodifiers alt+F4 &&
  wait_until 12 browser_stopped && wait "$browser_pid" ||
  fail 'The image fixture did not close normally.'
browser_pid=''
! exists "$window" || fail 'The image host still exists after normal shutdown.'
stop_child "$fixture_pid"
fixture_pid=''
[[ -s "$scratch/image-requests-verified" ]] &&
  cmp -s -- "$scratch/image-requests-verified" "$scratch/requests" ||
  fail 'Unexpected request by image-fixture shutdown.'
