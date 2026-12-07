#!/usr/bin/env bash
# Disposable CEF test executable only; never a real profile or remote URL.
set -euo pipefail
usage() {
  printf '%s\n' "$1" 'Usage: xvfb-run -a bash scripts/linux-offline-save-fixture.sh TEST_BIN /absolute/libcef.so [SYMUL_BIN]' >&2
  exit 2
}
[[ $# -ge 2 && $# -le 3 ]] || usage 'Expected a fixture binary and the locked CEF runtime.'
[[ -f "$1" && -x "$1" && "$2" == /*/libcef.so && -f "$2" ]] ||
  usage 'The fixture binary must be executable and libcef.so must be an absolute existing path.'
[[ "${DISPLAY:-}" =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -n "${XAUTHORITY:-}" ]] ||
  usage 'An authenticated, private local Xvfb from xvfb-run is required.'
symul_bin=''
if (( $# == 3 )); then
  [[ -f "$3" && -x "$3" ]] || usage 'The supplied Symul product binary is not executable.'
  symul_bin="$(realpath -- "$3")"
fi
test_bin="$(realpath -- "$1")"
cef_lib="$2"

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"
symul_bin="${symul_bin:-$repo_root/target/debug/symul}"
runtime="$(dirname -- "$cef_lib")"
wm_helper="$repo_root/scripts/linux-offline-x11-ready.py"
[[ -r "$wm_helper" ]] || usage 'The fixture X11 readiness helper is missing.'
for tool in python3 xdotool timeout openbox; do
  command -v "$tool" >/dev/null || usage "Missing fixture dependency: $tool."
done
openbox_bin="$(type -P openbox)"
export SYMUL_CEF_RESOURCES="$runtime"
export LD_LIBRARY_PATH="$runtime${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

control_dir="$repo_root/tests/fixtures/offline-save/control"
http_dir="$repo_root/tests/fixtures/offline-save/http"
control_html="$control_dir/index.html"
http_html="$http_dir/index.html"

for required_file in \
  "$control_html" \
  "$control_dir/saved.css" \
  "$http_html" \
  "$http_dir/saved.css"
do
  [[ -f "$required_file" ]]
done

control_file_url="$(python3 - "$control_html" <<'PY'
import pathlib, sys
print(pathlib.Path(sys.argv[1]).resolve().as_uri())
PY
)"

scratch="$(mktemp -d)"
browser_pid=''
http_pid=''
wm_pid=''
wm_owner_pid=''

cleanup() {
  local result=$?
  trap - EXIT
  for pid in "$browser_pid" "$http_pid" "$wm_pid"; do
    if [[ -n "$pid" ]]; then
      if jobs -p | grep -Fxq -- "$pid"; then kill "$pid" 2>/dev/null || true; fi
      wait "$pid" 2>/dev/null || true
    fi
  done
  if (( result != 0 )); then
    for log_file in \
      "$scratch/direct-control.log" \
      "$scratch/moved-bundle.log" \
      "$scratch/http-reopen.log" \
      "$scratch/http-server.log" \
      "$scratch/window-manager.log" \
      "$scratch/window-manager-verify.log"
    do
      if [[ -f "$log_file" ]]; then
        echo "--- $(basename "$log_file") ---" >&2
        tail -n 80 "$log_file" >&2 || true
      fi
    done
  fi
  rm -rf -- "$scratch"
  exit "$result"
}
trap cleanup EXIT

verify_window_manager() {
  [[ "$wm_owner_pid" =~ ^[1-9][0-9]{0,9}$ ]] && kill -0 "$wm_pid" 2>/dev/null || return 1
  env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout 2 \
    python3 "$wm_helper" verify "$wm_owner_pid" >"$scratch/window-manager-verify.log" 2>&1 || return 1
  kill -0 "$wm_pid" 2>/dev/null
}

start_window_manager() {
  local ready="$scratch/window-manager.ready" deadline=$((SECONDS + 27))
  # GNU timeout owns this supervisor process group, including its own
  # Openbox child. TERM from cleanup is forwarded, with a bounded kill
  # grace even if a dead X socket left libX11 stuck during setup.
  env -u LD_LIBRARY_PATH -u LD_PRELOAD timeout --kill-after=3 600 \
    python3 "$wm_helper" start "$ready" "$openbox_bin" >"$scratch/window-manager.log" 2>&1 &
  wm_pid=$!
  while (( SECONDS < deadline )); do
    if [[ -s "$ready" ]]; then
      wm_owner_pid="$(cat -- "$ready")"
      if verify_window_manager; then
        echo 'Private Xvfb has the exact owned Openbox EWMH activation manager.'
        return 0
      fi
    fi
    if ! kill -0 "$wm_pid" 2>/dev/null; then
      echo 'The private Xvfb/Openbox supervisor exited before EWMH readiness.' >&2
      return 1
    fi
    sleep 0.15
  done
  echo 'Timed out waiting for the private Xvfb and the owned Openbox EWMH manager.' >&2
  return 1
}

start_window_manager

echo "=== Step 0: Symul product boundary checks ==="
: >"$scratch/boundaries.log"
if [[ -x "$symul_bin" ]]; then
  set +e
  launcher_out="$(env -u LD_LIBRARY_PATH -u LD_PRELOAD bash scripts/run-linux-preview.sh --check "$symul_bin" "$runtime" --start-url="$control_file_url" 2>&1)"
  launcher_rc=$?
  cli_out="$(env LD_PRELOAD="$cef_lib" "$symul_bin" --start-url="$control_file_url" 2>&1)"
  cli_rc=$?
  set -e
  (( launcher_rc != 0 ))
  (( cli_rc != 0 ))
  echo "BOUNDARY launcher_file_url rc=$launcher_rc message=$(printf '%s' "$launcher_out" | tr '\n' ' ')" | tee -a "$scratch/boundaries.log"
  echo "BOUNDARY product_cli_file_url rc=$cli_rc message=$(printf '%s' "$cli_out" | tr '\n' ' ')" | tee -a "$scratch/boundaries.log"
fi
echo "BOUNDARY complete_page_save status=unimplemented note=\"Symul implements portable filename suggestion only (symul_content_primitives::html_export_leaf); no complete-HTML save writer or Save command exists.\"" | tee -a "$scratch/boundaries.log"

find_symul_window() {
  local pid="$1"
  window=''
  for _ in {1..100}; do
    if ! kill -0 "$pid" 2>/dev/null; then
      return 1
    fi
    window="$(xdotool search --all --onlyvisible --pid "$pid" --name '^Symul' 2>/dev/null | head -n 1 || true)"
    [[ -n "$window" ]] && break
    sleep 0.20
  done
  [[ -n "$window" && "$(xdotool getwindowpid "$window")" == "$pid" ]]
}

wait_for_exact_title() {
  local pid="$1"
  local expected="$2"
  for _ in {1..100}; do
    if ! kill -0 "$pid" 2>/dev/null; then
      return 1
    fi
    [[ "$(xdotool getwindowname "$window" 2>/dev/null || true)" == "$expected" ]] && return 0
    sleep 0.15
  done
  return 1
}

wait_for_title_or_settle() {
  local pid="$1"
  local expected="$2"
  for _ in {1..40}; do
    if ! kill -0 "$pid" 2>/dev/null; then
      return 1
    fi
    [[ "$(xdotool getwindowname "$window" 2>/dev/null || true)" == "$expected" ]] && return 0
    sleep 0.15
  done
  kill -0 "$pid" 2>/dev/null
}

click_probe() {
  local pid="$1"
  local log_file="$2"
  local step_label="$3"
  local geometry width height
  timeout 5 xdotool windowactivate --sync "$window"
  geometry="$(xdotool getwindowgeometry --shell "$window")"
  width="$(awk -F= '$1=="WIDTH"{print $2}' <<< "$geometry")"
  height="$(awk -F= '$1=="HEIGHT"{print $2}' <<< "$geometry")"
  [[ "$width" =~ ^[0-9]+$ && "$height" =~ ^[0-9]+$ ]] && (( width >= 900 && height >= 550 ))
  [[ "$(xdotool getactivewindow)" == "$window" ]]
  xdotool mousemove --window "$window" "$((width / 2))" "$((height - 15))" click 1
  for _ in {1..80}; do
    if grep -Fq "OFFLINE_SAVE_READY step=$step_label" "$log_file" 2>/dev/null; then
      return 0
    fi
    if ! kill -0 "$pid" 2>/dev/null; then
      break
    fi
    sleep 0.15
  done
  echo "Timed out waiting for OFFLINE_SAVE_READY step=$step_label" >&2
  return 1
}

emit_close_trace() {
  local pid="$1" log_file="$2"
  awk -v pid="$pid" '
    $1 == "SYMUL_CLOSE_TRACE" && $2 == "pid=" pid &&
    NF == 6 && $3 ~ /^seq=[0-9]+$/ && $4 ~ /^phase=[A-Za-z]+$/ &&
    $5 ~ /^windows=([0-9]+|-)$/ && $6 ~ /^browsers=([0-9]+|-)$/ {
      print
      if (++lines >= 64) exit
    }
  ' "$log_file" >&2 || true
}

close_and_verify() {
  local pid="$1"
  local log_file="$2"
  local run_label="$3"
  timeout 5 xdotool windowactivate --sync "$window"
  printf 'SYMUL_CLOSE_DISPATCH pid=%s\n' "$pid" >&2
  xdotool key --clearmodifiers --delay 120 alt+F4
  for _ in {1..80}; do
    if ! kill -0 "$pid" 2>/dev/null; then
      break
    fi
    sleep 0.15
  done
  if kill -0 "$pid" 2>/dev/null; then
    emit_close_trace "$pid" "$log_file"
    echo "Offline save fixture did not close normally during $run_label." >&2
    return 1
  fi
  set +e
  wait "$pid"
  local rc=$?
  set -e
  browser_pid=''
  emit_close_trace "$pid" "$log_file"
  grep -E '^OFFLINE_SAVE_(OBSERVATION|CONSOLE) ' "$log_file" || true
  if (( rc != 0 )); then
    echo "Offline save fixture exited with status $rc during $run_label." >&2
    return 1
  fi
  [[ "$(grep -xcF 'Symul offline save fixture verified after normal close.' "$log_file")" == 1 ]]
}

echo "=== Step 1: Direct local-file control (fresh disposable profile, no HTTP server) ==="
mkdir -p "$scratch/tmp-direct"
verify_window_manager || { echo 'Lost owned Openbox before the direct control.' >&2; exit 1; }
env \
  TMPDIR="$scratch/tmp-direct" \
  SYMUL_TEST_OFFLINE_SAVE_MODE="direct-control" \
  SYMUL_TEST_OFFLINE_SAVE_CONTROL_FILE="$control_html" \
  LD_PRELOAD="$cef_lib" \
  "$test_bin" >"$scratch/direct-control.log" 2>&1 &
browser_pid=$!

find_symul_window "$browser_pid" || {
  echo 'The owned direct-control Symul window did not open.' >&2
  exit 1
}
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 1000 650
wait_for_title_or_settle "$browser_pid" 'Symul | Complete HTML offline'
click_probe "$browser_pid" "$scratch/direct-control.log" 'direct-control'
close_and_verify "$browser_pid" "$scratch/direct-control.log" 'direct-control'

echo "=== Step 2: Live HTTP fixture, server stop, address-bar reopen vs. CEF frame reopen ==="
port="$(python3 - <<'PY'
import socket
for candidate in (8765, 0):
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        sock.bind(("127.0.0.1", candidate))
        chosen = sock.getsockname()[1]
        sock.close()
        print(chosen)
        break
    except OSError:
        sock.close()
PY
)"
[[ "$port" =~ ^[0-9]+$ ]]

python3 -u -m http.server "$port" --bind 127.0.0.1 --directory "$http_dir" >"$scratch/http-server.log" 2>&1 &
http_pid=$!

python3 - "$port" <<'PY'
import sys, time, urllib.request

port = int(sys.argv[1])
deadline = time.monotonic() + 10.0
while time.monotonic() < deadline:
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/saved.css", timeout=1.0) as resp:
            body = resp.read().decode("utf-8", errors="replace")
            if resp.status == 200 and "rgb(12, 34, 56)" in body:
                sys.exit(0)
    except Exception:
        time.sleep(0.1)
sys.exit("HTTP fixture server did not become ready")
PY
echo "HTTP_SERVER started bind=127.0.0.1:$port directory=$http_dir"

mkdir -p "$scratch/tmp-reopen"
verify_window_manager || { echo 'Lost owned Openbox before the HTTP reopen fixture.' >&2; exit 1; }
env \
  TMPDIR="$scratch/tmp-reopen" \
  SYMUL_TEST_OFFLINE_SAVE_MODE="http-and-reopen" \
  SYMUL_TEST_OFFLINE_SAVE_LOOPBACK_PORT="$port" \
  SYMUL_TEST_OFFLINE_SAVE_CONTROL_FILE="$control_html" \
  SYMUL_TEST_OFFLINE_SAVE_HTTP_FILE="$http_html" \
  LD_PRELOAD="$cef_lib" \
  "$test_bin" >"$scratch/http-reopen.log" 2>&1 &
browser_pid=$!

find_symul_window "$browser_pid" || {
  echo 'The owned http-and-reopen Symul window did not open.' >&2
  exit 1
}
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 1000 650
wait_for_exact_title "$browser_pid" 'Symul | Start'

xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "http://127.0.0.1:$port/"
xdotool key --clearmodifiers Return
wait_for_exact_title "$browser_pid" 'Symul | Archive snapshot fixture'
click_probe "$browser_pid" "$scratch/http-reopen.log" 'live-http'

kill "$http_pid" 2>/dev/null || true
wait "$http_pid" 2>/dev/null || true
http_pid=''

python3 - "$port" <<'PY'
import socket, sys, time

port = int(sys.argv[1])
deadline = time.monotonic() + 5.0
while time.monotonic() < deadline:
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=0.3):
            time.sleep(0.1)
    except OSError:
        sys.exit(0)
sys.exit("HTTP fixture server port is still accepting connections after stop")
PY
echo "HTTP_SERVER stopped bind=127.0.0.1:$port"

timeout 5 xdotool windowactivate --sync "$window"
xdotool key --clearmodifiers ctrl+l ctrl+a
xdotool type --clearmodifiers "$control_file_url"
xdotool key --clearmodifiers Return
sleep 0.4
click_probe "$browser_pid" "$scratch/http-reopen.log" 'address-bar-reopen'

click_probe "$browser_pid" "$scratch/http-reopen.log" 'load-control-file'
wait_for_title_or_settle "$browser_pid" 'Symul | Complete HTML offline'
click_probe "$browser_pid" "$scratch/http-reopen.log" 'cef-frame-reopen-control'

click_probe "$browser_pid" "$scratch/http-reopen.log" 'load-unrewritten-file'
wait_for_title_or_settle "$browser_pid" 'Symul | Complete HTML missing style'
click_probe "$browser_pid" "$scratch/http-reopen.log" 'cef-frame-unrewritten-negative-control'

close_and_verify "$browser_pid" "$scratch/http-reopen.log" 'http-and-reopen'

echo "=== Step 3: Standalone symul-offline-bundle staged, moved on disk, and reopened in CEF ==="
stage_helper="$repo_root/crates/symul-offline-bundle/target/debug/examples/stage_moved_bundle"
if [[ ! -x "$stage_helper" ]]; then
  env -u LD_PRELOAD -u LD_LIBRARY_PATH cargo +stable build --offline \
    --manifest-path "$repo_root/crates/symul-offline-bundle/Cargo.toml" \
    --example stage_moved_bundle
fi
mkdir -p "$scratch/bundle-staging" "$scratch/bundle-relocated" "$scratch/tmp-moved"
env -u LD_PRELOAD -u LD_LIBRARY_PATH "$stage_helper" \
  "$scratch/bundle-staging/initial-bundle" \
  "$scratch/bundle-relocated/moved-bundle"
[[ ! -e "$scratch/bundle-staging/initial-bundle" ]]
[[ -f "$scratch/bundle-relocated/moved-bundle/index.html" ]]

verify_window_manager || { echo 'Lost owned Openbox before the moved-bundle fixture.' >&2; exit 1; }
env \
  TMPDIR="$scratch/tmp-moved" \
  SYMUL_TEST_OFFLINE_SAVE_MODE="moved-bundle" \
  SYMUL_TEST_OFFLINE_SAVE_BUNDLE_HTML="$scratch/bundle-relocated/moved-bundle/index.html" \
  LD_PRELOAD="$cef_lib" \
  "$test_bin" >"$scratch/moved-bundle.log" 2>&1 &
browser_pid=$!

find_symul_window "$browser_pid" || {
  echo 'The owned moved-bundle Symul window did not open.' >&2
  exit 1
}
timeout 5 xdotool windowactivate --sync "$window"
xdotool windowsize "$window" 1000 650
wait_for_title_or_settle "$browser_pid" 'Symul | Moved offline bundle'
click_probe "$browser_pid" "$scratch/moved-bundle.log" 'moved-bundle'
close_and_verify "$browser_pid" "$scratch/moved-bundle.log" 'moved-bundle'

echo "=== HTTP fixture server log ==="
cat "$scratch/http-server.log"

if [[ -n "${GITHUB_ACTIONS:-}" ]]; then
  python3 - "$scratch" "$runtime" <<'PY'
import os, pathlib, subprocess, sys

scratch = pathlib.Path(sys.argv[1])
runtime = pathlib.Path(sys.argv[2])

def escape_notice(text: str) -> str:
    return text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")

def cmd_out(args):
    try:
        return subprocess.check_output(args, text=True, stderr=subprocess.STDOUT).strip()
    except Exception as exc:
        return str(exc)

archive = (runtime / "archive.json").read_text(encoding="utf-8").strip() if (runtime / "archive.json").is_file() else "missing"
env_text = "\n".join([
    f"uname={cmd_out(['uname', '-srvmo'])}",
    f"rustc={cmd_out(['rustc', '+stable', '-V'])}",
    f"cargo={cmd_out(['cargo', '+stable', '-V'])}",
    f"python3={cmd_out(['python3', '--version'])}",
    f"archive_json={archive}",
])
boundaries = (scratch / "boundaries.log").read_text(encoding="utf-8").strip()
direct_lines = [
    line for line in (scratch / "direct-control.log").read_text(encoding="utf-8", errors="replace").splitlines()
    if line.startswith(("OFFLINE_SAVE_OBSERVATION ", "OFFLINE_SAVE_CONSOLE "))
]
moved_lines = [
    line for line in (scratch / "moved-bundle.log").read_text(encoding="utf-8", errors="replace").splitlines()
    if line.startswith(("OFFLINE_SAVE_OBSERVATION ", "OFFLINE_SAVE_CONSOLE "))
]
reopen_lines = [
    line for line in (scratch / "http-reopen.log").read_text(encoding="utf-8", errors="replace").splitlines()
    if line.startswith(("OFFLINE_SAVE_OBSERVATION ", "OFFLINE_SAVE_CONSOLE "))
]
http_srv = (scratch / "http-server.log").read_text(encoding="utf-8", errors="replace").strip()

print(f"::notice title=offline-save-env::{escape_notice(env_text)}")
print(f"::notice title=offline-save-boundaries::{escape_notice(boundaries)}")
print(f"::notice title=offline-save-direct::{escape_notice(chr(10).join(direct_lines))}")
print(f"::notice title=offline-save-moved-bundle::{escape_notice(chr(10).join(moved_lines))}")
print(f"::notice title=offline-save-reopen::{escape_notice(chr(10).join(reopen_lines))}")
print(f"::notice title=offline-save-http-log::{escape_notice(http_srv)}")

summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
if summary_path:
    with open(summary_path, "a", encoding="utf-8") as handle:
        handle.write("## Offline Save Fixture Receipts\n\n```text\n")
        handle.write(env_text + "\n\n" + boundaries + "\n\n")
        handle.write("\n".join(direct_lines) + "\n\n")
        handle.write("\n".join(moved_lines) + "\n\n")
        handle.write("\n".join(reopen_lines) + "\n\n")
        handle.write(http_srv + "\n```\n")
PY
fi

echo "Dedicated Ubuntu CEF offline save fixture verified local control, moved offline bundle, live HTTP, address-bar policy, CEF frame reopen, negative control, and normal shutdown."
