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
BROKERS = {"renderer-broker", "gpu-process-broker", "utility-broker", "zygote-broker"}
READ_ERRORS = (OSError, ValueError, IndexError, UnicodeError, Unavailable)


def stat(pid):
    data = small_file(PROC / str(pid) / "stat", 8192)
    first, end = data.find(b" ("), data.rfind(b") ")
    verify(first >= 1 and end > first and int(data[:first]) == pid, "bad-proc-stat")
    fields = data[end + 2:].split()
    # state, ppid, pgrp, session, ... starttime (kernel clock ticks).
    return (fields[0], int(fields[1]), int(fields[2]), int(fields[3]), int(fields[19]))


def owned_comm(pid):
    data = small_file(PROC / str(pid) / "stat", 8192)
    first, end = data.find(b" ("), data.rfind(b") ")
    verify(first >= 1 and end > first and int(data[:first]) == pid, "bad-owned-comm-record")
    return data[first + 2:end]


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


def membership(all_pids, observer, root, older, first_start, *, phase, closing=False):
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
    if any(all_pids[pid][0] in (b"Z", b"X")
           or all_pids[pid][2:4] != (root, root) for pid in owned):
        # Report only categories within the already witnessed membership.
        # A row can belong to more than one category. Never admit it.
        rows = [all_pids[pid] for pid in owned]
        zombies = sum(row[0] == b"Z" for row in rows)
        dead = sum(row[0] == b"X" for row in rows)
        wrong_pgid = sum(row[2] != root for row in rows)
        wrong_sid = sum(row[3] != root for row in rows)
        raise Unavailable(f"owned-member-changed-{phase}-zombie{zombies}-dead{dead}"
                          f"-pgid{wrong_pgid}-sid{wrong_sid}")
    if closing:
        verify(not owned, "owned-process-remained-after-normal-close")
    return {pid: identity(all_pids[pid]) for pid in owned}


def closure_candidates(all_pids, observer, root, older, sampled):
    """Only terminal direct children already attested by the last complete sample."""
    verify(root not in all_pids, "browser-pid-still-present")
    owned = {pid for pid, row in all_pids.items() if row[2] == root or row[3] == root}
    adopted = {pid for pid, row in all_pids.items()
               if row[1] == observer and identity(row) != older.get(pid)}
    verify(adopted <= owned, "adopted-child-left-fixture-session")
    verify(not any(row[1] in owned and pid not in owned for pid, row in all_pids.items()),
           "descendant-left-fixture-session")
    terminal = {}
    for pid in owned:
        row = all_pids[pid]
        prior = sampled.get(pid)
        # PPID is the only expected transition: same PID generation and exact
        # group/session, now a waitable child of this observer. Unknown exits
        # never qualify, even if they happen to be in the right group.
        verify(pid not in older and prior is not None and row[2:] == prior[1:]
               and row[2:4] == (root, root), "normal-close-new-or-changed-owned-member")
        verify(row[0] == b"Z" and row[1] == observer,
               "normal-close-member-not-terminal-adopted")
        terminal[pid] = row
    return terminal


def no_terminal_mm(pid, expected):
    path = PROC / str(pid)
    data = small_file(path / "stat", 8192)
    end = data.rfind(b") ")
    verify(end > 0, "bad-terminal-stat")
    fields = data[end + 2:].split()
    verify((fields[0], *(int(value) for value in fields[1:4]), int(fields[19])) == expected,
           "normal-close-member-identity-changed")
    verify((int(fields[20]), int(fields[21])) == (0, 0), "terminal-memory-not-zero")
    statm = small_file(path / "statm", 128).split()
    verify(len(statm) == 7 and all(int(value) == 0 for value in statm), "terminal-pages-not-zero")
    # The kernel returns ESRCH for a no-mm task. That errno is useful only
    # while we can still positively identify the same unreaped zombie here.
    try:
        small_file(path / "smaps_rollup", 16384)
    except ProcessLookupError:
        verify(stat(pid) == expected, "terminal-gone-during-no-mm-check")
    else:
        raise Unavailable("terminal-smaps-still-present")


