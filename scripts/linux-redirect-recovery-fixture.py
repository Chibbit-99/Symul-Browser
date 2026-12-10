#!/usr/bin/env python3
"""Native redirected-failure recovery with an independently live sibling tab."""

from collections import Counter
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import re
import runpy
import subprocess
import sys
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
X = runpy.run_path(str(HERE / "linux-omnibox-surface-fixture.py"))
wait, xdo, owned, focused, deliver = (X[name] for name in (
    "wait", "xdo", "owned", "focused", "deliver"))
FINAL = "/final?retry=exact"
ORIGIN_KEYS = ("/source", "/sibling", "/redirect?case=background")
WIDTH, HEIGHT = 900, 620
PHASE = "authenticate display"


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        target = self.server
        paths = (FINAL,) if target.destination else ORIGIN_KEYS
        valid = (self.path in paths and
                 self.headers.get_all("Host") == [f"127.0.0.1:{target.server_port}"])
        with target.lock:
            target.hits[self.path if valid else "!unexpected"] += 1
        if not valid:
            self.send_error(404)
            return
        if self.path == ORIGIN_KEYS[2]:
            target.pending.set()
            if not target.release.wait(18):
                self.send_error(504)
                return
            self.send_response(302)
            self.send_header("Location", target.redirect)
            self.send_header("Content-Length", "0")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            target.redirected.set()
            return
        title = {ORIGIN_KEYS[0]: "Retry Source", ORIGIN_KEYS[1]: "Retry Sibling",
                 FINAL: "Retry Final Exact"}[self.path]
        payload = (f"<!doctype html><meta charset=utf-8><title>{title}</title>"
                   '<link rel=icon href="data:,">'
                   '<style>html,body{min-height:95vh;background:#17ac79}</style>'
                   '<body tabindex="0">Loopback recovery fixture')
        if self.path == ORIGIN_KEYS[1]:
            payload += ('<script nonce="retry-sibling">'
                        'let n=0;document.addEventListener("keydown",e=>{'
                        'if(e.isTrusted&&!e.repeat&&!e.ctrlKey&&!e.altKey&&!e.shiftKey&&'
                        'e.key==="F2"&&e.target===document.body&&document.activeElement===document.body){'
                        'e.preventDefault();document.title="Retry Sibling Live "+(++n);}'
                        '});</script>')
        body = payload.encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Security-Policy",
                         "default-src 'none'; style-src 'unsafe-inline'; "
                         "script-src 'nonce-retry-sibling'; img-src data:")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def bound_server(destination):
    # A bound TCP port that has not yet called listen is an actual refusal;
    # we retain ownership of that exact port until the deliberate retry.
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler, bind_and_activate=False)
    try:
        server.server_bind()
    except BaseException:
        server.server_close()
        raise
    server.destination = destination
    server.hits = Counter()
    server.lock = threading.Lock()
    return server


def start(server):
    server.server_activate()
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return thread


def served(server):
    with server.lock:
        return server.hits.copy()


def error_deck(frame, window):
    rows = frame.capture(window, WIDTH, 265, 96, 600, 475)
    gray = bytes((2 * ((p >> 16) & 255) + 5 * ((p >> 8) & 255) + (p & 255)) // 8
                 for row in rows for p in row)
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "11"],
        input=b"P5\n600 475\n255\n" + gray, capture_output=True, check=True, timeout=4,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    ).stdout.decode("utf-8")
    return "errconnectionrefused" in re.sub("[^a-z]", "", result.lower())


