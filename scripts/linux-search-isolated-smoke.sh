#!/usr/bin/env bash
# Optional read-only-observed acceptance of a synthetic native search action.
# Namespace/mount setup and the reviewed disposable runner are external gates.
set +x
set -euo pipefail
umask 077
export LC_ALL=C
fail() { printf 'search isolated smoke: %s\n' "$1" >&2; exit 1; }
[[ $# == 4 ]] || fail 'usage: APP LIBCEF OUTER_NET_LINK OUTER_MNT_LINK'
app="$(realpath -e -- "$1")"
lib="$(realpath -e -- "$2")"
outer_net=$3
outer_mnt=$4
[[ "$(id -u)" != 0 && -x "$app" && -f "$lib" && "$(basename -- "$lib")" == libcef.so ]] ||
  fail 'unprivileged runner and a reviewed native build/runtime are required'
[[ "$outer_net" =~ ^net:\[[0-9]+\]$ && "$outer_mnt" =~ ^mnt:\[[0-9]+\]$ ]] ||
  fail 'outer namespace references are invalid'
inner_net="$(readlink /proc/self/ns/net)"
inner_mnt="$(readlink /proc/self/ns/mnt)"
[[ "$inner_net" != "$outer_net" && "$inner_mnt" != "$outer_mnt" ]] ||
  fail 'namespace is not demonstrably different from the outer runner'
for variable in DISPLAY XAUTHORITY WAYLAND_DISPLAY XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS \
  DBUS_SYSTEM_BUS_ADDRESS DBUS_STARTER_ADDRESS SSH_AUTH_SOCK GPG_AGENT_INFO \
  SYSTEMD_BUS_ADDRESS PIPEWIRE_REMOTE PULSE_SERVER AT_SPI_BUS_ADDRESS LD_PRELOAD LD_AUDIT LD_LIBRARY_PATH \
  http_proxy https_proxy all_proxy no_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY; do
  [[ -z "${!variable-}" ]] || fail 'inherited display, proxy or broker setting'
done
for fd in /proc/$$/fd/*; do
  target="$(readlink "$fd" 2>/dev/null || true)"
  [[ "$target" != socket:* ]] || fail 'inherited socket descriptor'
done
# Select the kernel mount backing an open directory descriptor. A target
# lookup alone can also return mounts which are hidden under the intended one.
python3 - <<'PY'
from contextlib import ExitStack
import os
from pathlib import Path
import re


class MountWitnessError(Exception):
    """A fixed categorical refusal, without mount IDs, paths or proc contents."""


def mount_id(data):
    keys = []
    for line in data.splitlines():
        key, separator, value = line.partition(b":")
        if key == b"mnt_id" and separator:
            keys.append(value.split())
    if len(keys) != 1 or len(keys[0]) != 1 or not keys[0][0].isdigit():
        raise MountWitnessError("mount_descriptor_unavailable")
    return int(keys[0][0])


def decode_mount_field(value):
    # mountinfo encodes space, tab, newline and backslash as octal escapes.
    return re.sub(rb"\\(040|011|012|134)",
                  lambda match: bytes([int(match[1], 8)]), value)


def verify_mounts(wanted, mountinfo):
    seen = set()
    for raw in mountinfo.splitlines():
        left, separator, right = raw.partition(b" - ")
        columns = left.split()
        if not columns or not columns[0].isdigit():
            raise MountWitnessError("mount_metadata_unreadable")
        identity = int(columns[0])
        if identity not in wanted:
            continue
        filesystem = right.split()
        if not separator or len(columns) < 6 or len(filesystem) < 3 or identity in seen:
            raise MountWitnessError("mount_metadata_unreadable")
        if decode_mount_field(columns[4]) != wanted[identity]:
            raise MountWitnessError("mount_exact_target_unverified")
        if filesystem[0] != b"tmpfs":
            raise MountWitnessError("mount_not_tmpfs")
        tags = {entry.partition(b":")[0] for entry in columns[6:]}
        if tags & {b"shared", b"master", b"propagate_from", b"unbindable"}:
            raise MountWitnessError("mount_not_private")
        seen.add(identity)
    if seen != wanted.keys():
        raise MountWitnessError("mount_descriptor_not_in_namespace")


def mount_gate():
    with ExitStack() as cleanup:
        descriptors = {}
        for target in (b"/tmp", b"/run"):
            fd = os.open(target, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC)
            cleanup.callback(os.close, fd)
            identity = mount_id(Path(f"/proc/self/fdinfo/{fd}").read_bytes())
            if identity in descriptors:
                raise MountWitnessError("mount_distinct_targets_unverified")
            descriptors[identity] = target
        verify_mounts(descriptors, Path("/proc/self/mountinfo").read_bytes())


try:
    mount_gate()
except MountWitnessError as error:
    raise SystemExit(f"search isolated smoke: {error}")
except (OSError, ValueError, OverflowError):
    raise SystemExit("search isolated smoke: mount_witness_unavailable")
PY
[[ "$(realpath -e /var/run)" == /run ]] || fail 'unexpected /var/run broker path'
[[ -z "$(find /tmp /run -xdev -type s -print -quit)" ]] || fail 'pre-existing runtime socket'
for candidate in /var/lib/sss/pipes/nss /var/lib/sss/pipes/pam /var/lib/samba/winbindd_privileged/pipe; do
  [[ ! -S "$candidate" ]] || fail 'pre-existing host authentication broker'
done
for tool in ip Xvfb xauth xdotool xclip openbox python3 timeout sha256sum; do
  command -v "$tool" >/dev/null || fail 'required local diagnostic tool unavailable'
done
[[ "$(sha256sum -- "$lib" | cut -d ' ' -f 1)" == \
  734487a56fba9e85ab80a83c31afb69b97edece7fe68fbb528a7fe78dc342b16 ]] ||
  fail 'pinned CEF library digest does not match'
runtime="$(dirname -- "$lib")"
[[ -f "$runtime/resources.pak" && -d "$runtime/locales" ]] || fail 'CEF resources are incomplete'

network_gate() {
  python3 - "$inner_net" "$inner_mnt" <<'PY'
import ipaddress
import json
import os
import subprocess
import sys

def ip(*args):
    return json.loads(subprocess.check_output(["ip", "-j", *args], timeout=3))

try:
    if (os.readlink("/proc/self/ns/net"), os.readlink("/proc/self/ns/mnt")) != tuple(sys.argv[1:]):
        raise ValueError
    status = dict(line.split(":", 1) for line in open("/proc/self/status") if ":" in line)
    if os.geteuid() == 0 or any(int(status[k].strip(), 16) for k in (
        "CapInh", "CapPrm", "CapEff", "CapAmb"
    )):
        raise ValueError
    interfaces = ip("address", "show")
    if len(interfaces) != 1 or interfaces[0]["ifname"] != "lo":
        raise ValueError
    if not {"UP", "LOOPBACK"}.issubset(interfaces[0]["flags"]):
        raise ValueError
    bound = [ipaddress.ip_address(row["local"]) for row in interfaces[0]["addr_info"]]
    if ipaddress.ip_address("127.0.0.1") not in bound or not all(x.is_loopback for x in bound):
        raise ValueError
    for family in ("-4", "-6"):
        for row in ip(family, "route", "show", "table", "all"):
            if row.get("dst") == "default" or row.get("dev") != "lo" or "gateway" in row:
                raise ValueError
except (OSError, ValueError, KeyError, subprocess.SubprocessError):
    raise SystemExit(1)
PY
}
network_gate || fail 'non-root no-capability loopback/route preflight failed'
scratch="$(mktemp -d /tmp/symul-search.XXXXXXXX)"
browser='' fixture='' wm='' xvfb=''
cleanup() {
  local prior=$? pid running
  running="$(jobs -pr)"
  for pid in "$browser" "$wm" "$fixture" "$xvfb"; do
    if [[ -n "$pid" ]] && grep -Fxq "$pid" <<< "$running"; then
      kill "$pid" 2>/dev/null || true
    fi
  done
  for _ in {1..20}; do
    running="$(jobs -pr)"
    [[ -z "$running" ]] && break
    sleep .05
  done
  running="$(jobs -pr)"
  for pid in "$browser" "$wm" "$fixture" "$xvfb"; do
    if [[ -n "$pid" ]]; then
      if grep -Fxq "$pid" <<< "$running"; then kill -KILL "$pid" 2>/dev/null || true; fi
      wait "$pid" 2>/dev/null || true
    fi
  done
  rm -rf -- "$scratch"
  return "$prior"
}
trap cleanup EXIT
trap 'exit 1' INT TERM
export HOME="$scratch/home" TMPDIR="$scratch/tmp" XDG_CONFIG_HOME="$scratch/cfg" \
  XDG_CACHE_HOME="$scratch/cache" XDG_DATA_HOME="$scratch/data" XDG_STATE_HOME="$scratch/state" \
  XDG_RUNTIME_DIR="$scratch/xdg"
mkdir -- "$HOME" "$TMPDIR" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_DATA_HOME" \
  "$XDG_STATE_HOME" "$XDG_RUNTIME_DIR"
export DISPLAY=:77 XAUTHORITY="$scratch/auth"
: >"$XAUTHORITY"
cookie="$(python3 -c 'import secrets; print(secrets.token_hex(16))')"
# Cookie goes over stdin, not a command argument or test output.
printf 'add %s MIT-MAGIC-COOKIE-1 %s\n' "$DISPLAY" "$cookie" |
  xauth -q -f "$XAUTHORITY" >"$scratch/xauth.log" 2>&1 || fail 'could not set private X authentication'
unset cookie
Xvfb "$DISPLAY" -screen 0 1280x800x24 -nolisten tcp -auth "$XAUTHORITY" \
  </dev/null >"$scratch/xvfb.log" 2>&1 &
xvfb=$!
for _ in {1..50}; do
  if [[ -S /tmp/.X11-unix/X77 ]] && timeout 2 xdotool getdisplaygeometry >/dev/null 2>&1; then break; fi
  kill -0 "$xvfb" 2>/dev/null || fail 'private X server exited'
  sleep .1
done
[[ -S /tmp/.X11-unix/X77 ]] || fail 'private X socket unavailable'
python3 - "$xvfb" <<'PY' || fail 'private X server identity/authentication unverified'
import os
import socket
import stat
import struct
import sys

info = os.stat(os.environ["XAUTHORITY"])
assert info.st_uid == os.geteuid() and stat.S_ISREG(info.st_mode) and info.st_mode & 0o077 == 0
with socket.socket(socket.AF_UNIX) as local:
    local.settimeout(2)
    local.connect("/tmp/.X11-unix/X77")
    pid, uid, _gid = struct.unpack("3i", local.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
    assert (pid, uid) == (int(sys.argv[1]), os.geteuid())
PY
if env XAUTHORITY="$scratch/no-cookie" timeout 2 xdotool getdisplaygeometry >/dev/null 2>&1; then
  fail 'unauthenticated X access was not rejected'
fi
openbox --sm-disable </dev/null >"$scratch/wm.log" 2>&1 &
wm=$!

python3 - "$scratch/port" "$scratch/requests" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
import threading

port, requests = map(Path, sys.argv[1:])
lock = threading.Lock()
class Local(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass
    def do_GET(self):
        path = self.path if self.path in {"/first", "/second", "/favicon.ico"} else "unexpected"
        with lock, requests.open("a", encoding="ascii") as data:
            print(path, file=data)
        if path in {"/first", "/second"}:
            title = "Search Isolation First" if path == "/first" else "Search Isolation Second"
            body = (f"<!doctype html><meta charset=utf-8><title>{title}</title>"
                    "<style>html{background:#19a477}body{margin:24px}</style>"
                    "<h1>Disposable Symul test</h1><p>Local static document.</p>").encode("ascii")
            self.send_response(200)
        else:
            body = b""
            self.send_response(204 if path == "/favicon.ico" else 404)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if body:
            self.wfile.write(body)
with ThreadingHTTPServer(("127.0.0.1", 0), Local) as server:
    port.write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
fixture=$!
for _ in {1..50}; do
  [[ -s "$scratch/port" ]] && break
  kill -0 "$fixture" 2>/dev/null || fail 'loopback fixture exited'
  sleep .1
done
[[ -s "$scratch/port" ]] || fail 'loopback fixture not ready'
port="$(cat "$scratch/port")"
[[ "$port" =~ ^[0-9]{1,5}$ ]] || fail 'loopback port invalid'
first="http://127.0.0.1:$port/first"
second="http://127.0.0.1:$port/second"
# Direct exec preserves PID and closes excess descriptors. The only start URL
# is loopback; the accept button is the sole source of the provider URL.
python3 - "$app" "$lib" "$first" >"$scratch/browser.log" 2>&1 <<'PY' &
import os
import resource
import sys

app, library, loopback = sys.argv[1:]
os.dup2(os.open("/dev/null", os.O_RDONLY), 0)
limit = resource.getrlimit(resource.RLIMIT_NOFILE)[0]
os.closerange(3, limit if limit != resource.RLIM_INFINITY else 1048576)
env = {key: os.environ[key] for key in ("PATH", "HOME", "TMPDIR", "DISPLAY", "XAUTHORITY",
        "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR")}
env.update(LC_ALL="C", SYMUL_CHROME_THEME="light", LD_PRELOAD=library,
           SYMUL_CEF_RESOURCES=os.path.dirname(library))
os.execve(app, [app, f"--start-url={loopback}"], env)
PY
browser=$!
title() { timeout 3 xdotool getwindowname "$window" 2>/dev/null || true; }
owned() {
  [[ "$(timeout 3 xdotool getwindowpid "$window" 2>/dev/null)" == "$browser" &&
    "$(timeout 3 xdotool getactivewindow 2>/dev/null)" == "$window" ]]
}
window=''
for _ in {1..100}; do
  while read -r candidate; do
    if [[ "$candidate" =~ ^[0-9]+$ &&
      "$(timeout 3 xdotool getwindowname "$candidate" 2>/dev/null || true)" == \
      'Symul | Search Isolation First' ]]; then window="$candidate"; break; fi
  done < <(timeout 3 xdotool search --onlyvisible --pid "$browser" 2>/dev/null || true)
  [[ -n "$window" ]] && break
  kill -0 "$browser" 2>/dev/null || fail 'sandboxed browser exited before fixture'
  sleep .1
done
[[ -n "$window" ]] || fail 'no owned native fixture window'
timeout 5 xdotool windowactivate --sync "$window" >/dev/null 2>&1 ||
  fail 'fixture window could not take native focus'
owned || fail 'window identity or focus does not match'
[[ "$(readlink "/proc/$browser/ns/net")" == "$inner_net" ]] || fail 'browser namespace differs'
key() {
  owned || fail 'native action would target a different window'
  timeout 4 xdotool key --clearmodifiers "$@" >/dev/null 2>&1 || fail 'native key input failed'
}
click() {
  owned || fail 'native action would target a different window'
  timeout 4 xdotool mousemove --window "$window" "$1" "$2" click 1 >/dev/null 2>&1 ||
    fail 'native pointer input failed'
}
type_text() {
  owned || fail 'native action would target a different window'
  timeout 4 xdotool type --clearmodifiers -- "$1" >/dev/null 2>&1 || fail 'native typing failed'
}
wait_title() {
  for _ in {1..70}; do
    [[ "$(title)" == "$1" ]] && return 0
    sleep .1
  done
  fail 'local fixture title was not observed'
}
native_copy() {
  printf 'symul-private-clipboard-sentinel' | timeout 3 xclip -selection clipboard -loops 1 -in \
    >/dev/null 2>&1 || fail 'could not seed the private clipboard'
  key ctrl+a ctrl+c
  printf '%s' "$1" >"$scratch/expected"
  for _ in {1..12}; do
    if timeout 1 xclip -selection clipboard -out -target UTF8_STRING \
      >"$scratch/copied" 2>/dev/null &&
      cmp -s "$scratch/expected" "$scratch/copied"; then return 0; fi
    sleep .1
  done
  return 1
}
address_is() { key ctrl+l; native_copy "$1"; }
deck() {
  python3 - "$window" <<'PY'
import ctypes as c
import sys
x = c.CDLL("libX11.so.6")
p, ul, ui, i = c.c_void_p, c.c_ulong, c.c_uint, c.c_int
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], p
x.XCloseDisplay.argtypes = [p]
x.XGetGeometry.argtypes = [p, ul, c.POINTER(ul), c.POINTER(i), c.POINTER(i),
                          c.POINTER(ui), c.POINTER(ui), c.POINTER(ui), c.POINTER(ui)]
x.XGetImage.argtypes = [p, ul, i, i, ui, ui, ul, i]
x.XGetImage.restype = p
x.XGetPixel.argtypes, x.XGetPixel.restype = [p, i, i], ul
x.XDestroyImage.argtypes = [p]
display, xid = x.XOpenDisplay(None), int(sys.argv[1])
if not display:
    raise SystemExit(1)
try:
    root, left, top, width, height, border, depth = ul(), i(), i(), ui(), ui(), ui(), ui()
    if not x.XGetGeometry(display, xid, *[c.byref(value) for value in (
        root, left, top, width, height, border, depth
    )]) or width.value < 600 or height.value < 400 or depth.value != 24:
        raise SystemExit(1)
    image = x.XGetImage(display, xid, width.value - 55, 35, 1, 275, ul(-1), 2)
    if not image:
        raise SystemExit(1)
    try:
        for y in range(261):
            if all(x.XGetPixel(image, 0, y + j) & 0xffffff == 0x19a477 for j in range(8)):
                print(width.value, y + 35)
                break
        else:
            raise SystemExit(1)
    finally:
        x.XDestroyImage(image)
finally:
    x.XCloseDisplay(display)
PY
}
await_deck() {
  local mode="$1" value w y
  for _ in {1..45}; do
    if value="$(deck 2>/dev/null)"; then
      read -r w y <<< "$value"
      if [[ "$mode" == new ]] ||
        [[ "$mode" == open && "$w" == "$width" && "$y" -ge "$((baseline + 65))" ]] ||
        [[ "$mode" == closed && "$w" == "$width" && "$y" == "$baseline" ]]; then
        printf '%s %s\n' "$w" "$y"
        return 0
      fi
    fi
    sleep .1
  done
  return 1
}
requests_are() {
  python3 - "$scratch/requests" "$1" <<'PY'
from collections import Counter
from pathlib import Path
import sys
seen = Counter(Path(sys.argv[1]).read_text().splitlines())
seen.pop("/favicon.ico", None)
raise SystemExit(0 if seen == Counter({"/first": 1, **({"/second": 1} if sys.argv[2] == "two" else {})}) else 1)
PY
}
renderer_proof() {
  python3 - "$browser" "$inner_net" <<'PY'
from pathlib import Path
import os
import sys

parent = int(sys.argv[1])
def status(pid):
    return dict(line.split(":", 1) for line in Path(f"/proc/{pid}/status").read_text().splitlines()
                if ":" in line)
try:
    main = status(parent)
    uid = [str(os.geteuid())] * 4
    if main["Uid"].split() != uid or os.readlink(f"/proc/{parent}/ns/net") != sys.argv[2]:
        raise ValueError
    if any(int(main[key].strip(), 16) for key in ("CapPrm", "CapEff", "CapAmb")):
        raise ValueError
    queue, visited, renderers = [parent], set(), 0
    forbidden = {b"--no-sandbox", b"--disable-seccomp-filter-sandbox", b"--disable-namespace-sandbox"}
    while queue and len(visited) < 64:
        pid = queue.pop()
        if pid in visited:
            continue
        visited.add(pid)
        try:
            base = Path(f"/proc/{pid}")
            args = (base / "cmdline").read_bytes().split(b"\0")
            if {arg.partition(b"=")[0] for arg in args} & forbidden:
                raise ValueError
            if b"--type=renderer" in args:
                row = status(pid)
                if row["Uid"].split() != uid or row.get("Seccomp", "").strip() != "2":
                    raise ValueError
                if "Seccomp_filters" in main and int(row["Seccomp_filters"]) <= int(main["Seccomp_filters"]):
                    raise ValueError
                renderers += 1
            for tasks in (base / "task").glob("*/children"):
                try:
                    queue.extend(int(child) for child in tasks.read_text().split())
                except FileNotFoundError:
                    pass
        except FileNotFoundError:
            if pid == parent:
                raise
    if queue or not renderers:
        raise ValueError
except (OSError, ValueError, KeyError):
    raise SystemExit(1)
PY
}
renderer_proof || fail 'normal CEF renderer sandbox evidence unavailable'
dimensions="$(await_deck new)" || fail 'first fixture did not paint'
read -r width baseline <<< "$dimensions"

# Legacy address editing remains text-only; an unknown phrase is not a search.
address_is "$first" || fail 'initial native address could not be copied exactly'
type_text 'Local draft only'
key ctrl+k
native_copy 'Local draft only' || fail 'page shortcut stole the active address draft'
key Return Escape
address_is "$first" || fail 'address editor treated a local draft as navigation'
requests_are one || fail 'legacy address editing changed local requests'
click 500 "$((baseline + 200))"

# With no selected provider, typing and Enter do not leave the native panel or
# create a tab; copy the actual focused query to prove input reached it.
key ctrl+k
await_deck open >/dev/null || fail 'native search panel did not appear'
click 250 "$((baseline + 48))"
type_text 'Unselected fixture'
native_copy 'Unselected fixture' || fail 'unselected query editor did not receive input'
key Return
await_deck open >/dev/null || fail 'unselected provider submitted or dismissed'
key Escape
await_deck closed >/dev/null || fail 'Escape did not return to the source view'
requests_are one || fail 'unselected typing or cancel changed local requests'
key ctrl+Tab
address_is "$first" || fail 'unselected typing created another active tab'

# Add an independent known source through real native controls, then switch
# away while the panel has an unsent selected-provider draft.
key ctrl+t
wait_title 'Symul | Start'
key ctrl+l
type_text "$second"
key Return
wait_title 'Symul | Search Isolation Second'
key ctrl+Tab
wait_title 'Symul | Search Isolation First'
click 500 "$((baseline + 200))"
key ctrl+k
await_deck open >/dev/null || fail 'search panel could not reopen from first source'
click 57 "$((baseline + 17))"
click 250 "$((baseline + 48))"
type_text 'Stale source fixture'
native_copy 'Stale source fixture' || fail 'selected query editor did not receive input'
key ctrl+Tab
wait_title 'Symul | Search Isolation Second'
await_deck closed >/dev/null || fail 'in-flight draft was not dismissed on source change'
key Return
key ctrl+Tab
wait_title 'Symul | Search Isolation First'
requests_are two || fail 'source switch changed local requests'
click 500 "$((baseline + 200))"
key ctrl+k
await_deck open >/dev/null || fail 'search panel could not reopen for explicit submission'
click 57 "$((baseline + 17))"
click 250 "$((baseline + 48))"
query='A+b & symul'
type_text "$query"
native_copy "$query" || fail 'explicit fixture query not in the native field'
await_deck open >/dev/null || fail 'typing selected provider caused early navigation'
requests_are two || fail 'typing selected provider changed local requests'
network_gate || fail 'namespace changed before explicit search'
click "$((width - 48))" "$((baseline + 48))"

# Check real newly active tab independently: it must be after both distinct
# synthetic tabs in the cycle. Re-activate it to synchronize the CEF main-frame
# URL after an offline error commit instead of requiring OnAddressChange.
expected='https://duckduckgo.com/?q=A%2Bb+%26+symul'
found=''
for _ in {1..10}; do
  sleep .45
  key ctrl+Tab
  wait_title 'Symul | Search Isolation First'
  key ctrl+Tab
  wait_title 'Symul | Search Isolation Second'
  key ctrl+Tab
  if address_is "$expected"; then found=yes; break; fi
  # Next cycle must start from page focus, not an active address draft.
  key Escape
done
[[ "$found" == yes ]] || fail 'exact canonical native Address of offline result was not observed'
requests_are two || fail 'positive search altered the synthetic loopback fixture'
renderer_proof || fail 'native renderer sandbox proof was lost'
network_gate || fail 'namespace changed during isolated smoke'
key Escape
key alt+F4
for _ in {1..50}; do
  if ! kill -0 "$browser" 2>/dev/null; then
    wait "$browser" || fail 'fixture browser did not close normally'
    browser=''
    break
  fi
  sleep .1
done
[[ -z "$browser" ]] || fail 'native close did not exit'
printf '%s\n' 'Native search submitted the exact offline Address in owned Xvfb; no direct IP egress or configured broker. No provider response tested.'
