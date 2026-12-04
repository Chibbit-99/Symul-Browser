#!/usr/bin/env python3
"""Disposable observation only; cannot signal or change process state."""

from itertools import islice
import os
from pathlib import Path
import sys
import time


PROC = Path("/proc")
MAX_TREE = 64
MAX_TASKS = 256
BYPASS = {
    b"--allow-file-access-from-files",
    b"--allow-no-sandbox-job",
    b"--allow-running-insecure-content",
    b"--disable-gpu-sandbox",
    b"--disable-namespace-sandbox",
    b"--disable-sandbox",
    b"--disable-seccomp-filter-sandbox",
    b"--disable-setuid-sandbox",
    b"--disable-web-security",
    b"--ignore-certificate-errors",
    b"--no-sandbox",
    b"--no-zygote",
    b"--no-zygote-sandbox",
    b"--single-process",
}


def require(condition, reason):
    if not condition:
        raise SystemExit(reason)


def identity(pid):
    # The comm field can contain spaces and parentheses. Fields 3 onward
    # begin after the final ') '; PPid and starttime are fields 4 and 22.
    tail = (PROC / str(pid) / "stat").read_bytes().rpartition(b") ")[2].split()
    require(len(tail) >= 20 and tail[0] not in (b"Z", b"X"), "process identity is not live")
    return int(tail[1]), int(tail[19])


def arguments(pid):
    return (PROC / str(pid) / "cmdline").read_bytes().rstrip(b"\0").split(b"\0")


def verify_owned(pid, binary_stat, argv):
    status = dict(
        line.split(b":", 1)
        for line in (PROC / str(pid) / "status").read_bytes().splitlines()
        if b":" in line
    )
    uid = str(os.getuid()).encode("ascii")
    require(status[b"Uid"].split() == [uid] * 4, "could not prove the smoke process UID")
    try:
        target = (PROC / str(pid) / "exe").stat()
    except PermissionError:
        raise SystemExit("owned renderer executable is not readable; no process was signaled") from None
    require(
        (target.st_dev, target.st_ino) == (binary_stat.st_dev, binary_stat.st_ino),
        "owned process executable did not match the smoke binary",
    )
    require(
        not any(arg.split(b"=", 1)[0] in BYPASS or arg == b"--service-sandbox-type=none"
                for arg in argv[1:]),
        "owned process has a switch incompatible with this sandboxed fixture",
    )
    return status


def children(pid):
    # Chromium can start processes on a non-leader thread. Inspect only
    # the tasks of already-proven descendants, never the global process list.
    tasks = list(islice((PROC / str(pid) / "task").iterdir(), MAX_TASKS + 1))
    require(len(tasks) <= MAX_TASKS, "owned smoke process has too many threads to verify")
    owned = set()
    for task in tasks:
        with (task / "children").open("rb") as children_file:
            data = children_file.read(1025)
        require(len(data) <= 1024, "owned smoke process has too many children to verify")
        owned.update(int(child) for child in data.split())
        require(len(owned) < MAX_TREE, "owned smoke process has too many children to verify")
    return owned


def argv_shape(pid):
    # Only categorize representation; neither argv presentation is treated
    # as an instruction, an executable identity or authority to signal.
    with (PROC / str(pid) / "cmdline").open("rb") as command:
        raw = command.read(64 * 1024 + 1)
    require(len(raw) <= 64 * 1024, "owned process command line exceeds census bound")
    argv = raw.rstrip(b"\0").split(b"\0")

    def has_renderer_role(items):
        roles = [value for value in items if value.startswith(b"--type=")]
        return roles == [b"--type=renderer"]

    return has_renderer_role(argv[1:]), has_renderer_role(argv[0].split()[1:])


def census(root_pid, deadline):
    checked = {root_pid}
    queue = [root_pid]
    snapshot = {}
    while queue:
        require(time.monotonic() < deadline, "owned census exceeded its observation time bound")
        pid = queue.pop()
        for child in sorted(children(pid)):
            require(child not in checked and len(checked) < MAX_TREE,
                    "owned census was ambiguous or exceeded its process bound")
            checked.add(child)
            parent, started = identity(child)
            require(parent == pid, "owned census ancestry changed")
            snapshot[child] = parent, started, argv_shape(child)
            queue.append(child)
    return snapshot


def name(value):
    return "yes" if value else "no"


def main():
    require(len(sys.argv) == 4, "usage: linux-owned-renderer.py BROWSER_PID BINARY FIXTURE_PORT")
    require(sys.argv[1].isascii() and sys.argv[1].isdecimal()
            and sys.argv[3].isascii() and sys.argv[3].isdecimal(), "invalid owned fixture input")
    root_pid, port = int(sys.argv[1]), int(sys.argv[3])
    require(root_pid > 1 and 1 <= port <= 65535, "invalid owned fixture input")
    binary = Path(sys.argv[2]).resolve(strict=True).stat()
    start_url = f"--start-url=http://127.0.0.1:{port}/symul-renderer-source".encode("ascii")
    root_identity = identity(root_pid)
    require(root_identity[0] == os.getppid(), "browser is not a direct child of this smoke shell")
    root_args = arguments(root_pid)
    require(root_args[1:] == [start_url], "browser was not launched for this isolated fixture")
    verify_owned(root_pid, binary, root_args)

    deadline = time.monotonic() + 8
    first = census(root_pid, deadline)
    second = census(root_pid, deadline)
    stable = (first == second and identity(root_pid) == root_identity
              and arguments(root_pid) == root_args)
    exact = sum(shapes[0] for _, _, shapes in second.values())
    flattened = sum(shapes[1] for _, _, shapes in second.values())
    print(f"Owned renderer census: descendants={len(second)} nul_role={exact} "
          f"flattened_role={flattened} retained_ancestry={name(stable)}")
    candidates = [(pid, (parent, started))
                  for pid, (parent, started, shapes) in second.items() if any(shapes)]
    if stable and len(candidates) == 1:
        pid, expected_identity = candidates[0]
        require(identity(pid) == expected_identity,
                "owned renderer census identity changed before executable observation")
        try:
            target = (PROC / str(pid) / "exe").stat()
        except OSError:
            target = None
        try:
            uid = str(os.getuid()).encode("ascii")
            status = (PROC / str(pid) / "status").read_bytes().splitlines()
            uid_matches = any(line.startswith(b"Uid:") and line.split()[1:] == [uid] * 4
                              for line in status)
        except OSError:
            uid_matches = False
        require(identity(pid) == expected_identity and identity(root_pid) == root_identity,
                "owned renderer census identity changed after executable observation")
        exe_matches = (target is not None
                       and (target.st_dev, target.st_ino) == (binary.st_dev, binary.st_ino))
        print(f"Single candidate observation: exe_readable={name(target is not None)} "
              f"exe_matches={name(exe_matches)} uid_matches={name(uid_matches)}")
    raise SystemExit("Observation only: no signal was sent, native renderer proof remains pending.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, KeyError, ValueError):
        raise SystemExit("Owned renderer census was unavailable; no signal was sent.") from None