def exercise(binary, library, workspace, frame, origin, target):
    global PHASE
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8", "DISPLAY": os.environ["DISPLAY"],
           "XAUTHORITY": os.environ["XAUTHORITY"], "LD_LIBRARY_PATH": str(library.parent),
           "LD_PRELOAD": str(library), "SYMUL_CEF_RESOURCES": str(library.parent),
           "SYMUL_CHROME_THEME": "light"}
    for key in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME",
                "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        p = workspace / key
        p.mkdir(mode=0o700)
        env[key] = str(p)
    base = f"http://127.0.0.1:{origin.server_port}"
    child = subprocess.Popen([binary, f"--start-url={base}{ORIGIN_KEYS[0]}"], env=env,
                             stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL)
    target_thread = None
    try:
        PHASE = "locate exact normal browser"
        def find():
            try:
                ids = xdo("search", "--all", "--onlyvisible", "--pid", child.pid,
                          "--name", "^Symul [|] Retry Source$").splitlines()
                if len(ids) == 1 and owned(ids[0], child.pid):
                    return int(ids[0])
            except subprocess.SubprocessError:
                return None
            return None

        window = wait(find)
        assert os.path.samefile(f"/proc/{child.pid}/exe", binary)
        xdo("windowactivate", "--sync", window)
        wait(lambda: focused(window, child.pid))
        deliver(window, child.pid, "windowsize", window, WIDTH, HEIGHT)
        wait(lambda: focused(window, child.pid) and frame.chrome(window, WIDTH, "light"))

        def key(*names):
            deliver(window, child.pid, "key", "--clearmodifiers", *names)

        def mouse(x, y, op=None):
            deliver(window, child.pid, "mousemove", "--window", window, x, y)
            if op:
                deliver(window, child.pid, op, 1)

        def title(name):
            return focused(window, child.pid) and xdo("getwindowname", window) == f"Symul | {name}"

        def native(mode):
            assert focused(window, child.pid) and frame.bounds(window) == (WIDTH, HEIGHT, 24)
            sample = subprocess.run([sys.executable, "-IB", HERE / "linux-chrome-colors.py", str(window),
                                     mode, "--concept-rail"], capture_output=True, text=True,
                                    timeout=4)
            if sample.returncode not in (0, 1):
                raise RuntimeError("bounded chrome classifier failed")
            return sample.stdout.strip() if sample.returncode == 0 else ""

        def visit(route):
            key("ctrl+l", "ctrl+a")
            deliver(window, child.pid, "type", "--clearmodifiers", base + route)
            key("Return")

        safe_prefix = Counter(ORIGIN_KEYS[:2])
        full_origin = Counter(ORIGIN_KEYS)
        full_target = Counter((FINAL,))
        assert origin.server_port != target.server_port

        PHASE = "mount sibling, save live DOM witness, and select first tab"
        key("ctrl+t")
        wait(lambda: title("Start"))
        visit(ORIGIN_KEYS[1])
        wait(lambda: title("Retry Sibling"))
        mouse(550, 450, "click")
        key("F2")
        wait(lambda: title("Retry Sibling Live 1"))
        wait(lambda: native("neutral"))
        reload_paint = native("load-button")
        assert reload_paint and served(origin) == safe_prefix and not served(target)
        key("ctrl+1")
        wait(lambda: title("Retry Source"))

        PHASE = "switch to exact sibling while redirect response is gated"
        visit(ORIGIN_KEYS[2])
        assert origin.pending.wait(8)
        assert not origin.redirected.is_set()
        key("ctrl+2")
        wait(lambda: title("Retry Sibling Live 1"))
        assert native("neutral") and served(origin) == full_origin
        origin.release.set()
        assert origin.redirected.wait(8)
        mouse(550, 450, "click")
        key("F2")
        wait(lambda: title("Retry Sibling Live 2"))
        assert native("neutral") and not served(target)

        PHASE = "identify failed redirected tab, not sibling or original document"
        key("ctrl+1")
        wait(lambda: focused(window, child.pid) and not title("Retry Source") and
             native("load-button") == reload_paint and error_deck(frame, window))
        assert not title("Retry Sibling Live 2")
        # The previously background attempt was not a certifiable foreground failure.
        assert native("neutral") and served(origin) == full_origin and not served(target)

        PHASE = "one physical Reload of exact final URL, no repeat redirect or automatic GET"
        mouse(96, 59, "mousedown")
        try:
            target_thread = start(target)
            # Give an unsolicited request a chance to become observable while
            # the actual Reload button is still held, before its release.
            for _ in range(5):
                assert focused(window, child.pid) and not served(target)
                assert served(origin) == full_origin
                time.sleep(0.12)
        finally:
            if focused(window, child.pid):
                deliver(window, child.pid, "mouseup", 1)
        wait(lambda: title("Retry Final Exact") and native("neutral"))
        assert served(origin) == full_origin and served(target) == full_target

        PHASE = "retain sibling document, close recovered tab, close native window"
        key("ctrl+2")
        wait(lambda: title("Retry Sibling Live 2"))
        mouse(550, 450, "click")
        key("F2")
        wait(lambda: title("Retry Sibling Live 3"))
        assert native("neutral") and served(origin) == full_origin and served(target) == full_target
        key("ctrl+1")
        wait(lambda: title("Retry Final Exact"))
        key("ctrl+w")
        wait(lambda: title("Retry Sibling Live 3"))
        assert native("neutral")
        key("alt+F4")
        assert child.wait(timeout=10) == 0
        assert served(origin) == full_origin and served(target) == full_target
    finally:
        origin.release.set()
        X["close_child"](child)
        if target_thread is not None:
            target.shutdown()
            target_thread.join(timeout=2)


def main(argv):
    X["assert_private_display"]()
    binary, library = (Path(value).resolve(strict=True) for value in argv)
    assert binary.name == "symul" and os.access(binary, os.X_OK)
    assert library.name == "libcef.so" and (library.parent / "resources.pak").is_file()
    with tempfile.TemporaryDirectory(prefix="symul-redirect-recovery-", dir="/tmp") as folder:
        workspace = Path(folder)
        ready = workspace / "wm.ready"
        wm = subprocess.Popen([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                               "start", ready, "/usr/bin/openbox"], stdin=subprocess.DEVNULL,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            wait(lambda: ready.is_file() and ready.stat().st_size > 0)
            pid = ready.read_text(encoding="ascii").strip()
            assert re.fullmatch("[1-9][0-9]{0,9}", pid)
            subprocess.run([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py", "verify", pid],
                           check=True, timeout=4, stdout=subprocess.DEVNULL)
            frame = X["NativeFrame"]()
            try:
                with bound_server(False) as origin, bound_server(True) as target:
                    origin.pending, origin.release, origin.redirected = (threading.Event() for _ in range(3))
                    origin.redirect = f"http://127.0.0.1:{target.server_port}{FINAL}"
                    thread = start(origin)
                    try:
                        exercise(binary, library, workspace, frame, origin, target)
                    finally:
                        origin.release.set()
                        origin.shutdown()
                        thread.join(timeout=2)
            finally:
                frame.close()
        finally:
            X["close_child"](wm)
    print("Native redirected background failure stayed isolated; exact final Reload, live sibling, and normal close verified.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, OSError, ValueError, RuntimeError, subprocess.SubprocessError) as err:
        sys.exit(f"Redirected recovery fixture stopped: {PHASE}: {err}")
