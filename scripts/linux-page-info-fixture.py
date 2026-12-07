#!/usr/bin/env python3
"""Native read-only Page & app info; only disposable loopback data."""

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

HERE = Path(__file__).resolve().parent
H = runpy.run_path(str(HERE / "linux-omnibox-surface-fixture.py"))
P = runpy.run_path(str(HERE / "linux-picker-endpoints-fixture.py"))
GREEN, BLUE = 0x17AC79, 0x0B57D0
PHASE = "authenticate private display"


class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        exact = self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        ordinary = self.path == "/private-path?hidden=secret"
        failed = self.path == "/failed"
        route = self.server.name if exact and ordinary else ("failed" if exact and failed else "unexpected")
        with self.server.guard:
            self.server.ledger.append(route)
        title = {"Amber": "Amber", "Boreal": "Boreal", "failed": "Failed",
                 "unexpected": "Unexpected"}[route]
        html = (
            f'<!doctype html><meta charset="utf-8"><title>{title}</title>'
            '<link rel="icon" href="data:,"><meta http-equiv="Content-Security-Policy" '
            'content="default-src \'none\'; style-src \'unsafe-inline\'; img-src data:; '
            'script-src \'nonce-bodyFocus\'">'
            '<style>html,body{margin:0;width:100%;height:100%;background:#17ac79}</style>'
            '<body tabindex="0"><script nonce="bodyFocus">'
            'const t=document.title;document.addEventListener("keydown",e=>{'
            'if(!e.isTrusted||e.repeat||e.altKey||e.ctrlKey||e.shiftKey||e.metaKey||'
            'e.target!==document.body||document.activeElement!==document.body)return;'
            'if(e.key==="b")document.title=t+" Body";if(e.key==="v")document.title=t;'
            '});</script>'
        ).encode("ascii")
        self.send_response(200 if exact and ordinary else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(html)))
        self.end_headers()
        self.wfile.write(html)


