#!/usr/bin/env python3
"""Opt-in Windows OS preflight. The only launched UI is a stock inert window.

Windows: python -IBS scripts/windows-native-window-preflight.py --run hosted
Clean ordinary Windows desktop: use --run ordinary after separate host approval.
Portable synthetic policy checks: python -IBS ... --self-test

No CEF, browser, input injection, elevation, installation, or network access.
"""
import argparse
import ctypes as c
from ctypes import wintypes as w
from dataclasses import dataclass, replace
from enum import IntEnum
from io import BytesIO
import os
from pathlib import Path
import queue
import re
import secrets
import subprocess
import sys
import threading
import time

# Windows SDK declarations cross-checked against microsoft/win32metadata
# v67.0.4-preview: WinUser.h, winnt.h, WtsApi32.h, and dwmapi.h.
MEDIUM_INTEGRITY = 0x2000
TOKEN_ELEVATION_DEFAULT = 1
ADMINISTRATORS = bytes.fromhex("01020000000000052000000020020000")
NONCE = re.compile(rb"[0-9a-f]{32}")


class Rejected(RuntimeError):
    """A missing witness, never a reason to weaken the launch boundary."""


class TokenClass(IntEnum):
    TokenUser = 1
    TokenGroups = 2
    TokenStatistics = 10
    TokenElevationType = 18
    TokenElevation = 20
    TokenHasRestrictions = 21
    TokenIntegrityLevel = 25
    TokenUIAccess = 26
    TokenIsAppContainer = 29


def token_buffer(read, kind, fixed_size=None, *, hosted_filter_diagnostic=False):
    # Microsoft WIL calls fixed-size GetTokenInformation classes directly.
    # Only a variable layout requires a NULL/zero-length sizing call.
    def reject(phase, error, expected, actual):
        last_error = "not-applicable (call succeeded)" if error is None else str(error)
        raise Rejected(f"{kind.name} ({int(kind)}) {phase} query rejected: "
                       f"GetLastError={last_error}; expected_bytes={expected}; returned_bytes={actual}.")

    if fixed_size is None:
        ok, error, capacity = read(kind, None, 0)
        if ok or error != 122 or not 4 <= capacity <= 65536:  # ERROR_INSUFFICIENT_BUFFER
            reject("sizing", error, "4..65536 on ERROR_INSUFFICIENT_BUFFER (122)", capacity)
    else:
        capacity = fixed_size
    data = c.create_string_buffer(capacity)
    ok, error, returned = read(kind, data, capacity)
    if (hosted_filter_diagnostic and kind is TokenClass.TokenHasRestrictions
            and fixed_size == 4 and ok and error is None and returned == 1):
        # Observed on hosted Windows. The documented value is a DWORD.
        # Neither read the byte nor promote it to known history.
        return None
    if not ok or returned != capacity:
        reject("data", error, str(capacity), returned)
    return data


def token_filter_history(read, mode):
    data = token_buffer(read, TokenClass.TokenHasRestrictions, 4,
                        hosted_filter_diagnostic=mode == "hosted")
    if data is None:
        return None
    value = int.from_bytes(data, "little")
    if value not in (0, 1):
        raise Rejected("TokenHasRestrictions (21) returned an invalid verified DWORD flag.")
    return bool(value)


@dataclass(frozen=True)
class Token:
    elevation: int
    elevated: bool
    administrators: bool
    integrity: int
    restricted: bool
    appcontainer: bool
    ui_access: bool = False
    ever_filtered: bool | None = False


@dataclass(frozen=True)
class TokenProof:
    policy: Token
    user_sid: bytes
    authentication_id: tuple[int, int]


class Luid(c.Structure):
    _fields_ = [("low", c.c_uint32), ("high", c.c_int32)]


