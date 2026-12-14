#!/usr/bin/env bash
# Ordinary Symul product test. Run inside a private Xvfb display.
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

browser_failure_receipt() {
  local child_status browser_log
  if [[ -n "$browser_pid" ]]; then
    if kill -0 "$browser_pid" 2>/dev/null; then
      printf 'Owned browser %s is still alive before fixture cleanup.\n' "$browser_pid" >&2
    else
      if wait "$browser_pid"; then child_status=0; else child_status=$?; fi
      printf 'Owned browser %s wait status at fixture failure: %s\n' \
        "$browser_pid" "$child_status" >&2
    fi
  fi
  case "$order" in primary|secondary) ;; *) return 0 ;; esac
  browser_log="$scratch/$order/browser.log"
  [[ -f "$browser_log" && ! -L "$browser_log" ]] || return 0
  python3 -I - "$browser_log" >&2 <<'FATAL_RECEIPT'
import re
import sys

severity = re.compile(
    r"Symul native lifetime invariant:|FATAL:|Check failed:|panicked at|"
    r"panic in a function that cannot unwind|thread caused non-unwinding panic|"
    r"BorrowMutError|BorrowError|already borrowed|SIGABRT|SIGSEGV|"
    r"free\(\):|malloc\(\):|double free|corrupted |invalid pointer|"
    r"AddressSanitizer|UndefinedBehaviorSanitizer|MemorySanitizer",
    re.IGNORECASE,
)
with open(sys.argv[1], "rb") as stream:
    end = stream.seek(0, 2)
    stream.seek(max(0, end - 16_384))
    lines = stream.read(16_384).decode("utf-8", errors="replace").splitlines()
matches = [line for line in lines if severity.search(line)]
for line in matches[-20:]:
    line = re.sub(r"[\x00-\x1f\x7f-\x9f]", "?", line)
    print(f"Owned synthetic browser: {line[:400]}")
if not matches:
    print("Owned synthetic browser: no classified fatal signature in the final 16 KiB.")
FATAL_RECEIPT
}

cleanup() {
  local status=$?
  trap - EXIT
  if (( status != 0 )); then
    printf 'Multiwindow fixture stopped: first=%s stage=%s\n' "${order:-none}" "$phase" >&2
    browser_failure_receipt || true
    if [[ -n "$order" && -f "$scratch/$order/requests" ]]; then
      cat "$scratch/$order/requests" >&2
    fi
  fi
  stop_child "$browser_pid"
  stop_child "$fixture_pid"
  stop_child "$wm_pid"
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
  foreground "$1" &&
    xdo mousemove --window "$1" 150 220 click 1 &&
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


viewport_top() {
  local sample
  sample=$(timeout -k 1s 2s python3 "$deck_helper" "$1" 320 one 2>/dev/null) || return 1
  [[ "$sample" =~ ^([0-9]{2,3})\ [0-9]{2,4}$ ]] || return 1
  printf '%s\n' "${BASH_REMATCH[1]}"
}

expect_open_menu() {
  local top
  top=$(viewport_top "$1") || return 1
  # Three measured native rows: 33 + 36 + 33 DIPs. Allow chrome-border
  # rounding only; an unchanged deck or the legacy two rows cannot pass.
  (( top - $2 >= 98 && top - $2 <= 106 )) || return 1
  menu_top=$top
}

capture_closed_top() { closed_top=$(viewport_top "$1"); }

expect_closed_deck() { [[ $(viewport_top "$1") == "$closed_top" ]]; }

click_new_window() {
  local wid=$1
  foreground "$wid" && xdo windowsize "$wid" 320 620 || return 1
  local top
  wait_until 8 capture_closed_top "$wid" || return 1
  xdo key --clearmodifiers alt+f || return 1
  wait_until 8 expect_open_menu "$wid" "$closed_top" || return 1
  top=$((menu_top - 84))
  # Product menu row is the first of those measured three rows. Existing menu
  # padding places the native 112×30 button center at x64, deck top minus 84.
  (( top > closed_top && top < menu_top )) || return 1
  xdo mousemove --window "$wid" 64 "$top" ||
    return 1
  [[ $(xdo getactivewindow) == "$wid" && $(xdo getwindowfocus) == "$wid" ]] ||
    return 1
  xdo click 1
}

navigate() {
  foreground "$1" &&
    xdo key --clearmodifiers ctrl+l ctrl+a &&
    xdo type --clearmodifiers "http://127.0.0.1:$port/$2" &&
    [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus) == "$1" ]] &&
    xdo key --clearmodifiers Return
}

