#!/usr/bin/env bash
# Draft native bookmark preview fixture. Validate the source-derived optical
# bounds on a dedicated sandboxed Linux run before enabling in CI.
set -euo pipefail
umask 077
fail() { printf '%s\n' "Bookmark fixture: $1" >&2; exit 1; }

paging=0 toolbar=0 folders=0
if (( $# == 3 )); then
  case "$3" in
    --paging) paging=1 ;;
    --toolbar) toolbar=1 ;;
    --folders) folders=1 ;;
    *) fail 'Unknown native Bookmark fixture mode.' ;;
  esac
else
  (( $# == 2 )) || fail 'Expected the trusted desktop binary and its exact libcef.so.'
fi
[[ $(id -u) != 0 && $(id -u) == "$(id -ru)" && $(id -g) == "$(id -rg)" ]] ||
  fail 'An ordinary unprivileged user is required.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.[0-9]{1,2})?$ && -f ${XAUTHORITY:-} ]] ||
  fail 'An authenticated dedicated Xvfb display is required.'
for name in python3 openbox xdotool timeout realpath mktemp; do
  command -v "$name" >/dev/null || fail 'A declared fixture dependency is unavailable.'
done
binary="$(realpath -e -- "$1" 2>/dev/null)" || fail 'Invalid trusted desktop binary.'
lib="$(realpath -e -- "$2" 2>/dev/null)" || fail 'Invalid trusted CEF library.'
[[ $binary == /*/symul && -f $binary && -x $binary && $lib == /*/libcef.so && -f $lib ]] ||
  fail 'Expected the exact existing product binary and pinned CEF library.'
runtime="${lib%/*}"
[[ -f $runtime/resources.pak && -d $runtime/locales ]] ||
  fail 'The pinned runtime resources are incomplete.'
scripts="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
[[ -r $scripts/linux-offline-x11-ready.py ]] || fail 'The existing X11 readiness helper is unavailable.'

# This is an assertion in the existing authenticated Foundation run, not an
# optional diagnostic. The child completes its separate Openbox lifecycle
# before the original paging fixture allocates scratch or touches the display.
if (( paging == 1 )); then
  bash "${BASH_SOURCE[0]}" "$binary" "$lib" --folders
fi

scratch="$(mktemp -d /tmp/symul-bookmark-fixture.XXXXXXXX)" || fail 'Could not allocate private scratch.'
browser_pid='' server_pid='' wm_pid=''
stop_job() {
  local pid="$1"
  [[ -n "$pid" ]] || return 0
  if jobs -p | grep -Fxq -- "$pid"; then
    kill "$pid" 2>/dev/null || true
  fi
  wait "$pid" 2>/dev/null || true
}
cleanup() {
  local result=$?
  trap - EXIT
  stop_job "$browser_pid"
  stop_job "$server_pid"
  stop_job "$wm_pid"
  rm -rf -- "$scratch" 2>/dev/null || true
  if (( result != 0 )); then
    printf '%s\n' 'Bookmark fixture failed; private diagnostics were not printed.' >&2
  fi
  exit "$result"
}
trap cleanup EXIT

# This helper reports status only. Never put process arguments, synthetic
# records, test paths or localized exception bodies in the fixture output.
fixture_data() {
  python3 -I -B - "$@" 2>"$scratch/data.log" <<'PY'
import hashlib
import json
import os
import stat
import sys
from pathlib import Path

def inventory(root):
    root_info = root.lstat()
    if not stat.S_ISDIR(root_info.st_mode) or root_info.st_uid != os.geteuid():
        raise ValueError("unexpected fixture root identity")
    result = {"": [root_info.st_dev, root_info.st_ino, root_info.st_mode, root_info.st_mtime_ns]}
    for parent, directories, files in os.walk(root, followlinks=False):
        if len(result) + len(directories) + len(files) > 32:
            raise ValueError("unexpected fixture inventory size")
        for label in sorted(directories + files):
            path = Path(parent) / label
            info = path.lstat()
            identity = [
                info.st_mode, info.st_dev, info.st_ino, info.st_nlink, info.st_uid,
                info.st_gid, info.st_size, info.st_mtime_ns, info.st_ctime_ns,
            ]
            content = None
            if stat.S_ISLNK(info.st_mode):
                content = os.readlink(path)
            elif stat.S_ISREG(info.st_mode):
                if info.st_size > 1_048_576:
                    raise ValueError("unexpected file size")
                fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
                with os.fdopen(fd, "rb") as f:
                    opened = os.fstat(f.fileno())
                    if (opened.st_dev, opened.st_ino, opened.st_mode, opened.st_size) != (
                        info.st_dev, info.st_ino, info.st_mode, info.st_size
                    ):
                        raise ValueError("fixture entry changed while being inspected")
                    body = f.read(1_048_577)
                    if len(body) != info.st_size:
                        raise ValueError("unexpected fixture read length")
                    content = hashlib.sha256(body).hexdigest()
            elif not stat.S_ISDIR(info.st_mode):
                raise ValueError("unexpected fixture entry type")
            result[str(path.relative_to(root))] = [identity, content]
    return result

step, raw_root, raw_ledger, *rest = sys.argv[1:]
root = Path(raw_root)
ledger = Path(raw_ledger)
if step == "seed":
    port, nonce, *mode = rest
    if mode not in ([], ["folders"]):
        raise ValueError("unexpected fixture seed mode")
    if not port.isascii() or not port.isdecimal() or not 0 < int(port) <= 65535:
        raise ValueError("unexpected fixture port")
    if len(nonce) != 24 or any(c not in "0123456789abcdef" for c in nonce):
        raise ValueError("unexpected fixture token")
    root.mkdir(mode=0o700)
    data = {
        "version": 1,
        "records": [
            {"kind": "folder", "id": 1, "parent": None, "order": 0, "title": "Proof Folder"},
            {"kind": "link", "id": 2, "parent": 1, "order": 0, "title": "Proof Alpha",
             "url": f"http://127.0.0.1:{port}/trap/{nonce}/alpha"},
            {"kind": "link", "id": 3, "parent": None, "order": 1, "title": "Proof Beta",
             "url": f"http://127.0.0.1:{port}/trap/{nonce}/beta"},
        ],
    }
    for case in ("valid", "absent", "corrupt", "symlink", "link-target", "decoy", "pagination"):
        (root / case).mkdir(mode=0o700)
    for case in ("valid", "link-target"):
        with (root / case / "bookmarks.json").open("x", encoding="ascii") as f:
            json.dump(data, f, ensure_ascii=True, separators=(",", ":"))
    pagination = {
        "version": 1,
        "records": [
            {"kind": "link", "id": order + 1, "parent": None, "order": order,
             "title": {0: "Proof Alpha", 7: "Proof Delta", 14: "Proof Tango"}.get(order, "Proof Plain"),
             "url": f"http://127.0.0.1:{port}/trap/{nonce}/page-{order}"}
            for order in range(33)
        ],
    }
    with (root / "pagination" / "bookmarks.json").open("x", encoding="ascii") as f:
        json.dump(pagination, f, ensure_ascii=True, separators=(",", ":"))
    if mode == ["folders"]:
        (root / "folders").mkdir(mode=0o700)
        folder_records = [
            {"kind": "folder", "id": order + 1, "parent": None, "order": order, "title": title}
            for order, title in enumerate((
                "Shared", "Shared", "Empty", "https://secret.invalid/a", "Green",
                "Silver", "Yellow", "Last", "Beyond sample",
            ))
        ]
        folder_records.extend(
            {"kind": "link", "id": 10 + order, "parent": parent, "order": 9 if parent is None else 0,
             "title": title, "url": f"http://127.0.0.1:{port}/trap/{nonce}/{marker}"}
            for order, (parent, title, marker) in enumerate((
                (1, "Proof Alpha", "folder-first"),
                (2, "Proof Beta", "folder-second"),
                (9, "Proof Delta", "folder-capped"),
                (None, "Proof Tango", "folder-root"),
            ))
        )
        with (root / "folders" / "bookmarks.json").open("x", encoding="ascii") as f:
            json.dump({"version": 1, "records": folder_records}, f, ensure_ascii=True, separators=(",", ":"))
    with (root / "corrupt" / "bookmarks.json").open("xb") as f:
        f.write(b"{incomplete synthetic document\n")
    (root / "symlink" / "bookmarks.json").symlink_to("../link-target/bookmarks.json")
    data["records"][1]["title"] = "Wrong Decoy"
    with (root / "decoy" / "bookmarks.json").open("x", encoding="ascii") as f:
        json.dump(data, f, ensure_ascii=True, separators=(",", ":"))
    with ledger.open("x", encoding="ascii") as f:
        json.dump(inventory(root), f, ensure_ascii=True, sort_keys=True)
elif step == "unchanged" and not rest:
    with ledger.open("r", encoding="ascii") as f:
        expected = json.load(f)
    if inventory(root) != expected:
        raise ValueError("fixture store changed")
else:
    raise ValueError("unknown fixture step")
PY
}

# Read only the exact app's /proc files and children named by its own task
# children lists. Never enumerate other processes, environments or argv.
owned_helper_argv() {
  python3 -I -B - "$@" 2>"$scratch/process.log" <<'PY'
import os
import sys
from itertools import islice
from pathlib import Path

raw_parent, raw_binary, raw_store = sys.argv[1:]
pid = int(raw_parent)
base = Path("/proc")
binary_info = os.stat(raw_binary)
exe = (binary_info.st_dev, binary_info.st_ino)
uid = os.geteuid()
flag = b"--bookmarks-dir="
private_path = os.fsencode(raw_store)
private_marker = os.fsencode(Path(raw_store).parent.name)
if not private_marker.startswith(b"bookmark-source-"):
    raise ValueError("unexpected scratch identifier")

def read(path, limit=16_384):
    with path.open("rb") as f:
        data = f.read(limit + 1)
    if len(data) > limit:
        raise ValueError("process read exceeds bound")
    return data

def identity(process):
    fields = read(process / "stat", 4096).rpartition(b") ")[2].split()
    if len(fields) < 20:
        raise ValueError("incomplete process identity")
    return int(fields[1]), int(fields[19])

def exact_exe(process):
    i = (process / "exe").stat()
    return (i.st_dev, i.st_ino) == exe and process.stat().st_uid == uid

def argv(process):
    result = read(process / "cmdline")
    if not result or not result.endswith(b"\0"):
        raise ValueError("missing bounded process argv")
    return result[:-1].split(b"\0")

parent = base / str(pid)
before = identity(parent)
if not exact_exe(parent):
    raise ValueError("unexpected rooted process identity")
args = argv(parent)
if args.count(flag + private_path) != 1 or sum(a.startswith(flag) for a in args) != 1:
    raise ValueError("missing exact positive parent option")
if any(a.startswith(b"--type=") for a in args) or identity(parent) != before:
    raise ValueError("rooted process changed")
thread_root = parent / "task"
threads = list(islice(thread_root.iterdir(), 257))
if not threads or len(threads) > 256:
    raise ValueError("unexpected browser task count")
children = set()
for thread in threads:
    if not thread.name.isascii() or not thread.name.isdecimal():
        raise ValueError("unexpected rooted task identifier")
    try:
        words = read(thread / "children", 4096).split()
    except FileNotFoundError:
        continue  # a browser thread exited during the bounded scan
    for word in words:
        if not word.isdigit() or len(word) > 10:
            raise ValueError("unexpected direct child identifier")
        children.add(int(word))
    if len(children) > 32:
        raise ValueError("unexpected browser direct-child count")
helper_types = {
    b"--type=zygote", b"--type=renderer", b"--type=gpu-process", b"--type=utility",
}
count = 0
for child in children:
    member = base / str(child)
    try:
        start = identity(member)
        if start[0] != pid or not exact_exe(member):
            continue
        arguments = argv(member)
        if identity(member) != start or not exact_exe(member):
            continue
    except (FileNotFoundError, PermissionError):
        continue  # exited or inaccessible direct children are never counted
    types = [a for a in arguments if a.startswith(b"--type=")]
    if len(types) != 1 or types[0] not in helper_types:
        continue
    if any(flag[:-1] in a or private_path in a or private_marker in a for a in arguments):
        raise SystemExit(3)  # an observed leak is final, never retry it
    count += 1
if identity(parent) != before or not exact_exe(parent) or not count:
    raise ValueError("no stable direct CEF helper positively verified")
PY
}

start_loopback() {
  local token="$1"
  python3 -I -B - "$scratch/port" "$scratch/requests" "$token" \
    >"$scratch/server.log" 2>&1 <<'PY' &
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import sys

port_path, ledger_path, trap_token = sys.argv[1:]
fixtures = {"valid", "absent", "corrupt", "symlink", "default", "restart", "secondary", "pagination", "folders"}
page = b"""<!doctype html><meta charset=utf-8><meta http-equiv=Content-Security-Policy
content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:">
<link rel=icon href="data:,"><title>Bookmark Fixture Ready</title>
<style>html{background:#17ac79}body{margin:20px}</style><p>Disposable test page</p>
<script>addEventListener('keydown',e=>{
if(e.isTrusted&&e.key==='k')document.title='Bookmark Fixture Focus';
});</script>"""

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        case = self.path.removeprefix("/fixture/")
        if self.path == "/favicon.ico":
            label, status, body = "favicon", 404, b""
        elif self.path.startswith("/trap/" + trap_token + "/"):
            label, status, body = "trap", 200, b"unexpected bookmark visit"
        elif self.path.startswith("/fixture/") and case in fixtures:
            label, status, body = case, 200, page
        else:
            label, status, body = "unknown", 404, b""
        with Path(ledger_path).open("a", encoding="ascii") as log:
            log.write(label + "\n")
        self.send_response(status)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

with HTTPServer(("127.0.0.1", 0), Handler) as server:
    Path(ledger_path).touch(exist_ok=False)
    temp = Path(port_path + ".new")
    temp.write_text(str(server.server_port) + "\n", encoding="ascii")
    temp.replace(port_path)
    server.serve_forever()
PY
  server_pid=$!
  local turn
  for turn in {1..40}; do
    [[ ! -s "$scratch/port" ]] || break
    kill -0 "$server_pid" 2>/dev/null || fail 'The loopback fixture stopped before readiness.'
    sleep 0.1
  done
  [[ -s "$scratch/port" ]] || fail 'Loopback readiness timed out.'
  read -r port <"$scratch/port"
  [[ $port =~ ^[0-9]{1,5}$ ]] && (( 10#$port > 0 && 10#$port <= 65535 )) ||
    fail 'Unexpected loopback port receipt.'
}

start_wm() {
  local openbox
  openbox="$(type -P openbox)" || fail 'Openbox is unavailable.'
  env -u LD_LIBRARY_PATH -u LD_PRELOAD python3 -I -B "$scripts/linux-offline-x11-ready.py" \
    start "$scratch/wm.ready" "$openbox" >"$scratch/wm.log" 2>&1 &
  wm_pid=$!
  local turn wm_owner
  for turn in {1..60}; do
    [[ ! -s "$scratch/wm.ready" ]] || break
    kill -0 "$wm_pid" 2>/dev/null || fail 'The dedicated window manager stopped.'
    sleep 0.1
  done
  [[ -s "$scratch/wm.ready" ]] || fail 'Window manager readiness timed out.'
  read -r wm_owner <"$scratch/wm.ready"
  [[ $wm_owner =~ ^[0-9]{1,10}$ ]] && \
    env -u LD_LIBRARY_PATH -u LD_PRELOAD python3 -I -B "$scripts/linux-offline-x11-ready.py" \
      verify "$wm_owner" >"$scratch/wm-verify.log" 2>&1 ||
    fail 'The dedicated Openbox owner could not be verified.'
}

launch_owned_browser() {
  local case="$1" selected="$2" private="$scratch/profile-$1" turn
  [[ $case =~ ^(valid|absent|corrupt|symlink|default|restart|pagination|folders)$ ]] ||
    fail 'Unexpected fixed fixture case.'
  mkdir -m 700 -- "$private" "$private/home" "$private/tmp" "$private/cache" "$private/config" \
    "$private/data" "$private/state" "$private/run" 2>"$scratch/profile.log" ||
    fail 'Could not initialize isolated profile directories.'
  local opts=("--start-url=http://127.0.0.1:$port/fixture/$case")
  if [[ -n $selected ]]; then
    [[ $selected == "$store_root"/* ]] || fail 'Selection escaped the synthetic store.'
    opts+=("--bookmarks-dir=$selected")
  fi
  env -i PATH=/usr/bin:/bin HOME="$private/home" TMPDIR="$private/tmp" \
    XDG_CACHE_HOME="$private/cache" XDG_CONFIG_HOME="$private/config" \
    XDG_DATA_HOME="$private/data" XDG_STATE_HOME="$private/state" \
    XDG_RUNTIME_DIR="$private/run" DISPLAY="$DISPLAY" XAUTHORITY="$XAUTHORITY" \
    LC_ALL=C.UTF-8 SYMUL_CHROME_THEME=light SYMUL_CEF_RESOURCES="$runtime" \
    LD_LIBRARY_PATH="$runtime" LD_PRELOAD="$lib" "$binary" "${opts[@]}" \
    >"$scratch/browser.log" 2>&1 &
  browser_pid=$!
  window=''
  for turn in {1..100}; do
    window="$(xdotool search --all --onlyvisible --pid "$browser_pid" \
      --name '^Symul \| Bookmark Fixture Ready$' 2>/dev/null || true)"
    [[ $window =~ ^[0-9]{1,12}$ ]] && break
    kill -0 "$browser_pid" 2>/dev/null || fail 'The ordinary browser exited before readiness.'
    sleep 0.2
  done
  [[ $window =~ ^[0-9]{1,12}$ ]] && \
    [[ $(xdotool getwindowpid "$window" 2>/dev/null) == "$browser_pid" ]] ||
    fail 'Expected exactly one positively owned ready window.'
  timeout 5 xdotool windowactivate --sync "$window" 2>/dev/null ||
    fail 'Could not activate the owned browser window.'
  xdotool windowsize "$window" 320 620 2>/dev/null || fail 'Could not resize the owned window.'
  for turn in {1..40}; do
    if [[ $(xdotool getactivewindow 2>/dev/null) == "$window" ]] && \
      xdotool getwindowgeometry --shell "$window" 2>/dev/null | grep -qx 'WIDTH=320'; then
      return 0
    fi
    sleep 0.1
  done
  fail 'Exact 320px owner geometry was not observed.'
}

assert_requests() {
  local expected="$1" actual
  actual="$(grep -vFx 'favicon' "$scratch/requests" 2>/dev/null || true)"
  [[ $actual == "$expected" ]] || fail 'Unexpected loopback route sequence.'
}

assert_store_unchanged() {
  fixture_data unchanged "$store_root" "$scratch/baseline.json" ||
    fail 'A controlled store, input link or absent entry changed unexpectedly.'
}

check_owned_helper_boundary() {
  local selected="$1" turn status
  for turn in {1..30}; do
    if owned_helper_argv "$browser_pid" "$binary" "$selected"; then
      printf '%s\n' 'Browser option present; positively owned direct CEF helper argv did not contain the private option or marker.'
      return 0
    else
      status=$?
      (( status != 3 )) || fail 'A directly owned CEF helper exposed a private option or marker.'
    fi
    kill -0 "$browser_pid" 2>/dev/null || break
    sleep 0.15
  done
  fail 'The bounded direct CEF helper property could not be verified.'
}

report_private_close_failure() {
  # Read only the tail of this run's private browser log. The only observable
  # output is a fixed class, never a line, path, option, report or marker.
  if ! python3 -I -B - "$scratch/browser.log" "$1" 2>/dev/null <<'PY'
import os
import re
import sys

try:
    with open(sys.argv[1], "rb") as log:
        end = log.seek(0, os.SEEK_END)
        log.seek(max(0, end - 16_384))
        tail = log.read(16_384)
except OSError:
    tail = b""

checks = (
    ("symul-lifetime-invariant", rb"(?m)^Symul native lifetime invariant: "),
    ("allocator-fatal", rb"(?m)^(?:corrupted (?:double-linked list|size vs\. prev_size)|"
                        rb"(?:malloc|free|realloc|munmap_chunk)\(\): )"),
    ("rust-panic", rb"(?m)^thread .* panicked at |^fatal runtime error: "),
    ("chromium-fatal", rb"(?m)^\[[0-9]+:[0-9]+:[0-9/.]+:FATAL:"),
)
label = next((label for label, pattern in checks if re.search(pattern, tail)), None)
if label is None:
    label = "unclassified-abort" if sys.argv[2] == "134" else "unclassified-exit"
print(f"Bookmark close failure class: {label}")
PY
  then
    printf '%s\n' 'Bookmark close failure class: classifier-unavailable'
  fi
}

close_owned_browser() {
  local turn status='' problem=''
  # Keep Bash's signal/job message (which can include argv) private as well.
  {
    if [[ $(xdotool getwindowpid "$window" 2>/dev/null) != "$browser_pid" ]]; then
      problem=owner
    elif ! { timeout 5 xdotool windowactivate --sync "$window" 2>/dev/null &&
      [[ $(xdotool getactivewindow 2>/dev/null) == "$window" ]] &&
      xdotool key --clearmodifiers alt+F4 2>/dev/null; }; then
      problem=input
    else
      for turn in {1..80}; do
        if ! kill -0 "$browser_pid" 2>/dev/null; then
          status=0
          wait "$browser_pid" || status=$?
          browser_pid=''
          break
        fi
        sleep 0.15
      done
    fi
  } 2>"$scratch/exit.log"
  case "$problem" in
    owner) fail 'The native close target was not owned.' ;;
    input) fail 'Could not close the verified native owner.' ;;
  esac
  [[ -n $status ]] || fail 'Browser did not drain after the normal close.'
  if (( status != 0 )); then
    report_private_close_failure "$status" >&2
    fail 'The normal close did not exit successfully.'
  fi
}


window_witness() {
  # The captured pixels never leave memory. Reuse the existing single-line
  # optical routine, not its History-specific positions or expected text.
  python3 -I -B - "$scripts/linux-history-text.py" "${witness_width:-320}" "${witness_limit:-400}" "${#port}" "$@" 2>"$scratch/paint.log" <<'PY'
import ctypes as c
import os
import runpy
import subprocess
import sys
import time

helper, raw_width, raw_limit, port_digits, window, operation, *fields = sys.argv[1:]
xid = int(window)
client_width, edge_limit = int(raw_width), int(raw_limit)
if client_width not in (320, 900, 1000) or edge_limit not in (400, 510, 560) or port_digits not in ("4", "5"):
    raise SystemExit(1)
client_height = 700 if client_width == 1000 else 620
x = c.CDLL("libX11.so.6")
ptr, wid = c.c_void_p, c.c_ulong
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [ptr], c.c_int
x.XGetGeometry.argtypes = [
    ptr, wid, c.POINTER(wid), c.POINTER(c.c_int), c.POINTER(c.c_int),
    c.POINTER(c.c_uint), c.POINTER(c.c_uint), c.POINTER(c.c_uint), c.POINTER(c.c_uint),
]
x.XGetGeometry.restype = c.c_int
x.XGetImage.argtypes = [ptr, wid, c.c_int, c.c_int, c.c_uint, c.c_uint, wid, c.c_int]
x.XGetImage.restype = ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, c.c_int, c.c_int], wid
x.XDestroyImage.argtypes, x.XDestroyImage.restype = [ptr], c.c_int
d = x.XOpenDisplay(None)
if not d:
    raise SystemExit(1)
try:
    root = wid()
    left, top = c.c_int(), c.c_int()
    width, height, border, depth = (c.c_uint() for _ in range(4))
    if not x.XGetGeometry(d, xid, c.byref(root), c.byref(left), c.byref(top),
                          c.byref(width), c.byref(height), c.byref(border), c.byref(depth)):
        raise SystemExit(1)
    if (width.value, height.value, depth.value) != (client_width, client_height, 24):
        raise SystemExit(1)

    def pixels(left, top, width, height):
        if not (0 <= left < client_width and 0 <= top < client_height
                and left + width <= client_width and top + height <= client_height):
            raise SystemExit(1)
        image = x.XGetImage(d, xid, left, top, width, height, wid(-1), 2)
        if not image:
            raise SystemExit(1)
        try:
            return [[x.XGetPixel(image, a, b) & 0xffffff for a in range(width)]
                    for b in range(height)]
        finally:
            x.XDestroyImage(image)

    if operation == "edge" and not fields:
        color = 0x17ac79
        ends = []
        for pos in ((4, 308) if client_width == 320 else (260, client_width - 32)):
            stripe = pixels(pos, 0, 8, edge_limit + 30)
            full_green = [all(p == color for p in row) for row in stripe]
            faults = [i for i, is_green in enumerate(full_green) if not is_green]
            end = faults[-1] + 1 if faults else 0
            tail = pixels(pos, client_height - 14, 8, 10)
            if not 40 <= end <= edge_limit or not all(p == color for row in tail for p in row):
                raise SystemExit(1)
            ends.append(end)
        if ends[0] != ends[1]:
            raise SystemExit(1)
        print(ends[0])
    elif operation == "star" and not fields and client_width == 900:
        # The actual native star is independently detected before pointer
        # input. Check only its small address-row region, never the page.
        origin_x, origin_y = client_width - 210, 45
        grid = pixels(origin_x, origin_y, 68, 30)

        def outline(x, y):
            tone = 0x202124
            # A neutral outline with an empty center, not a circular badge
            # or the button to its right. Fixed synthetic preview colors only.
            ink = [(col, row) for row in range(y - 7, y + 8)
                   for col in range(x - 7, x + 8) if grid[row][col] == tone]
            return (12 <= len(ink) <= 100
                    and grid[y][x] != tone
                    and any(row <= y - 4 and abs(col - x) <= 2 for col, row in ink)
                    and any(col <= x - 4 for col, _ in ink)
                    and any(col >= x + 4 for col, _ in ink)
                    and any(col <= x - 3 and row >= y + 4 for col, row in ink)
                    and any(col >= x + 3 and row >= y + 4 for col, row in ink))

        found = [(x, y) for y in range(8, 22) for x in range(10, 57) if outline(x, y)]
        if not found:
            print("none")
        else:
            span_x, span_y = ([entry[dim] for entry in found] for dim in (0, 1))
            if max(span_x) - min(span_x) > 5 or max(span_y) - min(span_y) > 5:
                raise SystemExit(1)
            print(origin_x + (min(span_x) + max(span_x)) // 2,
                  origin_y + (min(span_y) + max(span_y)) // 2)
    elif operation in ("lines", "diagnose_lines") and len(fields) > 0 and (len(fields) - 1) % 5 == 0:
        expected_edge = int(fields[0])
        specs = list(zip(*[iter(fields[1:])] * 5, strict=True))
        if not 1 <= len(specs) <= 4:
            raise SystemExit(1)
        optical_line = runpy.run_path(helper)["optical_line"]
        env = {**os.environ, "OMP_THREAD_LIMIT": "1"}
        row_codes = {
            "new window": "stock",
            "bookmark preview": "trigger",
            "bookmarks 2 shown 2": "count",
            "proof alpha": "alpha",
            "proof beta": "beta",
            "no bookmarks in preview": "empty",
            "bookmark preview unavailable": "unavailable",
            "title sample 1 to 7 of 32": "sample_first",
            "title sample 8 to 14 of 32": "sample_second",
            "title sample 15 to 21 of 32": "sample_third",
            "proof delta": "delta",
            "proof tango": "tango",
            "previous titles": "previous_page",
            "next titles": "next_page",
            "search titles": "search_prompt",
            "title matches 1 32 sampled": "search_one",
            "title matches 0 32 sampled": "search_zero",
            "bookmarks 4 shown 4": "folder_all",
            "browse folders": "folder_browse",
            "next folder": "folder_next",
            "all titles": "folder_return",
            "folder 1 of 8 sampled shared 1 link": "folder_one",
            "folder 2 of 8 sampled shared 1 link": "folder_two",
            "folder 3 of 8 sampled empty 0 links": "folder_empty",
            "folder 4 of 8 sampled untitled folder 0 links": "folder_redacted",
            "folder 5 of 8 sampled green 0 links": "folder_green",
            "folder 6 of 8 sampled silver 0 links": "folder_silver",
            "folder 7 of 8 sampled yellow 0 links": "folder_yellow",
            "folder 8 of 8 sampled last 0 links": "folder_last",
            f"at launch 1 folder 2 links {374 + 2 * int(port_digits)} html bytes": "valid_summary",
            f"at launch 0 folders 33 links {2993 + 33 * int(port_digits)} html bytes": "page_summary",
        }
        # Never expose arbitrary OCR output. Classify only a fixed small set
        # of known synthetic phrases and optical spacing/truncation shapes.
        synthetic_variants = {
            "bookmarkpreview": "joined_trigger",
            "book mark preview": "split_trigger",
            "bookmark": "trigger_first_word",
            "preview": "trigger_last_word",
            "newwindow": "joined_stock",
            "bookmarks 2": "count_prefix",
            "shown 2": "count_suffix",
            "bookmarks shown 2": "count_missing_first_digit",
        }
        diagnostic = operation == "diagnose_lines"
        deadline = time.monotonic() + 5.0

        def read_line(start, y, wide, high, crop_width):
            image = pixels(start, y, wide, high)
            # Exact normalizer and padding used by the assertion path.
            rows = [row + [0xffffff] * (crop_width - wide) for row in image]
            optical_line.__globals__["RIGHT"] = optical_line.__globals__["LEFT"] + crop_width
            return optical_line(rows, env)

        for start, y, wide, high, expected in specs:
            if expected not in row_codes:
                raise SystemExit(1)
            start, y, wide, high = map(int, (start, y, wide, high))
            is_page_control = expected in ("previous titles", "next titles")
            is_summary = row_codes[expected] in ("valid_summary", "page_summary")
            x_ok = start == (8 if expected == "previous titles" else 122) if is_page_control else 8 <= start <= 20
            crop_width = 432 if is_summary else 304
            if not (x_ok and 16 <= high <= 30 and 96 <= wide <= crop_width
                    and (not is_summary or client_width == 900)
                    and 40 <= y <= edge_limit and y + high <= expected_edge):
                if diagnostic:
                    print(f"BOOKMARK_CROP row={row_codes[expected]} y={y} result=crop_guard")
                raise SystemExit(1)
            if diagnostic:
                # Failure-only. Compare only exact fixture vocabulary, within
                # the attested chrome, using known one-row/search-sized deltas.
                # Never print glyphs, OCR output, pixels, record data or paths.
                nominal = "not_sampled"
                shifted = "none"
                for offset in (0, -30, 30, -6, 6):
                    if time.monotonic() >= deadline:
                        break
                    top = y + offset
                    if not 40 <= top <= edge_limit or top + high > expected_edge:
                        continue
                    try:
                        result = read_line(start, top, wide, high, crop_width)
                    except (OSError, UnicodeError, subprocess.SubprocessError):
                        if offset == 0:
                            nominal = "ocr_error"
                        continue
                    if offset == 0:
                        nominal = ("exact" if result == expected else
                                   "blank" if not result else
                                   "other_" + row_codes[result] if result in row_codes else "unknown")
                        if nominal == "exact":
                            break
                    elif result == expected:
                        shifted = str(offset)
                        break
                print(f"BOOKMARK_CROP row={row_codes[expected]} y={y} nominal={nominal} exact_offset={shifted}")
                continue

            observed = read_line(start, y, wide, high, crop_width)
            if observed != expected:
                if observed in row_codes:
                    classification = "other_" + row_codes[observed]
                elif not observed:
                    classification = "blank"
                else:
                    classification = synthetic_variants.get(observed, "unclassified")
                print(f"{row_codes[expected]}:{classification}")
                raise SystemExit(1)
    else:
        raise SystemExit(1)
finally:
    x.XCloseDisplay(d)
PY
}

owned_active() {
  [[ $window =~ ^[0-9]{1,12}$ &&
    $(xdotool getwindowpid "$window" 2>/dev/null) == "$browser_pid" &&
    $(xdotool getactivewindow 2>/dev/null) == "$window" ]]
}

key_owned() {
  owned_active && xdotool key --clearmodifiers "$@" 2>/dev/null ||
    fail 'The synthetic key recipient was not the active browser owner.'
}

click_owned() {
  owned_active && xdotool mousemove --window "$window" "$1" "$2" click 1 2>/dev/null &&
    xdotool mousemove --window "$window" 8 520 2>/dev/null ||
    fail 'The synthetic pointer recipient was not the active browser owner.'
}

settled_edge() {
  local low="$1" high="$2" turn edge previous=-1 consecutive=0
  for turn in {1..36}; do
    if owned_active && edge="$(window_witness "$window" edge)" &&
      [[ $edge =~ ^[0-9]{2,3}$ ]] && (( edge >= low && edge <= high )); then
      if [[ $edge == "$previous" ]]; then
        consecutive=$((consecutive + 1))
      else
        consecutive=1
        previous="$edge"
      fi
      if (( consecutive == 3 )); then
        printf '%s\n' "$edge"
        return 0
      fi
    else
      consecutive=0
    fi
    sleep 0.12
  done
  return 1
}

require_lines() {
  local stage="$1" edge="$2" turn consecutive=0 measured candidate detail='no_stable_ocr_class'
  local edge_samples=0 exact_edges=0 passing_ocr=0 last_edge=none
  shift 2
  case "$stage" in
    stock_initial|stock_space|collapsed|valid_rows|valid_rows_after_click|absent|unavailable|page_first|page_second|page_third|search_result|folder_all|folder_selected|folder_reopened) ;;
    *) fail 'Unexpected fixed optical evidence stage.' ;;
  esac
  for turn in {1..12}; do
    if owned_active && measured="$(window_witness "$window" edge)" &&
      [[ $measured =~ ^[0-9]{2,3}$ ]]; then
      edge_samples=$((edge_samples + 1))
      last_edge="$measured"
      if (( measured != edge )); then
        consecutive=0
        sleep 0.12
        continue
      fi
      exact_edges=$((exact_edges + 1))
      if candidate="$(window_witness "$window" lines "$edge" "$@")"; then
        passing_ocr=$((passing_ocr + 1))
        if owned_active && measured="$(window_witness "$window" edge)" &&
          (( measured == edge )); then
          consecutive=$((consecutive + 1))
          (( consecutive < 2 )) || return 0
          sleep 0.12
          continue
        fi
      elif owned_active && measured="$(window_witness "$window" edge)" &&
        (( measured == edge )) &&
        [[ $candidate =~ ^(stock|trigger|count|alpha|beta|empty|unavailable|sample_first|sample_second|sample_third|delta|tango|previous_page|next_page|valid_summary|page_summary|search_prompt|search_one|search_zero):(blank|unclassified|joined_trigger|split_trigger|trigger_first_word|trigger_last_word|joined_stock|count_prefix|count_suffix|count_missing_first_digit|other_(stock|trigger|count|alpha|beta|empty|unavailable|sample_first|sample_second|sample_third|delta|tango|previous_page|next_page|valid_summary|page_summary|search_prompt|search_one|search_zero))$ ]]; then
        detail="$candidate"
      fi
    fi
    consecutive=0
    sleep 0.12
  done
  local diagnostic_phase=${optical_phase:-standard} diagnostic_width=${witness_width:-320}
  case "$diagnostic_phase" in
    standard|first_open|disabled_previous|page_forward|reopened_paging|wide_search|cleared_search|escape_reopen|resize_compact|resize_wide) ;;
    *) diagnostic_phase=unknown ;;
  esac
  case "$diagnostic_width" in 320|900|1000) ;; *) diagnostic_width=unknown ;; esac
  printf 'BOOKMARK_OPTICAL phase=%s stage=%s width=%s expected_edge=%s observed_edge=%s edge_samples=%s exact_edges=%s passing_ocr=%s\n' \
    "$diagnostic_phase" "$stage" "$diagnostic_width" "$edge" "$last_edge" \
    "$edge_samples" "$exact_edges" "$passing_ocr" >&2
  # A displaced label is diagnostic only. Do not accept it as visible in the
  # original crop, and do not sample a shifted page or a different window.
  if owned_active && measured="$(window_witness "$window" edge)" && [[ $measured == "$edge" ]]; then
    window_witness "$window" diagnose_lines "$edge" "$@" >&2 || true
  fi
  fail "Synthetic optical mismatch: $stage ($detail)."
}
wait_title() {
  local expected="$1" turn
  for turn in {1..50}; do
    if owned_active && [[ $(xdotool getwindowname "$window" 2>/dev/null) == "$expected" ]]; then
      return 0
    fi
    sleep 0.12
  done
  fail 'The owned native title did not reach its expected synthetic state.'
}

assert_private_logs() {
  # Never print a matched line. File and HTTP token are independent.
  [[ -f $scratch/browser.log ]] || fail 'Expected private browser diagnostics log is missing.'
  if grep -qF -- "$token" "$scratch/browser.log" ||
    grep -qF -- "${store_root##*/}" "$scratch/browser.log"; then
    fail 'Browser diagnostics included a private fixture token.'
  fi
}

stock_menu() {
  closed="$(settled_edge 42 170)" || fail 'Closed viewport edge was not stable.'
  key_owned alt+f
  local stock_low=$((closed + 70)) stock_high=$((closed + 130))
  if [[ -n ${stock_delta:-} ]]; then
    stock_low=$((closed + stock_delta))
    stock_high=$stock_low
  fi
  stock="$(settled_edge "$stock_low" "$stock_high")" || fail 'Stock Menu did not match its witness.'
  require_lines stock_initial "$stock" 8 "$((closed + 5))" 112 26 'new window'
  stock_delta=$((stock - closed))
  key_owned Escape
  settled_edge "$closed" "$closed" >/dev/null || fail 'Escape did not restore the closed viewport.'
  # Opening by Space without refocusing validates the actual Menu-trigger
  # focus restoration, not merely a change of panel visibility.
  key_owned space
  settled_edge "$stock" "$stock" >/dev/null || fail 'The restored Menu trigger did not reopen.'
  require_lines stock_space "$stock" 8 "$((closed + 5))" 112 26 'new window'
}

opted_menu() {
  closed="$(settled_edge 42 170)" || fail 'Opted-in closed viewport edge was not stable.'
  stock=$((closed + stock_delta))
  collapsed=$((stock + 34))
  key_owned alt+f
  check_collapsed
}

check_collapsed() {
  settled_edge "$collapsed" "$collapsed" >/dev/null ||
    fail 'The opted-in Menu did not show exactly one collapsed extra row.'
  require_lines collapsed "$collapsed" \
    8 "$((closed + 5))" 112 26 'new window' \
    8 "$((stock + 5))" 162 24 'bookmark preview'
}

show_labels() {
  local kind="$1" edge
  check_collapsed
  click_owned $((8 + 162 / 2)) "$((stock + 3 + 28 / 2))"
  case "$kind" in
    valid)
      edge=$((collapsed + 3 * 21))
      settled_edge "$edge" "$edge" >/dev/null ||
        fail 'The expanded valid preview did not occupy exactly three native lines.'
      require_lines valid_rows "$edge" \
        8 "$((collapsed + 2))" 304 17 'bookmarks 2 shown 2' \
        8 "$((collapsed + 23))" 304 17 'proof alpha' \
        8 "$((collapsed + 44))" 304 17 'proof beta'
      click_owned 60 "$((collapsed + 31))"
      require_lines valid_rows_after_click "$edge" \
        8 "$((collapsed + 2))" 304 17 'bookmarks 2 shown 2' \
        8 "$((collapsed + 23))" 304 17 'proof alpha' \
        8 "$((collapsed + 44))" 304 17 'proof beta'
      ;;
    absent|unavailable)
      edge=$((collapsed + 21))
      settled_edge "$edge" "$edge" >/dev/null ||
        fail 'The empty or unavailable preview did not occupy exactly one native line.'
      local caption='bookmark preview unavailable'
      [[ $kind != absent ]] || caption='no bookmarks in preview'
      require_lines "$kind" "$edge" 8 "$((collapsed + 2))" 304 17 "$caption"
      ;;
    *) fail 'Unexpected fixed native evidence case.' ;;
  esac
  wait_title 'Symul | Bookmark Fixture Ready'
  key_owned Escape
  settled_edge "$closed" "$closed" >/dev/null ||
    fail 'Escape did not close the opted-in Menu.'
  key_owned space
  check_collapsed
}

show_pages() {
  local width base collapsed_edge page_edge control_y saved_stock="$stock_delta" page_size_caption
  local search_height first_title search_y result_edge zero_edge compact_edge compact_top optical_phase
  # Independent byte count from the fixed fixture: 2,993 fixed HTML bytes,
  # plus 33 copies of the decimal loopback port width. Never inspect product output.
  page_size_caption="at launch 0 folders 33 links $((2993 + 33 * ${#port})) html bytes"
  witness_width=320
  witness_limit=560
  for width in 320 900; do
    if (( width == 900 )); then
      # Keep the compact witness until Escape restores the closed client.
      # The wide stock Menu has a different base height from the compact one.
      key_owned Escape
      settled_edge "$closed" "$closed" >/dev/null || fail 'Menu did not close before the wider view.'
      witness_width="$width"
      owned_active && xdotool windowsize "$window" 900 620 2>/dev/null ||
        fail 'Could not resize the exact owner for wide bookmark paging.'
      stock_delta="$stock_delta_wide"
      opted_menu
    fi
    base="$stock"
    collapsed_edge="$collapsed"
    optical_phase=first_open
    search_height=0
    page_edge=$((collapsed_edge + 9 * 21))
    control_y=$((collapsed_edge + 8 * 21))
    if (( width == 900 )); then
      search_height=30
      page_edge=$((page_edge + 21 + search_height))
      control_y=$((control_y + 21 + search_height))
    fi
    first_title=$((collapsed_edge + 23 + search_height))
    if (( width == 320 )); then
      compact_edge="$page_edge"
      compact_top="$collapsed_edge"
    fi
    click_owned 89 "$((base + 3 + 28 / 2))"
    settled_edge "$page_edge" "$page_edge" >/dev/null ||
      fail 'A paged preview did not fit its existing label budget.'
    require_lines page_first "$page_edge" \
      8 "$((collapsed_edge + 2))" 304 17 'title sample 1 to 7 of 32' \
      8 "$first_title" 304 17 'proof alpha' \
      8 "$((control_y + 2))" 114 17 'previous titles' \
      122 "$((control_y + 2))" 114 17 'next titles'
    if (( width == 900 )); then
      require_lines page_first "$page_edge" \
        8 "$((control_y - 19))" 432 17 "$page_size_caption"
    fi
    optical_phase=disabled_previous
    click_owned 65 "$((control_y + 10))"
    require_lines page_first "$page_edge" \
      8 "$((collapsed_edge + 2))" 304 17 'title sample 1 to 7 of 32'
    optical_phase=page_forward
    click_owned 179 "$((control_y + 10))"
    require_lines page_second "$page_edge" \
      8 "$((collapsed_edge + 2))" 304 17 'title sample 8 to 14 of 32' \
      8 "$first_title" 304 17 'proof delta'
    # A repeated traversal through freshly visible exact buttons is read-only.
    click_owned 179 "$((control_y + 10))"
    if (( width == 900 )); then
      require_lines page_third "$page_edge" \
        8 "$((control_y - 19))" 432 17 "$page_size_caption"
    fi
    require_lines page_third "$page_edge" \
      8 "$((collapsed_edge + 2))" 304 17 'title sample 15 to 21 of 32' \
      8 "$first_title" 304 17 'proof tango'
    click_owned 65 "$((control_y + 10))"
    require_lines page_second "$page_edge" \
      8 "$((collapsed_edge + 2))" 304 17 'title sample 8 to 14 of 32'
    wait_title 'Symul | Bookmark Fixture Ready'
    key_owned Escape
    settled_edge "$closed" "$closed" >/dev/null || fail 'Escape did not close bookmark paging.'
    optical_phase=reopened_paging
    key_owned space
    check_collapsed
    click_owned 89 "$((base + 3 + 28 / 2))"
    require_lines page_first "$page_edge" \
      8 "$((collapsed_edge + 2))" 304 17 'title sample 1 to 7 of 32'
    if (( width == 900 )); then
      optical_phase=wide_search
      search_y=$((collapsed_edge + 24))
      result_edge=$((collapsed_edge + search_height + 3 * 21))
      zero_edge=$((result_edge - 21))
      require_lines search_result "$page_edge" 8 "$search_y" 304 23 'search titles'
      # The focused disclosure trigger is immediately followed by the real
      # edit field; a positive away-page match proves actual typing landed.
      key_owned Tab
      owned_active && xdotool type --clearmodifiers 'Tango' ||
        fail 'Could not enter the synthetic bookmark-title query.'
      require_lines search_result "$result_edge" \
        8 "$((collapsed_edge + 2))" 304 17 'title matches 1 32 sampled' \
        8 "$first_title" 304 17 'proof tango'
      key_owned Return
      require_lines search_result "$result_edge" \
        8 "$first_title" 304 17 'proof tango'
      assert_requests "$requests"
      key_owned ctrl+a
      owned_active && xdotool type --clearmodifiers 'page-14' ||
        fail 'Could not enter the synthetic URL-only query.'
      require_lines search_result "$zero_edge" \
        8 "$((collapsed_edge + 2))" 304 17 'title matches 0 32 sampled'
      optical_phase=cleared_search
      key_owned ctrl+a BackSpace
      require_lines page_first "$page_edge" \
        8 "$((collapsed_edge + 2))" 304 17 'title sample 1 to 7 of 32' \
        8 "$first_title" 304 17 'proof alpha'
      owned_active && xdotool type --clearmodifiers 'Tango' ||
        fail 'Could not re-enter the queue-clearing search.'
      require_lines search_result "$result_edge" 8 "$first_title" 304 17 'proof tango'
      # Escape while the search editor is focused must use the existing
      # menu accelerator, restoring its real trigger, not the page.
      key_owned Escape
      settled_edge "$closed" "$closed" >/dev/null ||
        fail 'Escape from the actual search field did not close the menu.'
      optical_phase=escape_reopen
      key_owned space
      check_collapsed
      click_owned 89 "$((base + 3 + 28 / 2))"
      require_lines page_first "$page_edge" \
        8 "$((collapsed_edge + 2))" 304 17 'title sample 1 to 7 of 32' \
        8 "$search_y" 304 23 'search titles' \
        8 "$first_title" 304 17 'proof alpha'
      key_owned Tab
      owned_active && xdotool type --clearmodifiers 'Tango' ||
        fail 'Could not enter the query before retiring the wide field.'
      require_lines search_result "$result_edge" 8 "$first_title" 304 17 'proof tango'
      owned_active && xdotool windowsize "$window" 320 620 2>/dev/null ||
        fail 'Could not shrink the exact menu owner with a focused title search.'
      optical_phase=resize_compact
      witness_width=320
      require_lines page_first "$compact_edge" \
        8 "$((compact_top + 2))" 304 17 'title sample 1 to 7 of 32' \
        8 "$((compact_top + 23))" 304 17 'proof alpha'
      owned_active && xdotool windowsize "$window" 900 620 2>/dev/null ||
        fail 'Could not widen the exact menu owner after search revocation.'
      optical_phase=resize_wide
      witness_width=900
      require_lines page_first "$page_edge" \
        8 "$((collapsed_edge + 2))" 304 17 'title sample 1 to 7 of 32' \
        8 "$search_y" 304 23 'search titles' \
        8 "$first_title" 304 17 'proof alpha'
      # The new blank field must not regain the retired editor's focus.
      # Before Tab, typing must leave the unfiltered menu unchanged.
      owned_active && xdotool type --clearmodifiers 'Tango' ||
        fail 'Could not check that the restored field did not steal focus.'
      require_lines page_first "$page_edge" \
        8 "$search_y" 304 23 'search titles' \
        8 "$first_title" 304 17 'proof alpha'
      key_owned Tab
      owned_active && xdotool type --clearmodifiers 'Tango' ||
        fail 'Could not type in the newly focused field after widening.'
      require_lines search_result "$result_edge" \
        8 "$((collapsed_edge + 2))" 304 17 'title matches 1 32 sampled' \
        8 "$first_title" 304 17 'proof tango'
      key_owned ctrl+a BackSpace
      require_lines page_first "$page_edge" \
        8 "$search_y" 304 23 'search titles' \
        8 "$first_title" 304 17 'proof alpha'
    fi
    click_owned 89 "$((base + 3 + 28 / 2))"
    check_collapsed
    assert_store_unchanged
    assert_requests "$requests"
  done
  stock_delta="$saved_stock"
  unset witness_width witness_limit
  printf '%s\n' 'Native bookmark paging: narrow and wide owned clients changed only sanitized title samples; reopening reset to page one.'
}

expect_star() {
  local expectation="$1" turn result previous="" repeats=0
  for turn in {1..36}; do
    if owned_active && result="$(window_witness "$window" star)" &&
      { [[ $expectation == absent && $result == none ]] ||
        [[ $expectation == present && $result =~ ^[0-9]{3}\ [0-9]{2}$ ]]; }; then
      if [[ $result == "$previous" ]]; then
        repeats=$((repeats + 1))
      else
        repeats=1
        previous="$result"
      fi
      if (( repeats == 3 )); then
        printf '%s\n' "$result"
        return 0
      fi
    else
      repeats=0
    fi
    sleep 0.12
  done
  fail "Bookmark star did not reach the expected exact light native state: $expectation."
}

show_toolbar_preview() {
  local compact_closed="$closed" compact_stock="$stock_delta" wide_closed wide_stock open_edge point x y valid_size_caption
  # Two URLs each contribute one decimal port. All other HTML bytes are fixed.
  valid_size_caption="at launch 1 folder 2 links $((374 + 2 * ${#port})) html bytes"
  key_owned Escape
  settled_edge "$compact_closed" "$compact_closed" >/dev/null ||
    fail 'The compact Bookmark entry did not close before the wider star check.'
  owned_active && xdotool windowsize "$window" 900 620 2>/dev/null ||
    fail 'The exact configured client could not be widened.'
  witness_width=900
  wide_closed="$(settled_edge 42 170)" || fail 'The closed wide preview client did not settle.'
  wide_stock=$((wide_closed + stock_delta_wide))
  open_edge=$((wide_stock + 34 + 4 * 21))

  point="$(expect_star present)"
  read -r x y <<< "$point"
  key_owned ctrl+l Tab space
  settled_edge "$open_edge" "$open_edge" >/dev/null ||
    fail 'The focus stop after the address field did not open the actual read-only Bookmark preview.'
  require_lines valid_rows "$open_edge" \
    8 "$((wide_stock + 36))" 304 17 'bookmarks 2 shown 2' \
    8 "$((wide_stock + 57))" 304 17 'proof alpha' \
    8 "$((wide_stock + 78))" 304 17 'proof beta' \
    8 "$((wide_stock + 99))" 432 17 "$valid_size_caption"
  key_owned Escape
  settled_edge "$wide_closed" "$wide_closed" >/dev/null ||
    fail 'Escape did not close the wider Bookmark preview.'
  # A second Space with no refocus must operate the star, not the stock Menu.
  key_owned space
  settled_edge "$open_edge" "$open_edge" >/dev/null ||
    fail 'Escape did not restore focus to the live Bookmark star.'
  key_owned Escape
  settled_edge "$wide_closed" "$wide_closed" >/dev/null ||
    fail 'The restored star did not close after the keyboard proof.'

  click_owned "$x" "$y"
  settled_edge "$open_edge" "$open_edge" >/dev/null ||
    fail 'Direct pointer input did not open the read-only preview.'
  click_owned 96 "$((wide_stock + 109))"
  require_lines valid_rows "$open_edge" \
    8 "$((wide_stock + 36))" 304 17 'bookmarks 2 shown 2' \
    8 "$((wide_stock + 57))" 304 17 'proof alpha' \
    8 "$((wide_stock + 78))" 304 17 'proof beta' \
    8 "$((wide_stock + 99))" 432 17 "$valid_size_caption"
  key_owned Escape
  settled_edge "$wide_closed" "$wide_closed" >/dev/null ||
    fail 'Could not prove the closed wide state before holding the star.'
  owned_active && xdotool mousemove --window "$window" "$x" "$y" mousedown 1 2>/dev/null ||
    fail 'Could not hold the exact witnessed star.'
  settled_edge "$wide_closed" "$wide_closed" >/dev/null ||
    fail 'A press alone opened the Bookmark preview.'
  owned_active && xdotool windowsize "$window" 320 620 2>/dev/null ||
    fail 'The exact client could not revoke the held star at compact width.'
  witness_width=320
  settled_edge "$compact_closed" "$compact_closed" >/dev/null ||
    fail 'The compact state did not settle before releasing the revoked star.'
  # Recreate the icon before releasing so the old held receiver cannot pass
  # merely because there is nowhere in the compact toolbar to dispatch.
  owned_active && xdotool windowsize "$window" 900 620 2>/dev/null ||
    fail 'The exact client could not restore the wide toolbar after revocation.'
  witness_width=900
  settled_edge "$wide_closed" "$wide_closed" >/dev/null ||
    fail 'The post-revocation wide client did not settle before release.'
  point="$(expect_star present)"
  read -r x y <<< "$point"
  owned_active && xdotool mousemove --window "$window" "$x" "$y" mouseup 1 \
    mousemove --window "$window" 8 520 2>/dev/null ||
    fail 'Could not release the held input over the newly witnessed wide star.'
  settled_edge "$wide_closed" "$wide_closed" >/dev/null ||
    fail 'A stale release opened Bookmark preview after the compact round trip.'
  click_owned "$x" "$y"
  settled_edge "$open_edge" "$open_edge" >/dev/null ||
    fail 'A fresh click on the replacement star did not reopen the preview.'
  key_owned Escape
  settled_edge "$wide_closed" "$wide_closed" >/dev/null ||
    fail 'The fresh preview did not close before restoring compact mode.'
  owned_active && xdotool windowsize "$window" 320 620 2>/dev/null ||
    fail 'Could not restore the exact compact geometry.'
  witness_width=320
  settled_edge "$compact_closed" "$compact_closed" >/dev/null ||
    fail 'The final compact client did not settle.'
  unset witness_width
  stock_delta="$compact_stock"
  opted_menu
  show_labels valid
  assert_store_unchanged
  assert_requests "$requests"
}

verify_secondary_stock() {
  local primary="$window" candidate turn
  check_collapsed
  click_owned $((8 + 112 / 2)) "$((closed + 3 + 30 / 2))"
  for turn in {1..60}; do
    candidate="$(xdotool search --all --onlyvisible --pid "$browser_pid" \
      --name '^Symul \| Start$' 2>/dev/null || true)"
    [[ $candidate =~ ^[0-9]{1,12}$ && $candidate != "$primary" ]] && break
    sleep 0.12
  done
  [[ $candidate =~ ^[0-9]{1,12}$ && $candidate != "$primary" &&
    $(xdotool getwindowpid "$candidate" 2>/dev/null) == "$browser_pid" ]] ||
    fail 'No exact same-process secondary owner reached Start.'
  window="$candidate"
  timeout 5 xdotool windowactivate --sync "$window" 2>/dev/null ||
    fail 'Secondary owner could not be activated.'
  xdotool windowsize "$window" 320 620 2>/dev/null || fail 'Could not resize the secondary owner.'
  key_owned ctrl+l ctrl+a
  owned_active && xdotool type --clearmodifiers "http://127.0.0.1:$port/fixture/secondary" \
    2>/dev/null || fail 'Could not enter the one scoped secondary fixture address.'
  key_owned Return
  wait_title 'Symul | Bookmark Fixture Ready'
  if (( toolbar == 1 )); then
    local previous_stock="$stock_delta"
    owned_active && xdotool windowsize "$window" 900 620 2>/dev/null ||
      fail 'The exact secondary could not be widened.'
    witness_width=900
    stock_delta="$stock_delta_wide"
    stock_menu
    key_owned Escape
    settled_edge "$closed" "$closed" >/dev/null ||
      fail 'Secondary stock Menu did not restore its closed client.'
    expect_star absent >/dev/null
    stock_delta="$previous_stock"
    unset witness_width
  else
    stock_menu
    key_owned Escape
  fi
  key_owned alt+F4
  for turn in {1..60}; do
    xdotool getwindowpid "$candidate" >/dev/null 2>&1 || break
    sleep 0.12
  done
  ! xdotool getwindowpid "$candidate" >/dev/null 2>&1 ||
    fail 'Secondary owned window did not close.'
  window="$primary"
  timeout 5 xdotool windowactivate --sync "$window" 2>/dev/null ||
    fail 'Primary owner did not remain alive after secondary close.'
}

# One user-owned browser at a time. No folder row appears in the compact
# geometry already covered above; all action coordinates require exact crops.
show_folders() {
  local edge caption controls child
  launch_owned_browser default ''
  witness_width=1000
  witness_limit=560
  owned_active && xdotool windowsize "$window" 1000 700 2>/dev/null ||
    fail 'Could not open the exact wider stock window for folder proof.'
  stock_menu
  local wide_delta="$stock_delta"
  close_owned_browser
  assert_requests 'default'
  launch_owned_browser folders "$store_root/folders"
  check_owned_helper_boundary "$store_root/folders"
  witness_width=1000
  owned_active && xdotool windowsize "$window" 1000 700 2>/dev/null ||
    fail 'Could not open the exact wider folder window.'
  stock_delta="$wide_delta"
  opted_menu
  click_owned 89 "$((stock + 17))"
  # Status, four titles, global read-only launch summary and one action.
  edge=$((collapsed + 6 * 21 + 26))
  require_lines folder_all "$edge" \
    8 "$((collapsed + 2))" 304 17 'bookmarks 4 shown 4' \
    8 "$((collapsed + 22))" 164 24 'browse folders' \
    8 "$((collapsed + 49))" 304 17 'proof alpha' \
    8 "$((collapsed + 112))" 304 17 'proof tango'
  local ordinal
  for ordinal in {1..8}; do
    click_owned 90 "$((collapsed + 34))"
    controls='next folder'
    edge=$((collapsed + 2 * 21 + 26))
    child=''
    case "$ordinal" in
      1) caption='shared 1 link'; child='proof alpha' ;;
      2) caption='shared 1 link'; child='proof beta' ;;
      3) caption='empty 0 links' ;;
      4) caption='untitled folder 0 links' ;;
      5) caption='green 0 links' ;;
      6) caption='silver 0 links' ;;
      7) caption='yellow 0 links' ;;
      8) caption='last 0 links'; controls='all titles' ;;
    esac
    if [[ -n $child ]]; then
      require_lines folder_selected "$((edge + 21))" \
        8 "$((collapsed + 2))" 304 17 "folder $ordinal of 8 sampled $caption" \
        8 "$((collapsed + 22))" 164 24 "$controls" \
        8 "$((collapsed + 49))" 304 17 "$child"
      # The visible child row is a label, not a link to its private target.
      click_owned 60 "$((collapsed + 55))"
      require_lines folder_selected "$((edge + 21))" \
        8 "$((collapsed + 2))" 304 17 "folder $ordinal of 8 sampled $caption" \
        8 "$((collapsed + 49))" 304 17 "$child"
    else
      require_lines folder_selected "$edge" \
        8 "$((collapsed + 2))" 304 17 "folder $ordinal of 8 sampled $caption" \
        8 "$((collapsed + 22))" 164 24 "$controls"
    fi
  done
  click_owned 90 "$((collapsed + 34))"
  require_lines folder_all "$((collapsed + 6 * 21 + 26))" \
    8 "$((collapsed + 2))" 304 17 'bookmarks 4 shown 4' \
    8 "$((collapsed + 22))" 164 24 'browse folders'
  click_owned 90 "$((collapsed + 34))"
  require_lines folder_selected "$((collapsed + 3 * 21 + 26))" \
    8 "$((collapsed + 2))" 304 17 'folder 1 of 8 sampled shared 1 link'
  key_owned Escape
  settled_edge "$closed" "$closed" >/dev/null || fail 'Folder overlay did not close.'
  key_owned space
  check_collapsed
  click_owned 89 "$((stock + 17))"
  require_lines folder_reopened "$((collapsed + 6 * 21 + 26))" \
    8 "$((collapsed + 2))" 304 17 'bookmarks 4 shown 4' \
    8 "$((collapsed + 22))" 164 24 'browse folders'
  wait_title 'Symul | Bookmark Fixture Ready'
  local expected=$'default\nfolders'
  assert_requests "$expected"
  assert_store_unchanged
  assert_private_logs
  close_owned_browser
  assert_requests "$expected"
  assert_store_unchanged
  assert_private_logs
  # Join the verified supervisor and prove this dedicated display is
  # unmanaged again before the --paging caller's independent setup.
  [[ -n $wm_pid ]] && kill -TERM "$wm_pid" 2>/dev/null && wait "$wm_pid" ||
    fail 'Could not join the dedicated folder window-manager supervisor.'
  wm_pid=''
  env -u LD_LIBRARY_PATH -u LD_PRELOAD python3 -I -B - "$scripts/linux-offline-x11-ready.py" \
    >"$scratch/wm-released.log" 2>&1 <<'PY' ||