class TokenStatistics(c.Structure):
    _fields_ = [("token_id", Luid), ("authentication_id", Luid),
                ("expiration_time", c.c_int64), ("token_type", c.c_int32),
                ("impersonation_level", c.c_int32), ("dynamic_charged", c.c_uint32),
                ("dynamic_available", c.c_uint32), ("group_count", c.c_uint32),
                ("privilege_count", c.c_uint32), ("modified_id", Luid)]


def assessment(token, mode, interactive, hosted):
    if not interactive:
        raise Rejected("No active, visible, unlocked interactive desktop was proved.")
    ordinary = (token.elevation == TOKEN_ELEVATION_DEFAULT and not token.elevated
                and not token.administrators and token.integrity == MEDIUM_INTEGRITY
                and not token.restricted and token.ever_filtered is False
                and not token.appcontainer and not token.ui_access)
    if mode == "hosted":
        return "hosted-diagnostic; not ordinary-user evidence", ordinary
    if mode != "ordinary" or hosted or not ordinary:
        raise Rejected("Ordinary mode requires a non-hosted, medium, unrestricted standard token.")
    return "ordinary-token preflight only; not Windows browser first boot", ordinary


def filter_history_label(token):
    if token.ever_filtered is None:
        return "unknown (one-byte result; documented DWORD not verified)"
    return "yes" if token.ever_filtered else "no"


def handshake(line, verb, nonce):
    fields = line[:-1].split(b" ") if line.endswith(b"\n") else []
    wanted = 4 if verb == b"ready" else 3
    if (not line.endswith(b"\n") or len(fields) != wanted or fields[0] != verb
            or fields[1] != nonce or not all(re.fullmatch(rb"[1-9][0-9]{0,19}", v)
                                               for v in fields[2:])):
        raise Rejected("Malformed or unrelated private child receipt.")
    values = tuple(map(int, fields[2:]))
    if values[0] >= 2**32 or any(value >= 2**64 for value in values):
        raise Rejected("Child receipt outside Windows identity range.")
    return values


class Message(c.Structure):
    # WinUser.h MSG has a trailing Windows-private field. Older CPython
    # wintypes.MSG omits it; it happens to occupy padding on x64.
    _fields_ = [("hwnd", w.HWND), ("message", c.c_uint32),
                ("wparam", c.c_size_t), ("lparam", c.c_ssize_t),
                ("time", c.c_uint32), ("x", c.c_int32), ("y", c.c_int32),
                ("private", c.c_uint32)]


class SidAndAttributes(c.Structure):
    _fields_ = [("sid", c.c_void_p), ("attributes", w.DWORD)]


class TokenGroups(c.Structure):
    _fields_ = [("count", w.DWORD), ("group", SidAndAttributes * 1)]


def sid_bytes(buffer, offset):
    start = c.addressof(buffer)
    end = start + c.sizeof(buffer)
    if not 0 <= offset <= c.sizeof(buffer) - c.sizeof(SidAndAttributes):
        raise Rejected("Invalid process token group layout.")
    address = SidAndAttributes.from_buffer(buffer, offset).sid
    if address is None or not start <= address <= end - 8:
        raise Rejected("Token SID outside the supplied buffer.")
    header = c.string_at(address, 8)
    length = 8 + 4 * header[1]
    if header[0] != 1 or not 0 < header[1] <= 15 or address + length > end:
        raise Rejected("Invalid bounded process token SID.")
    return c.string_at(address, length)


def binding(lib, name, result, *args):
    function = getattr(lib, name)
    function.restype, function.argtypes = result, args
    return function


