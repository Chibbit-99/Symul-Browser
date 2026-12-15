#!/usr/bin/python3 -I
"""Exercise a fresh per-user install and two normal native desktop launches."""

import argparse
import ctypes as c
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
from queue import Queue
import re
import signal
import shutil
import subprocess
import tempfile
import threading
import time

BROWSER_CLASS = "org.symul.BrowserUser"


def wait_for(check, description, timeout=30):
    limit = time.monotonic() + timeout
    while time.monotonic() < limit:
        if result := check():
            return result
        time.sleep(0.1)
    raise AssertionError(f"Timed out waiting for {description}")


def process_field(pid, name):
    fields = Path(f"/proc/{pid}/status").read_text().splitlines()
    return next(entry.split(":", 1)[1].strip() for entry in fields if entry.startswith(name + ":"))


def installed_pids(exe):
    result = []
    for path in Path("/proc").iterdir():
        if not path.name.isdecimal():
            continue
        try:
            if (path / "exe").readlink() == exe:
                args = (path / "cmdline").read_bytes().split(b"\0")
                result.append((int(path.name), args))
        except (FileNotFoundError, PermissionError, ProcessLookupError):
            continue
    return result


def descendants(parent):
    processes = {}
    for path in Path("/proc").iterdir():
        if not path.name.isdecimal():
            continue
        try:
            pid = int(path.name)
            owner = int(process_field(pid, "PPid"))
            args = (path / "cmdline").read_bytes().split(b"\0")
            processes[pid] = (owner, args)
        except (OSError, ValueError, StopIteration):
            continue
    reachable = {parent}
    while new := {pid for pid, (owner, _) in processes.items() if owner in reachable} - reachable:
        reachable.update(new)
    return [(pid, processes[pid][1]) for pid in reachable if pid != parent]


def expect_restricted_cef_descendant(pid, expected_uid=None):
    """Require the existing Debian kernel witness, independently of Chromium's OS title."""
    parent_filters = int(process_field(pid, "Seccomp_filters"))
    last_sample = []

    def restricted_descendant():
        last_sample.clear()
        for child, args in sorted(descendants(pid)):
            try:
                seccomp = process_field(child, "Seccomp")
                no_new_privs = process_field(child, "NoNewPrivs")
                filters = int(process_field(child, "Seccomp_filters"))
                uid = process_field(child, "Uid").split()[0]
            except (OSError, StopIteration, ValueError, IndexError):
                continue
            switches = {token.split(b"=", 1)[0] for arg in args for token in arg.split()}
            forbidden = {b"--no-sandbox", b"--disable-seccomp-filter-sandbox"}
            if (seccomp == "2" and no_new_privs == "1" and filters > parent_filters
                    and (expected_uid is None or uid == str(expected_uid))
                    and not switches.intersection(forbidden)):
                return child
            if len(last_sample) < 12:
                # Role labels are diagnostic only: forked CEF processes can retain
                # the inherited zygote argv when proc-title initialization fails.
                title_tokens = args[0].split(b" ", 2) if args else []
                tokens = tuple(args[1:2]) + tuple(title_tokens[1:2])
                role = next((r for r in (b"renderer", b"zygote", b"utility", b"gpu-process")
                             if b"--type=" + r in tokens), b"unclassified").decode("ascii")
                last_sample.append((child, role, uid, seccomp, no_new_privs, filters))
        return None

    try:
        return wait_for(restricted_descendant, "owned restricted CEF descendant")
    except AssertionError as error:
        raise AssertionError(
            f"{error}; parent filters={parent_filters}; child sample "
            f"(pid, title role, uid, seccomp, no_new_privs, filters)={last_sample}"
        ) from error


def run(args, env):
    result = subprocess.run(args, env=env, text=True, capture_output=True)
    if result.returncode:
        raise AssertionError(f"{args[0]} failed: {result.stderr}")
    return result.stdout


def browser_window(exe, env):
    for pid, args in installed_pids(exe):
        if any(arg.startswith(b"--type=") for arg in args):
            continue
        result = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(pid)],
                                env=env, text=True, capture_output=True)
        if result.returncode == 0:
            return pid, result.stdout.splitlines()[0]
    return None


