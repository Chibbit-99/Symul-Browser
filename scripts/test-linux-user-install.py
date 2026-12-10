#!/usr/bin/python3 -I
"""Exercise a fresh per-user install and two normal native desktop launches."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
from queue import Queue
import signal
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--assets", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--scratch-parent", type=Path, default=Path.home())
    args = parser.parse_args()
    assert os.getuid() != 0
    source = args.assets.resolve(strict=True)
    sums = dict(line.split("  ", 1)[::-1] for line in (source / "SHA256SUMS").read_text().splitlines())
    (archive,) = source.glob("*.tar.gz")
    requests = Queue()

    class Fixture(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path in ("/initial", "/reopen"):
                requests.put((self.path, self.headers.get("Cookie")))
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                if self.path == "/initial":
                    self.send_header("Set-Cookie", "symul_installed=retained; Max-Age=3600; Path=/")
                self.end_headers()
                self.wfile.write(b"<title>Installed Symul loopback fixture</title>"
                                 b"<script>fetch('/rendered' + location.pathname)</script>"
                                 b"<p>Installed Symul</p>")
            elif self.path in ("/rendered/initial", "/rendered/reopen"):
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
        print(run([installer, "install", "--archive", str(archive), "--sha256", sums[archive.name],
                   "--source-commit", args.commit, "--launcher", str(source / "symul-launcher"),
                   "--launcher-sha256", sums["symul-launcher"], "--scratch-parent", str(args.scratch_parent.resolve())], env))
        desktop = base / "data/applications" / (BROWSER_CLASS + ".desktop")
        root = base / "data/symul"
        app = root / "versions" / args.commit / "symul"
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
                run(["xdotool", "windowfocus", "--sync", window, "key", "--clearmodifiers", "ctrl+l"], env)
                run(["xdotool", "type", f"http://127.0.0.1:{server.server_port}{path}"], env)
                run(["xdotool", "key", "Return"], env)
                actual, cookie = requests.get(timeout=25)
                assert actual == path
                if path == "/reopen":
                    assert cookie == "symul_installed=retained", cookie
                rendered, _ = requests.get(timeout=20)
                assert rendered == "/rendered" + path, rendered
                filters = int(process_field(pid, "Seccomp_filters"))

                def restricted_descendant():
                    for child, _ in descendants(pid):
                        try:
                            if (process_field(child, "Seccomp") == "2"
                                and process_field(child, "NoNewPrivs") == "1"
                                and int(process_field(child, "Seccomp_filters")) > filters):
                                return child
                        except (OSError, StopIteration):
                            continue
                    return None

                wait_for(restricted_descendant, "restricted CEF descendant")
                run(["xdotool", "key", "--clearmodifiers", "ctrl+shift+w"], env)
                wait_for(lambda: not installed_pids(app), "normal browser process tree shutdown")
                print(f"{path} reached loopback from the installed browser, with a JavaScript receipt and a restricted CEF descendant. Cookie: {cookie!r}", flush=True)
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
