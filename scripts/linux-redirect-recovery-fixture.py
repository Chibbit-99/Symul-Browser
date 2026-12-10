#!/usr/bin/env python3
"""Native deliberate Reload after a redirected, empty HTTP 503 response."""

from collections import Counter
import ctypes as c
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
NO_CLICK_SECONDS = 6.5
PHASE = "authenticate display"


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        target = self.server
        paths = (FINAL,) if target.destination else ORIGIN_KEYS
        valid = (self.path in paths and
                 self.headers.get_all("Host") == [f"127.0.0.1:{target.server_port}"])
        status = None
        with target.lock:
            target.hits[self.path if valid else "!unexpected"] += 1
            now = time.monotonic_ns()
            if target.first_request_ns is None:
                target.first_request_ns = now
            if target.destination and valid:
                status = 200 if target.success_ready else 503
                target.statuses[status] += 1
                if status == 200 and target.first_success_ns is None:
                    target.first_success_ns = now
        if not valid:
            self.send_error(404)
            return
        if status == 503:
            # The pinned Chromium HTTP-error throttle commits its own error
            # page for an empty Chrome-localized 503. That error is distinct
            # from an automatically reloadable TCP connection refusal.
            self.send_response(503)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", "0")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            target.error_sent.set()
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
    # Assign the two exact owned loopback ports before either URL is exposed.
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler, bind_and_activate=False)
    try:
        server.server_bind()
    except BaseException:
        server.server_close()
        raise
    server.destination = destination
    server.hits = Counter()
    server.first_request_ns = None
    server.first_success_ns = None
    server.statuses = Counter()
    server.success_ready = False
    server.error_sent = threading.Event()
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


def destination_receipt(server):
    with server.lock:
        return server.hits.copy(), server.statuses.copy()


def error_deck(frame, window):
    rows = frame.capture(window, WIDTH, 265, 96, 600, 475)
    gray = bytes((2 * ((p >> 16) & 255) + 5 * ((p >> 8) & 255) + (p & 255)) // 8
                 for row in rows for p in row)
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "11"],
        input=b"P5\n600 475\n255\n" + gray, capture_output=True, check=True, timeout=4,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    ).stdout.decode("utf-8")
    return bool(re.search(r"\bhttp\s+error\s+503\b", result.lower()))


