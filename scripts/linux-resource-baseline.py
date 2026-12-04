#!/usr/bin/env python3
"""Optional Linux CEF fixture baseline. No package, peak-memory or speed claim."""

import argparse
from collections import Counter
from contextlib import contextmanager
import hashlib
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import platform
import re
import secrets
import socket
import stat
from statistics import median
import subprocess
import sys
from types import SimpleNamespace
import tempfile
from threading import Thread
import time
import unittest
from unittest.mock import patch

CGROOT = Path("/sys/fs/cgroup")
PAGES = {
    "/symul-smoke": b"<!doctype html><title>Local Fixture Ready</title><h1>Symul smoke fixture</h1>",
    "/symul-second": b"<!doctype html><title>Local Navigation Ready</title><h1>Symul second fixture</h1>",
    "/symul-third": b"<!doctype html><title>Second Live Tab Ready</title><h1>Symul independent tab fixture</h1>",
}
REDIRECT = "/symul-redirect"
WARM_SECONDS = 15
SETTLE_SECONDS = 2
SAMPLE_COUNT = 5
SAMPLE_INTERVAL = 0.5
JOIN_AND_EXEC = (
    "import os,sys; "
    "fd=os.open(sys.argv[1], os.O_WRONLY); "
    "os.write(fd, str(os.getpid()).encode()); os.close(fd); "
    "os.execv(sys.argv[2], sys.argv[2:])"
)


def within(path, parent):
    return path.resolve().is_relative_to(parent.resolve())


def digest(path):
    value = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            value.update(block)
    return value.hexdigest()


def fail_walk(error):
    raise error


def regular_files(root):
    for directory, _, names in os.walk(root, followlinks=False, onerror=fail_walk):
        for name in names:
            path = Path(directory) / name
            entry = path.lstat()
            if stat.S_ISREG(entry.st_mode):
                yield path, entry


def regular_bytes(root):
    """Logical bytes of unique regular files, with no symlink targets."""
    seen = set()
    size = count = 0
    for _, entry in regular_files(root):
        identity = (entry.st_dev, entry.st_ino)
        if identity not in seen:
            seen.add(identity)
            size += entry.st_size
            count += 1
    return {"bytes": size, "files": count}


# Order also breaks ties when the same inode has names in different buckets.
CEF_COMPONENTS = (
    "libcef",
    "chromium_helper_executables",
    "graphics_support",
    "locales",
    "shared_resource_files",
    "distribution_metadata",
    "possible_sdk_build_debug",
    "unclassified",
)


def cef_component(relative):
    """Name-based accounting only: no dependency or shipping inference."""
    if relative.parts[0] == "locales":
        return "locales"
    name = relative.name
    if len(relative.parts) == 1:
        if name == "libcef.so":
            return "libcef"
        if name in {"chrome-sandbox", "chrome_sandbox", "chrome_crashpad_handler"}:
            return "chromium_helper_executables"
        if name in {"libEGL.so", "libGLESv2.so", "libvk_swiftshader.so", "vk_swiftshader_icd.json"}:
            return "graphics_support"
        if name == "libvulkan.so" or name.startswith("libvulkan.so."):
            return "graphics_support"
        if name.endswith(".pak") or name in {"icudtl.dat", "snapshot_blob.bin", "v8_context_snapshot.bin"}:
            return "shared_resource_files"
        if name in {"AUTHORS", "LICENSE", "LICENSE.txt", "README.txt", "NOTICE", "NOTICE.txt"}:
            return "distribution_metadata"
    if relative.parts[0].lower() in {"include", "cmake", "debug", "symbols", "libcef_dll", "libcef_dll_wrapper"}:
        return "possible_sdk_build_debug"
    if relative.suffix.lower() in {".a", ".o", ".obj", ".lib", ".debug", ".dwo", ".dwp", ".pdb", ".sym", ".cmake"}:
        return "possible_sdk_build_debug"
    return "unclassified"