class Windows:
    def __init__(self):
        if (sys.platform != "win32" or c.sizeof(c.c_void_p) != 8
                or c.sizeof(w.DWORD) != 4 or c.sizeof(w.BOOL) != 4):
            raise Rejected("A 64-bit Windows Python interpreter is required for native mode.")
        def system_library(name):
            # Never select an app-local or ambient PATH DLL for the probe.
            return c.WinDLL(name, use_last_error=True, winmode=0x00000800)  # SYSTEM32

        self.kernel = system_library("kernel32.dll")
        self.user = system_library("user32.dll")
        self.auth = system_library("advapi32.dll")
        self.wts = system_library("wtsapi32.dll")
        self.dwm = system_library("dwmapi.dll")
        current = binding(self.kernel, "GetCurrentProcess", w.HANDLE)()
        architecture = binding(self.kernel, "IsWow64Process2", w.BOOL, w.HANDLE,
                               c.POINTER(w.WORD), c.POINTER(w.WORD))
        process_machine, host_machine = w.WORD(), w.WORD()
        if (not architecture(current, c.byref(process_machine), c.byref(host_machine))
                or process_machine.value != 0 or host_machine.value != 0x8664):
            raise Rejected("A native x64 Windows host and interpreter are required.")

    def token(self, pid, mode, alive=None):
        open_process = binding(self.kernel, "OpenProcess", w.HANDLE,
                               w.DWORD, w.BOOL, w.DWORD)
        process_id = binding(self.kernel, "GetProcessId", w.DWORD, w.HANDLE)
        wait = binding(self.kernel, "WaitForSingleObject", w.DWORD, w.HANDLE, w.DWORD)
        close = binding(self.kernel, "CloseHandle", w.BOOL, w.HANDLE)
        open_token = binding(self.auth, "OpenProcessToken", w.BOOL,
                             w.HANDLE, w.DWORD, c.POINTER(w.HANDLE))
        info = binding(self.auth, "GetTokenInformation", w.BOOL, w.HANDLE, c.c_int,
                       c.c_void_p, w.DWORD, c.POINTER(w.DWORD))
        if alive is not None and not alive():
            raise Rejected("The exact child exited before token query.")
        # Retain an independently opened handle. A handle must resolve to the
        # expected live PID while the Popen-tracked child is also still live.
        process = open_process(0x00101000, False, pid)  # SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION
        if not process:
            raise Rejected("Could not open only the owned process for token query.")
        handle = w.HANDLE()
        try:
            def check_live():
                if (process_id(process) != pid or wait(process, 0) != 0x102
                        or (alive is not None and not alive())):
                    raise Rejected("Owned process identity or liveness changed during token query.")

            check_live()
            if not open_token(process, 0x0008, c.byref(handle)):  # TOKEN_QUERY
                raise Rejected("Could not read the owned primary token.")

            def read(kind, data, capacity):
                needed = w.DWORD()
                c.set_last_error(0)
                ok = info(handle, kind, data, capacity, c.byref(needed))
                # Only the immediate failure path has meaningful LastError.
                error = None if ok else c.get_last_error()
                return bool(ok), error, needed.value

            def number(kind):
                data = token_buffer(read, kind, c.sizeof(w.DWORD))
                return w.DWORD.from_buffer(data).value

            groups = token_buffer(read, TokenClass.TokenGroups)
            count = w.DWORD.from_buffer(groups).value
            first = TokenGroups.group.offset
            stride = c.sizeof(SidAndAttributes)
            if not 1 <= count <= 1024 or first + count * stride > c.sizeof(groups):
                raise Rejected("Process token groups do not fit the supplied buffer.")
            # Do not use only CheckTokenMembership: deny-only Administrator
            # SIDs are still evidence of a filtered administrative token.
            administrators = ADMINISTRATORS in [
                sid_bytes(groups, first + i * stride) for i in range(count)]
            level = sid_bytes(token_buffer(read, TokenClass.TokenIntegrityLevel), 0)
            if level[:8] != bytes.fromhex("0101000000000010"):
                raise Rejected("Unexpected integrity label authority.")
            integrity = int.from_bytes(level[8:12], "little")
            elevation, elevated, appcontainer, ui_access = (
                number(kind) for kind in (TokenClass.TokenElevationType, TokenClass.TokenElevation,
                                          TokenClass.TokenIsAppContainer, TokenClass.TokenUIAccess))
            if elevation not in (1, 2, 3) or any(
                    flag not in (0, 1) for flag in (elevated, appcontainer, ui_access)):
                raise Rejected("Invalid token elevation or restrictions metadata.")
            ever_filtered = token_filter_history(read, mode)
            # IsTokenRestricted measures current restricting SIDs, not
            # whether filtered state has ever existed on this token.
            restricted_sid_token = binding(self.auth, "IsTokenRestricted", w.BOOL, w.HANDLE)
            c.set_last_error(0)
            restricted_result = restricted_sid_token(handle)
            restriction_error = 0 if restricted_result else c.get_last_error()
            if restriction_error:
                raise Rejected(f"IsTokenRestricted failed: GetLastError={restriction_error}.")
            restricted = bool(restricted_result)
            user = sid_bytes(token_buffer(read, TokenClass.TokenUser), 0)
            statistics = token_buffer(read, TokenClass.TokenStatistics, c.sizeof(TokenStatistics))
            fields = TokenStatistics.from_buffer(statistics)
            if fields.token_type != 1 or fields.group_count != count:
                raise Rejected("Process token type or group metadata changed.")
            logon_id = (fields.authentication_id.low, fields.authentication_id.high)
            check_live()
            # Only same-user/logon equality is checked. Do not emit either ID.
            policy = Token(elevation, bool(elevated), administrators, integrity,
                           restricted, bool(appcontainer), bool(ui_access), ever_filtered)
            return TokenProof(policy, user, logon_id)
        finally:
            if handle:
                close(handle)
            close(process)

    def session(self, pid):
        call = binding(self.kernel, "ProcessIdToSessionId", w.BOOL, w.DWORD, c.POINTER(w.DWORD))
        result = w.DWORD()
        if not call(pid, c.byref(result)) or result.value == 0:
            raise Rejected("Process is not in a nonzero Windows session.")
        return result.value

    def interactive(self, pid, tid):
        session = self.session(pid)
        if session != self.session(os.getpid()) or not tid:
            raise Rejected("Window and verifier are not in the same nonzero session.")
        get_state = binding(self.wts, "WTSQuerySessionInformationW", w.BOOL, w.HANDLE,
                            w.DWORD, c.c_int, c.POINTER(c.c_void_p), c.POINTER(w.DWORD))
        free = binding(self.wts, "WTSFreeMemory", None, c.c_void_p)
        def require_active_session():
            data, size = c.c_void_p(), w.DWORD()
            if not get_state(None, session, 8, c.byref(data), c.byref(size)):
                raise Rejected("Could not read this session's WTSConnectState.")
            try:
                if (not data or size.value != c.sizeof(w.DWORD)
                        or c.cast(data, c.POINTER(w.DWORD)).contents.value != 0):
                    raise Rejected("Owned process session is not WTSActive.")
            finally:
                if data:
                    free(data)

        require_active_session()
        station = binding(self.user, "GetProcessWindowStation", w.HANDLE)()
        info = binding(self.user, "GetUserObjectInformationW", w.BOOL,
                       w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD))
        desktop = binding(self.user, "GetThreadDesktop", w.HANDLE, w.DWORD)(tid)
        active = binding(self.user, "OpenInputDesktop", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)(0, False, 1)
        close = binding(self.user, "CloseDesktop", w.BOOL, w.HANDLE)
        if not active:
            raise Rejected("Active input desktop is unavailable or protected.")
        try:
            def name(handle):
                value, size_needed = c.create_unicode_buffer(256), w.DWORD()
                if not handle or not info(handle, 2, value, c.sizeof(value), c.byref(size_needed)):
                    raise Rejected("Could not identify a station or desktop.")
                return value.value.casefold()

            flags = (w.DWORD * 3)()
            needed = w.DWORD()
            if (name(station) != "winsta0" or not info(station, 1, flags, c.sizeof(flags), c.byref(needed))
                    or needed.value != c.sizeof(flags) or flags[2] & 1 == 0
                    or name(desktop) != "default" or name(active) != "default"):
                raise Rejected("Expected visible WinSta0 and matching active Default desktops.")
            # OpenInputDesktop alone can return the future desktop when a
            # session disconnects. Independently require actual input routing.
            for handle in (desktop, active):
                receives_input = w.BOOL()
                if (not info(handle, 6, c.byref(receives_input), c.sizeof(receives_input), c.byref(needed))
                        or needed.value != c.sizeof(receives_input) or not receives_input.value):
                    raise Rejected("Default desktop was not receiving input at observation.")
            require_active_session()
            return True
        finally:
            close(active)

    def owned_visible(self, hwnd, pid, title):
        get_pid = binding(self.user, "GetWindowThreadProcessId", w.DWORD,
                          w.HWND, c.POINTER(w.DWORD))
        owner = w.DWORD()
        tid = get_pid(hwnd, c.byref(owner))
        visible = binding(self.user, "IsWindowVisible", w.BOOL, w.HWND)
        iconic = binding(self.user, "IsIconic", w.BOOL, w.HWND)
        get_text = binding(self.user, "GetWindowTextW", c.c_int,
                           w.HWND, w.LPWSTR, c.c_int)
        monitor = binding(self.user, "MonitorFromWindow", w.HANDLE, w.HWND, w.DWORD)
        cloaked = binding(self.dwm, "DwmGetWindowAttribute", c.c_long,
                          w.HWND, w.DWORD, c.c_void_p, w.DWORD)
        label, cloak = c.create_unicode_buffer(256), w.DWORD()
        if (tid == 0 or owner.value != pid or not visible(hwnd) or iconic(hwnd)
                or not monitor(hwnd, 0) or get_text(hwnd, label, len(label)) != len(title)
                or label.value != title or cloaked(hwnd, 14, c.byref(cloak), c.sizeof(cloak))
                or cloak.value):
            raise Rejected("No matching visible, non-cloaked on-screen owned inert window.")
        return tid


