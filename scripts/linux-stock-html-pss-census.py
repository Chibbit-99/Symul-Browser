"""Opt-in isolated stock HTML control/probe PSS census; no production use."""
from collections import Counter
import ctypes
import os
from pathlib import Path
import re
import statistics
import time


class Unavailable(RuntimeError):
    pass


def verify(ok, reason):
    if not ok:
        raise Unavailable(reason)


def small_file(path, limit):
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    verify(len(data) <= limit, "oversized-proc-record")
    return data


PROC = Path("/proc")
TYPES = {"zygote", "renderer", "gpu-process", "utility", "broker",
         "ppapi", "ppapi-broker", "crashpad-handler"}
READ_ERRORS = (OSError, ValueError, IndexError, UnicodeError, Unavailable)


def stat(pid):
    data = small_file(PROC / str(pid) / "stat", 8192)
    first, end = data.find(b" ("), data.rfind(b") ")
    verify(first >= 1 and end > first and int(data[:first]) == pid, "bad-proc-stat")
    fields = data[end + 2:].split()
    # state, ppid, pgrp, session, ... starttime (kernel clock ticks).
    return (fields[0], int(fields[1]), int(fields[2]), int(fields[3]), int(fields[19]))


def census():
    out = {}
    with os.scandir(PROC) as entries:
        for item in entries:
            if item.name.isascii() and item.name.isdecimal():
                pid = int(item.name)
                try:
                    out[pid] = stat(pid)
                except (FileNotFoundError, ProcessLookupError):
                    continue
    return out


def identity(row):
    # Ignore transient R/S state, but preserve linkage, group, session and start-time.
    return row[1:]


def membership(all_pids, observer, root, older, first_start, closing=False):
    if closing:
        verify(root not in all_pids, "browser-pid-still-present")
    else:
        owner = all_pids.get(root)
        verify(owner is not None and owner[0] not in (b"Z", b"X")
               and owner[1:] == (observer, root, root, first_start), "browser-owner-changed")
    owned = {pid for pid, row in all_pids.items() if row[2] == root or row[3] == root}
    # The observer is the nearest subreaper. A double-fork cannot escape this census.
    adopted = {pid for pid, row in all_pids.items()
               if row[1] == observer and identity(row) != older.get(pid)}
    verify(adopted <= owned, "adopted-child-left-fixture-session")
    descendants = set(adopted) | owned
    while True:
        extended = descendants | {pid for pid, row in all_pids.items() if row[1] in descendants}
        if extended == descendants:
            break
        descendants = extended
    verify(owned == descendants, "descendant-left-fixture-session")
    verify(all(all_pids[pid][0] not in (b"Z", b"X")
               and all_pids[pid][2:4] == (root, root) for pid in owned), "owned-member-changed")
    if closing:
        verify(not owned, "owned-process-remained-after-normal-close")
    return {pid: identity(all_pids[pid]) for pid in owned}


class Census:
    def __init__(self, binary):
        self.binary = os.fsencode(binary)
        self.observer = os.getpid()
        self.error = None
        self.root = self.start = None
        try:
            mountinfo = small_file(PROC / "self/mountinfo", 1_000_000)
            proc = [line.split() for line in mountinfo.splitlines()
                    if line.split()[4:5] == [b"/proc"]]
            verify(len(proc) == 1 and proc[0][3] == b"/"
                   and proc[0][proc[0].index(b"-") + 1] == b"proc"
                   and all(value == b"hidepid=0" for value in
                           re.findall(rb"hidepid=[a-z0-9]+", b" ".join(proc[0]))),
                   "proc-membership-not-fully-visible")
            libc = ctypes.CDLL(None, use_errno=True)
            verify(libc.prctl(36, 1, 0, 0, 0) == 0, "subreaper-unavailable")
            self.older = {pid: identity(row) for pid, row in census().items()
                          if row[1] == self.observer}
        except READ_ERRORS as failed:
            self.note(failed)

    def note(self, failed):
        self.error = str(failed) if isinstance(failed, Unavailable) else "proc-record-unreadable"

    def begin(self, pid):
        if self.error:
            return
        try:
            self.root, self.start = pid, stat(pid)[4]
            membership(census(), self.observer, self.root, self.older, self.start)
        except READ_ERRORS as failed:
            self.note(failed)

    def kind(self, pid):
        fields = small_file(PROC / str(pid) / "cmdline", 32768).split(b"\0")
        verify(fields[-1] == b"" and fields[0] == self.binary
               and b"--no-sandbox" not in fields, "unrecognized-owned-command")
        tags = [part[7:].decode("ascii") for part in fields[1:-1] if part.startswith(b"--type=")]
        if pid == self.root:
            verify(not tags, "browser-role-mismatch")
            return "browser"
        verify(len(tags) == 1 and tags[0] in TYPES, "unknown-owned-process-role")
        return tags[0]

    def sample(self, editor):
        if self.error:
            return None
        try:
            # No input, sampling callbacks, or data loading during this bounded interval.
            time.sleep(1.0)
            all_values, exact_rows = [], None
            for repeat in range(3):
                if repeat:
                    time.sleep(0.5)
                members = membership(census(), self.observer, self.root, self.older, self.start)
                roles = {pid: self.kind(pid) for pid in sorted(members)}
                counts = Counter(roles.values())
                verify(counts["browser"] == 1 and counts["renderer"] >= (2 if editor else 1),
                       "required-browser-or-renderer-missing")
                row = (members, roles)
                verify(exact_rows is None or exact_rows == row, "membership-changed-between-samples")
                exact_rows = row
                total = 0
                for pid in sorted(members):
                    verify(identity(stat(pid)) == members[pid], "member-changed-before-smaps")
                    try:
                        raw = small_file(PROC / str(pid) / "smaps_rollup", 16384)
                    except (PermissionError, FileNotFoundError, ProcessLookupError, OSError):
                        raise Unavailable(f"smaps-unreadable-{roles[pid]}") from None
                    matched = re.findall(rb"(?m)^Pss:\s+([0-9]+) kB\s*$", raw)
                    verify(len(matched) == 1 and int(matched[0]) > 0, "invalid-owned-pss-record")
                    total += int(matched[0])
                    verify(identity(stat(pid)) == members[pid] and self.kind(pid) == roles[pid],
                           "member-changed-after-smaps")
                verify(membership(census(), self.observer, self.root, self.older, self.start)
                       == members, "membership-changed-during-sample")
                all_values.append(total)
            return int(statistics.median(all_values)), ",".join(
                f"{name}:{count}" for name, count in sorted(counts.items()))
        except READ_ERRORS as failed:
            self.note(failed)
            return None

    def finish(self, mode, role, value):
        if self.error is None:
            deadline = time.monotonic() + 2
            while True:
                try:
                    membership(census(), self.observer, self.root, self.older, self.start, True)
                    verify(value is not None, "missing-pss-sample")
                    break
                except READ_ERRORS as failed:
                    if time.monotonic() >= deadline:
                        self.note(failed)
                        break
                    time.sleep(0.1)
        if self.error:
            print(f"PALETTE_PSS {mode} {role} unavailable {self.error}", flush=True)
        else:
            print(f"PALETTE_PSS {mode} {role} measured {value[0]} {value[1]}", flush=True)