def run(binary, lib, version, home, frame, width, amber, boreal):
    global PHASE
    PHASE = f"ordinary browser launch at {width}px"
    h = home / str(width)
    h.mkdir(mode=0o700)
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": "light"}
    for name in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME",
                 "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "XDG_STATE_HOME"):
        d = h / name
        d.mkdir(mode=0o700)
        env[name] = str(d)
    proc = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait, xdo, owned, focused = (H[k] for k in ("wait", "xdo", "owned", "focused"))
    expected = []
    baseline = len(amber.ledger)

    try:
        def traffic():
            with amber.guard:
                assert amber.ledger[baseline:] == expected

        def exact_title(win, title):
            return owned(win, proc.pid) and xdo("getwindowname", win) == f"Symul | {title}"

        def start():
            try:
                ids = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                          "--name", r"^Symul \| Start$").splitlines()
                if len(ids) == 1 and ids[0].isdecimal() and owned(int(ids[0]), proc.pid):
                    return int(ids[0])
            except subprocess.SubprocessError:
                pass
            return None

        def use(win, *args):
            H["deliver"](win, proc.pid, *args)

        def keys(win, *args):
            use(win, "key", "--clearmodifiers", *args)

        def activate(win):
            assert owned(win, proc.pid)
            xdo("windowactivate", "--sync", win)
            wait(lambda: focused(win, proc.pid))

        def resize(win):
            use(win, "windowsize", win, width, 620)
            wait(lambda: frame.bounds(win) == (width, 620, 24))

        def address(win, port, route, title):
            keys(win, "ctrl+l", "ctrl+a")
            use(win, "type", "--clearmodifiers", f"http://127.0.0.1:{port}{route}")
            keys(win, "Return")
            wait(lambda: exact_title(win, title))
            traffic()

        def edge(win, title):
            if not (focused(win, proc.pid) and exact_title(win, title)):
                return None
            if title != "Start":
                return P["green_edge"](frame, win, width)
            # Existing offline Start canvas; use two margin stripes, never
            # derive its geometry from the other window or the HTTP color.
            if frame.bounds(win) != (width, 620, 24):
                return None
            positions = (172 if width >= 720 else 4, width - 21)
            color = frame.pixel(win, width, positions[0], 608)
            if color not in (0xFFFFFF, 0x202124):
                return None
            result = []
            for x in positions:
                rows = frame.capture(win, width, x, 71, 4, 260)
                flat = [all(p == color for p in row) for row in rows]
                y = next((71+i for i in range(251) if all(flat[i:i+10])), None)
                if y is None or not all(p == color for r in
                                        frame.capture(win, width, x, 608, 4, 8) for p in r):
                    return None
                result.append(y)
            return result[0] if result[0] == result[1] else None

        def words(win, x, y, w, h):
            return P["text_tokens"](frame.capture(win, width, x, y, w, h), 7, "[a-z0-9]+")

        def open_menu(win, title):
            base = wait(lambda: edge(win, title))
            keys(win, "alt+f")
            menu = wait(lambda: (y if (y := edge(win, title)) is not None
                                and 98 <= y-base <= 106 else None))
            wait(lambda: words(win, 131, base+7, 102, 22) == ["page", "app", "info"])
            return base, menu

        def click_info(win, base):
            use(win, "mousemove", "--window", win, 182, base+17)
            use(win, "click", "1")

        def keyboard_info(win, base):
            # A real stock focus ring has complete blue top and side runs
            # inside the exact 112px About slot; do not press Return blindly.
            def ring():
                rows = frame.capture(win, width, 123, base, 119, 35)
                return (any(r.count(BLUE) >= 88 for r in rows[:6]) and
                        any(sum(rows[y][x] == BLUE for y in range(8, 26)) >= 12
                            for x in (*range(2, 8), *range(109, 117))))
            for _ in range(16):
                if focused(win, proc.pid) and ring():
                    keys(win, "Return")
                    return
                keys(win, "Tab")
            raise AssertionError("the exact info button never received stock focus")

        def info(win, title, menu, port=None):
            height = 32 + (28 if port is not None else 0)
            def exact():
                y = edge(win, title)
                if y != menu + height:
                    return False
                v = re.findall("[a-z0-9]+", f"Symul {version} Linux developer preview".lower())
                if words(win, 8, menu+1, 304, 28) != v:
                    return False
                return port is None or words(win, 8, menu+29, 304, 28) == [
                    "http", "address", "127", "0", "0", "1", str(port)]
            wait(exact)
            traffic()

        main = wait(start)
        activate(main)
        resize(main)
        PHASE = f"ordinary primary exact committed HTTP at {width}px"
        expected.append("Amber")
        address(main, amber.server_port, "/private-path?hidden=secret#fragment", "Amber")
        use(main, "mousemove", "--window", main, width//2, 420)
        use(main, "click", "1")
        keys(main, "b")
        wait(lambda: exact_title(main, "Amber Body"))
        keys(main, "v")
        wait(lambda: exact_title(main, "Amber"))
        keys(main, "ctrl+n")
        other = wait(start)
        assert other != main

        PHASE = f"other owner offline Start only shows app information at {width}px"
        activate(other)
        resize(other)
        base, menu = open_menu(other, "Start")
        click_info(other, base)
        info(other, "Start", menu)
        keys(other, "Escape")
        wait(lambda: edge(other, "Start") == base)

        PHASE = f"primary exact disclosed port and no path/query/fragment at {width}px"
        activate(main)
        base, menu = open_menu(main, "Amber")
        (click_info if width == 320 else keyboard_info)(main, base)
        info(main, "Amber", menu, amber.server_port)

        PHASE = f"secondary exact distinct disclosed port at {width}px"
        activate(other)
        expected.append("Boreal")
        address(other, boreal.server_port, "/private-path?hidden=secret#fragment", "Boreal")
        second_base, second_menu = open_menu(other, "Boreal")
        click_info(other, second_base)
        info(other, "Boreal", second_menu, boreal.server_port)

        PHASE = f"primary stays app-only after window loss until deliberate fresh reopen at {width}px"
        activate(main)
        info(main, "Amber", menu)
        click_info(main, base)
        wait(lambda: edge(main, "Amber") == menu)
        click_info(main, base)
        info(main, "Amber", menu, amber.server_port)
        keys(main, "Escape")
        wait(lambda: edge(main, "Amber") == base)

        PHASE = f"failed top-level response does not disclose an address at {width}px"
        expected.append("failed")
        address(main, amber.server_port, "/failed", "Failed")
        base, menu = open_menu(main, "Failed")
        click_info(main, base)
        info(main, "Failed", menu)
        keys(main, "Escape")
        wait(lambda: edge(main, "Failed") == base)

        PHASE = f"clean separate owners and exact request ledger at {width}px"
        activate(other)
        info(other, "Boreal", second_menu)
        keys(other, "Escape", "alt+F4")
        activate(main)
        keys(main, "alt+F4")
        assert proc.wait(timeout=12) == 0
        traffic()
    finally:
        H["close_child"](proc)


def main(argv):
    H["assert_private_display"]()
    binary, lib = (Path(x).resolve(strict=True) for x in argv[:2])
    version, = argv[2:]
    assert re.fullmatch(r"[0-9]+(?:\.[0-9]+){2}(?:-[a-z0-9.]+)?", version)
    assert binary.name == "symul" and os.access(binary, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    assert (lib.parent / "locales").is_dir()
    with tempfile.TemporaryDirectory(prefix="symul-page-info-", dir="/tmp") as tmp, ExitStack() as stack:
        home = Path(tmp)
        ready = home / "wm"
        wm = subprocess.Popen([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                               "start", ready, "/usr/bin/openbox"], stdin=subprocess.DEVNULL,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        stack.callback(H["close_child"], wm)
        H["wait"](lambda: ready.exists() and ready.stat().st_size > 0)
        owner = ready.read_text(encoding="ascii").strip()
        assert re.fullmatch(r"[1-9][0-9]{0,9}", owner)
        subprocess.run([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                        "verify", owner], check=True, timeout=4,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        frame = H["NativeFrame"]()
        stack.callback(frame.close)
        ledger, guard = [], threading.Lock()
        servers = []
        for name in ("Amber", "Boreal"):
            server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Source))
            server.name, server.ledger, server.guard = name, ledger, guard
            worker = threading.Thread(target=server.serve_forever, daemon=True)
            worker.start()
            stack.callback(worker.join, 2)
            stack.callback(server.shutdown)
            servers.append(server)
        for width in (320, 900):
            run(binary, lib, version, home, frame, width, *servers)
    print("Page & app info: native 320/900, exact owned HTTP ports, app-only Start/failure/deactivation, exact requests.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, OSError, KeyError, ValueError, RuntimeError, subprocess.SubprocessError):
        sys.exit(f"Page & app info fixture did not prove: {PHASE}")