def cef_runtime_bytes(root):
    buckets = {name: {"bytes": 0, "files": 0} for name in CEF_COMPONENTS}
    seen = {}
    total_bytes = total_files = 0
    try:
        for path, entry in regular_files(root):
            identity = (entry.st_dev, entry.st_ino)
            rank = CEF_COMPONENTS.index(cef_component(path.relative_to(root)))
            previous = seen.get(identity)
            if previous is None:
                total_bytes += entry.st_size
                total_files += 1
                seen[identity] = (rank, entry.st_size)
            elif previous[1] != entry.st_size:
                raise RuntimeError("a CEF file changed size during the component scan")
            elif rank < previous[0]:
                seen[identity] = (rank, entry.st_size)
    except OSError as error:
        raise RuntimeError("could not inventory every CEF regular file") from error
    for rank, size in seen.values():
        bucket = buckets[CEF_COMPONENTS[rank]]
        bucket["bytes"] += size
        bucket["files"] += 1
    if buckets["libcef"]["files"] != 1:
        raise RuntimeError("the component scan did not find the expected root libcef")
    if (
        sum(bucket["bytes"] for bucket in buckets.values()) != total_bytes
        or sum(bucket["files"] for bucket in buckets.values()) != total_files
    ):
        raise RuntimeError("CEF component totals do not match the complete directory totals")
    return {"bytes": total_bytes, "files": total_files, "components": buckets}


def starttime(text):
    end = text.rindex(")")
    return int(text[end + 2 :].split()[19])


def pss_kib(text):
    values = re.findall(r"^Pss:\s+(\d+) kB$", text, re.MULTILINE)
    if len(values) != 1:
        raise ValueError("expected exactly one Linux smaps_rollup Pss field")
    return int(values[0])


def proc_identity(pid):
    return pid, starttime(Path(f"/proc/{pid}/stat").read_text())


def members(group):
    pids = set()
    for directory, _, _ in os.walk(group, onerror=fail_walk):
        path = Path(directory) / "cgroup.procs"
        pids.update(int(pid) for pid in path.read_text().split())
    return pids


def process_role(pid, browser):
    cmd = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
    disabled = {b"--no-sandbox", b"--disable-seccomp-filter-sandbox"}
    if disabled & {arg.partition(b"=")[0] for arg in cmd}:
        raise RuntimeError("a process in the measured cgroup requests unsandboxed execution")
    if pid == browser:
        return "browser"
    role = next((arg[7:] for arg in cmd if arg.startswith(b"--type=")), b"helper")
    if role == b"renderer":
        status = Path(f"/proc/{pid}/status").read_text()
        if not re.search(r"^Seccomp:\s+2$", status, re.MULTILINE):
            raise RuntimeError("renderer lacks the required Linux seccomp filter")
    return role.decode("ascii") if re.fullmatch(rb"[a-z-]+", role) else "helper"


def stable_sample(group, browser):
    """Require the same PID/start-time set around every complete PSS read."""
    deadline = time.monotonic() + 4
    while time.monotonic() < deadline:
        if browser.poll() is not None:
            raise RuntimeError("browser exited before a complete sample")
        try:
            before = sorted(proc_identity(pid) for pid in members(group))
            if browser.pid in {pid for pid, _ in before}:
                rows = [
                    {
                        "pid": pid,
                        "start_ticks": start,
                        "role": process_role(pid, browser.pid),
                        "pss_kib": pss_kib(Path(f"/proc/{pid}/smaps_rollup").read_text()),
                    }
                    for pid, start in before
                ]
                after = sorted(proc_identity(pid) for pid in members(group))
                if before == after and any(row["role"] == "renderer" for row in rows):
                    return {
                        "total_pss_kib": sum(row["pss_kib"] for row in rows),
                        "processes": rows,
                    }
        except (FileNotFoundError, ProcessLookupError):
            pass  # A process changed; discard this whole partial sample.
        except PermissionError as error:
            raise RuntimeError("cannot read complete sandboxed PSS; no RSS fallback") from error
        time.sleep(0.1)
    raise RuntimeError("could not read a stable, complete browser cgroup")


