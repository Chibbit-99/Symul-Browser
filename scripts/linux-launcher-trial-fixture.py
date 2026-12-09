#!/usr/bin/env python3
"""Run the real browser against a private loopback page and Xvfb display."""

from contextlib import contextmanager
import ctypes as c
import fcntl
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
from queue import Queue
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread


class ClientMessage(c.Structure):
    _fields_ = [
        ("type", c.c_int), ("serial", c.c_ulong), ("send_event", c.c_int),
        ("display", c.c_void_p), ("window", c.c_ulong), ("message_type", c.c_ulong),
        ("format", c.c_int), ("data", c.c_long * 5),
    ]


class Event(c.Union):
    _fields_ = [("message", ClientMessage), ("padding", c.c_long * 24)]


def close_owned_window(pid):
    tree = subprocess.check_output(["xwininfo", "-root", "-tree"], text=True, timeout=5)
    windows = re.findall(r'^\s*(0x[0-9a-f]+)\s+"Symul', tree, re.MULTILINE)
    for window in windows:
        props = subprocess.check_output(
            ["xprop", "-id", window, "_NET_WM_PID", "WM_PROTOCOLS"], text=True, timeout=5,
        )
        if f"_NET_WM_PID(CARDINAL) = {pid}\n" in props and "WM_DELETE_WINDOW" in props:
            break
    else:
        raise RuntimeError("No native window owned by the trial browser")

    x11 = c.CDLL("libX11.so.6")
    x11.XOpenDisplay.argtypes, x11.XOpenDisplay.restype = [c.c_char_p], c.c_void_p
    x11.XInternAtom.argtypes = [c.c_void_p, c.c_char_p, c.c_int]
    x11.XInternAtom.restype = c.c_ulong
    x11.XSendEvent.argtypes = [c.c_void_p, c.c_ulong, c.c_int, c.c_long, c.POINTER(Event)]
    x11.XCloseDisplay.argtypes = [c.c_void_p]
    display = x11.XOpenDisplay(None)
    assert display, "Could not open the fixture display"
    try:
        event = Event()
        msg = event.message
        msg.type, msg.display, msg.window, msg.format = 33, display, int(window, 16), 32
        msg.message_type = x11.XInternAtom(display, b"WM_PROTOCOLS", 1)
        msg.data[0] = x11.XInternAtom(display, b"WM_DELETE_WINDOW", 1)
        assert x11.XSendEvent(display, msg.window, 0, 0, c.byref(event))
    finally:
        x11.XCloseDisplay(display)


@contextmanager
def trial_child(command, env):
    with subprocess.Popen(command, env=env, start_new_session=True) as child:
        try:
            yield child
        finally:
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGKILL)
                child.wait(timeout=10)


def test_trial(binary, runtime, scratch, server, receipts):
    profile = scratch / "profile"
    profile.mkdir(mode=0o700)
    env = dict(
        os.environ, HOME=str(scratch), SYMUL_PROFILE_DIR=str(profile),
        SYMUL_CEF_RESOURCES=str(runtime), LD_LIBRARY_PATH=str(runtime),
        LD_PRELOAD=str(runtime / "libcef.so"),
    )
    for name in ("XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"):
        env.pop(name, None)

    def command(page):
        return [binary, f"--start-url=http://127.0.0.1:{server.server_port}/{page}"]

    wrong = scratch / "wrong-runtime"
    wrong.mkdir()
    for name in ("resources.pak", "locales"):
        (wrong / name).symlink_to(runtime / name)
    (wrong / "libcef.so").write_bytes(b"not the loaded runtime")
    rejected = subprocess.run(
        command("write"), env=dict(env, SYMUL_CEF_RESOURCES=str(wrong),
                                   SYMUL_TRIAL_SOCKET=str(scratch / "wrong.sock")),
        capture_output=True, timeout=15,
    )
    assert rejected.returncode != 0 and b"did not load the expected bundled CEF library" in rejected.stderr

    snapshot = scratch / "snapshot"
    phases = (
        ("write", "write", profile, "/receipt/write"),
        ("new", "write-new", profile, "/receipt/write-new"),
        ("recover", "read", snapshot, "/receipt/survived"),
        ("original", "read", profile, "/receipt/new-data"),
    )
    for phase, page, selected, expected in phases:
        env["SYMUL_PROFILE_DIR"] = str(selected)
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener:
            listener.settimeout(15)
            env["SYMUL_TRIAL_SOCKET"] = str(scratch / f"{phase}.sock")
            listener.bind(env["SYMUL_TRIAL_SOCKET"])
            listener.listen(1)
            with trial_child(command(page), env) as browser:
                conn, _ = listener.accept()
                with conn, conn.makefile("rb") as status:
                    conn.settimeout(15)
                    peer = struct.unpack("3i", conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
                    assert peer[:2] == (browser.pid, os.getuid())
                    assert Path(f"/proc/{browser.pid}/exe").samefile(binary)
                    assert status.readline(32) == b"SYMUL-TRIAL/1 READY\n"
                    assert receipts.get(timeout=20) == expected
                    if phase == "write":
                        competing = subprocess.run(command("write"), env=env, capture_output=True, timeout=15)
                        assert competing.returncode != 0 and b"Symul profile is already in use" in competing.stderr
                    close_owned_window(browser.pid)
                    assert status.readline(32) == b"SYMUL-TRIAL/1 STOPPED\n"
                    assert browser.wait(timeout=15) == 0 and status.read(1) == b""
        if phase == "write":
            fd = os.open(profile, os.O_RDONLY | os.O_DIRECTORY)
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                shutil.copytree(profile, snapshot, symlinks=True)
            finally:
                os.close(fd)


def main():
    if len(sys.argv) != 3 or os.getuid() == 0 or not os.environ.get("XAUTHORITY"):
        raise SystemExit("Use a private authenticated Xvfb display: script /absolute/symul /absolute/cef")
    binary, runtime = (Path(value).resolve(strict=True) for value in sys.argv[1:])
    receipts = Queue()

    class Page(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            if self.path.startswith("/receipt/"):
                receipts.put(self.path)
                self.send_response(204)
                self.end_headers()
                return
            script = {
                "/write": "localStorage.setItem('symul-fixture','survived'); fetch('/receipt/write');",
                "/write-new": (
                    "localStorage.setItem('symul-fixture','new-data'); fetch('/receipt/write-new');"
                ),
                "/read": "fetch('/receipt/' + (localStorage.getItem('symul-fixture') || 'missing'));",
            }.get(self.path, "")
            body = f"<!doctype html><title>Trial fixture</title><script>{script}</script>".encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with TemporaryDirectory(prefix="symul-trial-", dir="/tmp") as scratch:
        with ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
            thread = Thread(target=server.serve_forever)
            thread.start()
            try:
                test_trial(binary, runtime, Path(scratch).resolve(), server, receipts)
            finally:
                server.shutdown()
                thread.join()
    print("Linux trial and snapshot recovery verified; the original profile retained newer site data.")


if __name__ == "__main__":
    main()
