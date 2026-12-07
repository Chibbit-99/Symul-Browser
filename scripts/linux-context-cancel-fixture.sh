#!/usr/bin/env bash
# Dedicated native witness: explicitly cancel a pending CEF context; no private HostWindow.
set -euo pipefail
phase=startup
fail() { printf 'Context cancel fixture (%s): %s\n' "$phase" "$*" >&2; exit 1; }
[[ $# == 2 && "$1" == /* && -x "$1" && "$2" == /*/libcef.so && -r "$2" ]] ||
  fail 'Pass the dedicated harnessless fixture executable and pinned libcef.so.'
[[ "$UID" != 0 && -n ${XAUTHORITY:-} && -n ${DISPLAY:-} ]] ||
  fail 'Use private authenticated Xvfb as an ordinary user.'
for tool in python3 xdotool openbox timeout; do command -v "$tool" >/dev/null; done

python3 - <<'DISPLAY_CHECK' || fail 'Could not attest the dedicated Xvfb.'
import os
from pathlib import Path
import re


def proc(pid):
    return Path("/proc") / str(pid)


def cmdline(pid):
    root = proc(pid)
    if root.stat().st_uid != os.geteuid():
        return []
    return root.joinpath("cmdline").read_bytes().rstrip(b"\0").split(b"\0")


def parent(pid):
    # comm is parenthesized and may itself contain spaces or parentheses.
    return int(proc(pid).joinpath("stat").read_text().rsplit(")", 1)[1].split()[1])


def private_xvfb():
    display = os.environ.get("DISPLAY", "")
    if not re.fullmatch(r":[0-9]{1,6}(?:\.0)?", display):
        return False
    auth = Path(os.environ["XAUTHORITY"]).resolve(strict=True)
    if auth.stat().st_uid != os.geteuid() or not auth.is_file():
        return False
    pid = os.getppid()
    for _ in range(5):
        if pid <= 1:
            return False
        argv = cmdline(pid)
        if any(Path(os.fsdecode(v)).name == "xvfb-run" for v in argv[:2]):
            matches = []
            for child in (proc(pid) / "task" / str(pid) / "children").read_text().split():
                try:
                    args = cmdline(int(child))
                except FileNotFoundError:
                    continue
                if not args or Path(os.fsdecode(args[0])).name != "Xvfb":
                    continue
                if display.split(".")[0].encode("ascii") not in args or b"-listen" in args:
                    continue
                if not any(a == b"-nolisten" and b == b"tcp" for a, b in zip(args, args[1:])):
                    continue
                paths = [Path(os.fsdecode(b)).resolve(strict=True)
                         for a, b in zip(args, args[1:]) if a == b"-auth"]
                if paths == [auth]:
                    matches.append(child)
            return len(matches) == 1
        pid = parent(pid)
    return False


if os.geteuid() == 0 or not private_xvfb():
    raise SystemExit("context cancel fixture requires the private Xvfb owned by this xvfb-run")
DISPLAY_CHECK

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
wm_helper="$here/linux-offline-x11-ready.py"
[[ -r "$wm_helper" ]] || fail 'The owned window manager helper is missing.'
fixture_bin=$1
runtime_lib=$2
runtime=$(dirname -- "$runtime_lib")
[[ -f "$runtime/resources.pak" && -d "$runtime/locales" ]] ||
  fail 'The pinned CEF resources are incomplete.'
scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/symul-context-cancel.XXXXXX")
export TMPDIR="$scratch"
wm_pid='' server_pid='' browser_pid=''

stop_child() {
  local pid=$1
  [[ -n "$pid" ]] || return 0
  if jobs -pr | grep -Fxq -- "$pid"; then
    kill "$pid" 2>/dev/null || true
    for _ in {1..25}; do
      jobs -pr | grep -Fxq -- "$pid" || break
      sleep 0.10
    done
    if jobs -pr | grep -Fxq -- "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
  fi
  wait "$pid" 2>/dev/null || true
}

cleanup() {
  local rc=$?
  trap - EXIT
  stop_child "$browser_pid"
  stop_child "$server_pid"
  stop_child "$wm_pid"
  if (( rc != 0 )); then
    printf 'Context cancel fixture failed at %s.\n' "$phase" >&2
    if [[ -f "$scratch/browser.log" ]]; then
      grep -E '^Symul context cancel fixture(:| rejected:)' "$scratch/browser.log" |
        head -n 12 >&2 || true
    fi
    if [[ -f "$scratch/requests" ]]; then
      grep -E '^(source|survivor|unexpected)$' "$scratch/requests" | head -n 12 >&2 || true
    fi
  fi
  rm -rf -- "$scratch"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

wait_for() {
  local deadline=$((SECONDS + $1)); shift
  while (( SECONDS < deadline )); do
    if "$@"; then return 0; fi
    sleep 0.15
  done
  return 1
}
xdo() { timeout -k 1s 3s xdotool "$@"; }

env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 3s 180s python3 \
  "$wm_helper" start "$scratch/wm.ready" "$(type -P openbox)" >"$scratch/wm.log" 2>&1 &
wm_pid=$!
owns_wm() {
  local value
  [[ -s "$scratch/wm.ready" ]] && kill -0 "$wm_pid" 2>/dev/null || return 1
  value=$(cat -- "$scratch/wm.ready") || return 1
  [[ "$value" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  env -u LD_PRELOAD -u LD_LIBRARY_PATH timeout -k 1s 2s \
    python3 "$wm_helper" verify "$value" >/dev/null 2>&1
}
wait_for 25 owns_wm || fail 'The owned Openbox did not establish foreground routing.'

: >"$scratch/requests"
env -u LD_PRELOAD -u LD_LIBRARY_PATH python3 - "$scratch" >"$scratch/server.log" 2>&1 <<'SERVER' &
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import sys

base = Path(sys.argv[1])
pages = {
    "/context-cancel-source": ("source", "Context Cancel Source Ready"),
    "/context-cancel-survivor": ("survivor", "Context Cancel Survivor Ready"),
}
icon = (
    "data:image/gif;base64,"
    "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7"
)


class Fixture(BaseHTTPRequestHandler):
    def setup(self):
        self.request.settimeout(2)
        super().setup()

    def log_message(self, *args):
        pass

    def record(self, label):
        with (base / "requests").open("a", encoding="ascii") as ledger:
            ledger.write(label + "\n")

    def send_error(self, *args, **kwargs):
        self.record("unexpected")
        return super().send_error(*args, **kwargs)

    def do_GET(self):
        route = pages.get(self.path)
        host = [f"127.0.0.1:{self.server.server_port}"]
        if route is None or self.headers.get_all("Host") != host:
            self.send_error(404)
            return
        label, title = route
        document = (
            f'<!doctype html><meta charset="utf-8"><title>{title}</title>'
            f'<link rel="icon" href="{icon}"><h1>{title}</h1>'
        ).encode("utf-8")
        self.record(label)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(document)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(document)


with HTTPServer(("127.0.0.1", 0), Fixture) as server:
    staging = base / "port.pending"
    staging.write_text(str(server.server_port), encoding="ascii")
    staging.replace(base / "port")
    server.serve_forever()
SERVER
server_pid=$!
wait_for 8 test -s "$scratch/port" || fail 'The synthetic listener did not become ready.'
port=$(cat -- "$scratch/port")
[[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] && (( port <= 65535 )) ||
  fail 'The synthetic port was not canonical.'

phase=launch
owns_wm || fail 'The owned Openbox changed before startup.'
env -u LD_LIBRARY_PATH -u LD_PRELOAD SYMUL_CEF_RESOURCES="$runtime" \
  SYMUL_CONTEXT_CANCEL_FIXTURE_PORT="$port" LD_PRELOAD="$runtime_lib" \
  "$fixture_bin" >"$scratch/browser.log" 2>&1 &
browser_pid=$!

one_title() {
  local -a names
  kill -0 "$browser_pid" 2>/dev/null || return 1
  mapfile -t names < <(
    xdo search --all --onlyvisible --pid "$browser_pid" --name '^Symul( \| .*)?$' \
      2>/dev/null || true
  )
  [[ ${#names[@]} == 1 && ${names[0]} =~ ^[1-9][0-9]*$ ]] || return 1
  [[ $(xdo getwindowpid "${names[0]}" 2>/dev/null) == "$browser_pid" &&
     $(xdo getwindowname "${names[0]}" 2>/dev/null) == "Symul | $1" ]] || return 1
  printf '%s\n' "${names[0]}"
}

source_ready() { xid=$(one_title 'Context Cancel Source Ready'); }
survivor_ready() { [[ $(one_title 'Context Cancel Survivor Ready') == "$xid" ]]; }
ledger_exact() { [[ $(cat -- "$scratch/requests") == "$1" ]]; }
foreground() {
  owns_wm &&
    [[ $(xdo getwindowpid "$xid" 2>/dev/null) == "$browser_pid" &&
       $(xdo getactivewindow) == "$xid" && $(xdo getwindowfocus) == "$xid" ]]
}
press() { foreground && xdo key --clearmodifiers "$1"; }

cancelled='Symul context cancel fixture: reservation cancelled'
denied='Symul context cancel fixture: exact late callback refused'
admitted='Symul context cancel fixture: fresh route admitted without native install'
drained='Symul context cancel fixture: normal owner drained and CEF returned'
markers() {
  grep -E '^Symul context cancel fixture:' "$scratch/browser.log" 2>/dev/null
}
has_decisions() { [[ $(markers) == "$(printf '%s\n%s\n%s' "$cancelled" "$denied" "$admitted")" ]]; }

phase=source
xid=''
wait_for 25 source_ready && ledger_exact source || fail 'Expected one normal source window and GET.'
xdo windowactivate --sync "$xid" && foreground ||
  fail 'The identified source did not become exact foreground.'
[[ -z $(markers || true) ]] || fail 'The fixture acted before the explicit native gesture.'

phase=cancel-and-compare
press alt+f && wait_for 10 has_decisions ||
  fail 'The explicit abort and real async deny/admit callbacks were not witnessed.'
[[ $(one_title 'Context Cancel Source Ready') == "$xid" ]] &&
  foreground && ledger_exact source || fail 'The ordinary source or its ledger changed.'

phase=survivor
press ctrl+l && foreground &&
  xdo type --clearmodifiers "http://127.0.0.1:$port/context-cancel-survivor" &&
  press Return && wait_for 10 survivor_ready &&
  ledger_exact "$(printf 'source\nsurvivor')" ||
  fail 'The same native window did not handle exactly one subsequent deliberate request.'

phase=normal-close
press alt+F4 || fail 'Could not request ordinary window close.'
stopped() { ! kill -0 "$browser_pid" 2>/dev/null; }
wait_for 12 stopped && wait "$browser_pid" ||
  fail 'The genuine owner did not close and exit normally.'
browser_pid=''
window_gone() {
  local status
  xdo getdisplaygeometry >/dev/null 2>&1 || return 1
  if xdo getwindowgeometry "$xid" >/dev/null 2>&1; then
    return 1
  else
    status=$?
    [[ "$status" == 1 ]]
  fi
}
[[ $(markers) == "$(printf '%s\n%s\n%s\n%s' "$cancelled" "$denied" "$admitted" "$drained")" ]] &&
  ledger_exact "$(printf 'source\nsurvivor')" &&
  owns_wm && window_gone ||
  fail 'Final native drain, display, and exact route evidence did not agree.'
printf '%s\n' 'Verified explicit async context cancellation and normal survivor; no private window was installed.'