def reap_verified_terminals(terminal, observer, root, older, sampled, first_start):
    if not terminal:
        membership(census(), observer, root, older, first_start, phase="normal-drain", closing=True)
        return 0
    verify(hasattr(os, "pidfd_open") and hasattr(os, "P_PIDFD"), "terminal-pidfd-unavailable")
    fds = {}
    flags = os.WEXITED | os.WNOHANG
    try:
        for pid, expected in sorted(terminal.items()):
            fds[pid] = os.pidfd_open(pid, 0)
            verify(stat(pid) == expected, "normal-close-member-identity-changed")
            info = os.waitid(os.P_PIDFD, fds[pid], flags | os.WNOWAIT)
            verify(info is not None and (info.si_pid, info.si_code, info.si_status)
                   == (pid, os.CLD_EXITED, 0), "terminal-not-clean-normal-exit")
            no_terminal_mm(pid, expected)
        # Re-see all of them together before the first destructive wait.
        # A new, live, foreign or previously unmeasured member must stop the lane.
        verify(closure_candidates(census(), observer, root, older, sampled) == terminal,
               "normal-close-roster-changed-before-reap")
        for pid, expected in sorted(terminal.items()):
            verify(stat(pid) == expected, "normal-close-member-identity-changed")
            info = os.waitid(os.P_PIDFD, fds[pid], flags)
            verify(info is not None and (info.si_pid, info.si_code, info.si_status)
                   == (pid, os.CLD_EXITED, 0), "verified-terminal-reap-unconfirmed")
        # Do not convert a category-level receipt into empty-session proof.
        membership(census(), observer, root, older, first_start, phase="normal-drain", closing=True)
        return len(terminal)
    finally:
        for fd in fds.values():
            os.close(fd)


def classify(raw, binary, root):
    if not raw.endswith(b"\0"):
        return "unterminated", None
    fields = raw[:-1].split(b"\0")
    cmd, args = fields[0], fields[1:]
    exact = (binary, b"/proc/self/exe")
    if cmd in exact:
        shape = "argv-fixture" if cmd == binary else "argv-proc-exe"
    elif not args and (prefix := next((x for x in exact if cmd.startswith(x + b" ")), None)):
        # Pinned Chromium Linux overwrites argv with one space-joined title.
        # Exact executable prefix and a unique complete --type= token only.
        shape = "flat-fixture" if prefix == binary else "flat-proc-exe"
        args = cmd[len(prefix) + 1:].split(b" ")
    else:
        basename = os.path.basename(cmd.split(b" ", 1)[0])
        if basename == os.path.basename(binary):
            return "fixture-basename-only", None
        if basename == b"chrome-sandbox":
            return "sandbox-basename", None
        if basename == b"chrome_crashpad_handler":
            return "crashpad-basename", None
        return "other-basename" if basename else "empty", None
    if any(arg == b"--no-sandbox" or arg.startswith(b"--no-sandbox=") for arg in args):
        return "sandbox-disabled", None
    tags = [arg[7:] for arg in args if arg.startswith(b"--type=")]
    if root:
        return (shape, "browser") if not tags else (shape, None)
    if len(tags) == 1 and re.fullmatch(rb"[a-z0-9-]{1,32}", tags[0]):
        value = tags[0].decode("ascii")
        if value in TYPES | BROKERS:
            return shape, value
    return shape, None


