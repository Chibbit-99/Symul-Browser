#!/usr/bin/env python3
"""Witness real wide rail hover paint without clicking either rail control."""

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
LIGHT = (0xDEE1E6, 0xFFFFFF, 0xCFD3DA, 0xDADCE0)
DARK = (0x1F1F23, 0x35363A, 0x2B2C30, 0x3C4043)
CAPTIONS = {"/alpha": "Alpha Page", "/beta": "Beta Page"}
# Exact native screenshot at 900×620 and the identical current rail blob:
# edge y83, rows y91–122 / y127–158, selected Close x134–159.
# Probe clean interior blocks, away from labels and the painted ×.
ALPHA = (104, 102, 8, 8)
BETA = (104, 138, 8, 8)
ALPHA_END = (150, 113, 8, 5)
BETA_END = (150, 149, 8, 5)
PHASE = "isolated X11 setup"


class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        caption = CAPTIONS.get(self.path)
        valid = caption is not None and self.headers.get("Host") == (
            f"127.0.0.1:{self.server.server_port}"
        )
        with self.server.guard:
            self.server.ledger.append(self.path if valid else "unexpected")
        body = (
            '<!doctype html><meta charset="utf-8">'
            f'<title>{caption or "Unexpected"}</title>'
            '<meta http-equiv="Content-Security-Policy" '
            'content="default-src \'none\'; style-src \'unsafe-inline\'; img-src data:">'
            '<link rel="icon" href="data:,">'
            '<style>html{background:#17ac79}</style>'
        ).encode("ascii")
        self.send_response(200 if valid else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def exercise(binary, lib, base, frame, server, theme, ordinal):
    global PHASE
    PHASE = f"{theme}: owned native launch"
    canvas, selected, hover, close_hover = LIGHT if theme == "light" else DARK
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
    expected = ["/alpha", "/beta"] * (ordinal - 1)

    def start():
        try:
            matches = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                          "--name", r"^Symul \| Start$").splitlines()
            if len(matches) == 1 and matches[0].isdecimal():
                xid = int(matches[0])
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

        def keys(*items):
            deliver(xid, proc.pid, "key", "--clearmodifiers", *items)

        def move(x, y):
            deliver(xid, proc.pid, "mousemove", "--window", xid, x, y)

        def title(caption):
            return (focused(xid, proc.pid)
                    and xdo("getwindowname", xid) == f"Symul | {caption}")

        def matches(rect, color):
            values = frame.capture(xid, WIDTH, *rect)
            return all(pixel == color for row in values for pixel in row)

        def paint(caption, alpha, beta, close, other_end=None):
            try:
                wait(lambda: frame.bounds(xid) == (WIDTH, HEIGHT, 24)
                     and title(caption) and frame.chrome(xid, WIDTH, theme)
                     and matches(ALPHA, alpha) and matches(BETA, beta)
                     and matches(BETA_END, close)
                     and (other_end is None or matches(ALPHA_END, other_end)))
            except RuntimeError:
                # Only the four synthetic native fill samples; never log a URL,
                # title or screenshot from a potentially wrong foreground XID.
                if focused(xid, proc.pid) and frame.bounds(xid) == (WIDTH, HEIGHT, 24):
                    samples = tuple(f"{frame.pixel(xid, WIDTH, x, y):06x}"
                                    for x, y in ((105, 106), (105, 142),
                                                 (152, 151), (152, 115)))
                    print(f"Rail fill samples (Alpha, Beta, Beta end, Alpha end): {samples}",
                          file=sys.stderr)
                raise
            traffic()

        deliver(xid, proc.pid, "windowsize", xid, WIDTH, HEIGHT)
        wait(lambda: frame.bounds(xid) == (WIDTH, HEIGHT, 24))
        move(420, 338)

        PHASE = f"{theme}: visit two exact pages in the same window"
        for index, (route, caption) in enumerate(CAPTIONS.items()):
            if index:
                keys("ctrl+t")
                wait(lambda: title("Start"))
            keys("ctrl+l", "ctrl+a")
            deliver(xid, proc.pid, "type", "--clearmodifiers",
                    f"http://127.0.0.1:{server.server_port}{route}")
            keys("Return")
            wait(lambda: title(caption))
            expected.append(route)
            traffic()

        PHASE = f"{theme}: idle rail baseline"
        paint("Beta Page", canvas, selected, selected, canvas)
        PHASE = f"{theme}: Alpha hover, Beta remains active"
        move(105, 106)
        # No click: full inactive control tints while the selected row,
        # mounted page, real window focus, and request ledger do not change.
        paint("Beta Page", hover, selected, selected, hover)
        PHASE = f"{theme}: clear inactive hover by moving into content"
        move(420, 338)
        paint("Beta Page", canvas, selected, selected, canvas)

        PHASE = f"{theme}: Beta Close hover repaints only that control"
        move(152, 145)
        paint("Beta Page", canvas, selected, close_hover, canvas)
        PHASE = f"{theme}: Close hover leaves selection and restores on exit"
        move(420, 338)
        paint("Beta Page", canvas, selected, selected, canvas)
        PHASE = f"{theme}: prior page remains selectable without a reload"
        keys("ctrl+Tab")
        paint("Alpha Page", selected, canvas, canvas, selected)

        PHASE = f"{theme}: normal close of the exact live window"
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
    with tempfile.TemporaryDirectory(prefix="symul-rail-hover-", dir="/tmp") as tmp:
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
    print("Native vertical rail: both palettes restore after hover; active pages and requests stay unchanged.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, KeyError, OSError, ValueError, RuntimeError,
            subprocess.SubprocessError) as error:
        sys.exit(f"Could not prove native rail hover ({PHASE}; {type(error).__name__}).")