# The existing helper execs the binary (the captured PID is the actual browser),
# checks the exact pinned runtime receipts, and accepts no flags changing sandbox.
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" --check "$browser_bin" "$runtime" >/dev/null ||
  fail 'The standard product launch validation did not accept the pinned runtime.'

for order in primary secondary; do
  phase='start synthetic local context'
  case_dir="$scratch/$order"
  mkdir -- "$case_dir"
  : >"$case_dir/requests"
  python3 -u - "$case_dir" >"$case_dir/server.log" 2>&1 <<'PY' &
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
from threading import Lock

scratch = Path(sys.argv[1])
lock = Lock()
records = []
cookie = "symul_normal_qa=synthetic"
pages = {"primary": "Primary", "secondary": "Secondary", "survivor": "Survivor"}


def record(event):
    with lock:
        if len(records) == 4:
            return
        records.append(event)
        next_path = scratch / "requests.next"
        next_path.write_text("\n".join(records) + "\n", encoding="ascii")
        next_path.replace(scratch / "requests")


class LocalPage(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        role = self.path.removeprefix("/")
        if self.path != "/" + role or role not in pages or (
            self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}"
        ):
            record("unexpected")
            self.send_error(409)
            return
        if self.headers.get_all("Cookie", []) != ([] if role == "primary" else [cookie]):
            record("wrong-context")
            self.send_error(409)
            return
        record(role)
        html = """
<!doctype html><meta charset=utf-8><title>Product window Loading</title>
<link rel=icon href="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%221%22%20height=%221%22/%3E">
<style>html{background:#1d7358;color:white}h1{margin:70px 30px;font:18px sans-serif}</style>
<h1>Synthetic normal-window context</h1>
<script>
const role = ROLE;
const prefix = "Product window " + role + " ";
const key = "symul-normal-qa";
let routing = 0, checks = 0, armed = false, ready = false;
addEventListener("load", () => requestAnimationFrame(() => {
  if (role === "Primary") localStorage.setItem(key, "synthetic");
  ready = localStorage.getItem(key) === "synthetic" && document.cookie === "symul_normal_qa=synthetic";
  document.title = prefix + (ready ? "Ready" : "Wrong context");
}), {once:true});
addEventListener("keydown", event => {
  if (!ready || !event.isTrusted || event.ctrlKey || event.shiftKey || event.altKey || event.metaKey) return;
  if (event.key === "r") {
    document.title = prefix + "Probe " + ++routing;
  } else if (event.key === "q") {
    document.title = prefix + "Routing " + routing + " Check " + ++checks;
  } else if (event.key === "j" && !armed && routing === 0 && checks === 2) {
    armed = true;
    document.title = prefix + "Armed";
  } else if (event.key === "k" && armed) {
    armed = false;
    document.title = prefix + "Retained";
  }
});
</script>
""".replace("ROLE", json.dumps(pages[role])).encode("ascii")
        self.send_response(200)
        if role == "primary":
            self.send_header("Set-Cookie", cookie + "; Path=/; SameSite=Lax")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(html)))
        self.end_headers()
        self.wfile.write(html)


with ThreadingHTTPServer(("127.0.0.1", 0), LocalPage) as server:
    (scratch / "port").write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