class Census:
    def __init__(self, binary):
        self.binary = os.fsencode(binary)
        self.observer = os.getpid()
        self.error = None
        self.root = self.start = None
        self.classes = None
        self.sampled = None
        try:
            file = binary.stat()
            self.executable = (file.st_dev, file.st_ino)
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
            membership(census(), self.observer, self.root, self.older, self.start,
                       phase="baseline")
        except READ_ERRORS as failed:
            self.note(failed)

    def kind(self, pid):
        raw = small_file(PROC / str(pid) / "cmdline", 32768)
        shape, role = classify(raw, self.binary, pid == self.root)
        if owned_comm(pid) == b"SymulPssRender":
            if pid != self.root and role in ("zygote", "renderer"):
                return f"{shape}-comm-mark", "renderer"
            return "unexpected-renderer-comm", None
        if role == "renderer":
            return "renderer-title-without-comm", None
        # Don't infer a role or drop an owned member from its inherited title.
        return shape, "zygote-title" if role == "zygote" else role

    def require_executable(self, pid, role):
        try:
            file = (PROC / str(pid) / "exe").stat()
        except OSError:
            raise Unavailable(f"executable-unreadable-{role}") from None
        verify((file.st_dev, file.st_ino) == self.executable, "fixture-executable-inode-mismatch")

    def sample(self, editor):
        if self.error:
            return None
        try:
            # No input, sampling callbacks, or data loading during this bounded interval.
            time.sleep(3.0)
            all_values, exact_rows = [], None
            for repeat in range(3):
                if repeat:
                    time.sleep(0.5)
                members = membership(census(), self.observer, self.root, self.older, self.start,
                                     phase=f"sample{repeat + 1}-pre")
                commands = {pid: self.kind(pid) for pid in sorted(members)}
                self.classes = ",".join(f"{shape}:{role or 'unknown'}:{count}"
                                        for (shape, role), count in sorted(
                                            Counter(commands.values()).items(),
                                            key=lambda row: (row[0][0], row[0][1] or "")))
                roles = {pid: role for pid, (_, role) in commands.items()}
                verify(all(roles.values()), "unrecognized-owned-command")
                counts = Counter(roles.values())
                verify(counts["browser"] == 1 and counts["renderer"] >= (2 if editor else 1),
                       "required-browser-or-renderer-missing")
                row = (members, commands)
                verify(exact_rows is None or exact_rows == row, "membership-changed-between-samples")
                exact_rows = row
                total = 0
                for pid in sorted(members):
                    verify(identity(stat(pid)) == members[pid], "member-changed-before-smaps")
                    try:
                        raw = small_file(PROC / str(pid) / "smaps_rollup", 16384)
                    except PermissionError:
                        verify(identity(stat(pid)) == members[pid] and self.kind(pid) == commands[pid],
                               "member-changed-during-smaps-denial")
                        raise Unavailable(f"smaps-permission-denied-{roles[pid]}") from None
                    except (FileNotFoundError, ProcessLookupError):
                        raise Unavailable("smaps-member-disappeared") from None
                    except OSError:
                        raise Unavailable(f"smaps-unreadable-{roles[pid]}") from None
                    matched = re.findall(rb"(?m)^Pss:\s+([0-9]+) kB\s*$", raw)
                    verify(len(matched) == 1 and int(matched[0]) > 0, "invalid-owned-pss-record")
                    total += int(matched[0])
                    self.require_executable(pid, roles[pid])
                    verify(identity(stat(pid)) == members[pid] and self.kind(pid) == commands[pid],
                           "member-changed-after-smaps")
                verify(membership(census(), self.observer, self.root, self.older, self.start,
                                  phase=f"sample{repeat + 1}-post") == members,
                       "membership-changed-during-sample")
                all_values.append(total)
            self.sampled = dict(exact_rows[0])
            return int(statistics.median(all_values)), ",".join(
                f"{name}:{count}" for name, count in sorted(counts.items()))
        except READ_ERRORS as failed:
            self.note(failed)
            return None

    def finish(self, mode, role, value):
        clean_reaps = None
        if self.error is None:
            try:
                verify(value is not None and self.sampled is not None, "missing-pss-sample")
                # The caller has already witnessed both normal native closes,
                # the isolated-editor teardown when applicable, root status 0,
                # and the final traffic ledger. This wait is not PSS sampling.
                deadline = time.monotonic() + 2
                while True:
                    try:
                        terminal = closure_candidates(
                            census(), self.observer, self.root, self.older, self.sampled)
                        break
                    except READ_ERRORS:
                        if time.monotonic() >= deadline:
                            raise
                        time.sleep(0.1)
                clean_reaps = reap_verified_terminals(
                    terminal, self.observer, self.root, self.older, self.sampled, self.start)
            except READ_ERRORS as failed:
                self.note(failed)
        if self.error:
            if self.classes:
                print(f"PALETTE_PSS_COMMANDS {mode} {role} {self.classes}", flush=True)
            print(f"PALETTE_PSS {mode} {role} unavailable {self.error}", flush=True)
        else:
            print(f"PALETTE_PSS_DRAIN {mode} {role} clean-adopted={clean_reaps} empty", flush=True)
            print(f"PALETTE_PSS {mode} {role} measured {value[0]} {value[1]}", flush=True)
