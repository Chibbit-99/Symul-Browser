#!/usr/bin/env bash
# Draft Linux same-tab bookmark witness; requires the exact candidate and pinned CEF.
# This fixture never interacts with an unproven dialog; beforeunload is not tested.
set -euo pipefail
umask 077
phase='private fixture startup'
fail() { printf 'Bookmark reopen (%s): %s\n' "$phase" "$*" >&2; exit 1; }
(( $# == 2 )) || fail 'Pass the ordinary Symul executable and exact pinned libcef.so.'
[[ $UID != 0 && "$UID" == "$EUID" && $(id -g) == "$(id -rg)" ]] ||
  fail 'Run as the ordinary unprivileged user.'
[[ ${DISPLAY:-} =~ ^:[0-9]{1,6}(\.0)?$ && -f ${XAUTHORITY:-} ]] ||
  fail 'An authenticated dedicated Xvfb display is required.'
for name in python3 openbox xdotool timeout realpath mktemp tesseract; do
  command -v "$name" >/dev/null || fail 'An existing native fixture dependency is unavailable.'
done
binary=$(realpath -e -- "$1") && lib=$(realpath -e -- "$2") &&
  [[ $binary == /*/symul && -x $binary && $lib == /*/libcef.so && -f $lib ]] ||
  fail 'Expected the ordinary build and exact CEF runtime path.'
runtime=${lib%/*}
[[ -f $runtime/resources.pak && -d $runtime/locales ]] || fail 'Incomplete pinned CEF resources.'
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
[[ -r $here/linux-offline-x11-ready.py && -r $here/linux-bookmark-reopen-probe.py ]] ||
  fail 'Fixture helpers are missing.'

python3 -I -B - <<'DISPLAY_CHECK' || fail 'Could not verify the exact private Xvfb owner.'
import os
from pathlib import Path

def process(pid):
    path = Path("/proc") / str(pid)
    assert path.stat().st_uid == os.geteuid()
    return path

def argv(pid):
    raw = (process(pid) / "cmdline").read_bytes()
    assert 0 < len(raw) <= 8192 and raw.endswith(b"\0")
    return raw[:-1].split(b"\0")

def parent(pid):
    return int((process(pid) / "stat").read_text().rsplit(")", 1)[1].split()[1])

display = os.environ["DISPLAY"].split(".")[0].encode("ascii")
auth = Path(os.environ["XAUTHORITY"]).resolve(strict=True)
assert auth.is_file() and auth.stat().st_uid == os.geteuid()
pid = os.getppid()
for _ in range(5):
    if pid <= 1:
        break
    if any(Path(os.fsdecode(a)).name == "xvfb-run" for a in argv(pid)[:2]):
        matches = []
        found = (process(pid) / "task" / str(pid) / "children").read_text().split()
        assert len(found) <= 16
        for child in found:
            try:
                args = argv(int(child))
            except FileNotFoundError:
                continue
            flags = tuple(zip(args, args[1:]))
            if (Path(os.fsdecode(args[0])).name == "Xvfb" and display in args
                    and b"-listen" not in args and (b"-nolisten", b"tcp") in flags
                    and [Path(os.fsdecode(b)).resolve(strict=True) for a, b in flags
                         if a == b"-auth"] == [auth]):
                matches.append(child)
        assert len(matches) == 1
        break
    pid = parent(pid)
else:
    raise SystemExit("missing bounded private Xvfb ancestry")
if pid <= 1:
    raise SystemExit("not in the isolated fixture process tree")
DISPLAY_CHECK

scratch=$(mktemp -d /tmp/symul-reopen-fixture-XXXXXXXX)
browser='' server='' wm='' held=''
cleanup() {
  local result=$? pid
  trap - EXIT
  if [[ -n $held ]] && at "$held"; then xdo mouseup 1 >/dev/null 2>&1 || true; fi
  for pid in "$browser" "$server" "$wm"; do
    [[ -n $pid ]] || continue
    if jobs -pr | grep -Fxq -- "$pid"; then kill "$pid" 2>/dev/null || true; fi
    wait "$pid" 2>/dev/null || true
  done
  rm -rf -- "$scratch"
  return "$result"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

wait_for() {
  local end=$((SECONDS + $1)); shift
  while (( SECONDS < end )); do "$@" && return 0; sleep 0.15; done
  return 1
}
xdo() { timeout -k 1s 3s xdotool "$@" 2>/dev/null; }
owned() { [[ $1 =~ ^[0-9]{1,12}$ && $(xdo getwindowpid "$1") == "$browser" ]]; }
at() { owned "$1" && [[ $(xdo getactivewindow) == "$1" && $(xdo getwindowfocus -f) == "$1" ]]; }
key() {
  local target=$1; shift
  at "$target" && xdo key --clearmodifiers "$@"
}
front() { owns_wm && owned "$1" && xdo windowactivate --sync "$1" && at "$1"; }
title() { at "$1" && [[ $(xdo getwindowname "$1") == "Symul | $2" ]]; }
find_start() {
  local -a matches
  mapfile -t matches < <(xdo search --all --onlyvisible --pid "$browser" --name '^Symul \| Start
}
probe() {
  local window=$1 width=$2; shift 2
  at "$window" && timeout -k 1s 7s python3 -I -B "$here/linux-bookmark-reopen-probe.py" \
    "$window" "$width" "$@" 2>/dev/null
}
hit() {
  local got
  got=$(probe "$1" "$2" present "$3") && [[ $got =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r hit_x hit_y <<<"$got"
}
point() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1"; }
click() {
  wait_for 10 hit "$1" "$2" "$3" && point "$1" "$hit_x" "$hit_y" &&
    probe "$1" "$2" pointer "$hit_x" "$hit_y" 0 && at "$1" && xdo click 1
}
check_closed() {
  local edge
  edge=$(probe "$1" "$2" edge) && [[ $edge =~ ^[0-9]+$ ]] && (( edge < 140 ))
}
check_size() { at "$1" && xdo getwindowgeometry --shell "$1" | grep -qx "WIDTH=$2"; }
layout() { at "$1" && xdo windowsize "$1" "$2" 620 && wait_for 8 check_size "$1" "$2"; }
notice() { wait_for 10 hit "$1" "$2" "$3" >/dev/null; }
absent() { probe "$1" "$2" absent "$3"; }
definite_absent() {
  absent "$1" "$2" "$3" && sleep 0.15 && absent "$1" "$2" "$3"
}
normal_menu() {
  wait_for 8 check_closed "$1" "$2" && key "$1" alt+f
}
preview() {
  normal_menu "$1" "$2" && click "$1" "$2" preview &&
    notice "$1" "$2" title && notice "$1" "$2" review
}
review() {
  click "$1" "$2" review && notice "$1" "$2" cancel && notice "$1" "$2" open
}

timeout -k 2s 235s env -u LD_LIBRARY_PATH -u LD_PRELOAD python3 -I -B \
  "$here/linux-offline-x11-ready.py" start "$scratch/wm.ready" "$(type -P openbox)" \
  >"$scratch/wm.log" 2>&1 &
wm=$!
owns_wm() {
  local owner
  [[ -s $scratch/wm.ready ]] && kill -0 "$wm" 2>/dev/null || return 1
  read -r owner <"$scratch/wm.ready"
  [[ $owner =~ ^[1-9][0-9]{0,9}$ ]] &&
    timeout -k 1s 3s env -u LD_LIBRARY_PATH -u LD_PRELOAD python3 -I -B \
      "$here/linux-offline-x11-ready.py" verify "$owner" >"$scratch/wm-verify.log" 2>&1
}
wait_for 18 owns_wm || fail 'Missing verified dedicated Openbox.'

python3 -I -B - "$scratch" >"$scratch/server.log" 2>&1 <<'SERVER' &
import hashlib
import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock, Thread

scratch = Path(sys.argv[1])
root = scratch / "authorized"
root.mkdir(mode=0o700)
ledger = scratch / "requests"
ledger.touch(exist_ok=False)
lock = Lock()
titles = {"/seed": "Bookmark Seed", "/source": "Bookmark Source", "/side": "Bookmark Side"}

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        host = self.headers.get("Host")
        expected_host = f"127.0.0.1:{self.server.server_port}"
        outcome = "unexpected"
        if host == expected_host:
            if not self.server.saved and self.path in titles:
                outcome, title = self.path[1:], titles[self.path]
            elif self.server.saved and self.path == "/":
                outcome, title = "destination", "Bookmark Destination"
        with lock, ledger.open("a", encoding="ascii") as out:
            out.write(outcome + "\n")
        if outcome == "unexpected":
            self.send_error(404)
            return
        policy = "default-src 'none'; style-src 'unsafe-inline'; img-src data:"
        witness = ""
        if outcome == "source":
            # Only the controlled ordinary source can attest focus; it
            # doesn't change URL, grant, Chromium options, or page storage.
            policy += "; script-src 'nonce-CBfByqPKpZK8'"
            witness = """<body tabindex="0"><script nonce="CBfByqPKpZK8">
document.addEventListener("keydown", event => {
    if (!event.isTrusted || event.repeat || event.ctrlKey || event.altKey ||
        event.shiftKey || event.metaKey || event.target !== document.body ||
        document.activeElement !== document.body) return;
    if (event.key === "b" && document.title === "Bookmark Source")
        document.title = "Bookmark Source Body";
    if (event.key === "v" && document.title === "Bookmark Source Body")
        document.title = "Bookmark Source";
});
</script>"""
        body = (
            f"<!doctype html><meta charset=utf-8><title>{title}</title>"
            f'<meta http-equiv="Content-Security-Policy" content="{policy}">'
            '<link rel="icon" href="data:,">'
            '<style>html,body{margin:0;width:100%;height:100%;background:#17ac79}</style>'
            + witness
        ).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as source, \
     ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as saved:
    source.saved, saved.saved = False, True
    path = root / "bookmarks.json"
    with path.open("x", encoding="ascii") as out:
        json.dump({"version": 1, "records": [{
            "kind": "link", "id": 1, "parent": None, "order": 0,
            "title": "Proof Beacon",
            "url": f"http://127.0.0.1:{saved.server_port}/",
        }]}, out)
    os.chmod(path, 0o600)
    state = path.stat()
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    (scratch / "baseline").write_text(
        f"{state.st_dev}:{state.st_ino}:{state.st_mode}:{state.st_mtime_ns}:{digest}\n", encoding="ascii")
    ready = scratch / "source-port.pending"
    ready.write_text(f"{source.server_port}\n", encoding="ascii")
    ready.replace(scratch / "source-port")
    Thread(target=saved.serve_forever, daemon=True).start()
    source.serve_forever()
SERVER
server=$!
ready_server() { [[ -s $scratch/source-port ]] && kill -0 "$server" 2>/dev/null; }
wait_for 10 ready_server || fail 'Missing synthetic loopback and explicit grant.'
read -r source_port < "$scratch/source-port"
[[ $source_port =~ ^[1-9][0-9]{0,4}$ ]] && (( source_port < 65536 )) ||
  fail 'Unexpected synthetic listen receipt.'
store="$scratch/authorized"

unchanged() {
  python3 -I -B - "$store" "$scratch/baseline" 2>/dev/null <<'PY'
import hashlib
from pathlib import Path
import stat
import sys
root, baseline = map(Path, sys.argv[1:])
path = root / "bookmarks.json"
i = path.lstat()
assert root.is_dir() and not root.is_symlink() and stat.S_ISREG(i.st_mode)
assert {p.name for p in root.iterdir()} == {"bookmarks.json"}
digest = hashlib.sha256(path.read_bytes()).hexdigest()
assert baseline.read_text(encoding="ascii") == f"{i.st_dev}:{i.st_ino}:{i.st_mode}:{i.st_mtime_ns}:{digest}\n"
PY
}
requests() {
  local expected=$1
  ! grep -qvxE 'seed|source|side|destination' "$scratch/requests" &&
    [[ $(grep -cFx destination "$scratch/requests" || true) == "$expected" ]]
}
no_navigation() {
  # Keep the source and the exact network guard throughout a short quiet window.
  local i
  for i in 1 2 3; do
    title "$1" "$2" && requests "$3" && unchanged || return 1
    sleep 0.15
  done
}
focus_source_body() {
  local edge y
  edge=$(probe "$1" "$2" edge) && [[ $edge =~ ^[0-9]+$ ]] && (( edge < 140 )) || return 1
  y=$((edge + 92))
  point "$1" "$(($2 / 2))" "$y" &&
    probe "$1" "$2" pointer "$(($2 / 2))" "$y" 0 &&
    at "$1" && xdo click 1 && key "$1" b &&
    wait_for 8 title "$1" 'Bookmark Source Body' &&
    key "$1" v && wait_for 8 title "$1" 'Bookmark Source'
}
visit() {
  key "$1" ctrl+l ctrl+a && at "$1" &&
    xdo type --clearmodifiers "http://127.0.0.1:$source_port/$3" &&
    key "$1" Return && wait_for 12 title "$1" "$4" && wait_for 8 check_closed "$1" "$2"
}
launch() {
  local width=$1 grant=$2 profile
  local -a options=()
  [[ $grant == absent ]] || options+=("--bookmarks-dir=$store")
  profile=$(mktemp -d "$scratch/profile-XXXXXXXX")
  mkdir -m 700 -- "$profile/home" "$profile/tmp" "$profile/cache" "$profile/config" \
    "$profile/data" "$profile/state" "$profile/run"
  env -i PATH=/usr/bin:/bin HOME="$profile/home" TMPDIR="$profile/tmp" \
    XDG_CACHE_HOME="$profile/cache" XDG_CONFIG_HOME="$profile/config" \
    XDG_DATA_HOME="$profile/data" XDG_STATE_HOME="$profile/state" \
    XDG_RUNTIME_DIR="$profile/run" DISPLAY="$DISPLAY" XAUTHORITY="$XAUTHORITY" \
    LC_ALL=C.UTF-8 SYMUL_CHROME_THEME=light SYMUL_CEF_RESOURCES="$runtime" \
    LD_LIBRARY_PATH="$runtime" LD_PRELOAD="$lib" "$binary" "${options[@]}" \
    >"$profile/browser.log" 2>&1 &
  browser=$!
  wait_for 22 find_start && primary=$found && front "$primary" && layout "$primary" "$width"
}
stop_browser() {
  key "$primary" alt+F4 && wait_for 10 browser_exited && wait "$browser" || return 1
  browser=''
}
browser_exited() { ! jobs -pr | grep -Fxq -- "$browser"; }
closed_window() { ! xdo getwindowgeometry "$1" >/dev/null; }

for width in 320 720; do
  prior=$(( (width == 720) ? 1 : 0 ))
  phase="exact source and granted preview at ${width}px"
  launch "$width" present &&
    visit "$primary" "$width" seed 'Bookmark Seed' &&
    visit "$primary" "$width" source 'Bookmark Source' &&
    preview "$primary" "$width" &&
    no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'Could not establish the owned native preview on a committed source.'

  phase="inert title hover and press at ${width}px"
  hit "$primary" "$width" title && point "$primary" "$hit_x" "$hit_y" &&
    no_navigation "$primary" 'Bookmark Source' "$prior" &&
    click "$primary" "$width" title && notice "$primary" "$width" review &&
    definite_absent "$primary" "$width" open &&
    no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'Title input altered the source or exposed Open.'

  phase="Review pointer delivery at ${width}px"
  click "$primary" "$width" review || fail 'Could not deliver the verified native Review click.'
  phase="Review Cancel text at ${width}px"
  notice "$primary" "$width" cancel || fail 'The exact Cancel control was never witnessed.'
  phase="Review Open text at ${width}px"
  notice "$primary" "$width" open || fail 'The exact Open control was never witnessed.'
  phase="Review stays inert at ${width}px"
  no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'Review changed the source, request ledger, grant, or owner.'

  phase="Physical Space delivery to the owned Review window at ${width}px"
  key "$primary" space || fail 'Could not deliver one Space to the verified target window.'
  phase="Review trigger restoration after Space at ${width}px"
  notice "$primary" "$width" review || fail 'The exact Review trigger did not return after Space.'
  phase="Open action torn down after Space at ${width}px"
  wait_for 8 definite_absent "$primary" "$width" open ||
    fail 'Could not witness two stock-Menu frames without Open after Space.'
  phase="No navigation or writes after default Cancel at ${width}px"
  no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'Default Cancel changed the source, request ledger, grant, or owner.'

  phase="Fresh review before Escape at ${width}px"
  review "$primary" "$width" || fail 'Could not establish the new native review before Escape.'
  phase="Escape closes the native review without navigation at ${width}px"
  key "$primary" Escape && wait_for 8 check_closed "$primary" "$width" &&
    no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'Escape did not restore the same source and unchanged store/request ledger.'

  phase="Fresh review before stock New tab at ${width}px"
  preview "$primary" "$width" && review "$primary" "$width" ||
    fail 'Could not establish a fresh review before the native tab switch.'
  phase="Stock New tab from the owned review at ${width}px"
  key "$primary" ctrl+t && wait_for 10 title "$primary" Start ||
    fail 'The stock Ctrl+T action did not enter the new offline Start tab.'
  phase="Global previous tab returns to the exact original source at ${width}px"
  # New tabs intentionally focus the address editor; Ctrl+1 is a PageInput
  # shortcut. The Window-level previous-tab accelerator works at that focus.
  key "$primary" ctrl+shift+Tab && wait_for 10 title "$primary" 'Bookmark Source' ||
    fail 'The stock previous-tab accelerator did not return to the original source.'

  phase="No stale Open after the source-tab round trip at ${width}px"
  preview "$primary" "$width" && definite_absent "$primary" "$width" open ||
    fail 'The owned preview did not return without the previous Open control.'
  phase="Original source and store unchanged after the tab round trip at ${width}px"
  no_navigation "$primary" 'Bookmark Source' "$prior" && key "$primary" Escape ||
    fail 'The tab round trip changed the source, request ledger, grant, or owner.'

  primary_request_total=$(wc -l <"$scratch/requests")
  phase="Trusted noneditable primary page focus before Ctrl+N at ${width}px"
  wait_for 8 check_closed "$primary" "$width" && focus_source_body "$primary" "$width" &&
    no_navigation "$primary" 'Bookmark Source' "$prior" &&
    [[ $(wc -l <"$scratch/requests") == "$primary_request_total" ]] ||
    fail 'Could not prove focused noneditable source Body with exact restored title.'
  phase="Stock Ctrl+N opens a distinct owned offline Start at ${width}px"
  key "$primary" ctrl+n && wait_for 15 find_start ||
    fail 'One Ctrl+N from the proved page did not create an offline Start window.'
  secondary=$found
  [[ $secondary != "$primary" ]] && owned "$primary" &&
    [[ $(xdo getwindowname "$primary") == 'Symul | Bookmark Source' ]] &&
    front "$secondary" && title "$secondary" Start && requests "$prior" && unchanged &&
    [[ $(wc -l <"$scratch/requests") == "$primary_request_total" ]] ||
    fail 'The secondary or its unchanged primary source could not be independently verified.'
  phase="Exact secondary committed synthetic page at ${width}px"
  layout "$secondary" "$width" && visit "$secondary" "$width" side 'Bookmark Side' ||
    fail 'The independently owned secondary did not commit its synthetic page.'
  secondary_request_total=$(wc -l <"$scratch/requests")
  phase="Stock secondary Menu witness at ${width}px"
  normal_menu "$secondary" "$width" && notice "$secondary" "$width" stock ||
    fail 'Could not establish a real stock Menu in the exact secondary.'
  phase="No secondary bookmark disclosure or action at ${width}px"
  wait_for 8 definite_absent "$secondary" "$width" preview &&
    definite_absent "$secondary" "$width" review &&
    definite_absent "$secondary" "$width" open ||
    fail 'The secondary Menu could not be verified without bookmark controls.'
  phase="Secondary source and unchanged startup grant at ${width}px"
  no_navigation "$secondary" 'Bookmark Side' "$prior" &&
    [[ $(wc -l <"$scratch/requests") == "$secondary_request_total" ]] &&
    key "$secondary" Escape ||
    fail 'The secondary Menu test changed its source, ledger, grant, or owner.'

  phase="Fresh exact primary Open hit before physical press at ${width}px"
  front "$primary" && title "$primary" 'Bookmark Source' && preview "$primary" "$width" &&
    review "$primary" "$width" && hit "$primary" "$width" open &&
    point "$primary" "$hit_x" "$hit_y" &&
    probe "$primary" "$width" pointer "$hit_x" "$hit_y" 0 ||
    fail 'Could not identify the exact native Open hit while Button1 was released.'
  phase="Physical Open press held in the exact primary at ${width}px"
  held=$primary
  at "$primary" && xdo mousedown 1 &&
    probe "$primary" "$width" pointer "$hit_x" "$hit_y" 1 ||
    fail 'Could not witness the genuinely held physical Open press.'
  phase="Deactivate exact primary while Open is held at ${width}px"
  front "$secondary" && title "$secondary" 'Bookmark Side' ||
    fail 'Could not switch ownership to the unchanged secondary while holding.'
  phase="Retire exact Open before returning the held press at ${width}px"
  front "$primary" && wait_for 8 definite_absent "$primary" "$width" open ||
    fail 'Open retirement was not proved in the returned exact primary.'
  phase="Release only the old held pointer in the exact primary at ${width}px"
  point "$primary" "$hit_x" "$hit_y" &&
    probe "$primary" "$width" pointer "$hit_x" "$hit_y" 1 &&
    at "$primary" && xdo mouseup 1 ||
    fail 'The old physical hold could not be requalified before release.'
  held=''
  phase="No navigation or grant changes after the old release at ${width}px"
  no_navigation "$primary" 'Bookmark Source' "$prior" &&
    [[ $(wc -l <"$scratch/requests") == "$secondary_request_total" ]] ||
    fail 'A stale release changed the exact source, request ledger, grant, or owner.'
  phase="Close the exact secondary normally after the owner-switch test at ${width}px"
  key "$primary" Escape && wait_for 8 check_closed "$primary" "$width" &&
    front "$secondary" && key "$secondary" alt+F4 &&
    wait_for 10 closed_window "$secondary" && front "$primary" ||
    fail 'Could not drain the independently owned secondary normally.'

  phase="a fresh explicit Open stays in the exact source tab at ${width}px"
  preview "$primary" "$width" && review "$primary" "$width" &&
    no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'The fresh review did not stay read-only.'
  if (( width == 320 )); then
    key "$primary" Tab space || fail 'The separately focused compact Open action was not delivered.'
  else
    click "$primary" "$width" open || fail 'The independently identified wide Open hit was not delivered.'
  fi
  wait_for 12 title "$primary" 'Bookmark Destination' &&
    requests "$((prior + 1))" && unchanged &&
    key "$primary" ctrl+1 && wait_for 8 title "$primary" 'Bookmark Destination' &&
    key "$primary" alt+Left && wait_for 12 title "$primary" 'Bookmark Source' &&
    no_navigation "$primary" 'Bookmark Source' "$((prior + 1))" && stop_browser ||
    fail 'Expected one exact root request and existing source-tab Back history.'
done

phase='ordinary launch without a grant'
launch 320 absent && visit "$primary" 320 seed 'Bookmark Seed' &&
  visit "$primary" 320 source 'Bookmark Source' &&
  normal_menu "$primary" 320 && wait_for 8 definite_absent "$primary" 320 preview &&
  definite_absent "$primary" 320 review && no_navigation "$primary" 'Bookmark Source' 2 &&
  key "$primary" Escape && stop_browser ||
  fail 'Ordinary no-grant launch unexpectedly retained bookmark authority.'

printf '%s\n' 'Synthetic bookmark reopen: exact 320px and wide same-tab witnesses; no writes to the granted store.'
printf '%s\n' 'Default beforeunload is intentionally not exercised by this fixture.'
 || true)
  [[ ${#matches[@]} == 1 ]] && owned "${matches[0]}" &&
    [[ $(xdo getwindowname "${matches[0]}") == 'Symul | Start' ]] &&
    found=${matches[0]}
}
probe() {
  local window=$1 width=$2; shift 2
  at "$window" && timeout -k 1s 7s python3 -I -B "$here/linux-bookmark-reopen-probe.py" \
    "$window" "$width" "$@" 2>/dev/null
}
hit() {
  local got
  got=$(probe "$1" "$2" present "$3") && [[ $got =~ ^[0-9]+\ [0-9]+$ ]] || return 1
  read -r hit_x hit_y <<<"$got"
}
point() { at "$1" && xdo mousemove --window "$1" "$2" "$3" && at "$1"; }
click() {
  wait_for 10 hit "$1" "$2" "$3" && point "$1" "$hit_x" "$hit_y" &&
    probe "$1" "$2" pointer "$hit_x" "$hit_y" 0 && at "$1" && xdo click 1
}
check_closed() {
  local edge
  edge=$(probe "$1" "$2" edge) && [[ $edge =~ ^[0-9]+$ ]] && (( edge < 140 ))
}
check_size() { at "$1" && xdo getwindowgeometry --shell "$1" | grep -qx "WIDTH=$2"; }
layout() { at "$1" && xdo windowsize "$1" "$2" 620 && wait_for 8 check_size "$1" "$2"; }
notice() { wait_for 10 hit "$1" "$2" "$3" >/dev/null; }
absent() { probe "$1" "$2" absent "$3"; }
definite_absent() {
  absent "$1" "$2" "$3" && sleep 0.15 && absent "$1" "$2" "$3"
}
normal_menu() {
  wait_for 8 check_closed "$1" "$2" && key "$1" alt+f
}
preview() {
  normal_menu "$1" "$2" && click "$1" "$2" preview &&
    notice "$1" "$2" title && notice "$1" "$2" review
}
review() {
  click "$1" "$2" review && notice "$1" "$2" cancel && notice "$1" "$2" open
}

timeout -k 2s 235s env -u LD_LIBRARY_PATH -u LD_PRELOAD python3 -I -B \
  "$here/linux-offline-x11-ready.py" start "$scratch/wm.ready" "$(type -P openbox)" \
  >"$scratch/wm.log" 2>&1 &
wm=$!
owns_wm() {
  local owner
  [[ -s $scratch/wm.ready ]] && kill -0 "$wm" 2>/dev/null || return 1
  read -r owner <"$scratch/wm.ready"
  [[ $owner =~ ^[1-9][0-9]{0,9}$ ]] &&
    timeout -k 1s 3s env -u LD_LIBRARY_PATH -u LD_PRELOAD python3 -I -B \
      "$here/linux-offline-x11-ready.py" verify "$owner" >"$scratch/wm-verify.log" 2>&1
}
wait_for 18 owns_wm || fail 'Missing verified dedicated Openbox.'

python3 -I -B - "$scratch" >"$scratch/server.log" 2>&1 <<'SERVER' &
import hashlib
import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock, Thread

scratch = Path(sys.argv[1])
root = scratch / "authorized"
root.mkdir(mode=0o700)
ledger = scratch / "requests"
ledger.touch(exist_ok=False)
lock = Lock()
titles = {"/seed": "Bookmark Seed", "/source": "Bookmark Source", "/side": "Bookmark Side"}

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        host = self.headers.get("Host")
        expected_host = f"127.0.0.1:{self.server.server_port}"
        outcome = "unexpected"
        if host == expected_host:
            if not self.server.saved and self.path in titles:
                outcome, title = self.path[1:], titles[self.path]
            elif self.server.saved and self.path == "/":
                outcome, title = "destination", "Bookmark Destination"
        with lock, ledger.open("a", encoding="ascii") as out:
            out.write(outcome + "\n")
        if outcome == "unexpected":
            self.send_error(404)
            return
        policy = "default-src 'none'; style-src 'unsafe-inline'; img-src data:"
        witness = ""
        if outcome == "source":
            # Only the controlled ordinary source can attest focus; it
            # doesn't change URL, grant, Chromium options, or page storage.
            policy += "; script-src 'nonce-CBfByqPKpZK8'"
            witness = """<body tabindex="0"><script nonce="CBfByqPKpZK8">
document.addEventListener("keydown", event => {
    if (!event.isTrusted || event.repeat || event.ctrlKey || event.altKey ||
        event.shiftKey || event.metaKey || event.target !== document.body ||
        document.activeElement !== document.body) return;
    if (event.key === "b" && document.title === "Bookmark Source")
        document.title = "Bookmark Source Body";
    if (event.key === "v" && document.title === "Bookmark Source Body")
        document.title = "Bookmark Source";
});
</script>"""
        body = (
            f"<!doctype html><meta charset=utf-8><title>{title}</title>"
            f'<meta http-equiv="Content-Security-Policy" content="{policy}">'
            '<link rel="icon" href="data:,">'
            '<style>html,body{margin:0;width:100%;height:100%;background:#17ac79}</style>'
            + witness
        ).encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as source, \
     ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as saved:
    source.saved, saved.saved = False, True
    path = root / "bookmarks.json"
    with path.open("x", encoding="ascii") as out:
        json.dump({"version": 1, "records": [{
            "kind": "link", "id": 1, "parent": None, "order": 0,
            "title": "Proof Beacon",
            "url": f"http://127.0.0.1:{saved.server_port}/",
        }]}, out)
    os.chmod(path, 0o600)
    state = path.stat()
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    (scratch / "baseline").write_text(
        f"{state.st_dev}:{state.st_ino}:{state.st_mode}:{state.st_mtime_ns}:{digest}\n", encoding="ascii")
    ready = scratch / "source-port.pending"
    ready.write_text(f"{source.server_port}\n", encoding="ascii")
    ready.replace(scratch / "source-port")
    Thread(target=saved.serve_forever, daemon=True).start()
    source.serve_forever()
SERVER
server=$!
ready_server() { [[ -s $scratch/source-port ]] && kill -0 "$server" 2>/dev/null; }
wait_for 10 ready_server || fail 'Missing synthetic loopback and explicit grant.'
read -r source_port < "$scratch/source-port"
[[ $source_port =~ ^[1-9][0-9]{0,4}$ ]] && (( source_port < 65536 )) ||
  fail 'Unexpected synthetic listen receipt.'
store="$scratch/authorized"

unchanged() {
  python3 -I -B - "$store" "$scratch/baseline" 2>/dev/null <<'PY'
import hashlib
from pathlib import Path
import stat
import sys
root, baseline = map(Path, sys.argv[1:])
path = root / "bookmarks.json"
i = path.lstat()
assert root.is_dir() and not root.is_symlink() and stat.S_ISREG(i.st_mode)
assert {p.name for p in root.iterdir()} == {"bookmarks.json"}
digest = hashlib.sha256(path.read_bytes()).hexdigest()
assert baseline.read_text(encoding="ascii") == f"{i.st_dev}:{i.st_ino}:{i.st_mode}:{i.st_mtime_ns}:{digest}\n"
PY
}
requests() {
  local expected=$1
  ! grep -qvxE 'seed|source|side|destination' "$scratch/requests" &&
    [[ $(grep -cFx destination "$scratch/requests" || true) == "$expected" ]]
}
no_navigation() {
  # Keep the source and the exact network guard throughout a short quiet window.
  local i
  for i in 1 2 3; do
    title "$1" "$2" && requests "$3" && unchanged || return 1
    sleep 0.15
  done
}
focus_source_body() {
  local edge y
  edge=$(probe "$1" "$2" edge) && [[ $edge =~ ^[0-9]+$ ]] && (( edge < 140 )) || return 1
  y=$((edge + 92))
  point "$1" "$(($2 / 2))" "$y" &&
    probe "$1" "$2" pointer "$(($2 / 2))" "$y" 0 &&
    at "$1" && xdo click 1 && key "$1" b &&
    wait_for 8 title "$1" 'Bookmark Source Body' &&
    key "$1" v && wait_for 8 title "$1" 'Bookmark Source'
}
visit() {
  key "$1" ctrl+l ctrl+a && at "$1" &&
    xdo type --clearmodifiers "http://127.0.0.1:$source_port/$3" &&
    key "$1" Return && wait_for 12 title "$1" "$4" && wait_for 8 check_closed "$1" "$2"
}
launch() {
  local width=$1 grant=$2 profile
  local -a options=()
  [[ $grant == absent ]] || options+=("--bookmarks-dir=$store")
  profile=$(mktemp -d "$scratch/profile-XXXXXXXX")
  mkdir -m 700 -- "$profile/home" "$profile/tmp" "$profile/cache" "$profile/config" \
    "$profile/data" "$profile/state" "$profile/run"
  env -i PATH=/usr/bin:/bin HOME="$profile/home" TMPDIR="$profile/tmp" \
    XDG_CACHE_HOME="$profile/cache" XDG_CONFIG_HOME="$profile/config" \
    XDG_DATA_HOME="$profile/data" XDG_STATE_HOME="$profile/state" \
    XDG_RUNTIME_DIR="$profile/run" DISPLAY="$DISPLAY" XAUTHORITY="$XAUTHORITY" \
    LC_ALL=C.UTF-8 SYMUL_CHROME_THEME=light SYMUL_CEF_RESOURCES="$runtime" \
    LD_LIBRARY_PATH="$runtime" LD_PRELOAD="$lib" "$binary" "${options[@]}" \
    >"$profile/browser.log" 2>&1 &
  browser=$!
  wait_for 22 find_start && primary=$found && front "$primary" && layout "$primary" "$width"
}
stop_browser() {
  key "$primary" alt+F4 && wait_for 10 browser_exited && wait "$browser" || return 1
  browser=''
}
browser_exited() { ! jobs -pr | grep -Fxq -- "$browser"; }
closed_window() { ! xdo getwindowgeometry "$1" >/dev/null; }

for width in 320 720; do
  prior=$(( (width == 720) ? 1 : 0 ))
  phase="exact source and granted preview at ${width}px"
  launch "$width" present &&
    visit "$primary" "$width" seed 'Bookmark Seed' &&
    visit "$primary" "$width" source 'Bookmark Source' &&
    preview "$primary" "$width" &&
    no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'Could not establish the owned native preview on a committed source.'

  phase="inert title hover and press at ${width}px"
  hit "$primary" "$width" title && point "$primary" "$hit_x" "$hit_y" &&
    no_navigation "$primary" 'Bookmark Source' "$prior" &&
    click "$primary" "$width" title && notice "$primary" "$width" review &&
    definite_absent "$primary" "$width" open &&
    no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'Title input altered the source or exposed Open.'

  phase="Review pointer delivery at ${width}px"
  click "$primary" "$width" review || fail 'Could not deliver the verified native Review click.'
  phase="Review Cancel text at ${width}px"
  notice "$primary" "$width" cancel || fail 'The exact Cancel control was never witnessed.'
  phase="Review Open text at ${width}px"
  notice "$primary" "$width" open || fail 'The exact Open control was never witnessed.'
  phase="Review stays inert at ${width}px"
  no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'Review changed the source, request ledger, grant, or owner.'

  phase="Physical Space delivery to the owned Review window at ${width}px"
  key "$primary" space || fail 'Could not deliver one Space to the verified target window.'
  phase="Review trigger restoration after Space at ${width}px"
  notice "$primary" "$width" review || fail 'The exact Review trigger did not return after Space.'
  phase="Open action torn down after Space at ${width}px"
  wait_for 8 definite_absent "$primary" "$width" open ||
    fail 'Could not witness two stock-Menu frames without Open after Space.'
  phase="No navigation or writes after default Cancel at ${width}px"
  no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'Default Cancel changed the source, request ledger, grant, or owner.'

  phase="Fresh review before Escape at ${width}px"
  review "$primary" "$width" || fail 'Could not establish the new native review before Escape.'
  phase="Escape closes the native review without navigation at ${width}px"
  key "$primary" Escape && wait_for 8 check_closed "$primary" "$width" &&
    no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'Escape did not restore the same source and unchanged store/request ledger.'

  phase="Fresh review before stock New tab at ${width}px"
  preview "$primary" "$width" && review "$primary" "$width" ||
    fail 'Could not establish a fresh review before the native tab switch.'
  phase="Stock New tab from the owned review at ${width}px"
  key "$primary" ctrl+t && wait_for 10 title "$primary" Start ||
    fail 'The stock Ctrl+T action did not enter the new offline Start tab.'
  phase="Global previous tab returns to the exact original source at ${width}px"
  # New tabs intentionally focus the address editor; Ctrl+1 is a PageInput
  # shortcut. The Window-level previous-tab accelerator works at that focus.
  key "$primary" ctrl+shift+Tab && wait_for 10 title "$primary" 'Bookmark Source' ||
    fail 'The stock previous-tab accelerator did not return to the original source.'

  phase="No stale Open after the source-tab round trip at ${width}px"
  preview "$primary" "$width" && definite_absent "$primary" "$width" open ||
    fail 'The owned preview did not return without the previous Open control.'
  phase="Original source and store unchanged after the tab round trip at ${width}px"
  no_navigation "$primary" 'Bookmark Source' "$prior" && key "$primary" Escape ||
    fail 'The tab round trip changed the source, request ledger, grant, or owner.'

  primary_request_total=$(wc -l <"$scratch/requests")
  phase="Trusted noneditable primary page focus before Ctrl+N at ${width}px"
  wait_for 8 check_closed "$primary" "$width" && focus_source_body "$primary" "$width" &&
    no_navigation "$primary" 'Bookmark Source' "$prior" &&
    [[ $(wc -l <"$scratch/requests") == "$primary_request_total" ]] ||
    fail 'Could not prove focused noneditable source Body with exact restored title.'
  phase="Stock Ctrl+N opens a distinct owned offline Start at ${width}px"
  key "$primary" ctrl+n && wait_for 15 find_start ||
    fail 'One Ctrl+N from the proved page did not create an offline Start window.'
  secondary=$found
  [[ $secondary != "$primary" ]] && owned "$primary" &&
    [[ $(xdo getwindowname "$primary") == 'Symul | Bookmark Source' ]] &&
    front "$secondary" && title "$secondary" Start && requests "$prior" && unchanged &&
    [[ $(wc -l <"$scratch/requests") == "$primary_request_total" ]] ||
    fail 'The secondary or its unchanged primary source could not be independently verified.'
  phase="Exact secondary committed synthetic page at ${width}px"
  layout "$secondary" "$width" && visit "$secondary" "$width" side 'Bookmark Side' ||
    fail 'The independently owned secondary did not commit its synthetic page.'
  secondary_request_total=$(wc -l <"$scratch/requests")
  phase="Stock secondary Menu witness at ${width}px"
  normal_menu "$secondary" "$width" && notice "$secondary" "$width" stock ||
    fail 'Could not establish a real stock Menu in the exact secondary.'
  phase="No secondary bookmark disclosure or action at ${width}px"
  wait_for 8 definite_absent "$secondary" "$width" preview &&
    definite_absent "$secondary" "$width" review &&
    definite_absent "$secondary" "$width" open ||
    fail 'The secondary Menu could not be verified without bookmark controls.'
  phase="Secondary source and unchanged startup grant at ${width}px"
  no_navigation "$secondary" 'Bookmark Side' "$prior" &&
    [[ $(wc -l <"$scratch/requests") == "$secondary_request_total" ]] &&
    key "$secondary" Escape ||
    fail 'The secondary Menu test changed its source, ledger, grant, or owner.'

  phase="Fresh exact primary Open hit before physical press at ${width}px"
  front "$primary" && title "$primary" 'Bookmark Source' && preview "$primary" "$width" &&
    review "$primary" "$width" && hit "$primary" "$width" open &&
    point "$primary" "$hit_x" "$hit_y" &&
    probe "$primary" "$width" pointer "$hit_x" "$hit_y" 0 ||
    fail 'Could not identify the exact native Open hit while Button1 was released.'
  phase="Physical Open press held in the exact primary at ${width}px"
  held=$primary
  at "$primary" && xdo mousedown 1 &&
    probe "$primary" "$width" pointer "$hit_x" "$hit_y" 1 ||
    fail 'Could not witness the genuinely held physical Open press.'
  phase="Deactivate exact primary while Open is held at ${width}px"
  front "$secondary" && title "$secondary" 'Bookmark Side' ||
    fail 'Could not switch ownership to the unchanged secondary while holding.'
  phase="Retire exact Open before returning the held press at ${width}px"
  front "$primary" && wait_for 8 definite_absent "$primary" "$width" open ||
    fail 'Open retirement was not proved in the returned exact primary.'
  phase="Release only the old held pointer in the exact primary at ${width}px"
  point "$primary" "$hit_x" "$hit_y" &&
    probe "$primary" "$width" pointer "$hit_x" "$hit_y" 1 &&
    at "$primary" && xdo mouseup 1 ||
    fail 'The old physical hold could not be requalified before release.'
  held=''
  phase="No navigation or grant changes after the old release at ${width}px"
  no_navigation "$primary" 'Bookmark Source' "$prior" &&
    [[ $(wc -l <"$scratch/requests") == "$secondary_request_total" ]] ||
    fail 'A stale release changed the exact source, request ledger, grant, or owner.'
  phase="Close the exact secondary normally after the owner-switch test at ${width}px"
  key "$primary" Escape && wait_for 8 check_closed "$primary" "$width" &&
    front "$secondary" && key "$secondary" alt+F4 &&
    wait_for 10 closed_window "$secondary" && front "$primary" ||
    fail 'Could not drain the independently owned secondary normally.'

  phase="a fresh explicit Open stays in the exact source tab at ${width}px"
  preview "$primary" "$width" && review "$primary" "$width" &&
    no_navigation "$primary" 'Bookmark Source' "$prior" ||
    fail 'The fresh review did not stay read-only.'
  if (( width == 320 )); then
    key "$primary" Tab space || fail 'The separately focused compact Open action was not delivered.'
  else
    click "$primary" "$width" open || fail 'The independently identified wide Open hit was not delivered.'
  fi
  wait_for 12 title "$primary" 'Bookmark Destination' &&
    requests "$((prior + 1))" && unchanged &&
    key "$primary" ctrl+1 && wait_for 8 title "$primary" 'Bookmark Destination' &&
    key "$primary" alt+Left && wait_for 12 title "$primary" 'Bookmark Source' &&
    no_navigation "$primary" 'Bookmark Source' "$((prior + 1))" && stop_browser ||
    fail 'Expected one exact root request and existing source-tab Back history.'
done

phase='ordinary launch without a grant'
launch 320 absent && visit "$primary" 320 seed 'Bookmark Seed' &&
  visit "$primary" 320 source 'Bookmark Source' &&
  normal_menu "$primary" 320 && wait_for 8 definite_absent "$primary" 320 preview &&
  definite_absent "$primary" 320 review && no_navigation "$primary" 'Bookmark Source' 2 &&
  key "$primary" Escape && stop_browser ||
  fail 'Ordinary no-grant launch unexpectedly retained bookmark authority.'

printf '%s\n' 'Synthetic bookmark reopen: exact 320px and wide same-tab witnesses; no writes to the granted store.'
printf '%s\n' 'Default beforeunload is intentionally not exercised by this fixture.'