import runpy
import sys
probe = runpy.run_path(sys.argv[1])
with probe["X11"]() as display:
    probe["unmanaged"](display, set())
PY
    fail 'The dedicated folder display did not return to an unmanaged state.'
  printf '%s\n' 'Native bookmark folders: exact duplicate ordinals, direct counts, redaction and eight-folder cap; no bookmark requests or writes.'
}

# One bounded run; case names and requests have fixed synthetic labels.
command -v tesseract >/dev/null || fail 'The existing native OCR dependency is unavailable.'
[[ -r $scripts/linux-history-text.py ]] || fail 'The existing native OCR helper is unavailable.'
token="$(python3 -I -B -c 'import secrets; print(secrets.token_hex(12))')"
store_tag="$(python3 -I -B -c 'import secrets; print(secrets.token_hex(12))')"
store_root="$scratch/bookmark-source-$store_tag"
start_wm
start_loopback "$token"
fixture_data seed "$store_root" "$scratch/baseline.json" "$port" "$token" ||
  fail 'Could not seed the private synthetic bookmark fixtures.'
stock_delta=''
requests=''
cases=(default valid absent corrupt symlink restart)
(( paging == 0 )) || cases+=(pagination)
if (( toolbar == 1 )); then
  cases=(default valid)
fi
for case in "${cases[@]}"; do
  selected=''
  case "$case" in
    valid|absent|corrupt|symlink|pagination) selected="$store_root/$case" ;;
    restart) selected="$store_root/valid" ;;
  esac
  launch_owned_browser "$case" "$selected"
  if [[ -n $requests ]]; then requests+=$'\n'; fi
  requests+="$case"
  assert_requests "$requests"
  if [[ $case == default ]]; then
    stock_menu
    if (( paging == 1 || toolbar == 1 )); then
      compact_stock="$stock_delta"
      key_owned Escape
      settled_edge "$closed" "$closed" >/dev/null ||
        fail 'The default compact Menu did not close.'
      witness_width=900
      owned_active && xdotool windowsize "$window" 900 620 2>/dev/null ||
        fail 'Could not measure the exact wider stock Menu.'
      stock_delta=''
      stock_menu
      stock_delta_wide="$stock_delta"
      stock_delta="$compact_stock"
      if (( toolbar == 1 )); then
        key_owned Escape
        settled_edge "$closed" "$closed" >/dev/null ||
          fail 'Unconfigured stock Menu did not restore its closed wide client.'
        expect_star absent >/dev/null
      fi
      unset witness_width
    fi
  else
    if [[ $case == valid ]]; then
      check_owned_helper_boundary "$selected"
    fi
    opted_menu
    case "$case" in
      valid|restart) show_labels valid ;;
      absent) show_labels absent ;;
      corrupt|symlink) show_labels unavailable ;;
      pagination) show_pages ;;
    esac
    if [[ $case == valid ]]; then
      if (( toolbar == 1 )); then
        show_toolbar_preview
      fi
      verify_secondary_stock
      requests+=$'\nsecondary'
    fi
  fi
  assert_store_unchanged
  assert_private_logs
  assert_requests "$requests"
  close_owned_browser
  assert_private_logs
  assert_requests "$requests"
  assert_store_unchanged
done
printf '%s\n' 'Native bookmark fixture observed scoped read-only previews, restored Menu focus, and no trap visits.'
