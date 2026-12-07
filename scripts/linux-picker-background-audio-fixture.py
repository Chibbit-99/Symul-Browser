#!/usr/bin/env python3
"""Native highlighted-background audio control, disposable loopback only."""

from contextlib import ExitStack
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
P = runpy.run_path(str(HERE / "linux-picker-endpoints-fixture.py"))
H = P["H"]
OPTICAL = runpy.run_path(str(HERE / "linux-history-text.py"))["optical_line"]
wait, xdo, owned, focused, deliver = (H[k] for k in ("wait", "xdo", "owned", "focused", "deliver"))
BLUE, SELECTED = 0x0B57D0, 0xE7DEF4
ROWS = {"/amber": "Amber Signal", "/cedar": "Cedar Signal",
        "/boreal": "Boreal Active", "/side": "Side Window"}
PHASE = "authenticate private native fixture"


class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        valid = self.path in ROWS and self.headers.get("Host") == (
            f"127.0.0.1:{self.server.server_port}"
        )
        with self.server.guard:
            self.server.ledger.append(self.path if valid else "unexpected")
        title = ROWS.get(self.path, "Unexpected")
        source = (
            f'<!doctype html><meta charset="utf-8"><title>{title}</title>'
            '<link rel="icon" href="data:,"><meta http-equiv="Content-Security-Policy" '
            'content="default-src \'none\'; style-src \'unsafe-inline\'; img-src data:; '
            'script-src \'nonce-audioBody\'">'
            '<style>html,body{margin:0;width:100%;height:100%;background:#17ac79}</style>'
            '<body tabindex="0"><script nonce="audioBody">'
            'const t=document.title;document.addEventListener("keydown",e=>{'
            'if(!e.isTrusted||e.repeat||e.altKey||e.ctrlKey||e.shiftKey||e.metaKey||'
            'e.target!==document.body||document.activeElement!==document.body)return;'
            'if(e.key==="b")document.title=t+" Body";if(e.key==="v")document.title=t;'
            '});</script>'
        ).encode("ascii")
        self.send_response(200 if valid else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(source)))
        self.end_headers()
        self.wfile.write(source)


