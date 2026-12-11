#!/usr/bin/python3 -I
"""Test launcher-first install in the standard-account Debian 13 candidate VM.

Only the fixture opens a synthetic GitHub transport in-process. The installed
launcher and staged candidate bytes stay unmodified; no credentials or release
network are used. The first open uses the real launcher CLI in a private PTY,
not GIO (which cannot inject a local transport into an isolated Python process).
The second launch uses the unchanged stock GIO desktop entry.
"""

import argparse
from hashlib import file_digest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
from io import BytesIO
import json
import os
from pathlib import Path
import pty
from queue import Queue
import re
import runpy
import signal
import subprocess
import sys
import tempfile
import threading

DESKTOP = "org.symul.BrowserUser.desktop"
PYTHON = "/usr/bin/python3"


def load_module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def sha(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def forbid_launcher_network(event, _):
    if event.startswith("socket."):
        raise AssertionError(f"Unexpected network operation in launcher fixture: {event}")


def setup_child(source):
    # Audit hooks are process-local and don't alter the staged browser sandbox.
    sys.addaudithook(forbid_launcher_network)
    sys.argv = [str(source), "setup"]
    runpy.run_path(str(source), run_name="__main__")


def response_map(launcher, assets, commit):
    build = json.loads((assets / "build.json").read_bytes())
    version = build["version"]
    assert re.fullmatch(r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}", version)
    assert re.fullmatch(r"[0-9a-f]{40}", commit) and build["commit"] == commit
    assert (build["platform"], build["architecture"], build["mode"]) == ("debian-13", "x86_64", "manual")
    tag = f"v{version}-debian13-x64"
    archive = f"symul-{version}-linux-x86_64-{commit[:12]}.tar.gz"
    names = ("build.json", "install.sh", "symul-launcher", archive)
    urls = {name: f"{launcher.DOWNLOAD}{tag}/{name}" for name in names}
    records = []
    for name in names:
        path = assets / name
        assert path.is_file() and not path.is_symlink()
        records.append(dict(name=name, size=path.stat().st_size, digest=f"sha256:{sha(path)}",
                            state="uploaded", browser_download_url=urls[name]))
    release = dict(tag_name=tag, id=1, draft=False, prerelease=False, published_at="2026-01-01T00:00:00Z")
    meta = {
        launcher.API + "/releases?per_page=100&page=1": [release],
        launcher.API + f"/releases/tags/{tag}": release | {"assets": records},
        launcher.API + f"/commits/{tag}": {"sha": commit},
        launcher.API + f"/git/ref/tags/{tag}": {"ref": f"refs/tags/{tag}", "object": {"sha": commit, "type": "commit"}},
    }
    payload = {urls[name]: assets / name for name in names}
    return meta, payload, urls


def open_child(source, assets, commit, journal):
    launcher = load_module("verified_launcher_first_use", source)
    meta, payload, _ = response_map(launcher, assets, commit)
    # Only get() is replaced; all trust decisions, size/digest checks, receipts,
    # locking, channel prompts and stock bootstrap invocation stay in the exact helper.
    def local_get(url):
        assert url in meta or url in payload, f"Unexpected synthetic transport request: {url}"
        with journal.open("a", encoding="ascii") as out:
            print(url, file=out)
        return BytesIO(json.dumps(meta[url]).encode()) if url in meta else payload[url].open("rb")

    launcher.get = local_get
    sys.addaudithook(forbid_launcher_network)
    sys.argv = [str(source), "open"]
    launcher.main()


def test(assets, source, stock_fixture, commit):
    stock = load_module("stock_installed_browser_fixture", stock_fixture)
    assert os.getuid() == os.geteuid() == 1000 and set(os.getgroups()) == {1000}
    assert Path("/sys/module/apparmor/parameters/enabled").read_text().strip() == "Y"
    assert os.environ.get("DISPLAY") and os.environ.get("SYMUL_X11_NATIVE_CLOSE") == "1"
    subprocess.run(["sha256sum", "--strict", "--check", "SHA256SUMS"], cwd=assets, check=True)
    requests = Queue()

    class Fixture(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path in ("/initial", "/reopen"):
                requests.put((self.path, self.headers.get("Cookie")))
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                if self.path == "/initial":
                    self.send_header("Set-Cookie", "symul_first_use=retained; Max-Age=3600; Path=/")
                self.end_headers()
                self.wfile.write(b"<title>Symul first-use guest fixture</title>"
                                 b"<script>fetch('/rendered'+location.pathname)</script>")
            elif self.path in ("/rendered/initial", "/rendered/reopen"):
                requests.put((self.path, None))
                self.send_response(204)
                self.end_headers()
            else:
                self.send_error(404)

        def log_message(self, *_):
            pass

    def check_browser(app, env, server, path):
        pid, window = stock.wait_for(lambda: stock.browser_window(app, env), "owned first-use browser", timeout=180)
        assert int(stock.process_field(pid, "Uid").split()[0]) == 1000
        assert stock.BROWSER_CLASS in stock.run(["xprop", "-id", window, "WM_CLASS"], env)

        def renderer():
            filters = int(stock.process_field(pid, "Seccomp_filters"))
            for child, args in stock.descendants(pid):
                try:
                    if (b"--type=renderer" in args
                            and not any(a in (b"--no-sandbox", b"--disable-seccomp-filter-sandbox") for a in args)
                            and int(stock.process_field(child, "Uid").split()[0]) == 1000
                            and stock.process_field(child, "Seccomp") == "2"
                            and stock.process_field(child, "NoNewPrivs") == "1"
                            and int(stock.process_field(child, "Seccomp_filters")) > filters):
                        return child
                except (OSError, StopIteration, ValueError):
                    continue
            return None

        stock.run(["xdotool", "windowfocus", "--sync", window, "key", "--clearmodifiers", "ctrl+l"], env)
        stock.run(["xdotool", "type", f"http://127.0.0.1:{server.server_port}{path}"], env)
        stock.run(["xdotool", "key", "Return"], env)
        route, cookie = requests.get(timeout=25)
        assert route == path and requests.get(timeout=20)[0] == "/rendered" + path
        stock.wait_for(renderer, "owned restricted CEF renderer")
        stock.close_window(window, env)
        stock.wait_for(lambda: not stock.installed_pids(app), "owned normal close")
        return cookie

    script = str(Path(__file__).resolve())
    with tempfile.TemporaryDirectory(prefix="symul-first-use-witness-", dir=Path.home()) as directory, \
            ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        base = Path(directory)
        scratch = base / "temporary"
        private_home = base / "home"
        runtime = base / "runtime"
        for directory in (scratch, private_home, runtime):
            directory.mkdir(mode=0o700)
        env = os.environ | {
            "HOME": str(private_home),
            "XDG_DATA_HOME": str(base / "data"), "XDG_CONFIG_HOME": str(base / "config"),
            "XDG_CACHE_HOME": str(base / "cache"), "XDG_RUNTIME_DIR": str(runtime),
            "TMPDIR": str(scratch),
        }
        for shared_session in ("AT_SPI_BUS_ADDRESS", "DBUS_SESSION_BUS_ADDRESS", "SESSION_MANAGER"):
            env.pop(shared_session, None)
        root = base / "data/symul"
        desktop = base / "data/applications" / DESKTOP
        installed = root / source.name
        app = root / "versions" / commit / "symul"
        selector = root / "installed-selection"
        log = base / "first-open.log"
        journal = base / "transport.log"
        first = None
        try:
            assert source.name == "symul-first-use.py"
            subprocess.run([PYTHON, "-BI", script, "--setup-child", str(source)], env=env, check=True)
            assert sha(installed) == sha(source)
            assert {path.name for path in root.iterdir()} == {installed.name, ".first-use.lock"}
            before = desktop.read_text()
            assert f'Exec=/usr/bin/python3 -BI "{installed}" open\n' in before and "Terminal=true\n" in before
            assert not app.exists() and not selector.exists() and not journal.exists()
            print("first-use-setup: only exact launcher frontend and owned desktop shortcut; no network or browser payload", flush=True)

            master, slave = pty.openpty()
            try:
                with log.open("wb") as output:
                    first = subprocess.Popen(
                        [PYTHON, "-BI", script, "--open-child", str(installed), str(assets), commit, str(journal)],
                        stdin=slave, stdout=output, stderr=output, env=env, start_new_session=True,
                    )
                # Default stable choice must be reached before an actual synthetic download.
                stock.wait_for(lambda: "Choose a channel [1]:" in log.read_text(), "stable first-use menu")
                assert not journal.exists()
                os.write(master, b"\n")
                check_browser(app, env, server, "/initial")
                assert first.wait(timeout=30) == 0
            finally:
                os.close(slave)
                os.close(master)
            launched = selector.read_bytes()
            assert launched.splitlines()[0].split()[0].decode() == commit
            transport = journal.read_bytes()
            meta, payload, urls = response_map(load_module("installed_first_use_for_receipts", installed), assets, commit)
            events = transport.decode().splitlines()
            assert events[:2] == list(meta)[:2], events
            assert events[2] == urls["build.json"], events
            assert events[3] in tuple(meta)[2:], events
            assert events[4:] == list(payload)[1:], events
            print("first-use-launch: private PTY exact helper, synthetic transport, real stock bootstrap and restricted native renderer", flush=True)

            after = desktop.read_text()
            assert f'Exec="{root / "symul-launcher"}" --installed\n' in after and "Terminal=false\n" in after
            subprocess.run(["gio", "launch", str(desktop)], env=env, check=True)
            assert check_browser(app, env, server, "/reopen") == "symul_first_use=retained"
            assert journal.read_bytes() == transport and selector.read_bytes() == launched
            assert requests.empty()
            print("first-use-reopen: actual stock GIO entry, retained cookie and selection, zero additional release fixture requests", flush=True)
        except Exception:
            if log.exists():
                print(log.read_text()[-12000:], flush=True)
            raise
        finally:
            if first is not None and first.poll() is None:
                os.killpg(first.pid, signal.SIGTERM)
                first.wait(timeout=15)
            for pid, _ in stock.installed_pids(app):
                try:
                    os.kill(pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
            server.shutdown()


def main():
    argv = sys.argv[1:]
    if len(argv) == 2 and argv[0] == "--setup-child":
        return setup_child(Path(argv[1]).resolve(strict=True))
    if len(argv) == 5 and argv[0] == "--open-child":
        return open_child(Path(argv[1]).resolve(strict=True), Path(argv[2]).resolve(strict=True), argv[3], Path(argv[4]))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--assets", type=Path, required=True)
    parser.add_argument("--launcher-source", type=Path, required=True)
    parser.add_argument("--stock-fixture", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    args = parser.parse_args()
    test(args.assets.resolve(strict=True), args.launcher_source.resolve(strict=True),
         args.stock_fixture.resolve(strict=True), args.commit)


if __name__ == "__main__":
    main()
