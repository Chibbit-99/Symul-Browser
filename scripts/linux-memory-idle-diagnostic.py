#!/usr/bin/env python3
"""Optional synthetic, sandboxed Linux cgroup-v2 idle-charge diagnostic."""

from collections import Counter
from contextlib import contextmanager
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path, PurePosixPath
import re
import secrets
import shutil
import socket
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch


SOURCE = "28bebb0b4461605fb46248755afc693c3cfbc80e"
CEF_SHA = "734487a56fba9e85ab80a83c31afb69b97edece7fe68fbb528a7fe78dc342b16"
CG = Path("/sys/fs/cgroup")
SYSTEMCTL = "/usr/bin/systemctl"
SYSTEMD_RUN = "/usr/bin/systemd-run"
IDLE_SECONDS = 15
SAMPLES = 5
INTERVAL = 0.5
FIXTURES = {f"/fixture-{index}": index for index in range(1, 7)}
BAD_FLAGS = {
    b"--no-sandbox", b"--disable-seccomp-filter-sandbox", b"--disable-setuid-sandbox",
    b"--disable-namespace-sandbox", b"--single-process", b"--no-zygote",
    b"--renderer-cmd-prefix", b"--allow-sandbox-debugging",
}


class NotMeasured(Exception):
    """Only fixed, sanitized reason labels."""


class CensusChurn(NotMeasured):
    """A short-lived census mismatch while the same owned browser is alive."""


def need(ok, reason):
    if not ok:
        raise NotMeasured(reason)