def title_for(nonce):
    return "Symul test-only inert window " + nonce.decode("ascii")


def child():
    import msvcrt

    api = Windows()
    file_type = binding(api.kernel, "GetFileType", w.DWORD, w.HANDLE)
    if any(file_type(msvcrt.get_osfhandle(stream.fileno())) != 3
           for stream in (sys.stdin, sys.stdout)):  # FILE_TYPE_PIPE
        raise Rejected("The inert child requires private piped standard I/O.")
    challenge = line_within(sys.stdin.buffer)
    nonce = challenge.removesuffix(b"\n")
    if not challenge.endswith(b"\n") or not NONCE.fullmatch(nonce):
        raise Rejected("Missing the parent's private ready challenge.")
    pid = os.getpid()
    tid = binding(api.kernel, "GetCurrentThreadId", w.DWORD)()
    api.interactive(pid, tid)
    hwnd_type = w.HWND
    create = binding(api.user, "CreateWindowExW", hwnd_type, w.DWORD, w.LPCWSTR,
                     w.LPCWSTR, w.DWORD, c.c_int, c.c_int, c.c_int, c.c_int,
                     hwnd_type, w.HMENU, w.HINSTANCE, c.c_void_p)
    show = binding(api.user, "ShowWindow", w.BOOL, hwnd_type, c.c_int)
    update = binding(api.user, "UpdateWindow", w.BOOL, hwnd_type)
    alive = binding(api.user, "IsWindow", w.BOOL, hwnd_type)
    destroy = binding(api.user, "DestroyWindow", w.BOOL, hwnd_type)
    peek = binding(api.user, "PeekMessageW", w.BOOL, c.POINTER(Message),
                   hwnd_type, w.UINT, w.UINT, w.UINT)
    dispatch = binding(api.user, "DispatchMessageW", c.c_ssize_t, c.POINTER(Message))
    owner_of = binding(api.user, "GetWindowThreadProcessId", w.DWORD,
                       w.HWND, c.POINTER(w.DWORD))
    hwnd = create(0, "STATIC", title_for(nonce), 0x00C00000,
                  0x80000000 - 2**32, 0, 400, 120, None, None, None, None)
    if not hwnd:
        raise Rejected("Could not create the owned inert window.")
    replies = queue.Queue(maxsize=1)
    threading.Thread(target=lambda: replies.put(sys.stdin.buffer.readline(128)), daemon=True).start()
    try:
        show(hwnd, 4)  # SW_SHOWNOACTIVATE; no global focus or input operations
        update(hwnd)
        api.owned_visible(hwnd, pid, title_for(nonce))
        print("ready", nonce.decode(), pid, hwnd, flush=True)
        end = time.monotonic() + 20
        message = Message()
        while time.monotonic() < end and alive(hwnd):
            # Bound each drain so window traffic cannot indefinitely postpone close.
            for _ in range(64):
                if not peek(c.byref(message), hwnd, 0, 0, 1):
                    break
                dispatch(c.byref(message))
            try:
                request = replies.get(timeout=0.04)
            except queue.Empty:
                continue
            if (time.monotonic() >= end or request != b"close " + nonce + b"\n"
                    or api.owned_visible(hwnd, pid, title_for(nonce)) != tid):
                raise Rejected("Missing timely, exact private close ownership.")
            if not destroy(hwnd) or alive(hwnd):
                raise Rejected("Inert window did not close normally on its owning thread.")
            print("closed", nonce.decode(), pid, flush=True)
            return
        raise Rejected("No orderly close before the owned inert window deadline.")
    finally:
        owner = w.DWORD()
        if owner_of(hwnd, c.byref(owner)) == tid and owner.value == pid:
            destroy(hwnd)