def exercise(browser, lib, root, frame, server, width):
    global PHASE
    def phase(name):
        global PHASE
        PHASE = f"{name} at {width}px"

    phase("ordinary browser startup")
    home = root / str(width)
    home.mkdir(mode=0o700)
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": "light"}
    for name in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                 "XDG_RUNTIME_DIR", "XDG_STATE_HOME"):
        folder = home / name
        folder.mkdir(mode=0o700)
        env[name] = str(folder)
    proc = subprocess.Popen([browser], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    expected, baseline = [], len(server.ledger)
    def traffic():
        with server.guard:
            assert server.ledger[baseline:] == expected

    def title(win, caption):
        return owned(win, proc.pid) and xdo("getwindowname", win) == f"Symul | {caption}"

    def start():
        try:
            wins = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                       "--name", r"^Symul \| Start$").splitlines()
            if len(wins) == 1 and wins[0].isdecimal() and owned(int(wins[0]), proc.pid):
                return int(wins[0])
        except subprocess.SubprocessError:
            pass
        return None

    def keys(win, *sequence):
        deliver(win, proc.pid, "key", "--clearmodifiers", *sequence)

    def point(win, x, y):
        deliver(win, proc.pid, "mousemove", "--window", win, x, y)
        deliver(win, proc.pid, "click", "1")

    def write(win, value):
        deliver(win, proc.pid, "type", "--clearmodifiers", value)

    def resize(win, w=width, h=620):
        deliver(win, proc.pid, "windowsize", win, w, h)
        wait(lambda: frame.bounds(win) == (w, h, 24))

    def same(win, caption):
        return focused(win, proc.pid) and title(win, caption)

    def live_edge(win, caption):
        return P["green_edge"](frame, win, width) if same(win, caption) else None

    def launch_page(win, route):
        keys(win, "ctrl+l", "ctrl+a")
        write(win, f"http://127.0.0.1:{server.server_port}{route}")
        expected.append(route)
        keys(win, "Return")
        wait(lambda: same(win, ROWS[route]))
        traffic()

    def focus_body(win, caption):
        point(win, width//2, 420)
        keys(win, "b")
        wait(lambda: same(win, caption+" Body"))
        keys(win, "v")
        wait(lambda: same(win, caption))

    def native_audio(win, caption, marker):
        # Independent current-tab engine projection; not the new picker action.
        base = wait(lambda: live_edge(win, caption))
        keys(win, "alt+f")
        wait(lambda: (y if (y := live_edge(win, caption)) is not None and
                       98 <= y-base <= 106 else None))
        wait(lambda: same(win, caption) and
             P["text_tokens"](frame.capture(win, width, 248, base+7, 56, 22), 7) == [marker])
        keys(win, "Escape")
        wait(lambda: live_edge(win, caption) == base)
        traffic()

    def result(win, caption, base, row_number, legend, highlight=True, w=width, h=620):
        def exact():
            if not same(win, caption) or frame.bounds(win) != (w, h, 24):
                return False
            y = base+42+32*row_number
            if y+28 > h:
                return False
            painted = frame.capture(win, w, w-22, y, 1, 28)
            if any((r[0] == SELECTED) != highlight for r in painted):
                return False
            return OPTICAL(frame.capture(win, w, 8, y+3, 304, 22),
                           {**os.environ, "OMP_THREAD_LIMIT": "1"}) == legend
        wait(exact)
        traffic()

    def picker(win, caption, count):
        base = wait(lambda: live_edge(win, caption))
        keys(win, "ctrl+shift+a")
        wait(lambda: live_edge(win, caption) == base+44+32*count)
        return base

    def search_paint(win, caption, base, value, w=width, x=None):
        def exact():
            if not same(win, caption):
                return False
            left = x if x is not None else (8 if w < 720 else 150)
            rows = frame.capture(win, w, left, base+2, 96, 38)
            top = any(all(p == BLUE for p in row[10:88]) for row in rows[1:4])
            bottom = any(all(p == BLUE for p in row[10:88]) for row in rows[34:37])
            return (top and bottom and P["text_tokens"]([r[4:90] for r in rows[6:31]], 7)
                    == [value.lower()])
        wait(exact)
        traffic()

    def query(win, caption, base, value, count):
        write(win, value)
        search_paint(win, caption, base, value)
        wait(lambda: live_edge(win, caption) == base+44+32*count)
        traffic()

    try:
        win = wait(start)
        xdo("windowactivate", "--sync", win)
        resize(win)
        phase("three exact same-origin resident sources and one separate owned window")
        for j, path in enumerate(("/amber", "/cedar", "/boreal")):
            if j:
                keys(win, "ctrl+t")
                wait(lambda: same(win, "Start"))
            launch_page(win, path)
        focus_body(win, "Boreal Active")
        keys(win, "ctrl+n")
        other = wait(start)
        assert other != win
        xdo("windowactivate", "--sync", other)
        resize(other)
        launch_page(other, "/side")
        native_audio(other, "Side Window", "mute")
        xdo("windowactivate", "--sync", win)

        phase("live Search owns a visible highlighted background row")
        base = picker(win, "Boreal Active", 3)
        query(win, "Boreal Active", base, "Signal", 2)
        result(win, "Boreal Active", base, 0, "amber signal")
        result(win, "Boreal Active", base, 1, "cedar signal", highlight=False)
        phase("one physical Search press mutes only exact background Amber")
        keys(win, "ctrl+shift+m")
        result(win, "Boreal Active", base, 0, "muted amber signal")
        result(win, "Boreal Active", base, 1, "cedar signal", highlight=False)
        keys(win, "Escape")
        wait(lambda: live_edge(win, "Boreal Active") == base)
        native_audio(win, "Boreal Active", "mute")
        xdo("windowactivate", "--sync", other)
        native_audio(other, "Side Window", "mute")
        xdo("windowactivate", "--sync", win)

        phase("independent current-tab CEF state on explicitly activated Amber")
        base = picker(win, "Boreal Active", 3)
        query(win, "Boreal Active", base, "Amber", 1)
        result(win, "Boreal Active", base, 0, "muted amber signal")
        keys(win, "Return")
        wait(lambda: same(win, "Amber Signal"))
        native_audio(win, "Amber Signal", "unmute")

        phase("typed live Search Ctrl+Shift+M on active row is consumed and inert")
        base = picker(win, "Amber Signal", 3)
        query(win, "Amber Signal", base, "Amber", 1)
        result(win, "Amber Signal", base, 0, "muted amber signal")
        keys(win, "ctrl+shift+m")
        time.sleep(0.18)
        result(win, "Amber Signal", base, 0, "muted amber signal")
        keys(win, "Escape")
        wait(lambda: live_edge(win, "Amber Signal") == base)
        native_audio(win, "Amber Signal", "unmute")

        phase("second deliberate background action unmutes same exact Amber")
        focus_body(win, "Amber Signal")
        keys(win, "ctrl+3")
        wait(lambda: same(win, "Boreal Active"))
        base = picker(win, "Boreal Active", 3)
        query(win, "Boreal Active", base, "Signal", 2)
        result(win, "Boreal Active", base, 0, "muted amber signal")
        keys(win, "ctrl+shift+m")
        result(win, "Boreal Active", base, 0, "amber signal")
        result(win, "Boreal Active", base, 1, "cedar signal", highlight=False)
        keys(win, "Return")
        wait(lambda: same(win, "Amber Signal"))
        native_audio(win, "Amber Signal", "mute")

        if width == 900:
            phase("short owned Search leaves an exact visible background state unchanged")
            focus_body(win, "Amber Signal")
            keys(win, "ctrl+3")
            wait(lambda: same(win, "Boreal Active"))
            base = picker(win, "Boreal Active", 3)
            query(win, "Boreal Active", base, "Amber", 1)
            result(win, "Boreal Active", base, 0, "amber signal")
            resize(win, 720, 300)
            result(win, "Boreal Active", base, 0, "amber signal", w=720, h=300)
            search_paint(win, "Boreal Active", base, "Amber", w=720, x=8)
            keys(win, "ctrl+shift+m")
            time.sleep(0.25)
            result(win, "Boreal Active", base, 0, "amber signal", w=720, h=300)
            search_paint(win, "Boreal Active", base, "Amber", w=720, x=8)
            keys(win, "Escape")
            resize(win)
            wait(lambda: live_edge(win, "Boreal Active") == base)
            native_audio(win, "Boreal Active", "mute")

        phase("two ordinary owners closed with the exact four navigation requests")
        xdo("windowactivate", "--sync", other)
        native_audio(other, "Side Window", "mute")
        keys(other, "alt+F4")
        wait(lambda: focused(win, proc.pid))
        keys(win, "alt+F4")
        assert proc.wait(timeout=12) == 0
        traffic()
    finally:
        H["close_child"](proc)


def main(args):
    H["assert_private_display"]()
    browser, lib = (Path(arg).resolve(strict=True) for arg in args)
    assert browser.name == "symul" and os.access(browser, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    assert (lib.parent / "locales").is_dir()
    with tempfile.TemporaryDirectory(prefix="symul-search-audio-", dir="/tmp") as folder, ExitStack() as stack:
        root = Path(folder)
        ready = root / "wm"
        wm = subprocess.Popen([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                               "start", ready, "/usr/bin/openbox"], stdin=subprocess.DEVNULL,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        stack.callback(H["close_child"], wm)
        wait(lambda: ready.exists() and ready.stat().st_size > 0)
        owner = ready.read_text(encoding="ascii").strip()
        assert re.fullmatch(r"[1-9][0-9]{0,9}", owner)
        subprocess.run([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                        "verify", owner], check=True, timeout=4,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        frame = H["NativeFrame"]()
        stack.callback(frame.close)
        server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Source))
        server.guard, server.ledger = threading.Lock(), []
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        stack.callback(worker.join, 2)
        stack.callback(server.shutdown)
        for width in (320, 900):
            exercise(browser, lib, root, frame, server, width)
    print("Native picker background audio: 320/900, per-tab CEF state, short/active no-op, independent window, exact ledger.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, OSError, KeyError, ValueError, RuntimeError, subprocess.SubprocessError):
        sys.exit(f"Native picker audio fixture did not prove: {PHASE}")
