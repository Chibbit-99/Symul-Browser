#!/usr/bin/env bash
# Real default CEF UI only: no JS-dialog handler, product test hook or CDP.
# Invoke with the exact production Linux executable inside a private Xvfb.
set -euo pipefail
[[ $# == 2 && -x "$1" && "$2" == /*/libcef.so && -f "$2" && -n "$DISPLAY" ]]
[[ "$(id -u)" != 0 ]]
for tool in openbox xdotool xprop tesseract python3; do command -v "$tool" >/dev/null; done
witness="$(dirname -- "$0")/linux-beforeunload-witness.py"
runtime="$(dirname -- "$2")"
[[ -f "$witness" && -f "$runtime/resources.pak" && -d "$runtime/locales" ]]
scratch="$(mktemp -d)"
browser_pid=''
fixture_pid=''
wm_pid=''
window=''
diag_phase='startup'
diag_previous=''
diag_last=''
diag_snapshot=''
diag_owner_mode=''
diag_original_active=0
diag_other_active=0
diag_owned=0
diag_ocr_failed=0
diag_ocr_passed=0
cleanup() {
  local result=$?
  trap - EXIT
  if (( result != 0 )) && [[ -n "$browser_pid" && -n "$window" ]]; then
    # Exactly one failure snapshot, before the process/window we own can
    # disappear during cleanup. The diagnostic never supplies a click.
    printf 'Beforeunload failed phase=%s original=%s last=%s previous=%s sameSamples=%s otherSamples=%s ownerPass=%s ocrFail=%s ocrPass=%s\n' \
      "$diag_phase" "$window" "${diag_last:-none}" "${diag_previous:-none}" \
      "$diag_original_active" "$diag_other_active" "$diag_owned" "$diag_ocr_failed" "$diag_ocr_passed" >&2
    printf 'Beforeunload pre-request client snapshot=%s last owner mode=%s\n' \
      "${diag_snapshot:-none}" "${diag_owner_mode:-none}" >&2
    timeout 12 python3 "$witness" --diagnose "$window" "$browser_pid" "${diag_last:-0}" >&2 || true
  fi
  for pid in "$browser_pid" "$fixture_pid" "$wm_pid"; do
    if [[ -n "$pid" ]]; then
      if jobs -p | grep -Fxq -- "$pid"; then kill "$pid" 2>/dev/null || true; fi
      wait "$pid" 2>/dev/null || true
    fi
  done
  if (( result != 0 )); then
    for log in browser fixture owner modal window-manager; do
      [[ ! -f "$scratch/$log.log" ]] || tail -n 30 "$scratch/$log.log" >&2
    done
  fi
  rm -rf -- "$scratch"
  exit "$result"
}
trap cleanup EXIT
export TMPDIR="$scratch"
export LANG=C.UTF-8 LC_ALL=C.UTF-8
openbox --sm-disable >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!
python3 -u - "$scratch/fixture.port" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys

PAGE = b"""<!doctype html><meta charset=utf-8>
<title>Beforeunload Ready</title>
<style>
html,body{margin:0;background:white}
button{box-sizing:border-box;position:fixed;left:0;width:100%;height:50%;font:22px sans-serif}
#arm{top:0;background:#def}
#survive{bottom:0;background:#fed}
</style>
<button id=arm>Arm synthetic unload</button><button id=survive>Witness still here</button>
<script>
const arm = document.querySelector("#arm");
const survive = document.querySelector("#survive");
let armed = false;
let attempts = 0;
arm.addEventListener("click", event => {
  if (armed || !event.isTrusted || navigator.userActivation?.hasBeenActive !== true) return;
  addEventListener("beforeunload", inner => {
    attempts++;
    inner.preventDefault();
    inner.returnValue = "fixture";
  });
  armed = true;
  document.title = "Beforeunload Trusted Arm";
});
survive.addEventListener("click", event => {
  if (event.isTrusted && armed && attempts === 1) {
    document.title = "Beforeunload Survived One Attempt";
  }
});
</script>"""

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}":
            print("unexpected host", flush=True)
            self.send_error(409)
            return
        if self.path == "/favicon.ico":
            self.send_response(204)
            self.end_headers()
            return
        if self.path != "/symul-beforeunload":
            print("unexpected route", flush=True)
            self.send_error(409)
            return
        print("GET synthetic beforeunload document", flush=True)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(PAGE)))
        self.end_headers()
        self.wfile.write(PAGE)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as http:
    Path(sys.argv[1]).write_text(str(http.server_port), encoding="ascii")
    http.serve_forever()