def until(condition, seconds, failure):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = condition()
        if result:
            return result
        time.sleep(0.1)
    raise RuntimeError(failure)


def stop(proc):
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=3)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=3)


@contextmanager
def own_group(parent):
    if not parent.is_dir() or not (parent / "cgroup.procs").is_file():
        raise RuntimeError("supply a writable delegated cgroup-v2 parent")
    group = parent / f"symul-resource-{secrets.token_hex(8)}"
    group.mkdir()
    killer = group / "cgroup.kill"
    try:
        if not os.access(killer, os.W_OK):
            raise RuntimeError("delegate cgroup.kill as well as cgroup.procs for safe cleanup")
        if members(group):
            raise RuntimeError("new benchmark cgroup unexpectedly is not empty")
        yield group
    finally:
        if members(group):
            # This cgroup was created exclusively for this invocation.
            killer.write_text("1")
            until(lambda: not members(group), 5, "browser cgroup did not empty")
        group.rmdir()


@contextmanager
def fixture():
    counts = Counter()

    class Fixture(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.0"

        def do_GET(self):
            body = PAGES.get(self.path)
            if self.path == REDIRECT:
                counts[self.path] += 1
                self.send_response(302)
                self.send_header("Location", "/symul-second")
                self.end_headers()
            elif body is None:
                self.send_error(404)
            else:
                counts[self.path] += 1
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Cache-Control", "no-store")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        def log_message(self, *_args):
            pass

    with HTTPServer(("127.0.0.1", 0), Fixture) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", counts
        finally:
            server.shutdown()
            thread.join()


def run_x(*args, check=True):
    return subprocess.run(
        ("xdotool", *args), check=check, capture_output=True, text=True, timeout=5
    ).stdout.strip()


def wait_title(browser, window, title):
    def has_title():
        if browser.poll() is not None:
            raise RuntimeError("Symul exited before the fixture was ready")
        return title in run_x("getwindowname", window, check=False)

    until(has_title, 15, f"Symul did not show fixture title: {title}")


def navigate(url):
    run_x("key", "--clearmodifiers", "ctrl+l", "ctrl+a")
    run_x("type", "--clearmodifiers", url)
    run_x("key", "--clearmodifiers", "Return")


def private_env(root):
    paths = {
        "HOME": root / "home",
        "TMPDIR": root / "tmp",
        "XDG_CONFIG_HOME": root / "config",
        "XDG_CACHE_HOME": root / "cache",
        "XDG_DATA_HOME": root / "data",
        "XDG_STATE_HOME": root / "state",
        "XDG_RUNTIME_DIR": root / "runtime",
    }
    for path in paths.values():
        path.mkdir(mode=0o700)
    return {"PATH": os.environ["PATH"], "LANG": "C.UTF-8"} | {
        key: str(path) for key, path in paths.items()
    }


def trial(args, tabs, root):
    env = private_env(root)
    env |= {key: os.environ[key] for key in ("DISPLAY", "XAUTHORITY")}
    env |= {
        "SYMUL_CEF_RESOURCES": str(args.runtime),
        "LD_LIBRARY_PATH": str(args.runtime),
        "LD_PRELOAD": str(args.runtime / "libcef.so"),
    }
    with fixture() as (origin, hits), own_group(args.cgroup_parent) as group:
        # The trampoline enters the dedicated cgroup before Symul can fork.
        with (root / "browser.log").open("wb") as output:
            browser = subprocess.Popen(
                [
                    sys.executable, "-c", JOIN_AND_EXEC, str(group / "cgroup.procs"),
                    str(args.binary), f"--start-url={origin}/symul-smoke",
                ],
                env=env, stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        try:
            def ready_window():
                if browser.poll() is not None:
                    raise RuntimeError("Symul exited; check the exact CEF build and sandbox")
                matches = run_x(
                    "search", "--onlyvisible", "--name", "Symul.*Local Fixture Ready", check=False
                )
                return matches.splitlines()[0] if matches else None

            window = until(ready_window, 30, "no visible Symul localhost fixture")
            run_x("windowactivate", "--sync", window)
            if not hits["/symul-smoke"]:
                raise RuntimeError("initial fixture was not served")

            navigate(origin + REDIRECT)
            wait_title(browser, window, "Local Navigation Ready")
            if not hits[REDIRECT] or not hits["/symul-second"]:
                raise RuntimeError("the local redirect or destination was not served")
            phase_start = time.monotonic()
            ready_hits = hits.copy()
            if tabs == 2:
                run_x("key", "--clearmodifiers", "ctrl+t")
                wait_title(browser, window, "Symul | Start")
                navigate(origin + "/symul-third")
                wait_title(browser, window, "Second Live Tab Ready")
                if not hits["/symul-third"]:
                    raise RuntimeError("the second tab fixture was not served")
                ready_hits = hits.copy()
                run_x("key", "--clearmodifiers", "ctrl+Tab")
                wait_title(browser, window, "Local Navigation Ready")
            elif hits["/symul-third"]:
                raise RuntimeError("more than one fixture tab was served")

            remaining = phase_start + WARM_SECONDS - time.monotonic()
            if remaining < SETTLE_SECONDS:
                raise RuntimeError("fixture took too long; unequal settling would bias this trial")
            time.sleep(remaining)
            if hits != ready_hits:
                raise RuntimeError("settling or switching tabs unexpectedly reloaded a fixture")
            samples = []
            for index in range(SAMPLE_COUNT):
                if index:
                    time.sleep(SAMPLE_INTERVAL)
                sample = stable_sample(group, browser)
                sample["seconds_since_phase_start"] = round(time.monotonic() - phase_start, 3)
                samples.append(sample)
            if hits != ready_hits:
                raise RuntimeError("fixture requests changed during the idle sample")
            profiles = list(Path(env["TMPDIR"]).glob("symul-profile-*"))
            if len(profiles) != 1 or not profiles[0].is_dir() or profiles[0].is_symlink():
                raise RuntimeError("expected one isolated Symul profile directory")
            profile = regular_bytes(profiles[0])
            run_x("windowactivate", "--sync", window, "key", "alt+F4")
            if browser.wait(timeout=20):
                raise RuntimeError("Symul did not shut down successfully")
            until(lambda: not members(group), 10, "Symul left browser processes running")
            return {"tabs": tabs, "profile": profile, "samples": samples}
        finally:
            stop(browser)


def method_summary(records, tabs):
    trials = [trial for trial in records if trial["tabs"] == tabs]
    if not trials:
        raise ValueError("cannot summarize an empty tab condition")
    pss = [median(sample["total_pss_kib"] for sample in row["samples"]) for row in trials]
    sizes = [row["profile"]["bytes"] for row in trials]
    return {
        "trials": len(trials),
        "median_steady_pss_kib": median(pss),
        "range_of_trial_medians_pss_kib": [min(pss), max(pss)],
        "median_profile_logical_bytes": median(sizes),
        "range_of_profile_logical_bytes": [min(sizes), max(sizes)],
    }


def check_loopback_only():
    if {name for _, name in socket.if_nameindex()} != {"lo"}:
        raise RuntimeError("strict baseline needs a network namespace with loopback only")


def delegated_parent(path):
    if platform.system() != "Linux" or os.geteuid() == 0:
        raise RuntimeError("live measurement needs an unprivileged Linux process")
    if path is None:
        raise RuntimeError("supply a writable delegated cgroup-v2 parent")
    path = path.resolve(strict=True)
    if path == CGROOT or not within(path, CGROOT):
        raise RuntimeError("supply an unprivileged delegated cgroup below /sys/fs/cgroup")
    if not (CGROOT / "cgroup.controllers").is_file():
        raise RuntimeError("cgroup v2 is required; no RSS or session-only fallback")
    return path


def probe_cgroup(parent):
    """Check containment and readable PSS for a synthetic child, not CEF."""
    parent = delegated_parent(parent)
    with own_group(parent) as group:
        child = subprocess.Popen(
            [
                sys.executable, "-c", JOIN_AND_EXEC, str(group / "cgroup.procs"),
                sys.executable, "-c", "import time; time.sleep(30)",
            ],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        try:
            until(
                lambda: child.pid in members(group), 3,
                "could not migrate a same-user synthetic child into the delegated group",
            )
            proc = Path(f"/proc/{child.pid}/smaps_rollup")
            pss_kib(proc.read_text())
        finally:
            stop(child)
        until(lambda: not members(group), 3, "synthetic child did not leave the group")
    print(json.dumps({
        "delegated_cgroup_v2": True,
        "synthetic_child_pss_readable": True,
        "cef_pss": "UNVERIFIED",
    }))


def logical_build_bytes(binary, runtime, app_digest, cef_digest, *, components=False):
    return {
        "app_binary_bytes": binary.stat().st_size,
        "app_binary_sha256": app_digest,
        "cef_runtime": cef_runtime_bytes(runtime) if components else regular_bytes(runtime),
        "libcef_sha256": cef_digest,
    }


def worker(args, root):
    # xvfb-run must provide a private, authenticated X server inside this scratch root.
    auth = Path(os.environ["XAUTHORITY"])
    private_tmp = root / "tmp"
    if (
        not root.name.startswith("symul-resource-")
        or root.stat().st_uid != os.getuid()
        or stat.S_IMODE(root.stat().st_mode) != 0o700
        or not within(auth, private_tmp)
        or not auth.is_file()
        or not re.fullmatch(r":\d+", os.environ["DISPLAY"])
    ):
        raise RuntimeError("benchmark needs its own authenticated local Xvfb display")
    app_digest = digest(args.binary)
    cef_digest = digest(args.runtime / "libcef.so")
    with (root / "wm.log").open("wb") as output:
        wm = subprocess.Popen(["openbox", "--sm-disable"], stdout=output, stderr=subprocess.STDOUT)
    try:
        records = []
        for number in range(args.trials):
            order = (1, 2) if number % 2 == 0 else (2, 1)
            for tabs in order:
                with tempfile.TemporaryDirectory(prefix="case-", dir=root) as case:
                    records.append(trial(args, tabs, Path(case)))
    finally:
        stop(wm)

    if app_digest != digest(args.binary) or cef_digest != digest(args.runtime / "libcef.so"):
        raise RuntimeError("app binary or CEF library changed during measurement")
    one = method_summary(records, 1)
    two = method_summary(records, 2)
    print(json.dumps({
        "context": {
            "revision_declared": args.revision,
            "python": platform.python_version(),
            "linux": platform.release(),
            "architecture": platform.machine(),
            "build_kind_declared": args.build_kind,
            "cef_id_declared": args.cef_id,
            "display": "Xvfb Openbox 1024x768x24",
            "scope": "sandboxed Linux CEF loopback fixtures; no installer or peak-memory claim",
            "warm_seconds": WARM_SECONDS,
            "sample_count": SAMPLE_COUNT,
            "sample_interval_seconds": SAMPLE_INTERVAL,
        },
        "logical_build_bytes": logical_build_bytes(
            args.binary, args.runtime, app_digest, cef_digest,
        ),
        "one_tab": one,
        "two_tabs": two,
        "difference_of_condition_median_pss_kib": (
            two["median_steady_pss_kib"] - one["median_steady_pss_kib"]
        ),
        "raw_trials": records,
    }, indent=2))


def run(args):
    args.binary = args.binary.resolve(strict=True)
    args.runtime = args.runtime.resolve(strict=True)
    if not args.binary.is_file() or not os.access(args.binary, os.X_OK):
        raise RuntimeError("binary must be the trusted executable from the named locked build")
    library = args.runtime / "libcef.so"
    if (
        not library.is_file() or library.is_symlink()
        or not (args.runtime / "resources.pak").is_file()
        or not (args.runtime / "locales").is_dir()
        or within(args.binary, args.runtime)
    ):
        raise RuntimeError("supply the exact extracted CEF runtime directory, separate from the app")
    if not re.fullmatch(r"[0-9a-f]{40}", args.revision) or not 1 <= args.trials <= 10:
        raise ValueError("revision must be a full Git SHA and trials must be 1 through 10")
    if args.bytes_only:
        if args._worker:
            raise ValueError("bytes-only must not use the native worker")
        print(json.dumps({
            "kind": "logical-build-bytes-only",
            "revision_declared": args.revision,
            "build_kind_declared": args.build_kind,
            "cef_id_declared": args.cef_id,
            "logical_build_bytes": logical_build_bytes(
                args.binary, args.runtime, digest(args.binary), digest(library),
                components=True,
            ),
            "live_profile_bytes": None,
            "proportional_memory": None,
        }, indent=2))
        return
    args.cgroup_parent = delegated_parent(args.cgroup_parent)
    if args.require_loopback_only:
        check_loopback_only()
    if args._worker:
        worker(args, Path(args._worker))
        return
    with tempfile.TemporaryDirectory(prefix="symul-resource-") as folder:
        root = Path(folder)
        env = private_env(root)
        subprocess.run(
            [
                "xvfb-run", "-a", "-s", "-screen 0 1024x768x24 -nolisten tcp",
                sys.executable, str(Path(__file__).resolve()), str(args.binary),
                str(args.runtime), "--cgroup-parent", str(args.cgroup_parent),
                "--revision", args.revision, "--build-kind", args.build_kind,
                "--cef-id", args.cef_id, "--trials", str(args.trials), "--_worker", str(root),
                *(["--require-loopback-only"] if args.require_loopback_only else []),
            ],
            check=True, env=env,
        )


class BaselineTests(unittest.TestCase):
    def test_parse_precise_pss_not_pss_dirty_or_rss(self):
        self.assertEqual(pss_kib("Rss: 102 kB\nPss: 51 kB\nPss_Dirty: 7 kB\n"), 51)
        for raw in ("Rss: 102 kB\n", "Pss: 2 kB\nPss: 3 kB\n"):
            with self.assertRaises(ValueError):
                pss_kib(raw)

    def test_proc_starttime_handles_comm_with_parens(self):
        line = "2 (worker ) name) R " + "0 " * 18 + "372 0 0"
        self.assertEqual(starttime(line), 372)

    def test_unique_file_bytes_exclude_symlinks_and_duplicate_hardlinks(self):
        original = SimpleNamespace(st_mode=stat.S_IFREG, st_dev=1, st_ino=1, st_size=4)
        empty = SimpleNamespace(st_mode=stat.S_IFREG, st_dev=1, st_ino=2, st_size=0)
        link = SimpleNamespace(st_mode=stat.S_IFLNK, st_dev=1, st_ino=3, st_size=10)
        listing = [("/test", [], ["original", "empty", "hard", "link"])]
        with patch("os.walk", return_value=listing), patch.object(
            Path, "lstat", side_effect=[original, empty, original, link]
        ):
            self.assertEqual(regular_bytes(Path("/test")), {"bytes": 4, "files": 2})

    def test_cef_bucket_counts_are_exact_private_and_independent_of_walk_order(self):
        root = Path("/test")
        contents = [
            ("dev/private-build-copy.o", 1, 320),
            ("libcef.so", 1, 320),  # Same inode, canonical libcef bucket wins.
            ("chrome_crashpad_handler", 2, 11),
            ("libGLESv2.so", 3, 12),
            ("locales/xx.pak", 4, 13),
            ("icudtl.dat", 5, 14),
            ("LICENSE.txt", 6, 15),
            ("include/a.h", 7, 16),
            ("private-unknown-name", 8, 17),
        ]
        entries = [
            (root / name, SimpleNamespace(st_dev=1, st_ino=ino, st_size=size))
            for name, ino, size in contents
        ]
        module = sys.modules[__name__]
        for order in (entries, list(reversed(entries))):
            with patch.object(module, "regular_files", return_value=order):
                full = regular_bytes(root)
                view = cef_runtime_bytes(root)
            self.assertEqual(full, {"bytes": 418, "files": 8})
            self.assertEqual((view["bytes"], view["files"]), (full["bytes"], full["files"]))
            self.assertEqual(tuple(view["components"]), CEF_COMPONENTS)
            for bucket, expected in zip(CEF_COMPONENTS, (320, 11, 12, 13, 14, 15, 16, 17)):
                self.assertEqual(view["components"][bucket], {"bytes": expected, "files": 1})
            self.assertNotIn("private-", json.dumps(view))

    def test_changed_hardlink_size_does_not_publish_a_breakdown(self):
        module = sys.modules[__name__]
        rows = [
            (Path("/test/libcef.so"), SimpleNamespace(st_dev=1, st_ino=1, st_size=20)),
            (Path("/test/alias.o"), SimpleNamespace(st_dev=1, st_ino=1, st_size=21)),
        ]
        with patch.object(module, "regular_files", return_value=rows):
            with self.assertRaisesRegex(RuntimeError, "changed size"):
                cef_runtime_bytes(Path("/test"))

    def test_missing_core_lib_refuses_an_incomplete_breakdown(self):
        module = sys.modules[__name__]
        rows = [(Path("/test/resources.pak"), SimpleNamespace(st_dev=1, st_ino=1, st_size=6))]
        with patch.object(module, "regular_files", return_value=rows):
            with self.assertRaisesRegex(RuntimeError, "expected root libcef"):
                cef_runtime_bytes(Path("/test"))

    def test_condition_uses_trial_medians_not_raw_sample_spikes(self):
        def row(pss, size, tabs=1):
            return {
                "tabs": tabs, "profile": {"bytes": size},
                "samples": [{"total_pss_kib": value} for value in pss],
            }
        results = method_summary([
            row([12, 10, 1000], 100), row([20, 10, 30], 140), row([50], 500, tabs=2),
        ], 1)
        self.assertEqual(results["median_steady_pss_kib"], 16)
        self.assertEqual(results["range_of_trial_medians_pss_kib"], [12, 20])
        self.assertEqual(results["median_profile_logical_bytes"], 120)

    def test_only_complete_stable_group_members_are_summed(self):
        module = sys.modules[__name__]
        browser = SimpleNamespace(pid=10, poll=lambda: None)
        with (
            patch.object(module, "members", return_value={10, 20, 30}),
            patch.object(module, "proc_identity", side_effect=lambda pid: (pid, pid + 100)),
            patch.object(module, "process_role", side_effect=["browser", "renderer", "gpu-process"]),
            patch.object(Path, "read_text", side_effect=["Pss: 16 kB", "Pss: 8 kB", "Pss: 4 kB"]),
        ):
            sample = stable_sample(Path("/test"), browser)
        self.assertEqual(sample["total_pss_kib"], 28)
        self.assertEqual(len(sample["processes"]), 3)

    def test_renderer_needs_filter_and_benchmark_refuses_disabled_sandbox_flags(self):
        cmd = b"symul\0--type=renderer\0"
        with patch.object(Path, "read_bytes", return_value=cmd), patch.object(
            Path, "read_text", return_value="Seccomp:\t2\n"
        ):
            self.assertEqual(process_role(20, 10), "renderer")
        with patch.object(Path, "read_bytes", return_value=cmd), patch.object(
            Path, "read_text", return_value="Seccomp:\t0\n"
        ):
            with self.assertRaisesRegex(RuntimeError, "seccomp"):
                process_role(20, 10)
        with patch.object(Path, "read_bytes", return_value=cmd + b"--no-sandbox\0"):
            with self.assertRaisesRegex(RuntimeError, "unsandboxed"):
                process_role(20, 10)

    def test_cgroup_or_pss_permission_failure_is_not_downgraded(self):
        module = sys.modules[__name__]
        browser = SimpleNamespace(pid=10, poll=lambda: None)
        with patch.object(module, "members", side_effect=PermissionError("denied")):
            with self.assertRaisesRegex(RuntimeError, "no RSS fallback"):
                stable_sample(Path("/test"), browser)

    def test_strict_loopback_preflight_refuses_other_interfaces(self):
        with patch.object(socket, "if_nameindex", return_value=[(1, "lo")]):
            check_loopback_only()
        with patch.object(socket, "if_nameindex", return_value=[(1, "lo"), (2, "eth0")]):
            with self.assertRaisesRegex(RuntimeError, "loopback only"):
                check_loopback_only()

    def test_static_bytes_mode_never_uses_a_cgroup_or_launches_a_process(self):
        module = sys.modules[__name__]
        args = SimpleNamespace(
            binary=Path("/test/symul"), runtime=Path("/test/cef"),
            revision="a" * 40, build_kind="debug", cef_id="locked fixture",
            trials=5, bytes_only=True, _worker=None,
        )
        expected = {"app_binary_bytes": 4, "cef_runtime": {"bytes": 10, "files": 2}}
        with (
            patch.object(Path, "resolve", lambda self, strict=False: self),
            patch.object(Path, "is_file", return_value=True),
            patch.object(Path, "is_symlink", return_value=False),
            patch.object(Path, "is_dir", return_value=True),
            patch.object(os, "access", return_value=True),
            patch.object(module, "digest", return_value="digest-fixture"),
            patch.object(module, "logical_build_bytes", return_value=expected) as account,
            patch.object(module, "delegated_parent", side_effect=AssertionError("no cgroup")),
            patch.object(subprocess, "run", side_effect=AssertionError("no child")),
            patch("builtins.print") as output,
        ):
            run(args)
        account.assert_called_once_with(
            args.binary, args.runtime, "digest-fixture", "digest-fixture", components=True,
        )
        result = json.loads(output.call_args.args[0])
        self.assertEqual(result["logical_build_bytes"], expected)
        self.assertIsNone(result["proportional_memory"])
        self.assertIsNone(result["live_profile_bytes"])

    def test_fixture_bodies_are_local_static_html(self):
        self.assertEqual(set(PAGES), {"/symul-smoke", "/symul-second", "/symul-third"})
        for body in PAGES.values():
            self.assertTrue(body.startswith(b"<!doctype html><title>"))
            self.assertNotIn(b"http", body)
            self.assertNotIn(b"<script", body)


def main():
    if sys.argv[1:] == ["--self-test"]:
        unittest.main(argv=[sys.argv[0]])
        return
    if len(sys.argv) == 3 and sys.argv[1] == "--probe-cgroup":
        try:
            probe_cgroup(Path(sys.argv[2]))
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
            raise SystemExit(f"cgroup probe invalid: {exc}") from exc
        return
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="Run --self-test or --probe-cgroup DELEGATED_PATH for isolated preflight.",
    )
    parser.add_argument("binary", type=Path)
    parser.add_argument("runtime", type=Path)
    parser.add_argument("--cgroup-parent", type=Path)
    parser.add_argument("--bytes-only", action="store_true", help="no process launch or memory claim")
    parser.add_argument(
        "--require-loopback-only", action="store_true",
        help="fail if any non-loopback interface is visible",
    )
    parser.add_argument("--revision", required=True)
    parser.add_argument("--build-kind", required=True, choices=["debug", "release"])
    parser.add_argument("--cef-id", required=True)
    parser.add_argument("--trials", type=int, default=5, help="fresh runs per condition")
    parser.add_argument("--_worker", help=argparse.SUPPRESS)
    args = parser.parse_args()
    try:
        run(args)
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError) as exc:
        parser.exit(1, f"baseline invalid: {exc}\n")


if __name__ == "__main__":
    main()
