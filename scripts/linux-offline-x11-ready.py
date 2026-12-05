#!/usr/bin/env python3
"""Start and attest this fixture's owned Openbox on a private local Xvfb."""

import ctypes as ct
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import time

DISPLAY_NAME = re.compile(r":[0-9]{1,6}(?:\.[0-9]{1,2})?")
PID_TEXT = re.compile(r"[1-9][0-9]{0,9}")
SETUP_BUDGET = 5
READY_BUDGET = 4
MAX_ATTEMPTS = 3
WAIT_TICK = 0.12


class ProbeError(RuntimeError):
    pass


class DisplayUnavailable(ProbeError):
    pass


class Stop:
    # A Python signal handler must not acquire a threading lock that the
    # interrupted main thread may hold. Its only action is a boolean write.
    requested = False

    def mark(self, *_):
        self.requested = True


class X11:
    def __init__(self):
        self.lib = ct.CDLL("libX11.so.6")
        ptr, xid = ct.c_void_p, ct.c_ulong
        pint, pword = ct.POINTER(ct.c_int), ct.POINTER(xid)
        signatures = (
            ("XOpenDisplay", [ct.c_char_p], ptr),
            ("XCloseDisplay", [ptr], ct.c_int),
            ("XDefaultScreen", [ptr], ct.c_int),
            ("XRootWindow", [ptr, ct.c_int], xid),
            ("XInternAtom", [ptr, ct.c_char_p, ct.c_int], xid),
            ("XGetSelectionOwner", [ptr, xid], xid),
            ("XGetWindowProperty", [
                ptr, xid, xid, ct.c_long, ct.c_long, ct.c_int, xid,
                pword, pint, pword, pword, ct.POINTER(ptr),
            ], ct.c_int),
            ("XQueryTree", [
                ptr, xid, pword, pword, ct.POINTER(pword), ct.POINTER(ct.c_uint),
            ], ct.c_int),
            ("XFree", [ptr], ct.c_int),
        )
        for name, inputs, result in signatures:
            fn = getattr(self.lib, name)
            fn.argtypes, fn.restype = inputs, result
        self.display = self.lib.XOpenDisplay(None)
        if not self.display:
            raise DisplayUnavailable("XOpenDisplay did not authenticate/connect")

        callback = ct.CFUNCTYPE(ct.c_int, ptr, ptr)

        @callback
        def note_xerror(_display, _event):
            self.xerror = True
            return 0

        self.xerror = False
        self.error_handler = note_xerror
        self.lib.XSetErrorHandler.argtypes = [ptr]
        self.lib.XSetErrorHandler.restype = ptr
        self.prior_handler = self.lib.XSetErrorHandler(ct.cast(self.error_handler, ptr))
        self.screen = self.lib.XDefaultScreen(self.display)
        self.root = self.lib.XRootWindow(self.display, self.screen)
        if not self.root:
            self.close()
            raise ProbeError("Xvfb did not report a root window")

    def close(self):
        if self.display:
            self.lib.XCloseDisplay(self.display)
            self.display = None
            self.lib.XSetErrorHandler(self.prior_handler)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def atom(self, name):
        # only_if_exists: property discovery cannot alter the X server.
        return self.lib.XInternAtom(self.display, name.encode("ascii"), 1)

    def selection(self):
        atom = self.atom(f"WM_S{self.screen}")
        return self.lib.XGetSelectionOwner(self.display, atom) if atom else 0

    def children(self):
        root, parent = ct.c_ulong(), ct.c_ulong()
        items, count = ct.POINTER(ct.c_ulong)(), ct.c_uint()
        self.xerror = False
        result = self.lib.XQueryTree(
            self.display, self.root, ct.byref(root), ct.byref(parent),
            ct.byref(items), ct.byref(count),
        )
        try:
            if (
                self.xerror or not result or root.value != self.root or parent.value
                or count.value > 2048 or (count.value and not items)
            ):
                raise ProbeError("could not verify direct X root children")
            return {items[i] for i in range(count.value)}
        finally:
            if items:
                self.lib.XFree(ct.cast(items, ct.c_void_p))

    def prop(self, window, name, expected_type, expected_format, limit):
        prop_atom = self.atom(name)
        type_atom = self.atom(expected_type)
        if not prop_atom or not type_atom:
            return None
        actual, count, extra = ct.c_ulong(), ct.c_ulong(), ct.c_ulong()
        fmt, data = ct.c_int(), ct.c_void_p()
        self.xerror = False
        status = self.lib.XGetWindowProperty(
            self.display, window, prop_atom, 0, limit, 0, type_atom,
            ct.byref(actual), ct.byref(fmt), ct.byref(count), ct.byref(extra), ct.byref(data),
        )
        try:
            if status != 0 or self.xerror:
                raise ProbeError(f"{name} could not be read")
            if not actual.value and not count.value and not extra.value:
                return None
            if (
                actual.value != type_atom or fmt.value != expected_format
                or extra.value or count.value > limit or (count.value and not data)
            ):
                raise ProbeError(f"{name} had unexpected X11 type or size")
            if expected_format == 8:
                return ct.string_at(data, count.value) if count.value else b""
            if not count.value:
                return ()
            words = ct.cast(data, ct.POINTER(ct.c_ulong))
            return tuple(words[i] for i in range(count.value))
        finally:
            if data:
                self.lib.XFree(data)


