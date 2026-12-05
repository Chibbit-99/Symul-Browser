#!/usr/bin/env bash
# Source from linux-smoke.sh after the independent native Session Links
# folder phase. Uses that script's private Xvfb, work directory and launcher.
# Only the helpers below and one owned loopback fixture child are new.

bulk_session_fixture() {
  python3 -u - "$scratch/bulk-fixture.port" >"$scratch/bulk-fixture.log" 2>&1 <<'PY' &
from errno import EADDRINUSE
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
from threading import Lock

counts = {"numeric": 0, "local": 0}
lock = Lock()

STALE_LISTENER = """
const channel = new BroadcastChannel("symul-synthetic-bulk-stale");
channel.addEventListener("message", (event) => {
  if (event.data !== "invalidate-first") return;
  history.replaceState(null, "", "/?bulk-stale");
  if (location.search === "?bulk-stale") channel.postMessage("invalidated-first");
});
"""

STALE_CONTROL = """
const channel = new BroadcastChannel("symul-synthetic-bulk-stale");
channel.addEventListener("message", (event) => {
  if (event.data === "invalidated-first") document.title = "Bulk hidden root changed";
});
document.querySelector("button").addEventListener("click", () =>
  channel.postMessage("invalidate-first"),
);
"""

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path == "/favicon.ico":
            self.send_response(204)
            self.end_headers()
            return

        port = self.server.server_port
        host = self.headers.get("Host")
        role = {f"127.0.0.1:{port}": "numeric", f"localhost:{port}": "local"}.get(host)
        if self.path != "/" or role is None:
            print("bulk unexpected", flush=True)
            self.send_error(409)
            return

        with lock:
            counts[role] += 1
            index = counts[role]
            print(f"bulk GET {role} {index}", flush=True)

        title = f"Bulk {role} {index} ready"
        content = ""
        if role == "numeric" and index == 3:
            # This is a hidden duplicate of numeric tab 4 in the second
            # browser. It changes its own document identity without a GET.
            content = f"<script>{STALE_LISTENER}</script>"
        if role == "numeric" and index == 4:
            content = (
                '<button style="position:fixed;left:8px;right:8px;bottom:26px;'
                'height:44px;">Change the synthetic hidden root</button>'
                f"<script>{STALE_CONTROL}</script>"
            )
        data = ("<!doctype html><html><meta charset=utf-8>"
                f"<title>{title}</title><body>{content}</body></html>").encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

class BulkLoopbackServer(ThreadingHTTPServer):
    # A live socket from another fixture must never share this endpoint.
    allow_reuse_port = False


def bind_bulk_fixture():
    # Avoid the observed 8/0-to-6 OCR substitutions on arbitrary ephemeral
    # ports. Keep exact port text in every native assertion; never relax OCR.
    for port in (53723, 57293):
        try:
            return BulkLoopbackServer(("127.0.0.1", port), Fixture)
        except OSError as error:
            if error.errno != EADDRINUSE:
                raise
    raise SystemExit("No owned Session Links fixture port was available.")


with bind_bulk_fixture() as http:
    # The exact already-bound/listening socket stays owned for the entire run.
    Path(sys.argv[1]).write_text(str(http.server_port), encoding="ascii")
    http.serve_forever()
PY
  bulk_fixture_pid=$!
  for _ in {1..100}; do
    [[ -s "$scratch/bulk-fixture.port" ]] && break
    sleep 0.05
  done
  bulk_port="$(cat "$scratch/bulk-fixture.port")"
  [[ "$bulk_port" =~ ^[0-9]{1,5}$ ]] && (( bulk_port > 0 && bulk_port <= 65535 ))
}

bulk_session_cleanup() {
  # This is a child of this shell, not a discovered or application PID.
  if [[ -n "${bulk_fixture_pid:-}" ]]; then
    if jobs -pr | grep -Fxq -- "$bulk_fixture_pid"; then
      kill "$bulk_fixture_pid" 2>/dev/null || true
    fi
    wait "$bulk_fixture_pid" 2>/dev/null || true
    bulk_fixture_pid=''
  fi
}

bulk_session_counts() {
  local expected_numeric="$1" expected_local="$2" numeric local_hits
  numeric="$(awk '$1 == "bulk" && $2 == "GET" && $3 == "numeric" {n++} END {print n+0}' "$scratch/bulk-fixture.log")"
  local_hits="$(awk '$1 == "bulk" && $2 == "GET" && $3 == "local" {n++} END {print n+0}' "$scratch/bulk-fixture.log")"
  if [[ "$numeric" != "$expected_numeric" || "$local_hits" != "$expected_local" ]] ||
     grep -Fxq 'bulk unexpected' "$scratch/bulk-fixture.log"; then
    printf 'Bulk fixture expected exact document GETs numeric=%s localhost=%s; saw %s/%s.\n' \
      "$expected_numeric" "$expected_local" "$numeric" "$local_hits" >&2
    return 1
  fi
}

bulk_session_three_tabs() {
  local numeric_a="$1" localhost_b="$2" numeric_c="$3"
  host_navigate "http://127.0.0.1:$bulk_port/"
  wait_title "Bulk numeric $numeric_a ready"
  xdotool key --clearmodifiers ctrl+t
  wait_title 'Symul | Start'
  host_navigate "http://localhost:$bulk_port/"
  wait_title "Bulk local $localhost_b ready"
  xdotool key --clearmodifiers ctrl+t
  wait_title 'Symul | Start'
  host_navigate "http://127.0.0.1:$bulk_port/"
  wait_title "Bulk numeric $numeric_c ready"
  [[ "$(width_now)" == 320 && "$(xdotool getwindowpid "$window")" == "$browser_pid" ]]
}

