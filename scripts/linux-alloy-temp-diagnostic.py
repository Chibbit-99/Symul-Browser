#!/usr/bin/env python3
"""Optional read-only lifetime observations for the isolated Alloy smoke case."""

import ctypes
import os
import re
import select
import stat
import struct
import sys
import time
from contextlib import ExitStack

EVENT = struct.Struct("iIII")
CREATE, MOVED_TO, MOVED_FROM, DELETE = 0x100, 0x80, 0x40, 0x200
WATCH_MASK = 0xFCE  # modify, attrib, close-write, move, create/delete, self changes
OVERFLOW, IGNORED, ISDIR = 0x4000, 0x8000, 0x40000000
STAGES = {
    "launch",
    "source-ready",
    "before-attachment",
    "headers-observed",
    "destination-cleared",
    "notice-observed",
    "source-button",
    "source-confirmed",
    "before-normal-close",
    "browser-drained",
    "end-of-case",
    "fixture-exit-ok",
    "fixture-exit-failed",
}
END = {"end-of-case", "fixture-exit-ok", "fixture-exit-failed"}
FLAGS = os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC
MAX_ENTRIES = 48
MAX_SNAPSHOT_ENTRIES = 12
MAX_EVENTS = 80
MAX_STAGE_BYTES = 2_048
DISPOSABLE_BYTES = 64
EVENT_BITS = (
    (0x2, "modify"),
    (0x4, "attrib"),
    (0x8, "close-write"),
    (MOVED_FROM, "move-out"),
    (MOVED_TO, "move-in"),
    (CREATE, "create"),
    (DELETE, "delete"),
    (0x400, "watched-dir-delete"),
    (0x800, "watched-dir-move"),
)


def owned_dir(fd):
    info = os.fstat(fd)
    return stat.S_ISDIR(info.st_mode) and info.st_uid == os.geteuid()


def safe_name(raw):
    return 0 < len(raw) <= 255 and b"/" not in raw and raw not in (b".", b"..")


def name_class(raw):
    if re.fullmatch(rb"\.org\.chromium\.Chromium\.[A-Za-z0-9]{6}", raw):
        return "chromium-temp-shaped"
    if raw.lower().endswith((b".crdownload", b".part", b".partial", b".download")):
        return "partial-shaped"
    if b"symul-alloy-default-proof" in raw.lower():
        return "fixture-name-shaped"
    return "other"


def attributes(dir_fd, name, directory_hint=False):
    try:
        info = os.stat(name, dir_fd=dir_fd, follow_symlinks=False)
    except FileNotFoundError:
        return ("gone-dir-hint" if directory_hint else "gone", "-", "-", "-")
    except OSError:
        return ("stat-unavailable", "-", "-", "-")
    if stat.S_ISREG(info.st_mode):
        kind = "regular"
    elif stat.S_ISDIR(info.st_mode):
        kind = "directory"
    elif stat.S_ISLNK(info.st_mode):
        kind = "symlink"
    elif stat.S_ISSOCK(info.st_mode):
        kind = "socket"
    else:
        kind = "other"
    size = ("zero" if info.st_size == 0 else
            "small" if info.st_size <= DISPOSABLE_BYTES else "larger")
    links = "one-link" if info.st_nlink == 1 else "other-links"
    owner = "owned" if info.st_uid == os.geteuid() else "foreign"
    return kind, size, links, owner


