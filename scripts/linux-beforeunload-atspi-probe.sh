#!/usr/bin/env bash
# Observe a synthetic native modal in a private D-Bus + Xvfb only. Never
# activate an accessibility object or direct input to a modal button.
set -euo pipefail

refuse() { printf '%s\n' "$1" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  refuse 'PRODUCT_BINARY_OR_PINNED_RUNTIME_UNAVAILABLE'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n ${XAUTHORITY:-} &&
  ${DBUS_SESSION_BUS_ADDRESS:-} == unix:* && "$UID" != 0 ]] ||
  refuse 'OWNED_DBUS_XVFB_REQUIRED'

src="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
runtime="$(dirname -- "$2")"
product=$1
libcef=$2
preview="$src/run-linux-preview.sh"
wm_helper="$src/linux-offline-x11-ready.py"
witness="$src/linux-beforeunload-witness.py"
observe="$src/linux-beforeunload-atspi-observe.py"
arm_paint="$src/linux-beforeunload-atspi-arm-paint.py"
for tool in timeout xdotool openbox gdbus readelf ldd; do
  command -v "$tool" >/dev/null || refuse 'DIAGNOSTIC_DEPENDENCY_UNAVAILABLE'
done
[[ -x /usr/bin/python3 && -x "$preview" && -r "$wm_helper" &&
  -r "$witness" && -r "$observe" && -r "$arm_paint" ]] || refuse 'DIAGNOSTIC_HELPER_UNAVAILABLE'
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$product" "$runtime" >/dev/null ||
  refuse 'PINNED_RUNTIME_NOT_VERIFIED'

# The pinned dynamic artifact is the input. A direct dependency and a
# transitive/dynamically loaded bridge are distinct, so log both observations
# but do not infer AT-SPI registration from the dependency list.
if dynamic="$(env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout -k 2s 20s readelf -d "$libcef" 2>/dev/null)"; then
  printf 'BEFOREUNLOAD_AX_PREFLIGHT readelf_status=0\n'
else
  readelf_status=$?
  printf 'BEFOREUNLOAD_AX_PREFLIGHT readelf_status=%d\n' "$readelf_status" >&2
  refuse 'PINNED_RUNTIME_DYNAMIC_TABLE_UNAVAILABLE'
fi
if loader="$(env -u LD_PRELOAD LD_LIBRARY_PATH="$runtime" timeout -k 2s 20s ldd "$libcef" 2>/dev/null)"; then
  printf 'BEFOREUNLOAD_AX_PREFLIGHT ldd_status=0\n'
else
  ldd_status=$?
  printf 'BEFOREUNLOAD_AX_PREFLIGHT ldd_status=%d\n' "$ldd_status" >&2
  refuse 'PINNED_RUNTIME_DEPENDENCIES_UNAVAILABLE'
fi
if grep -q 'not found' <<< "$loader"; then refuse 'PINNED_RUNTIME_DEPENDENCY_MISSING'; fi
atk_direct=no bridge_resolved=no
if grep -q 'NEEDED.*libatk-1\.0\.so' <<< "$dynamic"; then atk_direct=yes; fi
if grep -q 'libatk-bridge-2\.0\.so.*=>' <<< "$loader"; then bridge_resolved=yes; fi
printf 'BEFOREUNLOAD_AX_RUNTIME atk_direct=%s atk_bridge_resolved=%s\n' "$atk_direct" "$bridge_resolved"
if ! timeout -k 1s 5s /usr/bin/python3 -B -c \
  'import gi; gi.require_version("Atspi", "2.0"); from gi.repository import Atspi'; then
  refuse 'NO_BRIDGE_CLIENT'
fi
if ! timeout -k 1s 5s gdbus call --session \
  --dest org.a11y.Bus --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress >/dev/null 2>&1
then
  refuse 'NO_BRIDGE_SESSION'
fi

scratch="$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-unload-ax.XXXXXX")"
browser_pid='' server_pid='' wm_pid=''
export TMPDIR="$scratch" LANG=C.UTF-8 LC_ALL=C.UTF-8