bulk_session_create_folder() {
  folder_click 208 17
  folder_text 3 'no session folder'
  xdotool type --clearmodifiers 'Field notes'
  folder_click 266 73
  folder_text 2 'folder field notes'
  folder_click 140 101
  folder_text 0 'foldered links'
  folder_text 3 'no session links'
}

bulk_session_open_review() {
  folder_click 208 17
  folder_text 2 'folder field notes'
  folder_click 240 101
  folder_text 0 'review tab roots'
  folder_text 1 'destination field notes'
  folder_text 2 'root 1 of 2 part 1 of 1'
  folder_text 3 "http 127001 $bulk_port"
  folder_text 6 'save 2 roots'
}

bulk_session_second_root() {
  folder_click 110 185
  folder_text 2 'root 2 of 2 part 1 of 1'
  folder_text 3 "http localhost $bulk_port"
}

linux_session_bulk_smoke() {
  local binary="$1" cef="$2" height
  bulk_session_fixture

  folder_launch "$binary" "$cef"
  bulk_session_three_tabs 1 1 2
  bulk_session_counts 2 1
  folder_open_shelf
  folder_text 3 'no session links'
  xdotool type --clearmodifiers "http://localhost:$bulk_port/unfiled"
  folder_click 280 45
  folder_text 3 '1 1'
  bulk_session_create_folder

  bulk_session_open_review
  # The physical Save candidate really exists and reads "Save 2 roots",
  # but must be disabled before the last required page is shown.
  folder_click 204 185
  folder_text 0 'review tab roots'
  folder_text 2 'root 1 of 2 part 1 of 1'
  bulk_session_counts 2 1
  bulk_session_second_root
  bulk_session_counts 2 1
  folder_click 204 185
  folder_text 0 'session folders'
  folder_text 1 'tab roots saved'
  folder_click 208 17
  folder_text 0 'foldered links'
  # Reviewing numeric A, then localhost B, with active numeric C duplicated
  # really yielded exactly two scoped records in logical order.
  folder_text 3 '2 2'
  folder_text 3 "localhost $bulk_port"
  folder_click 33 101
  folder_text 3 '1 2'
  folder_text 3 "127001 $bulk_port"
  folder_click 287 101
  folder_text 3 '2 2'
  bulk_session_counts 2 1
  folder_click 80 129
  wait_title 'Bulk local 2 ready'
  wait_menu menu-hidden
  bulk_session_counts 2 2
  xdotool key --clearmodifiers ctrl+w
  wait_title 'Bulk numeric 2 ready'
  folder_open_shelf
  folder_text 0 'foldered links'
  folder_click 208 17
  folder_text 2 'folder field notes'
  folder_click 48 101
  folder_text 0 'session links'
  folder_text 3 '1 1'
  folder_text 3 'localhost'
  bulk_session_counts 2 2
  xdotool key --clearmodifiers Escape
  wait_menu menu-hidden
  timeout 5 xdotool windowactivate --sync "$window" key alt+F4
  wait_browser_exit 'isolated bulk review and exact Open fixture'
  echo 'Native 320px bulk review saved two exact roots into the chosen folder; only explicit Open fetched a document.'

  folder_launch "$binary" "$cef"
  bulk_session_three_tabs 3 3 4
  bulk_session_counts 4 3
  folder_open_shelf
  folder_text 3 'no session links'
  bulk_session_create_folder
  bulk_session_open_review
  bulk_session_second_root
  # Physical DOM click in live foreground numeric C, below native review.
  # Only hidden numeric A answers after changing its own URL with no GET.
  [[ "$(xdotool getactivewindow)" == "$window" ]]
  height="$(xdotool getwindowgeometry --shell "$window" | awk -F= '$1 == "HEIGHT" { print $2 }')"
  [[ "$height" =~ ^[0-9]+$ ]] && (( height >= 480 && height <= 720 ))
  xdotool mousemove --window "$window" 160 "$((height - 48))" click 1
  wait_title 'Bulk hidden root changed'
  folder_text 0 'review tab roots'
  folder_text 2 'root 2 of 2 part 1 of 1'
  folder_text 3 "http localhost $bulk_port"
  bulk_session_counts 4 3

  # Visible roots remain deduped and identical, but A's exact current
  # authority is no longer valid. Neither A/C nor B may be inserted.
  folder_click 204 185
  folder_text 0 'session folders'
  folder_text 1 'tabs changed review roots again'
  folder_click 208 17
  folder_text 0 'foldered links'
  folder_text 3 'no session links'
  folder_click 208 17
  folder_text 2 'folder field notes'
  folder_click 48 101
  folder_text 0 'session links'
  folder_text 3 'no session links'
  bulk_session_counts 4 3
  xdotool key --clearmodifiers Escape
  wait_menu menu-hidden
  timeout 5 xdotool windowactivate --sync "$window" key alt+F4
  wait_browser_exit 'isolated stale background duplicate fixture'
  bulk_session_counts 4 3
  bulk_session_cleanup
  echo 'Native bulk review rejected the whole batch after the hidden duplicate root changed, without any document GET.'
}