def root_owner_check(x11):
    root = x11.prop(x11.root, "_NET_SUPPORTING_WM_CHECK", "WINDOW", 32, 1)
    if root is not None and len(root) != 1:
        raise ProbeError("invalid root _NET_SUPPORTING_WM_CHECK length")
    return root[0] if root else 0


def unmanaged(x11, previous_pids):
    # Never replace another manager. A previously reaped owned attempt can
    # leave a dead XID in the root hint; it must not still own the selection
    # or a live root child. Unknown stale PID hints are not ours to ignore.
    if x11.selection():
        raise ProbeError("the display already has a WM_Sn selection owner")
    hint = x11.prop(x11.root, "_OPENBOX_PID", "CARDINAL", 32, 1)
    if hint is not None and (len(hint) != 1 or hint[0] not in previous_pids):
        raise ProbeError("the display has an unowned _OPENBOX_PID hint")
    check = root_owner_check(x11)
    if check and check in x11.children():
        raise ProbeError("the display already has a live WM support child")
    if x11.selection():
        raise ProbeError("another manager claimed the display")


def expect_ready(x11, expected_pid):
    hint = x11.prop(x11.root, "_OPENBOX_PID", "CARDINAL", 32, 1)
    if hint != (expected_pid,):
        raise ProbeError("the root does not identify the owned Openbox PID")
    check = root_owner_check(x11)
    if not check or x11.selection() != check:
        raise ProbeError("owned Openbox has not claimed WM_Sn with its EWMH support window")
    if check not in x11.children():
        raise ProbeError("the EWMH support window is not a direct child of this root")
    if x11.prop(check, "_NET_SUPPORTING_WM_CHECK", "WINDOW", 32, 1) != (check,):
        raise ProbeError("the EWMH support window does not affirm itself")
    if x11.prop(check, "_NET_WM_NAME", "UTF8_STRING", 8, 32) != b"Openbox":
        raise ProbeError("the EWMH support window does not identify Openbox")
    supported = x11.prop(x11.root, "_NET_SUPPORTED", "ATOM", 32, 256)
    required = [x11.atom(name) for name in ("_NET_ACTIVE_WINDOW", "_NET_SUPPORTING_WM_CHECK")]
    if not supported or not all(atom and atom in supported for atom in required):
        raise ProbeError("owned Openbox does not yet advertise EWMH window activation")
    # No browser exists yet, so the advertised capability is required but
    # _NET_ACTIVE_WINDOW itself may legitimately be unset or zero.
    if (
        x11.prop(x11.root, "_OPENBOX_PID", "CARDINAL", 32, 1) != (expected_pid,)
        or root_owner_check(x11) != check or x11.selection() != check
    ):
        raise ProbeError("the EWMH owner changed while checking readiness")
    return check