stop_owned() {
  local pid="$1"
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
  local rc=$?
  trap - EXIT
  # Teardown is process cleanup only. Killing an owned fixture with a modal
  # remains open is never proof of a real Cancel or Leave choice.
  stop_owned "$browser_pid"
  stop_owned "$server_pid"
  stop_owned "$wm_pid"
  rm -rf -- "$scratch"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

xdo() { timeout -k 1s 3s xdotool "$@"; }
wait_until() {
  local budget="$1"
  shift
  local end=$((SECONDS + budget))
  while (( SECONDS < end )); do
    if "$@"; then return 0; fi
    sleep 0.15
  done
  return 1
}

ready="$scratch/wm.ready"
env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout -k 3s 160s \
  /usr/bin/python3 -B "$wm_helper" start "$ready" "$(type -P openbox)" >"$scratch/wm.log" 2>&1 &
wm_pid=$!
wm_ready() {
  local owner
  kill -0 "$wm_pid" 2>/dev/null && [[ -s "$ready" ]] || return 1
  owner="$(cat -- "$ready")"
  [[ "$owner" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  timeout -k 1s 2s /usr/bin/python3 -B "$wm_helper" verify "$owner" >/dev/null 2>&1
}
wait_until 27 wm_ready || refuse 'OWNED_WM_NOT_READY'

/usr/bin/python3 -B -u - "$scratch" >"$scratch/server.log" 2>&1 <<'PAGE' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

directory = Path(sys.argv[1])
page = b"""
<!doctype html><meta charset=utf-8><title>AX Beforeunload Ready</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22/%3E">
<style>
  html {background:#f9fbfd;color:#222;}
  #arm {appearance:none;position:fixed;left:min(16vw,72px);top:96px;
        width:min(68vw,280px);height:48px;border:0;border-radius:0;
        background:#c3317e;color:white;font:20px sans-serif;}
</style>
<h1>Disposable beforeunload accessibility witness</h1>
<button id="arm" type="button">Arm test</button>
<script>
const arm = document.getElementById("arm");
arm.addEventListener("click", event => {
  if (event.currentTarget !== arm || !event.isTrusted
      || navigator.userActivation?.hasBeenActive !== true
      || document.title !== "AX Beforeunload Ready") return;
  addEventListener("beforeunload", attempt => {
    attempt.preventDefault();
    attempt.returnValue = "synthetic fixture";
  });
  document.title = "Beforeunload Trusted Arm";
});
</script>
"""


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        if (self.path != "/symul-beforeunload-ax"
                or self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}"):
            print("unexpected", flush=True)
            self.send_error(409)
            return
        print("document", flush=True)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(page)))
        self.end_headers()
        self.wfile.write(page)


with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    (directory / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PAGE
server_pid=$!
wait_until 8 test -s "$scratch/port" || refuse 'SYNTHETIC_LOOPBACK_UNAVAILABLE'
port="$(cat -- "$scratch/port")"
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) ||
  refuse 'SYNTHETIC_LOOPBACK_PORT_INVALID'

# Opt-in is process-local to the stock browser and sets no persistent prefs.
# The normal preview helper validates/execs the pinned runtime with the sandbox.
env -u LD_LIBRARY_PATH -u LD_PRELOAD ACCESSIBILITY_ENABLED=1 \
  "$preview" "$product" "$runtime" "--start-url=http://127.0.0.1:$port/symul-beforeunload-ax" \
  >"$scratch/browser.log" 2>&1 &
browser_pid=$!

one_get() { [[ "$(cat -- "$scratch/server.log")" == document ]]; }
original=''
before=''
find_original() {
  local -a matches
  mapfile -t matches < <(xdo search --all --onlyvisible --pid "$browser_pid" \
    --name '^Symul \| AX Beforeunload Ready$' 2>/dev/null || true)
  [[ ${#matches[@]} == 1 && ${matches[0]} =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  original="${matches[0]}"
}
owns_foreground() {
  [[ "$(xdo getwindowpid "$original" 2>/dev/null)" == "$browser_pid" &&
    "$(xdo getactivewindow 2>/dev/null)" == "$original" &&
    "$(xdo getwindowfocus 2>/dev/null)" == "$original" ]]
}
armed() {
  owns_foreground &&
    [[ "$(xdo getwindowname "$original" 2>/dev/null)" == 'Symul | Beforeunload Trusted Arm' ]]
}

# Creation phase alone exercises the ordinary page/WM. No input can be sent
# after the exact modal exists below. Never force or repair keyboard focus.
wait_until 20 find_original && wait_until 8 owns_foreground && one_get ||
  refuse 'OWNED_FOREGROUND_ARTICLE_NOT_READY'
measure_arm() {
  local result
  result="$(timeout -k 1s 6s /usr/bin/python3 -B "$arm_paint" "$original" "$browser_pid" \
    2>"$scratch/arm-paint.log")" || return 1
  [[ "$result" =~ ^[0-9]{1,4}([[:space:]][0-9]{1,4}){5}$ ]] || return 1
  arm_measurement="$result"
}
wait_until 8 measure_arm || refuse 'OWNED_SYNTHETIC_ARM_NOT_PAINTED'
arm_initial="$arm_measurement"
read -r arm_x arm_y _ _ _ _ <<< "$arm_initial"
owns_foreground && one_get && xdo mousemove --window "$original" "$arm_x" "$arm_y" ||
  refuse 'OWNED_SYNTHETIC_ARM_POINTER_UNAVAILABLE'
measure_arm && [[ "$arm_measurement" == "$arm_initial" ]] && owns_foreground && one_get ||
  refuse 'OWNED_SYNTHETIC_ARM_PAINT_CHANGED'
timeout -k 1s 3s /usr/bin/python3 -B "$witness" --verify-pointer "$original" "$arm_x" "$arm_y" ||
  refuse 'OWNED_SYNTHETIC_ARM_POINTER_MISROUTED'
# The only click in this diagnostic is the measured fixture-page arm. There
# is no native dialog yet and no path to send either of its button actions.
xdo click 1 && wait_until 8 armed || refuse 'TRUSTED_PAGE_ARM_NOT_RECEIVED'
printf '%s\n' 'BEFOREUNLOAD_AX_SETUP trusted_painted_page_arm=yes'
before="$(timeout -k 1s 5s /usr/bin/python3 -B "$witness" \
  --before-close "$original" "$browser_pid" 'Symul | Beforeunload Trusted Arm')" ||
  refuse 'PRE_CLOSE_OWNERSHIP_UNVERIFIED'
[[ "$before" == "$original" ]] && owns_foreground && one_get ||
  refuse 'PRE_CLOSE_EXACT_XID_UNVERIFIED'
xdo key --clearmodifiers alt+F4 || refuse 'PHYSICAL_CLOSE_REQUEST_FAILED'

# Observation phase: never call any AT-SPI action or input delivery API.
modal=''
modal_ready() {
  modal="$(xdo getactivewindow 2>/dev/null)" || return 1
  [[ "$modal" =~ ^[1-9][0-9]{0,9}$ && "$modal" != "$original" ]] || return 1
  local relation
  relation="$(timeout -k 1s 5s /usr/bin/python3 -B "$witness" --own-modal \
    "$original" "$browser_pid" 'Symul | Beforeunload Trusted Arm' "$before" "$modal" 2>/dev/null)" ||
    return 1
  [[ "$relation" == wm-transient || "$relation" == isolated-causal-no-transient ]]
}
wait_until 12 modal_ready && one_get || refuse 'X11_OWNED_MODAL_UNAVAILABLE'

last=''
previous=''
for _ in {1..5}; do
  # Fresh client instances avoid deriving stability from one AT-SPI cache.
  last="$(timeout -k 1s 7s /usr/bin/python3 -B "$observe" \
    "$original" "$browser_pid" "$before" "$modal" 2>/dev/null)" || last=AX_READ_TIMEOUT
  if [[ "$last" =~ ^TWO_CONTROLS[[:space:]][0-9,]+[[:space:]][0-9,]+[[:space:]][0-9,]+$ &&
    "$last" == "$previous" ]] && one_get; then
    printf 'BEFOREUNLOAD_AX_RESULT %s\n' "$last"
    exit 0
  fi
  previous="$last"
  sleep 0.20
done
phase_failure='^AX_RECEIPT_UNAVAILABLE:(APP_ROOT|MODAL_TREE|MODAL_GEOMETRY|CONTROL_TREE|CONTROL_GEOMETRY):(CHILD_LIMIT|CHILD_CHANGED|QUEUE_LIMIT|NODE_LIMIT|NO_COMPONENT|NO_EXTENT|API_MISSING|API_TYPE|DBUS|UNCLASSIFIED)$'
if [[ "$last" =~ $phase_failure ]]; then
  printf 'BEFOREUNLOAD_AX_RESULT %s\n' "$last"
else
  case "$last" in
    NO_BRIDGE|NO_APP|NO_MODAL|GEOMETRY_UNBOUND|CONTROL_PAIR_UNAVAILABLE|X11_OWNER_UNVERIFIED|AX_READ_TIMEOUT)
      printf 'BEFOREUNLOAD_AX_RESULT %s\n' "$last"
      ;;
    *) printf '%s\n' 'BEFOREUNLOAD_AX_RESULT UNSTABLE_OR_INVALID_RECEIPT' ;;
  esac
fi
exit 1