PY
fixture_pid=$!
for _ in {1..80}; do
  [[ -s "$scratch/fixture.port" ]] && break
  sleep 0.1
done
port="$(cat "$scratch/fixture.port")"
[[ "$port" =~ ^[0-9]{1,5}$ ]]
env -u LD_PRELOAD -u LD_LIBRARY_PATH SYMUL_CEF_RESOURCES="$runtime" LD_PRELOAD="$2" \
  "$1" "--start-url=http://127.0.0.1:$port/symul-beforeunload" >"$scratch/browser.log" 2>&1 &
browser_pid=$!

same_window() {
  [[ "$(xdotool getwindowpid "$window" 2>/dev/null)" == "$browser_pid" ]]
}
exact_get() {
  [[ "$(cat "$scratch/fixture.log")" == 'GET synthetic beforeunload document' ]]
}
wait_page_title() {
  local expected="$1"
  for _ in {1..72}; do
    if same_window && [[ "$(xdotool getwindowname "$window" 2>/dev/null)" == "Symul | $expected" ]]; then
      return 0
    fi
    kill -0 "$browser_pid" 2>/dev/null || break
    sleep 0.15
  done
  printf 'The exact owned page did not reach %s.\n' "$expected" >&2
  return 1
}

for _ in {1..96}; do
  mapfile -t matches < <(xdotool search --all --onlyvisible --pid "$browser_pid" --name '^Symul \| Beforeunload Ready$' 2>/dev/null || true)
  if (( ${#matches[@]} == 1 )); then window="${matches[0]}"; break; fi
  kill -0 "$browser_pid" 2>/dev/null || break
  sleep 0.15
done
[[ -n "$window" ]]
same_window
exact_get
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 720 560
width='' height=''
for _ in {1..48}; do
  geometry="$(xdotool getwindowgeometry --shell "$window")"
  width="$(awk -F= '$1 == "WIDTH" {print $2}' <<< "$geometry")"
  height="$(awk -F= '$1 == "HEIGHT" {print $2}' <<< "$geometry")"
  [[ "$width" == 720 && "$height" == 560 ]] && break
  sleep 0.12
done
[[ "$width" == 720 && "$height" == 560 ]]

physical_page_click() {
  local y="$1"
  same_window || return 1
  [[ "$(xdotool getactivewindow)" == "$window" ]] || return 1
  xdotool mousemove --window "$window" "$((width / 2))" "$y" click 1
}

snapshot_and_request_close() {
  local expected="$1"
  diag_snapshot=''
  diag_owner_mode=''
  close_snapshot="$(python3 "$witness" --before-close "$window" "$browser_pid" \
    "Symul | $expected" 2>"$scratch/owner.log")" || return 1
  [[ "$close_snapshot" =~ ^[0-9,]+$ ]] || return 1
  diag_snapshot="$close_snapshot"
  same_window || return 1
  [[ "$(xdotool getactivewindow)" == "$window" ]] || return 1
  exact_get || return 1
  xdotool key --clearmodifiers alt+F4
}

native_dialog_ownership() {
  local dialog="$1" expected="$2"
  python3 "$witness" --own-modal "$window" "$browser_pid" "Symul | $expected" \
    "$close_snapshot" "$dialog" 2>"$scratch/owner.log"
}

wait_and_click_dialog() {
  local desired="$1" previous="$2" expected="$3" active='' mode point confirmed mx my
  diag_phase="waiting-$desired"
  diag_previous="$previous"
  diag_last=''
  diag_original_active=0
  diag_other_active=0
  diag_owned=0
  diag_ocr_failed=0
  diag_ocr_passed=0
  for _ in {1..62}; do
    if ! kill -0 "$browser_pid" 2>/dev/null || ! same_window; then
      echo "The browser closed before the verified default $desired dialog; no decision proved." >&2
      return 1
    fi
    active="$(xdotool getactivewindow 2>/dev/null || true)"
    if [[ "$active" =~ ^[0-9]{1,10}$ ]]; then
      diag_last="$active"
      if [[ "$active" == "$window" ]]; then
        diag_original_active=$((diag_original_active + 1))
      else
        diag_other_active=$((diag_other_active + 1))
      fi
    fi
    if [[ -n "$active" && "$active" != "$window" && "$active" != "$previous" ]] &&
      mode="$(native_dialog_ownership "$active" "$expected")"
    then
      [[ "$mode" == wm-transient || "$mode" == isolated-causal-no-transient ]] || return 1
      diag_owner_mode="$mode"
      diag_owned=$((diag_owned + 1))
      if point="$(timeout 8 python3 "$witness" "$active" "$desired" 2>"$scratch/modal.log")"; then
        diag_ocr_passed=$((diag_ocr_passed + 1))
        read -r mx my <<< "$point"
        [[ "$mx" =~ ^[0-9]{1,4}$ && "$my" =~ ^[0-9]{1,4}$ ]] || return 1
        same_window || return 1
        [[ "$(native_dialog_ownership "$active" "$expected")" == "$mode" ]] || return 1
        # Global XTEST click at the painted label. Check the full isolated
        # client world again after moving the pointer, never just focus.
        xdotool mousemove --window "$active" "$mx" "$my"
        [[ "$(native_dialog_ownership "$active" "$expected")" == "$mode" ]] || return 1
        confirmed="$(timeout 8 python3 "$witness" "$active" "$desired" 2>"$scratch/modal.log")" || return 1
        [[ "$confirmed" == "$point" ]] || return 1
        [[ "$(native_dialog_ownership "$active" "$expected")" == "$mode" ]] || return 1
        exact_get || return 1
        timeout 3 python3 "$witness" --verify-pointer "$active" "$mx" "$my" >>"$scratch/modal.log" 2>&1 ||
          return 1
        xdotool click 1
        clicked_dialog="$active"
        printf 'Default beforeunload %s click used verified %s ownership.\n' "$desired" "$mode"
        return 0
      fi
      diag_ocr_failed=$((diag_ocr_failed + 1))
    fi
    sleep 0.15
  done
  printf 'No owned, painted, active default dialog proved the %s choice (last active XID: %s).\n' \
    "$desired" "${active:-none}" >&2
  return 1
}

diag_phase='arm'
physical_page_click "$((height / 3))"
wait_page_title 'Beforeunload Trusted Arm'
exact_get
diag_phase='close-request-cancel'
snapshot_and_request_close 'Beforeunload Trusted Arm'
clicked_dialog=''
wait_and_click_dialog cancel '' 'Beforeunload Trusted Arm'
cancel_dialog="$clicked_dialog"
diag_phase='after-cancel-click'
# The modal must be gone and the same owned document must then handle a
# fresh physical site click that reports exactly one beforeunload delivery.
for _ in {1..72}; do
  if ! xdotool getwindowgeometry "$cancel_dialog" >/dev/null 2>&1; then break; fi
  same_window
  sleep 0.15
done
if xdotool getwindowgeometry "$cancel_dialog" >/dev/null 2>&1; then
  echo 'The clicked Cancel dialog did not go away.' >&2
  exit 1
fi
same_window
timeout 5 xdotool windowactivate --sync "$window"
physical_page_click "$((height * 3 / 4))"
wait_page_title 'Beforeunload Survived One Attempt'
exact_get
diag_phase='close-request-leave'
snapshot_and_request_close 'Beforeunload Survived One Attempt'
wait_and_click_dialog leave "$cancel_dialog" 'Beforeunload Survived One Attempt'
diag_phase='after-leave-click'

for _ in {1..96}; do
  if ! kill -0 "$browser_pid" 2>/dev/null; then break; fi
  sleep 0.15
done
if kill -0 "$browser_pid" 2>/dev/null; then
  echo 'The browser did not close normally after the exact Leave click.' >&2
  exit 1
fi
wait "$browser_pid"
browser_pid=''
if xdotool getwindowgeometry "$window" >/dev/null 2>&1 ||
   xdotool getwindowgeometry "$clicked_dialog" >/dev/null 2>&1; then
  echo 'An owned close-fixture window remained after process exit.' >&2
  exit 1
fi
exact_get
echo 'One production Linux window survived a real default beforeunload Cancel and closed normally on Leave.'