PY
  fixture_pid=$!
  wait_until 8 test -s "$case_dir/port" || fail 'The synthetic loopback listener did not start.'
  port=$(cat -- "$case_dir/port")
  [[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) ||
    fail 'The synthetic loopback port is invalid.'

  phase='launch ordinary primary'
  verify_window_manager || fail 'The owned Openbox changed before the product launch.'
  env -u LD_LIBRARY_PATH -u LD_PRELOAD "$preview" "$browser_bin" "$runtime" \
    "--start-url=http://127.0.0.1:$port/primary" >"$case_dir/browser.log" 2>&1 &
  browser_pid=$!
  find_primary() { primary_window=$(discover 'Product window Primary Ready'); }
  wait_until 25 find_primary && owned_visible_count 1 && requests_are 'primary' ||
    fail 'Expected one ordinary native host and one seeded loopback document.'

  phase='physically open native New window menu action'
  click_new_window "$primary_window" || fail 'The real menu did not expose its measured New window target.'
  find_start() { secondary_window=$(discover Start); }
  wait_until 15 find_start &&
    [[ "$secondary_window" != "$primary_window" ]] &&
    visible_owned "$primary_window" 'Product window Primary Ready' &&
    owned_visible_count 2 && requests_are 'primary' ||
    fail 'New window must expose a second same-process Start, without loading or replacing the source document.'

  phase='same-context explicitly navigate second window'
  navigate "$secondary_window" secondary &&
    wait_until 15 visible_owned "$secondary_window" 'Product window Secondary Ready' &&
    visible_owned "$primary_window" 'Product window Primary Ready' &&
    requests_are $'primary\nsecondary' ||
    fail 'The second normal host did not inherit the context cookie/storage on its own explicit navigation.'

  phase='physically confirm the two-window cap'
  click_new_window "$primary_window" || fail 'The cap was not tested at the same physical native control.'
  # The disabled native button cannot close its menu, allocate another window,
  # or navigate. Escape is sent only after checking that enabled-path contrast.
  [[ $(viewport_top "$primary_window") == "$menu_top" ]] &&
    owned_visible_count 2 && guarded_key "$primary_window" Escape &&
    wait_until 8 expect_closed_deck "$primary_window" ||
    fail 'Clicking New window at the cap changed its disabled menu or native window count.'
  input_on_page "$primary_window" q &&
    wait_until 8 visible_owned "$primary_window" 'Product window Primary Routing 0 Check 1' &&
    input_on_page "$secondary_window" q &&
    wait_until 8 visible_owned "$secondary_window" 'Product window Secondary Routing 0 Check 1' &&
    visible_owned "$primary_window" 'Product window Primary Routing 0 Check 1' &&
    owned_visible_count 2 && requests_are $'primary\nsecondary' ||
    fail 'The capped action changed an independent owner, request count, or fresh renderer receipt.'

  if [[ "$order" == primary ]]; then
    first_window=$primary_window survivor_window=$secondary_window
    first_name=Primary survivor_name=Secondary
  else
    first_window=$secondary_window survivor_window=$primary_window
    first_name=Secondary survivor_name=Primary
  fi
  phase='prove exact foreground routing'
  focus_page "$first_window" || fail 'The requested foreground host is not ready for calibration.'
  if guarded_key "$survivor_window" r; then
    fail 'An inactive owner was accepted as the physical keyboard target.'
  else
    [[ $? == 42 ]] || fail 'The target guard did not explicitly reject the wrong active owner.'
  fi
  guarded_key "$first_window" r &&
    wait_until 8 visible_owned "$first_window" "Product window $first_name Probe 1" &&
    input_on_page "$first_window" q &&
    wait_until 8 visible_owned "$first_window" "Product window $first_name Routing 1 Check 2" &&
    input_on_page "$survivor_window" q &&
    wait_until 8 visible_owned "$survivor_window" "Product window $survivor_name Routing 0 Check 2" &&
    visible_owned "$first_window" "Product window $first_name Routing 1 Check 2" ||
    fail 'Fresh independent keyboard receipts did not identify only the real foreground receiver.'

  phase='arm and retain original survivor across physical first close'
  input_on_page "$survivor_window" j &&
    wait_until 8 visible_owned "$survivor_window" "Product window $survivor_name Armed" &&
    foreground "$first_window" && xdo key --clearmodifiers alt+F4 ||
    fail 'Failed to arm the exact survivor or use the first regular WM close.'
  first_drained() {
    if exists "$first_window"; then return 1; fi
    owned_visible_count 1 && visible_owned "$survivor_window" "Product window $survivor_name Armed"
  }
  phase='observe first host detach and the exact armed survivor still live'
  wait_until 12 first_drained && requests_are $'primary\nsecondary' ||
    fail 'First host detach or survival of the exact armed native document was not observed.'
  phase='verify the original survivor accepts the retained-document key'
  input_on_page "$survivor_window" k &&
    wait_until 8 visible_owned "$survivor_window" "Product window $survivor_name Retained" ||
    fail 'The original live document did not accept its retained-document key after first close.'

  phase='navigate and physically close exact survivor'
  navigate "$survivor_window" survivor &&
    wait_until 15 visible_owned "$survivor_window" 'Product window Survivor Ready' &&
    owned_visible_count 1 && requests_are $'primary\nsecondary\nsurvivor' &&
    foreground "$survivor_window" && xdo key --clearmodifiers alt+F4 ||
    fail 'Survivor navigation, shared context, or physical final close was not observed.'
  browser_stopped() { ! kill -0 "$browser_pid" 2>/dev/null; }
  wait_until 12 browser_stopped || fail 'The ordinary browser did not stop after its final close.'
  wait "$browser_pid" || fail 'The ordinary browser exited with failure after its final close.'
  browser_pid=''
  xdo getdisplaygeometry >/dev/null || fail 'X11 disappeared before closed IDs could be checked.'
  if exists "$first_window" || exists "$survivor_window"; then fail 'An original X11 window still exists.'; fi
  stop_child "$fixture_pid"
  fixture_pid=''
  requests_are $'primary\nsecondary\nsurvivor' || fail 'An extra document request occurred by shutdown.'
  printf 'Product New window, cap, shared context, focused routing and normal exit passed first=%s.\n' "$order"
done
