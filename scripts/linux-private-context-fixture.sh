#!/usr/bin/env bash
# Dedicated fixture executable: real sandboxed CEF, synthetic loopback only.
set -euo pipefail
[[ $# == 2 && -x "$1" && "$2" == /*/libcef.so && -f "$2" && -n "$DISPLAY" ]]
[[ "$(id -u)" != 0 ]]
runtime="$(dirname -- "$2")"
[[ -f "$runtime/resources.pak" && -d "$runtime/locales" ]]
scratch="$(mktemp -d)"
browser_pid=''
fixture_pid=''
wm_pid=''
cleanup() {
  local result=$?
  trap - EXIT
  for pid in "$browser_pid" "$fixture_pid" "$wm_pid"; do
    if [[ -n "$pid" ]]; then
      if jobs -p | grep -Fxq -- "$pid"; then kill "$pid" 2>/dev/null || true; fi
      wait "$pid" 2>/dev/null || true
    fi
  done
  if (( result != 0 )); then
    [[ ! -f "$scratch/browser.log" ]] || tail -n 40 "$scratch/browser.log" >&2
    [[ ! -f "$scratch/fixture.log" ]] || tail -n 25 "$scratch/fixture.log" >&2
  fi
  rm -rf -- "$scratch"
  exit "$result"
}
trap cleanup EXIT
export TMPDIR="$scratch"
openbox --sm-disable >"$scratch/window-manager.log" 2>&1 &
wm_pid=$!
python3 -u - "$scratch/fixture.port" >"$scratch/fixture.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import sys

KEY = "symul_fixture_cookie"
NORMAL_COOKIE, PRIVATE_COOKIE = "g_test_only", "p_test_only"
NORMAL_STORAGE, PRIVATE_STORAGE = "g_storage_only", "p_storage_only"

READS = {
    "/normal-write": (None, None, NORMAL_COOKIE, NORMAL_STORAGE),
    "/private-empty": (None, None, None, None),
    "/private-write": (None, None, PRIVATE_COOKIE, PRIVATE_STORAGE),
    "/normal-after": (NORMAL_COOKIE, NORMAL_STORAGE, None, None),
    "/control-read": (NORMAL_COOKIE, NORMAL_STORAGE, None, None),
    "/peer-read": (PRIVATE_COOKIE, PRIVATE_STORAGE, None, None),
    "/fresh-empty": (None, None, None, None),
    "/normal-final": (NORMAL_COOKIE, NORMAL_STORAGE, None, None),
}

JS = r"""
addEventListener("load", () => {
  try {
    const [name, initialCookie, initialStorage, writeCookie, writeStorage] = VALUES;
    const expectCookie = value => value === null ? "" : "symul_fixture_cookie=" + value;
    if (document.cookie !== expectCookie(initialCookie)
        || localStorage.getItem("symul-fixture-storage") !== initialStorage) {
      throw new Error("initial storage mismatch");
    }
    if (writeCookie !== null) {
      document.cookie = expectCookie(writeCookie) + "; Path=/; SameSite=Lax";
      localStorage.setItem("symul-fixture-storage", writeStorage);
      if (document.cookie !== expectCookie(writeCookie)
          || localStorage.getItem("symul-fixture-storage") !== writeStorage) {
        throw new Error("read back mismatch");
      }
    }
    document.title = "Fixture storage passed: " + name;
  } catch (_) {
    document.title = "Fixture storage mismatch";
  }
}, { once: true });
"""

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        host = self.headers.get("Host")
        if host != f"127.0.0.1:{self.server.server_port}":
            print("fixture unexpected host", flush=True)
            self.send_error(409)
            return

        if self.path == "/favicon.ico":
            self.send_response(204)
            self.end_headers()
            return
        expected = READS.get(self.path)
        if expected is None:
            print("fixture unexpected route", flush=True)
            self.send_error(409)
            return

        initial = expected[0]
        headers = self.headers.get_all("Cookie", [])
        wanted = [] if initial is None else [f"{KEY}={initial}"]
        name = self.path[1:]
        if headers != wanted:
            print(f"cookie-header mismatch: {name}", flush=True)
            page = '<title>Fixture storage mismatch</title>'
        else:
            seen = "none" if initial is None else ("normal" if initial == NORMAL_COOKIE else "private")
            print(f"verified {name} {seen}", flush=True)
            page = '<title>Fixture storage waiting</title><script>' + JS.replace(
                "VALUES", json.dumps([name, *expected])
            ) + '</script>'

        html = f"<!doctype html><meta charset=utf-8>{page}".encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(html)))
        self.end_headers()
        self.wfile.write(html)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as http:
    Path(sys.argv[1]).write_text(str(http.server_port), encoding="ascii")
    http.serve_forever()
PY
fixture_pid=$!
for _ in {1..80}; do
  [[ -s "$scratch/fixture.port" ]] && break
  sleep 0.15
done
port="$(cat "$scratch/fixture.port")"
[[ "$port" =~ ^[0-9]{1,5}$ ]]
env -u LD_LIBRARY_PATH -u LD_PRELOAD SYMUL_CEF_RESOURCES="$runtime" \
  SYMUL_TEST_PRIVATE_CONTEXT_LOOPBACK_PORT="$port" LD_PRELOAD="$2" \
  "$1" >"$scratch/browser.log" 2>&1 &
browser_pid=$!
for _ in {1..160}; do
  if grep -qF 'Private context fixture rejected:' "$scratch/browser.log"; then
    echo 'The native fixture reported a failed gate.' >&2
    exit 1
  fi
  if ! kill -0 "$browser_pid" 2>/dev/null; then break; fi
  sleep 0.25
done
if kill -0 "$browser_pid" 2>/dev/null; then
  echo 'The dedicated storage context fixture did not complete normal close.' >&2
  exit 1
fi
wait "$browser_pid"
browser_pid=''
[[ "$(grep -xcF 'Symul synthetic web storage contexts verified after normal close.' "$scratch/browser.log")" == 1 ]]
diff -u - "$scratch/fixture.log" <<'EXPECTED'
verified normal-write none
verified private-empty none
verified private-write none
verified normal-after normal
verified control-read normal
verified peer-read private
verified fresh-empty none
verified normal-final normal
EXPECTED
echo 'Dedicated Ubuntu CEF fixture verified cookie and localStorage isolation and normal close.'
