#!/usr/bin/env python3
"""One rootless cgroup-v2 capability canary, not a browser benchmark."""

import json
import mmap
import os
from pathlib import Path, PurePosixPath
import secrets
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch


CGROOT = Path("/sys/fs/cgroup")
SYSTEMCTL = "/usr/bin/systemctl"
SYSTEMD_RUN = "/usr/bin/systemd-run"
PYTHON = "/usr/bin/python3"
MIB = 1024 * 1024
CANARY_BYTES = 24 * MIB


class Unavailable(Exception):
    """A short public failure code, never a machine-specific diagnostic."""


def hosted_ci():
    return (
        sys.platform == "linux"
        and os.geteuid() != 0
        and os.environ.get("GITHUB_ACTIONS") == "true"
        and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
        and os.environ.get("RUNNER_OS") == "Linux"
    )


def command(*args):
    try:
        return subprocess.run(
            args,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            timeout=7,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        raise Unavailable("user_service_command_unavailable") from error


def keyed(text, separator):
    result = {}
    for line in text.splitlines():
        key, delimiter, value = line.partition(separator)
        if delimiter and key and key not in result:
            result[key] = value
    return result


def show(unit, *properties):
    result = command(SYSTEMCTL, "--user", "show", unit,
                     *(f"--property={key}" for key in properties))
    return result.returncode, keyed(result.stdout, "=")


def cgroup2_at_root(text):
    for line in text.splitlines():
        before, _, after = line.partition(" - ")
        fields = before.split()
        if len(fields) > 4 and fields[3:5] == ["/", str(CGROOT)]:
            return after.split()[:1] == ["cgroup2"]
    return False


def safe_group(raw, unit):
    """Resolve only an absolute unified path with this one generated unit name."""
    if not raw.startswith("/") or raw.startswith("//"):
        raise Unavailable("service_group_not_owned")
    relative = PurePosixPath(raw)
    if relative.name != unit or ".." in relative.parts or raw != relative.as_posix():
        raise Unavailable("service_group_not_owned")
    return CGROOT.joinpath(*relative.parts[1:])


def unified_path(text):
    groups = [line[3:] for line in text.splitlines() if line.startswith("0::/")]
    if len(groups) != 1:
        raise Unavailable("unified_membership_unavailable")
    return groups[0]


def identity(pid, euid):
    proc = Path("/proc") / str(pid)
    status = keyed((proc / "status").read_text(), ":")
    if status.get("Uid", "").split() != [str(euid)] * 4:
        raise Unavailable("service_owner_unverified")
    _, _, stat = (proc / "stat").read_text().rpartition(") ")
    return int(stat.split()[19])


def members(group):
    return {int(pid) for pid in (group / "cgroup.procs").read_text().split()}


def stat_count(group, key, filename):
    return int(keyed((group / filename).read_text(), " ")[key])


def verify_leaf(group, expected, pid):
    if group.resolve(strict=True) != group or members(group) != {pid}:
        raise Unavailable("exclusive_membership_unverified")
    if (group / "cgroup.type").read_text().strip() != "domain":
        raise Unavailable("exclusive_membership_unverified")
    if stat_count(group, "nr_descendants", "cgroup.stat") != 0:
        raise Unavailable("exclusive_membership_unverified")
    owned = unified_path((Path("/proc") / str(pid) / "cgroup").read_text())
    if owned != expected:
        raise Unavailable("exclusive_membership_unverified")


def sample(group, expected, pid, start_time):
    verify_leaf(group, expected, pid)
    if identity(pid, os.geteuid()) != start_time:
        raise Unavailable("service_identity_changed")
    current = int((group / "memory.current").read_text())
    anon = stat_count(group, "anon", "memory.stat")
    verify_leaf(group, expected, pid)
    if identity(pid, os.geteuid()) != start_time or current < 0 or anon < 0:
        raise Unavailable("service_identity_changed")
    return current, anon


def charge_observed(base, after):
    current, anon = (after[i] - base[i] for i in range(2))
    return 18 * MIB <= anon <= 32 * MIB and 18 * MIB <= current <= 40 * MIB


def wait_for(path, timeout):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if path.is_file():
            return
        time.sleep(0.05)
    raise Unavailable("canary_handshake_timeout")


def mark(path, value):
    temporary = path.with_suffix(".tmp")
    temporary.write_text(value, encoding="ascii")
    temporary.replace(path)


def canary(directory, token):
    if not hosted_ci() or os.environ.get("SYMUL_CANARY_TICKET") != token:
        return 3
    if directory.stat().st_uid != os.geteuid() or directory.stat().st_mode & 0o077:
        return 3
    seen = f"{token} {os.getpid()}"
    mark(directory / "ready", seen)
    wait_for(directory / "allocate", 10)
    with mmap.mmap(-1, CANARY_BYTES, flags=mmap.MAP_PRIVATE | mmap.MAP_ANONYMOUS,
                   prot=mmap.PROT_READ | mmap.PROT_WRITE) as region:
        for offset in range(0, CANARY_BYTES, mmap.PAGESIZE):
            region[offset] = 1
        mark(directory / "touched", seen)
        time.sleep(20)
    return 0


def stop_own(unit, group):
    # This name was newly generated and proved unused before our start request.
    try:
        command(SYSTEMCTL, "--user", "stop", unit)
        _, state = show(unit, "LoadState", "ActiveState")
    except Unavailable as error:
        raise Unavailable("scoped_cleanup_unverified") from error
    if state.get("LoadState") != "not-found" and state.get("ActiveState") not in {
        "inactive", "failed"
    }:
        raise Unavailable("scoped_cleanup_unverified")
    if group is not None:
        try:
            if members(group):
                raise Unavailable("scoped_cleanup_unverified")
        except FileNotFoundError:
            pass


def run_canary(directory):
    token = secrets.token_hex(16)
    unit = f"symul-memory-probe-{token}.service"
    _, vacant = show(unit, "LoadState")
    if vacant.get("LoadState") != "not-found":
        raise Unavailable("user_manager_or_unit_unavailable")

    group = None
    try:
        launched = command(
            SYSTEMD_RUN, "--user", "--quiet", "--collect", f"--unit={unit}",
            "--property=Type=exec", "--property=MemoryAccounting=yes",
            "--property=KillMode=control-group", "--property=Restart=no",
            "--property=RuntimeMaxSec=25s", "--property=TimeoutStopSec=3s",
            "--property=StandardOutput=null", "--property=StandardError=null",
            "--setenv=GITHUB_ACTIONS=true", "--setenv=RUNNER_ENVIRONMENT=github-hosted",
            "--setenv=RUNNER_OS=Linux", f"--setenv=SYMUL_CANARY_TICKET={token}",
            PYTHON, str(Path(__file__).resolve()), "--internal-canary", str(directory), token,
        )
        if launched.returncode:
            raise Unavailable("user_service_start_denied")
        wait_for(directory / "ready", 5)
        code, info = show(unit, "Id", "MainPID", "ControlGroup", "Transient",
                          "MemoryAccounting", "ActiveState")
        if (code or info.get("Id") != unit or info.get("ActiveState") != "active"
                or info.get("Transient") != "yes" or info.get("MemoryAccounting") != "yes"):
            raise Unavailable("memory_accounting_not_confirmed")
        pid = int(info.get("MainPID", "0"))
        expected = info.get("ControlGroup", "")
        observer = unified_path(Path("/proc/self/cgroup").read_text())
        if pid <= 0 or pid == os.getpid() or observer == expected or observer.startswith(expected + "/"):
            raise Unavailable("exclusive_membership_unverified")
        seen = f"{token} {pid}"
        if (directory / "ready").read_text() != seen:
            raise Unavailable("service_identity_changed")
        group = safe_group(expected, unit)
        verify_leaf(group, expected, pid)
        start_time = identity(pid, os.geteuid())
        before = sample(group, expected, pid, start_time)
        mark(directory / "allocate", "1")
        wait_for(directory / "touched", 5)
        if (directory / "touched").read_text() != seen:
            raise Unavailable("service_identity_changed")
        consecutive = 0
        for _ in range(12):
            measured = sample(group, expected, pid, start_time)
            consecutive = consecutive + 1 if charge_observed(before, measured) else 0
            if consecutive == 2:
                return
            time.sleep(0.15)
        raise Unavailable("synthetic_charge_not_confirmed")
    finally:
        stop_own(unit, group)


def probe():
    if not hosted_ci():
        raise Unavailable("requires_disposable_github_hosted_linux")
    if not cgroup2_at_root(Path("/proc/self/mountinfo").read_text()):
        raise Unavailable("cgroup_v2_mount_not_confirmed")
    if "memory" not in (CGROOT / "cgroup.controllers").read_text().split():
        raise Unavailable("memory_controller_unavailable")
    with tempfile.TemporaryDirectory(prefix="symul-mem-cap-") as scratch:
        run_canary(Path(scratch))


def report(outcome, reason=None):
    result = {
        "mode": "rootless_cgroup_v2_synthetic_capability",
        "capability": outcome,
        "browser_memory": "not_measured",
    }
    if reason:
        result["reason"] = reason
    else:
        result["checks"] = ["own_user_unit", "exclusive_leaf", "memory_current", "anon_stat",
                            "synthetic_charge", "scoped_cleanup"]
    return result


class LogicTests(unittest.TestCase):
    def test_mount_and_membership(self):
        text = "10 9 0:1 / /sys/fs/cgroup rw - cgroup2 cgroup rw\n"
        self.assertTrue(cgroup2_at_root(text))
        self.assertFalse(cgroup2_at_root(text.replace("cgroup2", "cgroup")))
        self.assertFalse(cgroup2_at_root(text.replace(" / /sys", " /delegate /sys")))
        self.assertEqual(unified_path("1:pids:/x\n0::/our-leaf\n"), "/our-leaf")
        with self.assertRaises(Unavailable):
            unified_path("1:pids:/x\n")

    def test_rejects_service_path_escape_and_other_unit(self):
        name = "symul-memory-probe-a.service"
        self.assertEqual(safe_group(f"/user.slice/{name}", name), CGROOT / "user.slice" / name)
        for invalid in (name, "/user.slice/other.service", f"/x/../{name}", f"//{name}", f"/x//{name}"):
            with self.subTest(invalid=invalid), self.assertRaises(Unavailable):
                safe_group(invalid, name)

    def test_charging_requires_both_distinct_bounded_signals(self):
        base = 8 * MIB, 6 * MIB
        for change, asserted in [((24, 24), True), ((24, 0), False), ((0, 24), False),
                                 ((17, 24), False), ((41, 24), False), ((24, 33), False)]:
            self.assertEqual(charge_observed(base, tuple(b + d * MIB for b, d in zip(base, change))),
                             asserted)

    def test_non_hosted_context_never_runs_service_commands(self):
        module = sys.modules[__name__]
        with patch.object(module, "hosted_ci", return_value=False), patch.object(
            module, "command"
        ) as call:
            with self.assertRaisesRegex(Unavailable, "requires_disposable"):
                probe()
            call.assert_not_called()

    def test_denied_start_does_not_try_a_different_manager_or_unit(self):
        module = sys.modules[__name__]
        absent = (0, {"LoadState": "not-found"})
        with patch.object(module, "show", return_value=absent), patch.object(
            module, "command", return_value=subprocess.CompletedProcess([], 1)
        ) as call:
            with self.assertRaisesRegex(Unavailable, "user_service_start_denied"):
                run_canary(Path("/synthetic"))
        start, stop = [record.args for record in call.call_args_list]
        self.assertEqual(start[:2], (SYSTEMD_RUN, "--user"))
        self.assertEqual(stop[:3], (SYSTEMCTL, "--user", "stop"))
        self.assertIn(f"--unit={stop[3]}", start)

    def test_output_never_claims_browser_measurement(self):
        for outcome, reason in [("available", None), ("unavailable", "probe_denied")]:
            result = report(outcome, reason)
            self.assertEqual(result["browser_memory"], "not_measured")
            self.assertNotIn("/", json.dumps(result))
            self.assertNotIn("bytes", json.dumps(result))


def main(args):
    if args == ["--self-test"]:
        return int(not unittest.TextTestRunner().run(
            unittest.defaultTestLoader.loadTestsFromTestCase(LogicTests)
        ).wasSuccessful())
    if len(args) == 3 and args[0] == "--internal-canary":
        try:
            return canary(Path(args[1]), args[2])
        except (Unavailable, OSError):
            return 3
    if args != ["--probe"]:
        print("usage: linux-memory-capability.py --self-test | --probe", file=sys.stderr)
        return 2
    try:
        probe()
    except Unavailable as error:
        print(json.dumps(report("unavailable", str(error)), sort_keys=True))
        return 3
    except (OSError, ValueError, KeyError, IndexError):
        print(json.dumps(report("unavailable", "cgroup_or_accounting_unreadable"), sort_keys=True))
        return 3
    print(json.dumps(report("available"), sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