def close_window(window, env):
    if env.get("SYMUL_X11_NATIVE_CLOSE") != "1":
        run(["xdotool", "key", "--clearmodifiers", "ctrl+shift+w"], env)
        return

    # On an Xvfb display there is no window manager. Send its normal
    # ICCCM request directly and let CEF handle the resulting shutdown.
    protocols = run(["xprop", "-id", window, "WM_PROTOCOLS"], env)
    assert "WM_DELETE_WINDOW" in protocols, protocols

    class ClientMessage(c.Structure):
        _fields_ = [
            ("type", c.c_int), ("serial", c.c_ulong), ("send_event", c.c_int),
            ("display", c.c_void_p), ("window", c.c_ulong), ("message_type", c.c_ulong),
            ("format", c.c_int), ("data", c.c_long * 5),
        ]

    class Event(c.Union):
        _fields_ = [("client", ClientMessage), ("padding", c.c_long * 24)]

    x11 = c.CDLL("libX11.so.6")
    x11.XOpenDisplay.argtypes = [c.c_char_p]
    x11.XOpenDisplay.restype = c.c_void_p
    x11.XInternAtom.argtypes = [c.c_void_p, c.c_char_p, c.c_int]
    x11.XInternAtom.restype = c.c_ulong
    x11.XSendEvent.argtypes = [c.c_void_p, c.c_ulong, c.c_int, c.c_long, c.POINTER(Event)]
    x11.XCloseDisplay.argtypes = [c.c_void_p]
    display = x11.XOpenDisplay(env["DISPLAY"].encode())
    assert display, "Could not connect to the test X11 display"
    try:
        xid = int(window)
        message = Event()
        message.client = ClientMessage(
            33, 0, 1, display, xid, x11.XInternAtom(display, b"WM_PROTOCOLS", 0), 32,
            (c.c_long * 5)(x11.XInternAtom(display, b"WM_DELETE_WINDOW", 0), 0, 0, 0, 0),
        )
        assert x11.XSendEvent(display, xid, 0, 0, c.byref(message)), "Window close request was not sent"
    finally:
        x11.XCloseDisplay(display)


def launcher_os_error(stderr, code, kind):
    # Rust's Result-returning main prints the final error using Debug.
    final_line = stderr.rstrip("\n").rsplit("\n", 1)[-1]
    return re.fullmatch(
        rf'Error: Os \{{ code: {code:d}, kind: {re.escape(kind)}, message: ".*" \}}',
        final_line,
    ) is not None


def expect_no_profile_copy_on_pre_spawn_failure(root, env):
    launcher = root / "symul-launcher"
    selection = root / "installed-selection"
    before = selection.read_bytes()
    profiles = root / "profiles"
    names = sorted(path.name for path in profiles.iterdir())
    assert names, "expected at least one existing profile"
    active = profiles / before.decode("utf-8").splitlines()[0].split()[1]
    cookies = active / "Default/Cookies"
    cookie_bytes = cookies.read_bytes()
    invalid = "f" * 40
    invalid_bundle = root / "versions" / invalid
    assert not invalid_bundle.exists()
    # The bundle and CEF paths pass validation in the second phase, but
    # Linux rejects the non-executable file at spawn (EACCES, no shell fallback).
    def retry(code, kind):
        for _ in range(2):
            result = subprocess.run(
                [str(launcher), "--installed", "trial", invalid],
                env=env | {"LC_ALL": "C"}, capture_output=True, text=True, timeout=15,
            )
            assert result.returncode > 0, (result.returncode, result.stderr)
            assert launcher_os_error(result.stderr, code, kind), result.stderr
            assert selection.read_bytes() == before
            assert sorted(path.name for path in profiles.iterdir()) == names
            assert cookies.read_bytes() == cookie_bytes
    retry(2, "NotFound")
    invalid_bundle.mkdir(mode=0o700)
    (invalid_bundle / "cef").mkdir(mode=0o700)
    (invalid_bundle / "cef/libcef.so").touch(mode=0o600)
    binary = invalid_bundle / "symul"
    binary.write_bytes(b"#!/bin/sh\nexit 99\n")
    binary.chmod(0o600)
    retry(13, "PermissionDenied")
    shutil.rmtree(invalid_bundle)
    print("Repeated pre-spawn failures left no scratch profiles and preserved selection and cookies.", flush=True)