def stop_owned(child):
    if child.poll() is not None:
        return
    child.terminate()
    try:
        child.wait(timeout=1.0)
    except subprocess.TimeoutExpired:
        child.kill()
        child.wait(timeout=1.0)


def await_display(cancel):
    deadline = time.monotonic() + SETUP_BUDGET
    while not cancel.requested and time.monotonic() < deadline:
        try:
            return X11()
        except DisplayUnavailable:
            time.sleep(WAIT_TICK)
    raise DisplayUnavailable("private Xvfb was unavailable or unauthenticated before launch")


def supervise(ready_path, openbox):
    cancel = Stop()
    signal.signal(signal.SIGTERM, cancel.mark)
    signal.signal(signal.SIGINT, cancel.mark)
    previous_pids = set()
    with await_display(cancel) as x11:
        # Keep this authenticated connection open across probes and starts:
        # a private Xvfb is not left with zero clients in between.
        for attempt in range(1, MAX_ATTEMPTS + 1):
            if cancel.requested:
                return 0
            unmanaged(x11, previous_pids)
            env = os.environ.copy()
            env["XDG_CONFIG_HOME"] = str(ready_path.parent / "openbox-config")
            child = subprocess.Popen(
                [openbox, "--sm-disable"], env=env, stdin=subprocess.DEVNULL,
            )
            last = "no readiness sample"
            try:
                deadline = time.monotonic() + READY_BUDGET
                stable = None
                while not cancel.requested and time.monotonic() < deadline:
                    code = child.poll()
                    if code is not None:
                        last = f"Openbox exited before readiness (status {code})"
                        break
                    try:
                        check = expect_ready(x11, child.pid)
                    except ProbeError as exc:
                        stable = None
                        last = str(exc)
                    else:
                        if stable == check and child.poll() is None:
                            # Only the parent-provided fixture scratch path.
                            with ready_path.open("x", encoding="ascii") as ready:
                                ready.write(f"{child.pid}\n")
                            print(
                                f"Owned Openbox ready: attempt={attempt} pid={child.pid} "
                                f"support={check} EWMH=_NET_ACTIVE_WINDOW", flush=True,
                            )
                            while not cancel.requested:
                                if child.poll() is not None:
                                    raise ProbeError("owned Openbox exited after readiness")
                                time.sleep(WAIT_TICK)
                            return 0
                        stable = check
                    time.sleep(WAIT_TICK)
            finally:
                stop_owned(child)
            previous_pids.add(child.pid)
            if not cancel.requested:
                print(f"Owned Openbox attempt {attempt}/{MAX_ATTEMPTS} did not become ready: {last}", flush=True)
                time.sleep(WAIT_TICK)
    if cancel.requested:
        return 0
    raise ProbeError("no owned Openbox attempt established EWMH readiness")


def main(arguments):
    if not DISPLAY_NAME.fullmatch(os.environ.get("DISPLAY", "")):
        raise ProbeError("use a fresh private local Xvfb display such as :99")
    if len(arguments) == 3 and arguments[0] == "start":
        return supervise(Path(arguments[1]), arguments[2])
    if len(arguments) == 2 and arguments[0] == "verify" and PID_TEXT.fullmatch(arguments[1]):
        with X11() as x11:
            expect_ready(x11, int(arguments[1]))
        return 0
    raise ProbeError("usage: linux-offline-x11-ready.py start READY OPENBOX | verify PID")


if __name__ == "__main__":
    try:
        result = main(sys.argv[1:])
    except (OSError, ProbeError, subprocess.SubprocessError) as error:
        print(f"Offline fixture X11 readiness: {error}", file=sys.stderr)
        result = 1
    sys.exit(result)