def pointer_receipt(frame, window, pid, point, was_held, phase):
    """Attest a real X Button1 state over the owned native window."""
    assert focused(window, pid), f"{phase}: browser lost exact foreground ownership"
    x = frame.x
    wid, integer, uint, ptr = c.c_ulong, c.c_int, c.c_uint, c.c_void_p
    x.XQueryPointer.argtypes = [
        ptr, wid, c.POINTER(wid), c.POINTER(wid), *([c.POINTER(integer)] * 4), c.POINTER(uint),
    ]
    x.XQueryPointer.restype = integer
    x.XQueryTree.argtypes = [
        ptr, wid, c.POINTER(wid), c.POINTER(wid), c.POINTER(ptr), c.POINTER(uint),
    ]
    x.XQueryTree.restype = integer
    x.XFree.argtypes = [ptr]
    x.XFree.restype = integer

    def sample(target):
        root, child, rx, ry, lx, ly, mask = (
            wid(), wid(), integer(), integer(), integer(), integer(), uint())
        assert x.XQueryPointer(frame.display, target, *(
            c.byref(value) for value in (root, child, rx, ry, lx, ly, mask)
        )), f"{phase}: private pointer sample failed"
        return root.value, child.value, (lx.value, ly.value), bool(mask.value & 0x100)

    root, _, position, held = sample(window)
    assert position == point, f"{phase}: pointer was at {position}, expected {point}"
    assert held == was_held, f"{phase}: Button1 held={held}, expected {was_held}"
    ancestor = window
    for _ in range(6):
        tree_root, parent, children, count = wid(), wid(), ptr(), uint()
        assert x.XQueryTree(frame.display, ancestor, *(
            c.byref(value) for value in (tree_root, parent, children, count)
        )), f"{phase}: window ancestry was unreadable"
        if children:
            x.XFree(children)
        assert tree_root.value == root and parent.value, f"{phase}: wrong native ancestor root"
        if parent.value == root:
            break
        ancestor = parent.value
    else:
        raise AssertionError(f"{phase}: unexpected native pointer ancestry depth")
    tracked_root, child, _, tracked_held = sample(root)
    assert (tracked_root, child, tracked_held) == (root, ancestor, held), (
        f"{phase}: frontmost window or Button1 state changed between X samples"
    )
    assert focused(window, pid), f"{phase}: browser changed focus while measuring pointer"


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
    child = None
    target_thread = None
    try:
        PHASE = "start the destination listener before launching the browser"
        target_thread = start(target)
        child = subprocess.Popen([binary, f"--start-url={base}{ORIGIN_KEYS[0]}"], env=env,
                                 stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL)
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
            assert focused(window, child.pid), f"{mode}: browser lost exact foreground ownership"
            bounds = frame.bounds(window)
            assert bounds == (WIDTH, HEIGHT, 24), f"{mode}: unexpected native bounds: {bounds}"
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
        failed_target = (Counter({FINAL: 1}), Counter({503: 1}))
        full_target = (Counter({FINAL: 2}), Counter({503: 1, 200: 1}))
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
        PHASE = "one empty 503 at the already-listening final path while sibling stays active"
        origin.release.set()
        assert origin.redirected.wait(8), "origin did not release the 302"
        assert target.error_sent.wait(8), "destination did not send the initial empty 503"
        assert destination_receipt(target) == failed_target, "wrong initial destination ledger"
        assert title("Retry Sibling Live 1")
        mouse(550, 450, "click")
        key("F2")
        wait(lambda: title("Retry Sibling Live 2"))
        assert native("neutral") and served(origin) == full_origin
        assert destination_receipt(target) == failed_target, "extra request while sibling active"

        PHASE = "identify browser-rendered HTTP ERROR 503 in the exact redirected tab"
        key("ctrl+1")
        wait(lambda: focused(window, child.pid) and not title("Retry Source") and
             native("load-button") == reload_paint and error_deck(frame, window))
        assert not title("Retry Sibling Live 2")
        assert native("neutral") and served(origin) == full_origin
        assert destination_receipt(target) == failed_target, "extra request on revealing the error"

        PHASE = "prove the ready endpoint does not recover on its own"
        point = (96, 59)
        started = time.monotonic_ns()
        milestones = {"start": started}

        def stamp(label):
            milestones[label] = time.monotonic_ns()

        def summary():
            with origin.lock:
                origin_hits = sorted(origin.hits.items())
            with target.lock:
                target_hits = sorted(target.hits.items())
                statuses = sorted(target.statuses.items())
                failure_arrival = target.first_request_ns
                success_arrival = target.first_success_ns
            timeline = dict(milestones)
            if failure_arrival is not None:
                timeline["initial destination GET"] = failure_arrival
            if success_arrival is not None:
                timeline["first successful destination GET"] = success_arrival
            elapsed = {key: (value - started) // 1_000_000 for key, value in timeline.items()}
            return (f"origin={origin_hits}; destination={target_hits}; statuses={statuses}; "
                    f"elapsed_ms={elapsed}")

        try:
            mouse(*point)
            pointer_receipt(frame, window, child.pid, point, False, "before enabling success")
            with target.lock:
                assert target.hits == failed_target[0] and target.statuses == failed_target[1]
                target.success_ready = True
                stamp("success ready on existing listener")
            # Observe a canary window even after the endpoint has recovered.
            # It covers the usual 1s/5s Chrome error retry intervals; it is not
            # an application-readiness wait, and any extra request fails.
            quiet_until = time.monotonic() + NO_CLICK_SECONDS
            while True:
                pointer_receipt(frame, window, child.pid, point, False, "no-click sample")
                assert destination_receipt(target) == failed_target, "extra destination GET without input"
                assert served(origin) == full_origin, "extra origin GET without input"
                remaining = quiet_until - time.monotonic()
                if remaining <= 0:
                    break
                time.sleep(min(0.20, remaining))
            assert native("load-button") == reload_paint and error_deck(frame, window), (
                "the Reload control or browser-rendered 503 changed without input")
            pointer_receipt(frame, window, child.pid, point, False, "end of no-click control")
            assert destination_receipt(target) == failed_target, "extra destination GET without input"
            assert served(origin) == full_origin, "extra origin GET without input"
            stamp("no-click control finished")

            PHASE = "press one real Reload on the exact owned native toolbar"
            stamp("press invoked")
            deliver(window, child.pid, "mousedown", 1)
            pointer_receipt(frame, window, child.pid, point, True, "press observed")
            stamp("press observed")

            PHASE = "observe the already-ready endpoint while physical Reload Button1 remains held"
            for index in range(5):
                pointer_receipt(frame, window, child.pid, point, True, f"hold sample {index + 1}")
                assert destination_receipt(target) == failed_target, (
                    "destination received an extra GET while Button1 was held")
                assert served(origin) == full_origin, "origin received an extra GET during hold"
                time.sleep(0.12)

            PHASE = "release that same physical Reload button once"
            pointer_receipt(frame, window, child.pid, point, True, "before release")
            assert destination_receipt(target) == failed_target, (
                "destination received an extra GET before Button1 release")
            assert served(origin) == full_origin, "origin ledger changed before Button1 release"
            stamp("release invoked")
            deliver(window, child.pid, "mouseup", 1)
            pointer_receipt(frame, window, child.pid, point, False, "release observed")
            stamp("release observed")

            PHASE = "observe the exact final page and verify native post-Reload request counts"
            wait(lambda: title("Retry Final Exact") and native("neutral"))
            stamp("recovered paint")
            assert served(origin) == full_origin, "manual Reload revisited the redirect origin"
            assert destination_receipt(target) == full_target, (
                "manual Reload did not make exactly one additional, successful final GET")
            with target.lock:
                arrival = target.first_success_ns
            assert arrival is not None, "missing timestamp for the sole final GET"
            assert arrival >= milestones["release invoked"], "final GET preceded release request"
        except (AssertionError, OSError, RuntimeError, subprocess.SubprocessError) as err:
            raise AssertionError(f"{type(err).__name__}: {err or 'input ownership'}; {summary()}") from err

        PHASE = "retain sibling document, close recovered tab, close native window"
        key("ctrl+2")
        wait(lambda: title("Retry Sibling Live 2"))
        mouse(550, 450, "click")
        key("F2")
        wait(lambda: title("Retry Sibling Live 3"))
        assert native("neutral") and served(origin) == full_origin
        assert destination_receipt(target) == full_target
        key("ctrl+1")
        wait(lambda: title("Retry Final Exact"))
        key("ctrl+w")
        wait(lambda: title("Retry Sibling Live 3"))
        assert native("neutral")
        key("alt+F4")
        assert child.wait(timeout=10) == 0
        assert served(origin) == full_origin and destination_receipt(target) == full_target
    finally:
        origin.release.set()
        if child is not None:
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
    print("Native redirected HTTP 503 stayed isolated; no passive or held retry, one exact final Reload, "
          "live sibling, and normal close verified.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, OSError, ValueError, RuntimeError, subprocess.SubprocessError) as err:
        sys.exit(f"Redirected recovery fixture stopped: {PHASE}: {err}")