def transitions(root, first, candidate, env, navigate, verified_update=None):
    launcher = [str(root / "symul-launcher"), "--installed"]
    selection = root / "installed-selection"
    before = selection.read_text()
    original_profile = root / "profiles" / before.splitlines()[0].split()[1]
    marker = original_profile / "fixture-profile-data"
    marker.write_text("earlier profile")
    log_path = root / "transitions.log"
    log = log_path.open("w+")

    def session(command, build, entry=None):
        # Read phase output through a separate descriptor; seeking the writer
        # while the child is alive could overwrite its output.
        offset = log.seek(0, os.SEEK_END)
        proc = subprocess.Popen(entry or launcher + command, env=env, stdout=log, stderr=log)
        try:
            def alive():
                result = proc.poll()
                assert result is None, f"{command} exited with status {result} before starting"

            def verified():
                alive()
                with log_path.open("rb") as reader:
                    reader.seek(offset)
                    output = reader.read()
                return b"Symul update: starting the verified browser trial.\n" in output

            def visible():
                alive()
                return browser_window(root / "versions" / build / "symul", env)

            if entry:
                wait_for(verified, "verified update files and native trial handoff", timeout=180)
                print("Offline update verified candidate files and entered the native trial.", flush=True)
            _, window = wait_for(visible, "trial or recovery window", timeout=40 if entry else 30)
            wait_for(lambda: selection.read_text().split()[0] == build, "activated build identity")
            navigate(window, "/" + command[0])
            close_window(window, env)
            assert proc.wait(timeout=30) == 0, f"{command} failed"
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            log.flush()
            log.seek(0)
            print(log.read(), end="", flush=True)

    # The real compiled A browser cannot authenticate a different build ID.
    foreign = "0" * 40
    versions = root / "versions"
    foreign_path = versions / foreign
    shutil.copytree(versions / first, foreign_path, copy_function=os.link)
    mismatch = subprocess.run(launcher + ["trial", foreign], env=env, text=True, capture_output=True)
    assert mismatch.returncode != 0 and "wrong readiness report" in mismatch.stderr, mismatch.stderr
    assert selection.read_text() == before
    shutil.rmtree(foreign_path)

    # Interrupt B immediately after its executable starts, before CEF can report.
    interrupted = subprocess.Popen(launcher + ["trial", candidate], env=env, stdout=log, stderr=log)
    target = versions / candidate / "symul"
    try:
        limit = time.monotonic() + 20
        while time.monotonic() < limit:
            children = installed_pids(target)
            if children:
                os.kill(children[0][0], signal.SIGSTOP)
                break
            assert interrupted.poll() is None
            time.sleep(0.005)
        else:
            raise AssertionError("No real candidate process to interrupt")
        assert selection.read_text() == before
    finally:
        interrupted.kill()
        interrupted.wait()
    wait_for(lambda: not installed_pids(target), "interrupted browser termination")

    session(["trial", candidate], candidate, verified_update)
    newer_profile = root / "profiles" / selection.read_text().splitlines()[0].split()[1]
    assert newer_profile != original_profile
    assert (newer_profile / marker.name).read_text() == "earlier profile"
    (newer_profile / marker.name).write_text("newer data")
    activated = selection.read_text()
    shutil.copytree(versions / first, foreign_path, copy_function=os.link)
    mismatch = subprocess.run(launcher + ["trial", foreign], env=env, text=True, capture_output=True)
    assert mismatch.returncode != 0 and "wrong readiness report" in mismatch.stderr, mismatch.stderr
    assert selection.read_text() == activated
    shutil.rmtree(foreign_path)
    restarted = subprocess.Popen(launcher, env=env, stdout=log, stderr=log)
    try:
        pid, window = wait_for(lambda: browser_window(target, env), "activated browser window")
        navigate(window, "/restart")
        os.kill(pid, signal.SIGKILL)
        assert restarted.wait(timeout=30) != 0
        assert selection.read_text() == activated
    finally:
        if restarted.poll() is None:
            restarted.kill()
            restarted.wait()
    refused = subprocess.run(launcher + ["rollback"], env=env, text=True, capture_output=True)
    assert refused.returncode != 0 and "--restore-profile-copy" in refused.stderr
    session(["rollback", "--restore-profile-copy"], first)
    recovered = root / "profiles" / selection.read_text().splitlines()[0].split()[1]
    assert len({recovered, newer_profile, original_profile}) == 3
    assert (recovered / marker.name).read_text() == "earlier profile"
    assert (newer_profile / marker.name).read_text() == "newer data"
    print("Real upgrade activated, a failed subsequent update kept it selected, and explicit rollback preserved both profiles.", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--assets", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--scratch-parent", type=Path, default=Path.home())
    parser.add_argument("--candidate-assets", type=Path)
    parser.add_argument("--candidate-commit")
    parser.add_argument("--exercise-installer-update", action="store_true")
    args = parser.parse_args()
    assert os.getuid() != 0
    assert bool(args.candidate_assets) == bool(args.candidate_commit)
    assert not args.exercise_installer_update or args.candidate_assets
    source = args.assets.resolve(strict=True)
    requests = Queue()

    def installer_command(assets, commit, action, env):
        subprocess.run(["sha256sum", "--strict", "--check", "SHA256SUMS"],
                       cwd=assets, check=True)
        sums = dict(line.split("  ", 1)[::-1] for line in (assets / "SHA256SUMS").read_text().splitlines())
        (archive,) = assets.glob("*.tar.gz")
        return [str(assets / "install.sh"), action, "--archive", str(archive),
                "--sha256", sums[archive.name], "--source-commit", commit,
                "--launcher", str(assets / "symul-launcher"), "--launcher-sha256", sums["symul-launcher"],
                "--scratch-parent", str(args.scratch_parent.resolve())]

    def install(assets, commit, env):
        print(run(installer_command(assets, commit, "install", env), env), flush=True)

    class Fixture(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path in ("/initial", "/reopen", "/trial", "/restart", "/rollback"):
                requests.put((self.path, self.headers.get("Cookie")))
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                if self.path == "/initial":
                    self.send_header("Set-Cookie", "symul_installed=retained; Max-Age=3600; Path=/")
                self.end_headers()
                self.wfile.write(b"<title>Installed Symul loopback fixture</title>"
                                 b"<script>fetch('/rendered' + location.pathname)</script>"
                                 b"<p>Installed Symul</p>")
            elif self.path in ("/rendered/initial", "/rendered/reopen", "/rendered/trial", "/rendered/restart", "/rendered/rollback"):
                requests.put((self.path, self.headers.get("Cookie")))
                self.send_response(204)
                self.end_headers()
            else:
                self.send_error(404)

        def log_message(self, *_):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server, tempfile.TemporaryDirectory() as scratch:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        base = Path(scratch).resolve()
        env = os.environ | {
            "XDG_DATA_HOME": str(base / "data"), "XDG_CONFIG_HOME": str(base / "config"),
            "XDG_CACHE_HOME": str(base / "cache"),
        }
        installer = str(source / "install.sh")
        install(source, args.commit, env)
        desktop = base / "data/applications" / (BROWSER_CLASS + ".desktop")
        root = base / "data/symul"
        app = root / "versions" / args.commit / "symul"
        def navigate(window, path):
            run(["xdotool", "windowfocus", "--sync", window, "key", "--clearmodifiers", "ctrl+l"], env)
            run(["xdotool", "type", f"http://127.0.0.1:{server.server_port}{path}"], env)
            run(["xdotool", "key", "Return"], env)
            actual, cookie = requests.get(timeout=25)
            assert actual == path
            rendered, _ = requests.get(timeout=20)
            assert rendered == "/rendered" + path, rendered
            return cookie

        try:
            for path in ("/initial", "/reopen"):
                with (base / "desktop.log").open("a") as log:
                    subprocess.run(["gio", "launch", str(desktop)], env=env,
                                   stdout=log, stderr=log, check=True)
                try:
                    pid, window = wait_for(lambda: browser_window(app, env), "installed browser window")
                except AssertionError:
                    print((base / "desktop.log").read_text(), flush=True)
                    raise
                assert int(process_field(pid, "Uid").split()[0]) == os.getuid()
                actual_class = run(["xprop", "-id", window, "WM_CLASS"], env)
                assert BROWSER_CLASS in actual_class, actual_class
                cookie = navigate(window, path)
                if path == "/reopen":
                    assert cookie == "symul_installed=retained", cookie
                expect_restricted_cef_descendant(pid)
                close_window(window, env)
                wait_for(lambda: not installed_pids(app), "normal browser process tree shutdown")
                print(f"{path} reached loopback from the installed browser, with a JavaScript receipt and a restricted CEF descendant. Cookie: {cookie!r}", flush=True)
            if not args.candidate_assets:
                # The upgrade path starts with a historical launcher; only
                # the fresh candidate path is evidence for this behavior.
                wait_for(lambda: not installed_pids(root / "symul-launcher"),
                         "installed launcher shutdown")
                expect_no_profile_copy_on_pre_spawn_failure(root, env)
            if args.candidate_assets:
                candidate = args.candidate_assets.resolve()
                install(candidate, args.candidate_commit, env)
                update = installer_command(candidate, args.candidate_commit, "update", env) \
                    if args.exercise_installer_update else None
                transitions(root, args.commit, args.candidate_commit, env, navigate, update)
            print(run([installer, "uninstall"], env))
            assert not app.exists() and not desktop.exists()
            assert any((root / "profiles").glob("profile-*/Default"))
        finally:
            for pid, _ in installed_pids(app):
                try:
                    os.kill(pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
            server.shutdown()


if __name__ == "__main__":
    main()