def command(args, reason, timeout=5, allow_failure=False):
    try:
        result = subprocess.run(
            args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, check=False, timeout=timeout,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        raise NotMeasured(reason) from error
    need(allow_failure or result.returncode == 0, reason)
    return result


def properties(name, *keys):
    result = command(
        [SYSTEMCTL, "--user", "show", name, *(f"--property={key}" for key in keys)],
        "user_service_query_unavailable", allow_failure=True,
    )
    return fields(result.stdout.decode(), "=")


def fields(content, separator):
    return dict((parts[0], parts[2].strip()) for line in content.splitlines()
                if (parts := line.partition(separator))[1])


def group_name(pid):
    lines = (Path("/proc") / str(pid) / "cgroup").read_text().splitlines()
    paths = [line[3:] for line in lines if line.startswith("0::/")]
    need(len(paths) == 1, "unified_membership_unavailable")
    return paths[0]


def leaf_path(name, raw):
    path = PurePosixPath(raw)
    need(raw.startswith("/") and not raw.startswith("//") and raw == path.as_posix()
         and ".." not in path.parts and path.name == name, "service_leaf_unverified")
    return CG.joinpath(*path.parts[1:])


def outside(leaf, other):
    return leaf != other and not other.startswith(leaf + "/")


def proc_details(pid):
    proc = Path("/proc") / str(pid)
    status = fields((proc / "status").read_text(), ":")
    need(status.get("Uid", "").split() == [str(os.geteuid())] * 4, "process_owner_unverified")
    stat = (proc / "stat").read_text().rpartition(") ")[2].split()
    return int(stat[19]), int(stat[1]), status


def members(group):
    return {int(pid) for pid in (group / "cgroup.procs").read_text().split()}


def descendants_of(root, parents):
    # Resolve only within the observed leaf; never inspect a nonmember PID.
    reached = {root}
    for _ in parents:
        expanded = reached | {pid for pid, parent in parents.items() if parent in reached}
        if expanded == reached:
            break
        reached = expanded
    return reached


def verify_main(group, raw, main, binary, external, stage, expected_start=None):
    pids = members(group)
    need(not (set(external) & pids), f"{stage}_observer_listed_in_leaf")
    need(len(pids) <= 64, f"{stage}_member_bound_exceeded")
    try:
        # MainPID came from our verified transient unit. Do not open its other
        # proc files unless this independent grouping and the census agree.
        actual = group_name(main)
    except (FileNotFoundError, ProcessLookupError) as error:
        raise NotMeasured(f"{stage}_main_pid_gone") from error
    need(actual == raw, f"{stage}_main_group_mismatch")
    if main not in pids:
        raise CensusChurn(f"{stage}_main_not_listed")
    try:
        start, _, _ = proc_details(main)
        argv0 = (Path("/proc") / str(main) / "cmdline").read_bytes().partition(b"\0")[0]
    except (FileNotFoundError, ProcessLookupError) as error:
        raise NotMeasured(f"{stage}_main_pid_gone") from error
    need(argv0 == os.fsencode(binary), f"{stage}_app_identity_unverified")
    need(expected_start is None or start == expected_start, f"{stage}_main_identity_changed")
    need(all(outside(raw, group_name(pid)) for pid in external), f"{stage}_observer_in_leaf")
    return start, pids


def confirm_launch(group, raw, main, binary, external):
    for _ in range(16):
        try:
            start, _ = verify_main(group, raw, main, binary, external, "launch")
            return start
        except CensusChurn:
            time.sleep(0.18)
    raise NotMeasured("launch_main_not_listed")


def browser_snapshot(group, raw, main, binary, external, main_start):
    need(group.resolve(strict=True) == group, "service_leaf_unverified")
    need((group / "cgroup.type").read_text().strip() == "domain"
         and fields((group / "cgroup.stat").read_text(), " ").get("nr_descendants") == "0",
         "service_leaf_not_exclusive")
    _, pids = verify_main(group, raw, main, binary, external, "idle", main_start)
    identities, parents, renderers = {}, {}, []
    main_filters = None
    for pid in pids:
        try:
            need(group_name(pid) == raw, "idle_member_group_mismatch")
            start, parent, status = proc_details(pid)
            args = (Path("/proc") / str(pid) / "cmdline").read_bytes().split(b"\0")
        except (FileNotFoundError, ProcessLookupError) as error:
            if pid != main and pid not in members(group):
                raise CensusChurn("idle_member_exited_during_census") from error
            raise NotMeasured("idle_owned_member_unreadable") from error
        if not args[0] and pid != main and pid not in members(group):
            raise CensusChurn("idle_member_exited_during_census")
        need(args[0] and not {arg.split(b"=", 1)[0] for arg in args} & BAD_FLAGS,
             "sandbox_or_process_unverified")
        if pid == main:
            need(args[0] == os.fsencode(binary) and start == main_start,
                 "idle_main_identity_changed")
            main_filters = status.get("Seccomp_filters")
        if b"--type=renderer" in args:
            need(status.get("Seccomp") == "2", "renderer_sandbox_unverified")
            renderers.append(status.get("Seccomp_filters"))
        identities[pid] = start
        parents[pid] = parent
    need(len(renderers) and set(pids) == descendants_of(main, parents), "cef_descendants_unverified")
    if main_filters is not None:
        need(all(value is not None and int(value) > int(main_filters) for value in renderers),
             "renderer_filter_not_distinct")
    _, after = verify_main(group, raw, main, binary, external, "idle", main_start)
    if after != pids:
        raise CensusChurn("idle_members_changed_during_census")
    return identities


def stable_before_samples(snapshot):
    previous = None
    last_reason = "idle_census_did_not_settle"
    for _ in range(16):
        try:
            current = snapshot()
        except CensusChurn as error:
            previous = None
            last_reason = str(error)
        else:
            if previous == current:
                return current
            previous = current
            last_reason = "idle_census_did_not_settle"
        time.sleep(0.18)
    raise NotMeasured(last_reason)


def hash_file(path):
    result = sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(4 * 1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def verify_runtime(binary, runtime, app_sha):
    library = runtime / "libcef.so"
    need(binary.is_file() and os.access(binary, os.X_OK) and library.is_file()
         and (runtime / "resources.pak").is_file() and (runtime / "locales").is_dir(),
         "native_runtime_incomplete")
    need(hash_file(binary) == app_sha and hash_file(library) == CEF_SHA, "native_hash_mismatch")
    return library.resolve(strict=True)


def verify_xvfb():
    match = re.fullmatch(r":([0-9]{1,4})(?:\.0)?", os.environ.get("DISPLAY", ""))
    auth = Path(os.environ.get("XAUTHORITY", ""))
    need(match and auth.is_file() and auth.stat().st_uid == os.geteuid()
         and auth.stat().st_mode & 0o077 == 0, "private_xvfb_unverified")
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.settimeout(2)
        client.connect(f"/tmp/.X11-unix/X{match[1]}")
        pid, uid, _ = struct.unpack("3i", client.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
    need(pid > 0 and uid == os.geteuid()
         and (Path("/proc") / str(pid) / "comm").read_text().strip() == "Xvfb", "private_xvfb_unverified")
    return pid, auth.resolve(strict=True)


def until(condition, timeout, reason):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if value := condition():
            return value
        time.sleep(0.10)
    raise NotMeasured(reason)


@contextmanager
def fixture_server():
    requests = Counter()
    lock = threading.Lock()

    class QuietServer(ThreadingHTTPServer):
        def handle_error(self, _request, _address):
            with lock:
                requests["handler_error"] += 1

    class Fixture(BaseHTTPRequestHandler):
        def setup(self):
            self.request.settimeout(3)
            super().setup()

        def log_message(self, *_args):
            pass

        def do_GET(self):
            index = FIXTURES.get(self.path)
            category = index if index else "favicon" if self.path == "/favicon.ico" else "unexpected"
            with lock:
                requests[category] += 1
            if index:
                body = (f"<!doctype html><meta charset=utf-8><title>Resource Tab {index}</title>"
                        "<style>body{margin:24px;background:#e6eef3;color:#172938}</style>"
                        "<h1>Disposable resource fixture</h1><p>Static same-origin document.</p>"
                        ).encode("ascii")
            else:
                body = b""
            self.send_response(200 if index else 204 if category == "favicon" else 404)
            self.send_header("Content-Type", "text/html")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            if body:
                self.wfile.write(body)

        def do_HEAD(self):
            with lock:
                requests["unexpected"] += 1
            self.send_response(405)
            self.end_headers()

    def counts():
        with lock:
            return requests.copy()

    with QuietServer(("127.0.0.1", 0), Fixture) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", counts
        finally:
            server.shutdown()
            worker.join(2)


def visible_window(xdotool, main):
    result = command([xdotool, "search", "--onlyvisible", "--pid", str(main)],
                     "owned_window_unverified", allow_failure=True)
    for item in result.stdout.decode().split():
        if item.isdecimal() and title(xdotool, item) == "Symul | Resource Tab 1":
            owner = command([xdotool, "getwindowpid", item], "owned_window_unverified").stdout
            need(owner.strip() == str(main).encode("ascii"), "owned_window_unverified")
            return item
    return None


def title(xdotool, window):
    return command([xdotool, "getwindowname", window], "owned_window_unverified",
                   allow_failure=True).stdout.decode().strip()


def key(xdotool, *keys):
    command([xdotool, "key", "--clearmodifiers", *keys], "native_key_not_delivered")


def wait_title(xdotool, window, caption):
    until(lambda: title(xdotool, window) == f"Symul | {caption}", 6, "fixture_title_unverified")


def cycle_and_return(xdotool, window, count, active):
    for shift in range(1, count + 1) if count > 1 else ():
        index = (active - 1 + shift) % count + 1
        key(xdotool, "ctrl+Tab")
        wait_title(xdotool, window, f"Resource Tab {index}")
    wait_title(xdotool, window, f"Resource Tab {active}")


def check_pages(requests, count):
    need(requests.get("unexpected", 0) == 0 and requests.get("handler_error", 0) == 0
         and all(requests.get(index, 0) == int(index <= count) for index in range(1, 7)),
         "fixture_requests_unverified")


def quiet_fixture(counts, count):
    previous = counts()
    steady_since = time.monotonic()

    def stable():
        nonlocal previous, steady_since
        current = counts()
        check_pages(current, count)
        if current != previous:
            previous, steady_since = current, time.monotonic()
        if time.monotonic() - steady_since >= 1:
            return current
        return None

    return until(stable, 4, "loopback_did_not_settle")


def service_exited(name):
    properties_now = properties(name, "LoadState", "ActiveState", "Result")
    if properties_now.get("LoadState") == "not-found":
        return True
    need(properties_now.get("ActiveState") != "failed", "normal_browser_close_unverified")
    return properties_now.get("ActiveState") == "inactive" and properties_now.get("Result") == "success"


def service_cleanup(name, group):
    try:
        command([SYSTEMCTL, "--user", "stop", name], "owned_service_cleanup_unverified",
                allow_failure=True)
        state = properties(name, "LoadState", "ActiveState")
        need(state.get("LoadState") == "not-found" or state.get("ActiveState") in {"inactive", "failed"},
             "owned_service_cleanup_unverified")
        if group is not None:
            try:
                need(not members(group), "owned_service_cleanup_unverified")
            except FileNotFoundError:
                pass
    except (OSError, ValueError) as error:
        raise NotMeasured("owned_service_cleanup_unverified") from error


def profile_from(temp):
    profiles = [p for p in temp.glob("symul-profile-*")
                if p.is_dir() and not p.is_symlink() and p.stat().st_uid == os.geteuid()]
    need(len(profiles) == 1 and profiles[0].resolve().parent == temp,
         "fresh_profile_unverified")
    inode = profiles[0].stat()
    return profiles[0], inode.st_dev, inode.st_ino


def measure_sample(snapshot, group, stable):
    need(snapshot() == stable, "browser_membership_changed")
    charges = fields((group / "memory.stat").read_text(), " ")
    row = {"current": int((group / "memory.current").read_text()),
           "anon": int(charges["anon"]), "file": int(charges["file"]),
           "kernel": int(charges["kernel"]) if "kernel" in charges else None}
    need(snapshot() == stable and all(value is None or value >= 0 for value in row.values()),
         "browser_membership_changed")
    return row


def trial(binary, library, xdotool, external, auth, directory, count):
    folders = {}
    for setting in ["HOME", "TMPDIR", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME",
                    "XDG_STATE_HOME", "XDG_RUNTIME_DIR"]:
        destination = directory / setting
        destination.mkdir(mode=0o700)
        folders[setting] = str(destination)
    temp = Path(folders["TMPDIR"])
    need(not list(temp.iterdir()), "fresh_profile_unverified")
    folders.update(DISPLAY=os.environ["DISPLAY"], XAUTHORITY=str(auth), LD_PRELOAD=str(library),
                   LD_LIBRARY_PATH=str(library.parent), SYMUL_CEF_RESOURCES=str(library.parent),
                   SYMUL_CHROME_THEME="light", WAYLAND_DISPLAY="")
    name = f"symul-idle-{secrets.token_hex(16)}.service"
    need(properties(name, "LoadState").get("LoadState") == "not-found",
         "user_manager_or_unused_unit_unavailable")
    service_leaf = None
    with fixture_server() as (origin, counts):
        try:
            command(
                [SYSTEMD_RUN, "--user", "--quiet", "--collect", f"--unit={name}",
                 "--property=Type=exec", "--property=MemoryAccounting=yes",
                 "--property=KillMode=control-group", "--property=Restart=no",
                 "--property=RuntimeMaxSec=90s", "--property=TimeoutStopSec=4s",
                 "--property=StandardOutput=null", "--property=StandardError=null",
                 *(f"--setenv={setting}={value}" for setting, value in folders.items()),
                 str(binary), f"--start-url={origin}/fixture-1"],
                "user_service_start_denied", timeout=8,
            )
            unit = properties(name, "Id", "MainPID", "ActiveState", "Transient",
                              "ControlGroup", "MemoryAccounting")
            need(unit.get("Id") == name and unit.get("ActiveState") == "active"
                 and unit.get("Transient") == "yes" and unit.get("MemoryAccounting") == "yes",
                 "memory_accounting_unverified")
            main = int(unit.get("MainPID", "0"))
            need(main > 0 and main not in external, "browser_identity_unverified")
            raw = unit.get("ControlGroup", "")
            service_leaf = leaf_path(name, raw)
            main_start = confirm_launch(service_leaf, raw, main, binary, external)
            window = until(lambda: visible_window(xdotool, main), 15, "owned_fixture_window_missing")
            command([xdotool, "windowactivate", "--sync", window], "owned_fixture_window_not_focused")
            need(command([xdotool, "getactivewindow"], "owned_fixture_window_not_focused")
                 .stdout.strip() == window.encode("ascii"), "owned_fixture_window_not_focused")
            for index in range(2, count + 1):
                key(xdotool, "ctrl+t")
                wait_title(xdotool, window, "Start")
                key(xdotool, "ctrl+l", "ctrl+a")
                command([xdotool, "type", "--clearmodifiers", f"{origin}/fixture-{index}"],
                        "fixture_address_not_delivered")
                key(xdotool, "Return")
                wait_title(xdotool, window, f"Resource Tab {index}")
            check_pages(counts(), count)
            cycle_and_return(xdotool, window, count, count)
            if count > 1:
                key(xdotool, "ctrl+Tab")
                wait_title(xdotool, window, "Resource Tab 1")
            command([xdotool, "mousemove", "--window", window, "400", "320", "click", "1"],
                    "fixture_page_focus_unverified")
            profile = profile_from(temp)
            first_requests = quiet_fixture(counts, count)
            time.sleep(IDLE_SECONDS)
            wait_title(xdotool, window, "Resource Tab 1")
            need(counts() == first_requests, "loopback_traffic_during_idle")
            need(profile_from(temp) == profile, "fresh_profile_unverified")

            def snapshot():
                return browser_snapshot(service_leaf, raw, main, binary, external, main_start)

            stable = stable_before_samples(snapshot)
            rows = []
            for index in range(SAMPLES):
                if index:
                    time.sleep(INTERVAL)
                rows.append(measure_sample(snapshot, service_leaf, stable))
            need(counts() == first_requests and profile_from(temp) == profile, "idle_state_changed")
            cycle_and_return(xdotool, window, count, 1)
            check_pages(counts(), count)
            key(xdotool, "alt+F4")
            until(lambda: service_exited(name), 7, "normal_browser_close_unverified")
            return rows
        finally:
            service_cleanup(name, service_leaf)


def condition_summary(trials):
    result = {}
    for field in ("current", "anon", "file", "kernel"):
        if any(row[field] is None for trial_rows in trials for row in trial_rows):
            result[field] = None
        else:
            medians = [statistics.median(row[field] for row in trial_rows) for trial_rows in trials]
            result[field] = {"median_of_trial_medians": statistics.median(medians),
                             "min_trial_median": min(medians), "max_trial_median": max(medians)}
    return result


def run(binary, runtime, app_sha, pairs):
    need(sys.platform == "linux" and os.geteuid() != 0 and os.environ.get("GITHUB_ACTIONS") == "true"
         and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
         and os.environ.get("RUNNER_OS") == "Linux", "requires_disposable_github_hosted_linux")
    mount = Path("/proc/self/mountinfo").read_text().splitlines()
    need(any(line.split(" - ", 1)[0].split()[3:5] == ["/", str(CG)]
             and " - cgroup2 " in line for line in mount)
         and "memory" in (CG / "cgroup.controllers").read_text().split(),
         "memory_controller_unavailable")
    need(1 <= pairs <= 5 and re.fullmatch(r"[0-9a-f]{64}", app_sha), "invalid_diagnostic_inputs")
    xvfb, auth = verify_xvfb()
    library = verify_runtime(binary, runtime, app_sha)
    xdotool = shutil.which("xdotool")
    manager = shutil.which("openbox")
    need(xdotool and manager, "fixture_tools_unavailable")
    cases = {key: [] for key in (1, 6)}
    with tempfile.TemporaryDirectory(prefix="symul-memory-idle-") as root:
        scratch = Path(root).resolve()
        wm_home = scratch / "observer-wm"
        wm_home.mkdir(mode=0o700)
        wm_env = {"PATH": "/usr/bin:/bin", "HOME": str(wm_home), "DISPLAY": os.environ["DISPLAY"],
                  "XAUTHORITY": str(auth)}
        wm = subprocess.Popen([manager, "--sm-disable"], stdin=subprocess.DEVNULL,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=wm_env)
        try:
            deadline = time.monotonic() + 390
            for pair in range(pairs):
                for count in (1, 6) if pair % 2 == 0 else (6, 1):
                    need(time.monotonic() < deadline and wm.poll() is None, "diagnostic_budget_or_display_lost")
                    directory = scratch / f"trial-{pair}-{count}"
                    directory.mkdir(mode=0o700)
                    cases[count].append(trial(binary, library, xdotool, (os.getpid(), xvfb, wm.pid),
                                              auth, directory, count))
        finally:
            if wm.poll() is None:
                wm.terminate()
                try:
                    wm.wait(4)
                except subprocess.TimeoutExpired:
                    wm.kill()
                    wm.wait(4)
    summary = {str(number): condition_summary(rows) for number, rows in cases.items()}
    return {"outcome": "measured", "declared_source": SOURCE, "app_sha256": app_sha,
            "libcef_sha256": CEF_SHA, "pairs": pairs, "idle_seconds": IDLE_SECONDS,
            "samples_per_trial": SAMPLES, "sample_interval_seconds": INTERVAL,
            "pre_sample_census_rechecks_max": 16,
            "bytes_by_tab_count": summary,
            "current_six_minus_one_bytes": summary["6"]["current"]["median_of_trial_medians"]
            - summary["1"]["current"]["median_of_trial_medians"],
            "metric": "Ubuntu sandboxed synthetic idle cgroup-v2 memory charges",
            "limits": ["not PSS/RSS, peak, installed RAM or per-tab memory",
                       "cache was read by hash verification before trials; shared charges follow ownership",
                       "components are contextual, not additive; no empty-leaf subtraction",
                       "loopback fixture only; not a general network-isolation proof"]}


class LogicTests(unittest.TestCase):
    def test_scope(self):
        unit = "symul-idle-test.service"
        self.assertEqual(leaf_path(unit, f"/private/{unit}"), CG / "private" / unit)
        for path in (f"../{unit}", f"/x/../{unit}", "/unrelated.service", f"//x/{unit}"):
            with self.assertRaises(NotMeasured):
                leaf_path(unit, path)
        self.assertTrue(outside("/private/owned", "/private/other"))
        self.assertFalse(outside("/private/owned", "/private/owned/deeper"))

    def test_ancestry_is_local_and_transitive(self):
        self.assertEqual(descendants_of(1, {3: 2, 2: 1, 1: 100, 4: 55, 5: 5}), {1, 2, 3})

    def test_pre_sample_poll_discards_churn_not_identity_failures(self):
        module = sys.modules[__name__]

        def scripted(values):
            iterator = iter(values)

            def snapshot():
                value = next(iterator)
                if isinstance(value, Exception):
                    raise value
                return value
            return snapshot

        with patch.object(module.time, "sleep"):
            self.assertEqual(stable_before_samples(scripted([
                {1: 10}, CensusChurn("idle_member_exited_during_census"),
                {1: 10, 2: 20}, {1: 10, 2: 20},
            ])), {1: 10, 2: 20})
            with self.assertRaisesRegex(NotMeasured, "idle_main_identity_changed"):
                stable_before_samples(scripted([
                    NotMeasured("idle_main_identity_changed"), {1: 10}, {1: 10},
                ]))

    def test_wrong_leaf_is_not_treated_as_a_transient_listing(self):
        module = sys.modules[__name__]
        with patch.object(module, "members", return_value={1}), patch.object(
            module, "group_name", return_value="/elsewhere"
        ), patch.object(module, "proc_details") as read_identity:
            with self.assertRaisesRegex(NotMeasured, "launch_main_group_mismatch"):
                confirm_launch(Path("/synthetic"), "/owned", 2, Path("/browser"), (3,))
            read_identity.assert_not_called()

    def test_fixtures_are_once_only(self):
        check_pages({1: 1, "favicon": 2}, 1)
        check_pages({i: 1 for i in range(1, 7)}, 6)
        for counts in ({1: 1, 2: 1}, {1: 2}, {1: 1, "unexpected": 1}, {}):
            with self.assertRaises(NotMeasured):
                check_pages(counts, 1)

    def test_off_hosted_context_never_launches_or_reads_browser_inputs(self):
        module = sys.modules[__name__]
        with patch.dict(os.environ, {"GITHUB_ACTIONS": "false"}), patch.object(
            module, "command"
        ) as launch, patch.object(module, "verify_runtime") as native:
            with self.assertRaisesRegex(NotMeasured, "requires_disposable"):
                run(Path("/synthetic-app"), Path("/synthetic-runtime"), "", 5)
            launch.assert_not_called()
            native.assert_not_called()

    def test_aggregates_trial_medians_instead_of_sample_outliers(self):
        def rows(values):
            return [{"current": value, "anon": 20, "file": 10, "kernel": None} for value in values]

        result = condition_summary([rows([10, 8, 900]), rows([12, 7, 11]), rows([20, 15, 14])])
        self.assertEqual(result["current"], {"median_of_trial_medians": 11,
                                             "min_trial_median": 10, "max_trial_median": 15})
        self.assertIsNone(result["kernel"])


def main(args):
    if args == ["--self-test"]:
        return int(not unittest.TextTestRunner().run(
            unittest.defaultTestLoader.loadTestsFromTestCase(LogicTests)).wasSuccessful())
    if len(args) != 5 or args[0] != "--probe":
        print("usage: linux-memory-idle-diagnostic.py --self-test | "
              "--probe APP CEF_RUNTIME EXPECTED_APP_SHA256 PAIRS", file=sys.stderr)
        return 2
    try:
        binary, runtime = (Path(value).absolute() for value in args[1:3])
        output = run(binary, runtime, args[3], int(args[4]))
    except NotMeasured as error:
        output = {"outcome": "not_measured", "reason": str(error)}
    except (OSError, ValueError, KeyError, IndexError, subprocess.SubprocessError):
        output = {"outcome": "not_measured", "reason": "required_observation_unavailable"}
    print(json.dumps(output, sort_keys=True))
    return 0 if output["outcome"] == "measured" else 3


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
