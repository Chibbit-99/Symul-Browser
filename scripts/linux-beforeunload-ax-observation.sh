#!/usr/bin/env bash
# Detached probe only: no BeforeUnload response, Escape, or post-Return input.
set -euo pipefail
umask 077
exec 2>/dev/null
finish() { printf '%s\n' "$1"; exit 2; }
fail() { finish "$1"; }
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
observe="$here/linux-beforeunload-ax-observer.py"
wm_probe="$here/linux-offline-x11-ready.py"
[[ -f $observe && -f $wm_probe ]] || fail NO_GO_MISSING_HELPERS
(( UID != 0 && UID == EUID )) || fail NO_GO_NONORDINARY_UID

if [[ ${1:-} != --private-fixture ]]; then
  (( $# == 2 )) || fail NO_GO_USAGE
  for tool in dbus-daemon gdbus openbox xauth xdotool xprop xwininfo xvfb-run Xvfb timeout realpath; do
    command -v "$tool" >/dev/null || fail NO_GO_PREREQUISITES
  done
  bin=$(realpath -e -- "$1") && lib=$(realpath -e -- "$2") &&
    [[ $bin == /*/symul && -x $bin && $lib == /*/libcef.so && -f $lib ]] || fail NO_GO_EXACT_ARTIFACT_PATH
  [[ -f ${lib%/*}/resources.pak && -d ${lib%/*}/locales ]] || fail NO_GO_CEF_RESOURCES
  work=$(mktemp -d /tmp/symul-modal-test.XXXXXXXX)
  mkdir -m 700 "$work"/{home,tmp,cache,config,data,state,run}
  bus_pid=''
  cleanup_outer() {
    if [[ -n $bus_pid ]] && jobs -pr | grep -Fxq "$bus_pid"; then
      kill "$bus_pid" >/dev/null 2>&1 || true
      wait "$bus_pid" >/dev/null 2>&1 || true
    fi
    rm -rf -- "$work"
  }
  trap cleanup_outer EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  env -i PATH=/usr/bin:/bin HOME="$work/home" XDG_RUNTIME_DIR="$work/run" TMPDIR="$work" LC_ALL=C.UTF-8 \
    dbus-daemon --session --nofork --address="unix:path=$work/session" >"$work/bus.log" 2>&1 &
  bus_pid=$!
  for _ in {1..40}; do [[ -S $work/session ]] && break; sleep 0.05; done
  [[ -S $work/session ]] || fail NO_GO_PRIVATE_SESSION_BUS
  private_bus="unix:path=$work/session"
  env -i PATH=/usr/bin:/bin HOME="$work/home" XDG_RUNTIME_DIR="$work/run" TMPDIR="$work" LC_ALL=C.UTF-8 \
    DBUS_SESSION_BUS_ADDRESS="$private_bus" timeout -k 1s 5s gdbus call --session --dest org.a11y.Bus \
    --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress >"$work/bridge-address" 2>&1 ||
    fail NO_GO_PRIVATE_AX_BRIDGE
  set +e
  env -i PATH=/usr/bin:/bin HOME="$work/home" XDG_RUNTIME_DIR="$work/run" TMPDIR="$work" LC_ALL=C.UTF-8 \
    DBUS_SESSION_BUS_ADDRESS="$private_bus" timeout -k 3s 125s xvfb-run -a -s '-screen 0 1600x900x24 -nolisten tcp -dpi 96' \
    bash "$here/linux-beforeunload-ax-observation.sh" --private-fixture "$work" "$bin" "$lib" \
    >"$work/result.log" 2>&1
  status=$?
  set -e
  # The top-level wrapper emits only a fixed classified code, never raw logs.
  IFS= read -r result <"$work/result.log" || result=''
  case "$result:$status" in
    OWNER_AX_OBSERVED_NO_CLICK:0) printf '%s\n' "$result"; exit 0 ;;
    NO_GO_PRIVATE_AX_BRIDGE:2|NO_GO_PRIVATE_DISPLAY:2|NO_GO_EXACT_WM:2|NO_GO_LOCAL_FIXTURE:2|\
    NO_GO_PRIMARY_PROCESS_EXITED:2|NO_GO_PRIMARY_TITLE:2|NO_GO_PRIMARY_FOREGROUND:2|\
    NO_GO_START_LEDGER_EMPTY:2|NO_GO_START_LEDGER_UNEXPECTED:2|NO_GO_START_LEDGER_SEQUENCE:2|\
    NO_GO_BODY_GEOMETRY:2|NO_GO_BODY_HIT:2|NO_GO_TRUSTED_BODY_FOCUS:2|\
    NO_GO_CTRL_N_DISPATCH:2|NO_GO_SIBLING_TITLE:2|NO_GO_SIBLING_PAIR:2|NO_GO_PRIMARY_TITLE_AFTER_SIBLING:2|\
    NO_GO_SIBLING_FOREGROUND:2|NO_GO_SIBLING_SIZE:2|NO_GO_SIBLING_MOVE:2|\
    NO_GO_PRIMARY_REFOCUS:2|NO_GO_PRIMARY_SIZE:2|NO_GO_PRIMARY_MOVE:2|\
    NO_GO_FIELD_HIT:2|NO_GO_TRUSTED_EDIT:2|NO_GO_ADDRESS_PREPARE:2|NO_GO_NATIVE_ADDRESS_FOCUS:2|NO_GO_EXACT_NATIVE_ADDRESS:2|\
    NO_GO_BASELINE_OR_PROTOCOL:2|NO_GO_EXACT_NATIVE_OWNER_OR_CONTROLS:2|NO_GO_TARGET_REQUESTED:2|NO_GO_LEDGER_CHANGED:2|\
    NO_GO_RETURN_DISPATCH:2|NO_GO_OWNED_SCOPE_CHANGED:2)
      fail "$result" ;;
    *) fail NO_GO_CONTROLLER_OR_TIMEOUT ;;
  esac
fi

(( $# == 4 )) || fail NO_GO_USAGE
work=$2 bin=$3 lib=$4
runtime=${lib%/*}
[[ $bin == /*/symul && -x $bin && $lib == /*/libcef.so && -f $lib &&
   -f $runtime/resources.pak && -d $runtime/locales ]] || fail NO_GO_PRIVATE_DISPLAY
[[ $(/usr/bin/python3 -I -B "$observe" display-only "$work") == PRIVATE_DISPLAY_PROVED ]] ||
  fail NO_GO_PRIVATE_DISPLAY

wm='' browser='' server='' observer=''
cleanup_inner() {
  # No keys, buttons, window activation, Close request or rendered content here.
  local p
  for p in "$observer" "$browser" "$server" "$wm"; do
    [[ -n $p ]] || continue
    if jobs -pr | grep -Fxq "$p"; then kill "$p" >/dev/null 2>&1 || true; fi
    wait "$p" >/dev/null 2>&1 || true
  done
}
trap cleanup_inner EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
wait_for() {
  local end=$((SECONDS + $1)); shift
  while (( SECONDS < end )); do "$@" && return 0; sleep 0.12; done
  return 1
}
timeout -k 2s 110s /usr/bin/python3 -I -B "$wm_probe" start "$work/wm.ready" /usr/bin/openbox >"$work/wm.log" 2>&1 &
wm=$!
owns_wm() {
  local n
  [[ -s $work/wm.ready ]] && kill -0 "$wm" 2>/dev/null || return 1
  read -r n <"$work/wm.ready"
  [[ $n =~ ^[1-9][0-9]{0,9}$ ]] && timeout -k 1s 3s /usr/bin/python3 -I -B "$wm_probe" verify "$n" >"$work/wm-check.log" 2>&1
}
wait_for 16 owns_wm || fail NO_GO_EXACT_WM

/usr/bin/python3 -I -B - "$work" >"$work/server.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from secrets import token_hex
from threading import Lock, Thread
import sys

work = Path(sys.argv[1])
nonce = token_hex(6)
records = work / "ledger"
records.touch(exist_ok=False)
lock = Lock()
icon = '<link rel="icon" href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">'
body = ("""<!doctype html><meta charset=utf-8><title>SYMUL-CLEAN-NONCE</title>""" + icon + """
<style>
html,body{margin:0;height:100%;background:#171a1d;color:#fff;font:20px sans-serif}
body::after{content:"";position:absolute;inset:auto 10% 0;height:175px;background:#215a86;pointer-events:none}
main{position:absolute;top:calc(50% - 100px);left:10%;width:80%}
label,input{display:block;width:100%;box-sizing:border-box}
input{height:160px;background:#2b806b;border:1px solid #6ef7da;color:#fff;font:22px monospace}
</style>
<body tabindex="0">
<main><label for=fixture>Disposable synthetic edit · NONCE</label><input id=fixture type=text maxlength=20 autocomplete=off spellcheck=false></main>
<script>
let trustedBodyPointer = false;
document.addEventListener('pointerdown', event => {
  trustedBodyPointer = event.isTrusted && event.isPrimary && event.button === 0 &&
    event.target === document.body;
});
document.addEventListener('keydown', event => {
  if (document.title === 'SYMUL-CLEAN-NONCE' && trustedBodyPointer && event.isTrusted &&
      event.key === 'v' && !event.repeat && !event.ctrlKey && !event.altKey && !event.metaKey &&
      !event.shiftKey && event.target === document.body && document.activeElement === document.body) {
    trustedBodyPointer = false;
    document.title = 'SYMUL-BODY-NONCE';
  }
});
document.getElementById('fixture').addEventListener('input', function (event) {
  if (!event.isTrusted || !navigator.userActivation.hasBeenActive || this.value !== 'symul-safe-edit') return;
  if (document.title !== 'SYMUL-BODY-NONCE') return;
  window.addEventListener('beforeunload', e => {
    e.preventDefault();
    e.returnValue = true;
  });
  document.title = 'SYMUL-UNLOAD-NONCE';
});
</script>""").replace("NONCE", nonce).encode("utf-8")
target = ('<!doctype html><meta charset=utf-8><title>Probe only target</title>' + icon).encode("ascii")

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def request(self):
        correct = self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}" and self.command == "GET"
        event, data = "unexpected", b""
        if correct and self.server is source_server and self.path == "/armed-source":
            event, data = "source", body
        if correct and self.server is target_server and self.path == "/probe-only":
            event, data = "target", target
        with lock, records.open("a", encoding="ascii") as log:
            print(event, file=log)
        self.send_response(200 if event != "unexpected" else 409)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Security-Policy", "default-src 'none'; img-src data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(data)

    do_GET = do_HEAD = do_POST = do_PUT = do_PATCH = do_DELETE = do_OPTIONS = request

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as source_server, \
     ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as target_server:
    ready = work / "routes.tmp"
    ready.write_text(f"{source_server.server_port} {target_server.server_port} {nonce}\n", encoding="ascii")
    ready.replace(work / "routes")
    Thread(target=source_server.serve_forever, daemon=True).start()
    target_server.serve_forever()
PY
server=$!
wait_for 6 test -s "$work/routes" || fail NO_GO_LOCAL_FIXTURE
read -r source_port target_port nonce <"$work/routes"
[[ $source_port =~ ^[1-9][0-9]{0,4}$ && $target_port =~ ^[1-9][0-9]{0,4}$ &&
   $nonce =~ ^[0-9a-f]{12}$ ]] && (( source_port <= 65535 && target_port <= 65535 && source_port != target_port )) ||
   fail NO_GO_LOCAL_FIXTURE
source="http://127.0.0.1:$source_port/armed-source"
target="http://127.0.0.1:$target_port/probe-only"
ledger_clean() { [[ $(cat -- "$work/ledger") == source ]]; }

env -i PATH=/usr/bin:/bin HOME="$work/home" TMPDIR="$work/tmp" \
  XDG_CACHE_HOME="$work/cache" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" \
  XDG_STATE_HOME="$work/state" XDG_RUNTIME_DIR="$work/run" DISPLAY="$DISPLAY" XAUTHORITY="$XAUTHORITY" \
  DBUS_SESSION_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS" LC_ALL=C.UTF-8 \
  SYMUL_CEF_RESOURCES="$runtime" LD_LIBRARY_PATH="$runtime" LD_PRELOAD="$lib" \
  "$bin" "--start-url=$source" >"$work/browser.log" 2>&1 &
browser=$!
input_open=1
xdo() { timeout -k 1s 3s /usr/bin/xdotool "$@"; }
owned() { [[ $1 =~ ^[1-9][0-9]{0,11}$ && $(xdo getwindowpid "$1") == "$browser" ]]; }
at() { owns_wm && owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus -f) == "$1" ]]; }
title() { owned "$1" && [[ $(xdo getwindowname "$1") == "Symul | $2" ]]; }
find() {
  local -a got
  mapfile -t got < <(xdo search --all --onlyvisible --pid "$browser" --name "^Symul \| $1$" || true)
  (( ${#got[@]} == 1 )) && owned "${got[0]}" && found=${got[0]}
}
front() { (( input_open )) && owns_wm && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
key() { (( input_open )) && at "$1" && xdo key --clearmodifiers "$2"; }
text() { (( input_open )) && at "$1" && xdo type --clearmodifiers --delay 10 "$2"; }
pair() {
  local -a got
  mapfile -t got < <(xdo search --all --onlyvisible --pid "$browser" --name '^Symul \|' || true)
  (( ${#got[@]} == 2 )) && [[ ( ${got[0]} == "$primary" && ${got[1]} == "$sibling" ) ||
    ( ${got[1]} == "$primary" && ${got[0]} == "$sibling" ) ]] && owned "$primary" && title "$sibling" Start
}
clean="SYMUL-CLEAN-$nonce"
body_focused="SYMUL-BODY-$nonce"
armed="SYMUL-UNLOAD-$nonce"
classify_start_ledger() {
  if [[ ! -s $work/ledger ]]; then fail NO_GO_START_LEDGER_EMPTY; fi
  if grep -qx unexpected "$work/ledger"; then fail NO_GO_START_LEDGER_UNEXPECTED; fi
  fail NO_GO_START_LEDGER_SEQUENCE
}
if ! wait_for 15 find "$clean"; then
  jobs -pr | grep -Fxq -- "$browser" || fail NO_GO_PRIMARY_PROCESS_EXITED
  if ! ledger_clean; then classify_start_ledger; fi
  fail NO_GO_PRIMARY_TITLE
fi
primary=$found
wait_for 5 at "$primary" || fail NO_GO_PRIMARY_FOREGROUND
ledger_clean || classify_start_ledger
at "$primary" && (( input_open )) && xdo windowsize "$primary" 720 620 &&
  at "$primary" && xdo windowmove "$primary" 45 90 && at "$primary" ||
  fail NO_GO_BODY_GEOMETRY
# Like the stock New Window fixture, require actual focused noneditable page
# content, not just the top-level foreground XID, before its one Ctrl+N.
at "$primary" && (( input_open )) && xdo mousemove --window "$primary" 360 530 &&
  [[ $(timeout -k 1s 6s /usr/bin/python3 -I -B "$observe" "$work" "$browser" "$primary" "$nonce" body) == BODY_ROOT_PIXEL_AND_OWNER ]] &&
  at "$primary" && title "$primary" "$clean" && ledger_clean && xdo click 1 &&
  key "$primary" v || fail NO_GO_BODY_HIT
wait_for 6 title "$primary" "$body_focused" && at "$primary" && ledger_clean ||
  fail NO_GO_TRUSTED_BODY_FOCUS
key "$primary" ctrl+n || fail NO_GO_CTRL_N_DISPATCH
if ! wait_for 8 find Start; then
  jobs -pr | grep -Fxq -- "$browser" || fail NO_GO_PRIMARY_PROCESS_EXITED
  if ! ledger_clean; then classify_start_ledger; fi
  fail NO_GO_SIBLING_TITLE
fi
sibling=$found
[[ $primary != "$sibling" ]] && pair || fail NO_GO_SIBLING_PAIR
title "$primary" "$body_focused" || fail NO_GO_PRIMARY_TITLE_AFTER_SIBLING
ledger_clean || classify_start_ledger
(( input_open )) && front "$sibling" || fail NO_GO_SIBLING_FOREGROUND
xdo windowsize "$sibling" 600 580 || fail NO_GO_SIBLING_SIZE
at "$sibling" && xdo windowmove "$sibling" 875 90 || fail NO_GO_SIBLING_MOVE
front "$primary" || fail NO_GO_PRIMARY_REFOCUS
xdo windowsize "$primary" 720 620 || fail NO_GO_PRIMARY_SIZE
at "$primary" && xdo windowmove "$primary" 45 90 && at "$primary" || fail NO_GO_PRIMARY_MOVE
wait_for 4 title "$primary" "$body_focused" && pair && ledger_clean || fail NO_GO_OWNED_SCOPE_CHANGED

# Pre-activation pointer is checked against visible root pixels from the synthetic edit field.
at "$primary" && (( input_open )) && xdo mousemove --window "$primary" 360 350 &&
  [[ $(timeout -k 1s 6s /usr/bin/python3 -I -B "$observe" "$work" "$browser" "$primary" "$sibling" "$nonce" field) == FIELD_ROOT_PIXEL_AND_OWNER ]] && at "$primary" && title "$primary" "$body_focused" &&
  ledger_clean && xdo click 1 && text "$primary" symul-safe-edit || fail NO_GO_FIELD_HIT
wait_for 6 title "$primary" "$armed" && at "$primary" && pair && ledger_clean || fail NO_GO_TRUSTED_EDIT
# Ctrl+L is a native Window accelerator. F6 is a page shortcut and rejects
# this deliberately focused editable DOM field. Do not type into a guessed field.
key "$primary" ctrl+l || fail NO_GO_ADDRESS_PREPARE
if ! address_status=$(timeout -k 1s 7s /usr/bin/python3 -I -B "$observe" "$work" "$browser" "$primary" "$sibling" "$nonce" address "$source_port"); then
  case "$address_status" in
    NO_GO_PRIVATE_AX_BRIDGE|NO_GO_BASELINE_OR_PROTOCOL) fail "$address_status" ;;
    *) fail NO_GO_NATIVE_ADDRESS_FOCUS ;;
  esac
fi
[[ $address_status == EXACT_NATIVE_ADDRESS_FOCUSED ]] &&
  at "$primary" && pair && title "$primary" "$armed" && ledger_clean ||
  fail NO_GO_NATIVE_ADDRESS_FOCUS
text "$primary" "$target" && ledger_clean || fail NO_GO_ADDRESS_PREPARE

timeout -k 1s 18s /usr/bin/python3 -I -B "$observe" "$work" "$browser" "$primary" "$sibling" "$nonce" "$target_port" \
  >"$work/observer.status" 2>&1 &
observer=$!
preflight() { grep -qx BASELINE_EXACT_AX_ADDRESS_NO_CLICK "$work/observer.status"; }
if ! wait_for 7 preflight; then
  for reason in NO_GO_PRIVATE_AX_BRIDGE NO_GO_EXACT_NATIVE_ADDRESS NO_GO_BASELINE_OR_PROTOCOL; do
    if grep -qx "$reason" "$work/observer.status"; then fail "$reason"; fi
  done
  fail NO_GO_EXACT_NATIVE_ADDRESS
fi
at "$primary" && pair && title "$primary" "$armed" && ledger_clean &&
  kill -0 "$observer" 2>/dev/null || fail NO_GO_OWNED_SCOPE_CHANGED

# The only navigation stimulus. Latch off all input before dispatch. No prompt
# buttons or keyboard events of any kind are sent after this dispatch attempt.
input_open=0
xdo key --clearmodifiers Return || fail NO_GO_RETURN_DISPATCH
wait "$observer" || true
observer=''
if grep -qx target "$work/ledger"; then fail NO_GO_TARGET_REQUESTED; fi
ledger_clean || fail NO_GO_LEDGER_CHANGED
grep -qx EXACT_AURA_PARENT_SEMANTICS_ONLY_NO_CLICK "$work/observer.status" ||
  fail NO_GO_EXACT_NATIVE_OWNER_OR_CONTROLS
printf '%s\n' OWNER_AX_OBSERVED_NO_CLICK
