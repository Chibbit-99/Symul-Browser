#!/usr/bin/env python3
"""Witness the real 900px toolbar paint and same-document native history."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import re
import runpy
import subprocess
import sys
import tempfile
import threading


HERE = Path(__file__).resolve().parent
H = runpy.run_path(str(HERE / "linux-omnibox-surface-fixture.py"))
NativeFrame, wait, xdo = H["NativeFrame"], H["wait"], H["xdo"]
owned, focused, deliver = H["owned"], H["focused"], H["deliver"]
WIDTH, HEIGHT = 900, 620
CENTERS = (24, 60, 96, 132)
TEXT = {"light": 0x202124, "dark": 0xE8EAED}
PHASE = "isolated X11 setup"


class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        valid = self.path == "/paint" and self.headers.get("Host") == (
            f"127.0.0.1:{self.server.server_port}"
        )
        with self.server.guard:
            self.server.ledger.append("paint" if valid else "unexpected")
        body = (
            b'<!doctype html><meta charset="utf-8"><title>Glyph One</title>'
            b'<meta http-equiv="Content-Security-Policy" content="default-src '
            b"'none'; style-src 'unsafe-inline'; img-src data:; script-src 'nonce-Glyph4Test'\">"
            b'<link rel="icon" href="data:,"><style>html{background:#17ac79}</style>'
            b'<script nonce="Glyph4Test">'
            b'function title(){document.title=location.hash==="#next"?"Glyph Two":"Glyph One";}'
            b'addEventListener("hashchange",title);title();</script>'
        )
        self.send_response(200 if valid else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def rgb(pixel):
    return ((pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255)


def glyph(frame, xid, center, canvas, text, minimum):
    background = rgb(canvas)
    full = max(abs(a - b) for a, b in zip(background, rgb(text)))
    rows = frame.capture(xid, WIDTH, center - 10, 49, 20, 20)
    peak, ink = 0, []
    for y, row in enumerate(rows):
        for x, pixel in enumerate(row):
            delta = max(abs(a - b) for a, b in zip(rgb(pixel), background))
            peak = max(delta, peak)
            if delta >= (full * minimum + 99) // 100:
                ink.append((x, y))
    if not ink:
        return None
    x0, x1 = min(x for x, _ in ink), max(x for x, _ in ink)
    y0, y1 = min(y for _, y in ink), max(y for _, y in ink)
    return (x1 - x0 + 1, y1 - y0 + 1, x0 + x1, y0 + y1, 100 * peak // full)


def qualifies(stats, minimum, enabled):
    if stats is None:
        return False
    wide, high, sum_x, sum_y, peak = stats
    return (minimum[0] <= wide <= 18 and minimum[1] <= high <= 18
            and 14 <= sum_x <= 24 and 13 <= sum_y <= 25
            and ((peak >= 72) if enabled else (23 <= peak <= 43)))


def exercise(binary, lib, base, frame, server, theme, ordinal):
    global PHASE
    PHASE = f"{theme}: ordinary owned browser"
    canvas, text = H["TOOLBAR"][theme], TEXT[theme]
    home = base / theme
    home.mkdir(mode=0o700)
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": theme}
    for key in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        folder = home / key
        folder.mkdir(mode=0o700)
        env[key] = str(folder)
    proc = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    expected = ["paint"] * (ordinal - 1)

    def start():
        try:
            hits = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                       "--name", r"^Symul \| Start$").splitlines()
            if len(hits) == 1 and hits[0].isdecimal():
                xid = int(hits[0])
                if 0 < xid < 2**32 and owned(xid, proc.pid):
                    return xid
        except subprocess.SubprocessError:
            pass
        return None

    def traffic():
        with server.guard:
            if server.ledger != expected:
                raise RuntimeError("the exact controlled request ledger changed")

    try:
        xid = wait(start)
        xdo("windowactivate", "--sync", xid)
        deliver(xid, proc.pid, "windowsize", xid, WIDTH, HEIGHT)
        wait(lambda: frame.bounds(xid) == (WIDTH, HEIGHT, 24))

        def move(x, y):
            deliver(xid, proc.pid, "mousemove", "--window", xid, x, y)

        def keys(*items):
            deliver(xid, proc.pid, "key", "--clearmodifiers", *items)

        def title(caption):
            return (focused(xid, proc.pid)
                    and xdo("getwindowname", xid) == f"Symul | {caption}")

        def chrome(caption):
            if not title(caption) or frame.bounds(xid) != (WIDTH, HEIGHT, 24):
                return False
            if caption == "Start":
                return (frame.pixel(xid, WIDTH, 251, 265) == H["RAIL"][theme]
                        and frame.pixel(xid, WIDTH, 150, 48) == canvas)
            return frame.chrome(xid, WIDTH, theme)

        def paint(caption, expected_states):
            stats = None

            def exact():
                nonlocal stats
                if not chrome(caption):
                    return False
                stats = tuple(glyph(frame, xid, x, canvas, text, 12 if enabled else 8)
                              for x, enabled in zip(CENTERS, expected_states))
                sizes = ((10, 8), (10, 8), (9, 9), (12, 11))
                return all(qualifies(measured, size, enabled)
                           for measured, size, enabled in zip(stats, sizes, expected_states))

            try:
                wait(exact)
            except RuntimeError:
                print(f"Owned toolbar glyph bounds / centering / peak: {stats}", file=sys.stderr)
                raise
            traffic()

        def navigate(suffix):
            keys("ctrl+l", "ctrl+a")
            deliver(xid, proc.pid, "type", "--clearmodifiers",
                    f"http://127.0.0.1:{server.server_port}/paint{suffix}")
            keys("Return")

        move(420, 345)
        PHASE = f"{theme}: Start has both direction buttons disabled but visibly painted"
        paint("Start", (False, False, True, True))
        PHASE = f"{theme}: first real owned page"
        navigate("")
        expected.append("paint")
        wait(lambda: chrome("Glyph One"))
        traffic()

        PHASE = f"{theme}: same mounted document gets a second history entry"
        navigate("#next")
        paint("Glyph Two", (True, False, True, True))

        def physical(expected_caption, states, center):
            # Only click a proven old, positioned, enabled native toolbar
            # control on the current owned source window. No guessed click.
            paint(expected_caption, states)
            move(center, 59)
            if not chrome(expected_caption):
                raise RuntimeError("lost current owned source before click")
            deliver(xid, proc.pid, "click", "1")
            move(420, 345)

        PHASE = f"{theme}: painted Back returns without navigation traffic"
        physical("Glyph Two", (True, False, True, True), CENTERS[0])
        # Back can remain enabled because the internal Start entry still
        # precedes the loopback document; only Forward must switch on.
        wait(lambda: chrome("Glyph One"))
        def forward_enabled():
            return (chrome("Glyph One")
                    and qualifies(glyph(frame, xid, CENTERS[1], canvas, text, 12), (10, 8), True))

        wait(forward_enabled)
        traffic()
        # Establish the entire strip before selecting the Forward target:
        # accepting either legitimately supported Back initial history state.
        back = glyph(frame, xid, CENTERS[0], canvas, text, 8)
        if qualifies(back, (10, 8), True) == qualifies(back, (10, 8), False):
            raise RuntimeError("the actual Back button state remained ambiguous")

        PHASE = f"{theme}: painted Forward returns to the same mounted document"
        physical("Glyph One", (qualifies(back, (10, 8), True), True, True, True), CENTERS[1])
        paint("Glyph Two", (True, False, True, True))

        PHASE = f"{theme}: actual address focus and draft remain native"
        idle = frame.ring(xid)
        keys("ctrl+l")
        wait(lambda: chrome("Glyph Two") and frame.ring(xid) != idle)
        deliver(xid, proc.pid, "type", "--clearmodifiers", "Paint Draft")
        wait(lambda: chrome("Glyph Two") and frame.draft(xid))
        keys("Escape")
        wait(lambda: chrome("Glyph Two") and frame.ring(xid) == idle)
        traffic()

        PHASE = f"{theme}: close the exact owned browser normally"
        keys("alt+F4")
        if proc.wait(timeout=H["TIMEOUT"]) != 0:
            raise RuntimeError("owned browser did not close normally")
        traffic()
    finally:
        H["close_child"](proc)


def main(argv):
    H["assert_private_display"]()
    binary, lib = (Path(path).resolve(strict=True) for path in argv)
    assert binary.name == "symul" and os.access(binary, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    assert (lib.parent / "locales").is_dir()
    ready_script = HERE / "linux-offline-x11-ready.py"
    with tempfile.TemporaryDirectory(prefix="symul-toolbar-glyphs-", dir="/tmp") as tmp:
        scratch = Path(tmp)
        ready = scratch / "wm.ready"
        wm = subprocess.Popen([sys.executable, "-IB", ready_script,
                               "start", ready, "/usr/bin/openbox"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                              stdin=subprocess.DEVNULL)
        try:
            wait(lambda: ready.exists() and ready.stat().st_size > 0)
            owner = ready.read_text(encoding="ascii").strip()
            assert re.fullmatch(r"[1-9][0-9]{0,9}", owner)
            verify = [sys.executable, "-IB", ready_script, "verify", owner]
            subprocess.run(verify, check=True, timeout=4,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            frame = NativeFrame()
            try:
                with ThreadingHTTPServer(("127.0.0.1", 0), Source) as server:
                    server.ledger, server.guard = [], threading.Lock()
                    thread = threading.Thread(target=server.serve_forever, daemon=True)
                    thread.start()
                    try:
                        for ordinal, theme in enumerate(("light", "dark"), 1):
                            exercise(binary, lib, scratch, frame, server, theme, ordinal)
                    finally:
                        server.shutdown()
                        thread.join(timeout=2)
            finally:
                frame.close()
            subprocess.run(verify, check=True, timeout=4,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        finally:
            H["close_child"](wm)
    print("Native toolbar: centered glyphs, disabled arrows, real Back/Forward and no extra requests.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, KeyError, OSError, ValueError, RuntimeError,
            subprocess.SubprocessError) as error:
        sys.exit(f"Could not prove native toolbar glyphs ({PHASE}; {type(error).__name__}).")