def main(scratch):
    if not os.path.isabs(scratch) or not re.fullmatch(
        r"symul-smoke\.[A-Za-z0-9]{6}", os.path.basename(scratch)
    ):
        raise ValueError
    if os.geteuid() == 0 or os.getuid() != os.geteuid():
        raise ValueError
    with ExitStack() as stack:
        def open_fd(name, flags, parent=None):
            fd = os.open(name, flags, dir_fd=parent)
            stack.callback(os.close, fd)
            return fd

        def directory(name, parent=None):
            fd = open_fd(name, FLAGS | os.O_DIRECTORY, parent)
            if not owned_dir(fd):
                raise ValueError
            return fd

        root = directory(scratch)
        if stat.S_IMODE(os.fstat(root).st_mode) != 0o700:
            raise ValueError
        case = directory("d", root)
        home = directory("home", case)
        zones = {
            "tmp": directory("tmp", case),
            "downloads": directory("Downloads", home),
        }
        markers = open_fd("alloy-diagnostic-stages", FLAGS | os.O_NONBLOCK, root)
        info = os.fstat(markers)
        if not (stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid()
                and info.st_nlink == 1 and not info.st_mode & 0o077):
            raise ValueError

        libc = ctypes.CDLL(None, use_errno=True)
        libc.inotify_init1.argtypes = [ctypes.c_int]
        libc.inotify_init1.restype = ctypes.c_int
        libc.inotify_add_watch.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
        libc.inotify_add_watch.restype = ctypes.c_int
        monitor = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
        if monitor < 0:
            raise OSError
        stack.callback(os.close, monitor)
        watches = {}
        for zone, fd in zones.items():
            descriptor_path = os.fsencode(f"/proc/self/fd/{fd}")
            watch = libc.inotify_add_watch(monitor, descriptor_path, WATCH_MASK)
            if watch < 0 or watch in watches:
                raise OSError
            watches[watch] = zone, fd

        start = time.monotonic()
        seen = {}
        latest = 0
        events = 0
        truncated = False
        previous = 0

        def report(message):
            ms = int((time.monotonic() - start) * 1000)
            print(f"Alloy temp observation +{ms}ms {message}", flush=True)

        def entry(zone, name, new=False):
            nonlocal latest, truncated
            key = (zone, name)
            if new or key not in seen:
                if latest >= MAX_ENTRIES:
                    truncated = True
                    return 0
                latest += 1
                seen[key] = latest
            return seen[key]

        def state(zone, fd, raw, ordinal, hint=False):
            kind, size, links, owner = attributes(fd, raw, hint)
            return f"{zone} entry={ordinal} class={name_class(raw)} type={kind} size={size} {links} {owner}"

        def snapshot(stage):
            nonlocal truncated
            report(f"stage={stage}")
            for zone, fd in zones.items():
                with os.scandir(fd) as children:
                    for index, candidate in enumerate(children):
                        if index >= MAX_SNAPSHOT_ENTRIES:
                            truncated = True
                            break
                        raw = os.fsencode(candidate.name)
                        if safe_name(raw) and (ordinal := entry(zone, raw)):
                            report(f"snapshot {state(zone, fd, raw, ordinal)}")

        def drain():
            nonlocal events, truncated
            # Bound each cycle independently; also bound the total log.
            for _ in range(4):
                try:
                    batch = os.read(monitor, 4_096)
                except BlockingIOError:
                    return
                cursor = 0
                while cursor + EVENT.size <= len(batch):
                    wd, mask, _, count = EVENT.unpack_from(batch, cursor)
                    cursor += EVENT.size
                    if count > len(batch) - cursor:
                        truncated = True
                        return
                    raw = batch[cursor:cursor + count].split(b"\0", 1)[0]
                    cursor += count
                    if mask & (OVERFLOW | IGNORED) or wd not in watches:
                        truncated = True
                        continue
                    if not raw:
                        if mask & 0xC00:
                            truncated = True
                        continue
                    if not safe_name(raw):
                        truncated = True
                        continue
                    zone, fd = watches[wd]
                    ordinal = entry(zone, raw, bool(mask & (CREATE | MOVED_TO)))
                    events += 1
                    if ordinal and events <= MAX_EVENTS:
                        kinds = "+".join(label for bit, label in EVENT_BITS if mask & bit)
                        report(f"event={kinds} {state(zone, fd, raw, ordinal, bool(mask & ISDIR))}")
                    else:
                        truncated = True
                    if mask & (DELETE | MOVED_FROM):
                        seen.pop((zone, raw), None)

        report("clock=observer-monotonic names=not-recorded")
        snapshot("watch-start")
        while time.monotonic() - start < 75:
            select.select([monitor], [], [], 0.025)
            drain()
            marker_data = os.pread(markers, MAX_STAGE_BYTES + 1, 0)
            if len(marker_data) > MAX_STAGE_BYTES:
                report("incomplete=stage-bound")
                return
            lines = marker_data.split(b"\n")
            for line in lines[previous:-1]:
                previous += 1
                stage = line.decode("ascii")
                if stage not in STAGES or previous > 16:
                    report("incomplete=unexpected-stage")
                    return
                snapshot(stage)
                if stage in END:
                    report("incomplete=event-bound-or-overflow" if truncated else "finished=bounded")
                    return
        report("incomplete=observer-timeout")


if __name__ == "__main__":
    try:
        if len(sys.argv) != 2:
            raise ValueError
        main(sys.argv[1])
    except (ValueError, OSError, UnicodeError):
        # Do not print exceptions carrying actual paths or names.
        print("Alloy temp observation incomplete=scope-or-os-receipt", flush=True)