def line_within(pipe, seconds=10):
    lines = queue.Queue(maxsize=1)

    def read():
        try:
            lines.put(pipe.readline(256))
        except (OSError, ValueError):
            lines.put(None)

    threading.Thread(target=read, daemon=True).start()
    try:
        line = lines.get(timeout=seconds)
    except queue.Empty as error:
        raise Rejected("Timed out waiting for an owned child receipt.") from error
    if line is None:
        raise Rejected("Could not read the owned child's private pipe.")
    return line.replace(b"\r\n", b"\n")


def live(mode):
    api = Windows()
    nonce = secrets.token_hex(16).encode("ascii")
    script = str(Path(__file__).resolve(strict=True))
    exe = str(Path(sys.executable).resolve(strict=True))
    hosted = os.environ.get("GITHUB_ACTIONS", "").casefold() == "true"
    # Precheck the runner before opening a window; the child checks again.
    tid = binding(api.kernel, "GetCurrentThreadId", w.DWORD)()
    first = api.token(os.getpid(), mode)
    classification, ordinary = assessment(first.policy, mode, api.interactive(os.getpid(), tid), hosted)
    with subprocess.Popen([exe, "-IBS", script, "--inert-child"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
        try:
            process.stdin.write(nonce + b"\n")
            process.stdin.flush()
            pid, hwnd = handshake(line_within(process.stdout), b"ready", nonce)
            if pid != process.pid or process.poll() is not None:
                raise Rejected("Ready receipt does not identify the exact live child.")
            owned = api.owned_visible(hwnd, pid, title_for(nonce))
            proof = api.token(pid, mode, alive=lambda: process.poll() is None)
            token = proof.policy
            result = assessment(token, mode, api.interactive(pid, owned), hosted)
            if proof != first or result != (classification, ordinary):
                raise Rejected("Child policy or user/logon identity does not match the parent token.")
            if api.owned_visible(hwnd, pid, title_for(nonce)) != owned or process.poll() is not None:
                raise Rejected("Owned window or child identity changed before close.")
            process.stdin.write(b"close " + nonce + b"\n")
            process.stdin.flush()
            closed, = handshake(line_within(process.stdout), b"closed", nonce)
            alive = binding(api.user, "IsWindow", w.BOOL, w.HWND)
            if closed != pid or process.wait(timeout=7) != 0 or alive(hwnd):
                raise Rejected("No exact, orderly child process and window shutdown.")
            build = sys.getwindowsversion().platform_version[2]
            print(f"{classification}; x64 Windows kernel32 build {build}; "
                  "HWND/PID, desktop, and private ready/close verified.")
            print(f"Token: elevation_type={token.elevation}, elevated={token.elevated}, "
                  f"administrators_sid={token.administrators}, integrity=0x{token.integrity:04x}, "
                  f"current_restricting_sids={token.restricted}, "
                  f"ever_filtered={filter_history_label(token)}, "
                  f"appcontainer={token.appcontainer}, ui_access={token.ui_access}.")
        finally:
            if process.poll() is None:
                # Failure cleanup only, exact retained child handle; no global input.
                process.kill()
                process.wait(timeout=6)


def self_test():
    def require(condition):
        if not condition:
            raise Rejected("Synthetic policy assertion failed.")

    def reject(callback):
        try:
            callback()
        except Rejected:
            return
        raise Rejected("A synthetic negative witness was accepted.")

    ordinary = Token(1, False, False, 0x2000, False, False)
    require(assessment(ordinary, "ordinary", True, False)[1])
    require(assessment(ordinary, "hosted", True, True)[0].startswith("hosted-diagnostic"))
    reject(lambda: assessment(ordinary, "ordinary", True, True))
    reject(lambda: assessment(ordinary, "ordinary", False, False))
    reject(lambda: assessment(ordinary, "hosted", False, True))
    for changed in (dict(elevated=True), dict(elevation=2), dict(elevation=3),
                    dict(administrators=True), dict(integrity=0x3000),
                    dict(integrity=0x1000), dict(integrity=0x2100),
                    dict(restricted=True), dict(ever_filtered=True), dict(ever_filtered=None),
                    dict(appcontainer=True), dict(ui_access=True)):
        token = replace(ordinary, **changed)
        reject(lambda: assessment(token, "ordinary", True, False))
        require(not assessment(token, "hosted", True, True)[1])
    nonce = b"f" * 32
    require(handshake(b"ready " + nonce + b" 18 42\n", b"ready", nonce) == (18, 42))
    require(handshake(b"closed " + nonce + b" 18\n", b"closed", nonce) == (18,))
    for bad in (b"", b"ready " + nonce + b" 18 42", b"ready wrong 18 42\n",
                b"closed " + nonce + b" 18 42\n", b"ready " + nonce + b" 0 42\n",
                b"ready " + nonce + b" 4294967296 42\n",
                b"ready " + nonce + b" 18 18446744073709551616\n",
                b"ready " + nonce + b" 18 42\n\n"):
        reject(lambda: handshake(bad, b"ready", nonce))
    require(line_within(BytesIO(b"closed\r\n")) == b"closed\n")
    pipe_done = threading.Event()

    class Stalled:
        def readline(self, _limit):
            pipe_done.wait(1)
            return b""

    try:
        reject(lambda: line_within(Stalled(), 0.02))
    finally:
        pipe_done.set()
    if c.sizeof(c.c_void_p) == 8:
        require(c.sizeof(Message) == 48 and Message.private.offset == 44)
    # Fixed-width Windows SDK layout, including the alignment of LARGE_INTEGER.
    require(c.sizeof(TokenStatistics) == 56 and TokenStatistics.authentication_id.offset == 8
            and TokenStatistics.token_type.offset == 24 and TokenStatistics.group_count.offset == 40)
    first = TokenProof(ordinary, b"synthetic user SID", (123, 0))
    require(first != replace(first, user_sid=b"distinct synthetic user SID"))
    require(first != replace(first, authentication_id=(123, 1)))
    calls = []

    def read_fixed(kind, data, capacity):
        require(kind == TokenClass.TokenElevationType and data is not None and capacity == 4)
        calls.append(capacity)
        return True, None, capacity

    require(c.sizeof(token_buffer(read_fixed, TokenClass.TokenElevationType, 4)) == 4 and calls == [4])
    calls.clear()

    def read_variable(kind, data, capacity):
        require(kind == TokenClass.TokenGroups and (data is None) == (capacity == 0))
        calls.append(capacity)
        return (False, 122, 64) if capacity == 0 else (True, None, 64)

    require(c.sizeof(token_buffer(read_variable, TokenClass.TokenGroups)) == 64 and calls == [0, 64])
    for kind, fixed, response, snippets in (
            (TokenClass.TokenGroups, None, (True, None, 0), ("sizing", "not-applicable", "returned_bytes=0")),
            (TokenClass.TokenGroups, None, (False, 5, 64), ("sizing", "GetLastError=5", "returned_bytes=64")),
            (TokenClass.TokenGroups, None, (False, 122, 65537), ("sizing", "returned_bytes=65537")),
            (TokenClass.TokenElevationType, 4, (False, 24, 0), ("data", "GetLastError=24", "expected_bytes=4")),
            (TokenClass.TokenHasRestrictions, 4, (True, None, 1), ("data", "expected_bytes=4", "returned_bytes=1"))):
        try:
            token_buffer(lambda *_: response, kind, fixed)
        except Rejected as error:
            require(kind.name in str(error) and all(piece in str(error) for piece in snippets))
        else:
            raise Rejected("An invalid token-query result was accepted.")

    unknown = replace(ordinary, ever_filtered=None)
    require(filter_history_label(unknown).startswith("unknown"))
    require(assessment(unknown, "hosted", True, True) ==
            ("hosted-diagnostic; not ordinary-user evidence", False))
    require(assessment(replace(unknown, restricted=True), "hosted", True, True)[1] is False)
    reject(lambda: assessment(unknown, "ordinary", True, False))

    def reader(value, ok=True, error=None, returned=4):
        def read(kind, data, capacity):
            require(kind == TokenClass.TokenHasRestrictions and data is not None and capacity == 4)
            data[0] = bytes((value,))
            return ok, error, returned
        return read

    require(token_filter_history(reader(0), "ordinary") is False)
    require(token_filter_history(reader(1), "ordinary") is True)
    for byte in (0, 1, 255):
        require(token_filter_history(reader(byte, returned=1), "hosted") is None)
        reject(lambda: token_filter_history(reader(byte, returned=1), "ordinary"))
    for bad in (reader(1, ok=False, error=122, returned=1), reader(2), reader(1, returned=0),
                reader(1, returned=2), reader(1, returned=8)):
        reject(lambda: token_filter_history(bad, "hosted"))
    reject(lambda: token_buffer(lambda *_: (True, None, 1), TokenClass.TokenElevationType, 4,
                                hosted_filter_diagnostic=True))
    raw = c.create_string_buffer(64)
    entry = SidAndAttributes.from_buffer(raw)
    address = c.addressof(raw)
    entry.sid = address + 32
    entry.attributes = 0x10  # SE_GROUP_USE_FOR_DENY_ONLY
    c.memmove(address + 32, ADMINISTRATORS, len(ADMINISTRATORS))
    require(sid_bytes(raw, 0) == ADMINISTRATORS)
    entry.sid = address + 61
    reject(lambda: sid_bytes(raw, 0))
    entry.sid = address + 32
    raw[33] = b"\xff"
    reject(lambda: sid_bytes(raw, 0))
    reject(lambda: sid_bytes(raw, -1))
    print("Synthetic Windows token policy, SID bounds, and private receipt checks passed; no native window ran.")


def main():
    if sys.argv[1:] == ["--inert-child"]:
        child()
        return
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--run", choices=("hosted", "ordinary"))
    action.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        self_test()
    elif args.run:
        live(args.run)
    else:
        parser.print_help()


if __name__ == "__main__":
    try:
        main()
    except Rejected as error:
        sys.exit(f"Windows inert preflight did not pass: {error}")
    except (AttributeError, OSError, subprocess.SubprocessError) as error:
        sys.exit(f"Windows inert preflight could not finish ({type(error).__name__}).")
