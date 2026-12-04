#!/usr/bin/env python3
"""Send normal SIGTERM only to this smoke shell's single proven CEF renderer."""

import os
from pathlib import Path
import signal
import sys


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
    tasks = list((PROC / str(pid) / "task").iterdir())
    require(len(tasks) <= MAX_TASKS, "owned smoke process has too many threads to verify")
    return {
        int(child)
        for task in tasks
        for child in (task / "children").read_bytes().split()
    }


def renderer_path(root_pid):
    checked = {root_pid}
    queue = [(root_pid, ())]
    candidates = []
    while queue:
        pid, chain = queue.pop()
        for child in sorted(children(pid)):
            require(child not in checked and len(checked) < MAX_TREE,
                    "owned smoke process tree was ambiguous or too large")
            checked.add(child)
            parent, started = identity(child)
            require(parent == pid, "owned smoke process ancestry changed")
            argv = arguments(child)
            route = (*chain, (child, started))
            if b"--type=renderer" in argv[1:]:
                candidates.append(route)
            queue.append((child, route))
    require(len(candidates) == 1,
            f"expected exactly one owned CEF renderer; found {len(candidates)}")
    return candidates[0]


def main():
    require(len(sys.argv) == 4, "usage: linux-owned-renderer.py BROWSER_PID BINARY FIXTURE_PORT")
    require(hasattr(os, "pidfd_open") and hasattr(signal, "pidfd_send_signal"),
            "this test requires Linux pidfds")
    require(sys.argv[1].isascii() and sys.argv[1].isdecimal()
            and sys.argv[3].isascii() and sys.argv[3].isdecimal(), "invalid owned fixture input")
    root_pid, port = int(sys.argv[1]), int(sys.argv[3])
    require(root_pid > 1 and 1 <= port <= 65535, "invalid owned fixture input")
    binary = Path(sys.argv[2]).resolve(strict=True).stat()
    start_url = f"--start-url=http://127.0.0.1:{port}/symul-renderer-source".encode("ascii")
    shell = os.getppid()
    root_identity = identity(root_pid)
    require(root_identity[0] == shell, "browser is not a direct child of this smoke shell")
    root_args = arguments(root_pid)
    require(root_args[1:] == [start_url], "browser was not launched for this isolated fixture")
    verify_owned(root_pid, binary, root_args)

    route = renderer_path(root_pid)
    renderer_pid, renderer_start = route[-1]
    pidfd = os.pidfd_open(renderer_pid)
    try:
        require(identity(root_pid) == root_identity and arguments(root_pid) == root_args,
                "owned fixture browser identity changed")
        require(renderer_path(root_pid) == route, "owned renderer identity changed")
        parent_pid = root_pid
        for pid, started in route:
            require(identity(pid) == (parent_pid, started),
                    "owned renderer ancestry/start time changed")
            argv = arguments(pid)
            roles = [arg for arg in argv[1:] if arg.startswith(b"--type=")]
            require(roles == [b"--type=renderer"] if pid == renderer_pid
                    else roles == [b"--type=zygote"], "unexpected owned Chromium process role")
            status = verify_owned(pid, binary, argv)
            if pid == renderer_pid:
                require(status.get(b"NoNewPrivs", b"").strip() == b"1"
                        and status.get(b"Seccomp", b"").strip() == b"2",
                        "renderer sandbox state was not verifiable")
            parent_pid = pid
        require(identity(renderer_pid)[1] == renderer_start, "renderer start time changed")
        signal.pidfd_send_signal(pidfd, signal.SIGTERM)
    finally:
        os.close(pidfd)
    print("Signaled the single verified sandboxed renderer in the owned fixture process tree.")


if __name__ == "__main__":
    signal.alarm(8)
    try:
        main()
    except (OSError, KeyError, ValueError):
        raise SystemExit("could not verify the isolated renderer; no alternate target was used") from None
