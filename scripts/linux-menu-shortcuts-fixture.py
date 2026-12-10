#!/usr/bin/env python3
"""Read-only native Shortcut Help acceptance on an authenticated private Xvfb."""

from contextlib import redirect_stdout
import hashlib
from http.server import BaseHTTPRequestHandler
import io
import os
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
STOCK = "linux-omnibox-surface-fixture.py"
# Only the reviewed scoped harness at 3dff3b7 and #305's d51b61c are accepted.
# Its test page is not shared: #305 deliberately changes page palette behavior.
HOST_BLOBS = {
    "f9ded4e5731043ebdbdb443223f8fd0dee8ab4f4",
    "5f9baee54a38658bf881d7ddae2137ef5497fd40",
}
WM_BLOB = "8c015722c4a8f43ece84512565bf9eeb2183bb6a"
WIDTH, HEIGHT = 1120, 620
NARROW = 320
SUMMARY_LABELS = re.compile(
    r"^keyboardshortcuts.*address.*newtab.*closetab.*reopentab.*nexttab.*find$"
)
PHASE = "authenticate helpers and owned Xvfb"


def exact(name, blobs):
    script = (HERE / name).read_bytes()
    assert hashlib.sha1(f"blob {len(script)}\0".encode() + script).hexdigest() in blobs
    return script


def load_helpers():
    exact("linux-offline-x11-ready.py", {WM_BLOB})
    code = exact(STOCK, HOST_BLOBS)
    scope = {"__file__": str(HERE / STOCK), "__name__": "owned_shortcut_fixture"}
    exec(compile(code, scope["__file__"], "exec"), scope)
    return scope


class Source(BaseHTTPRequestHandler):
    """Only a fixed-green, action-free loopback page for this menu fixture."""

    def log_message(self, *_):
        return

    def do_GET(self):
        host = f"127.0.0.1:{self.server.server_port}"
        valid = self.path == "/paint" and self.headers.get_all("Host") == [host]
        with self.server.guard:
            self.server.ledger.append("paint" if valid else "unexpected")
        body = (b'<!doctype html><meta charset=utf-8><title>Omnibox Fixture</title>'
                b'<meta http-equiv="Content-Security-Policy" content="default-src '
                b"'none'; style-src 'unsafe-inline'; img-src data:\">"
                b'<link rel="icon" href="data:,"><style>html{background:#17ac79}</style>')
        self.send_response(200 if valid else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def normalized(text):
    return re.sub(r"[^a-z0-9]", "", text.casefold())


def summary_painted(frame, xid, top, theme):
    pixels = frame.capture(xid, WIDTH, 8, top, WIDTH - 16, 32)
    rows, scale, pad = [], 4, 16
    width = scale * len(pixels[0]) + pad * 2
    margin = b"\xff" * width
    rows.extend([margin] * pad)
    for row in pixels:
        expanded = bytearray(b"\xff" * pad)
        for pixel in row:
            light = (77 * (pixel >> 16) + 150 * ((pixel >> 8) & 255) + 29 * (pixel & 255)) >> 8
            value = light if theme == "light" else 255 - light
            expanded.extend(bytes([value]) * scale)
        expanded.extend(b"\xff" * pad)
        rows.extend([expanded] * scale)
    rows.extend([margin] * pad)
    image = (f"P5\n{width} {len(rows)}\n255\n".encode() + b"".join(rows))
    got = subprocess.run(
        ["/usr/bin/tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7", "--dpi", "300"],
        input=image, capture_output=True, check=True, timeout=4,
        env={"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8", "OMP_THREAD_LIMIT": "1"},
    ).stdout.decode("utf-8")
    # OCR checks every painted caption in order; source pins the literals and
    # physical input below independently checks the actual tab accelerators.
    return SUMMARY_LABELS.fullmatch(normalized(got)) is not None


def exercise(binary, lib, base, frame, server, theme, count):
    global PHASE
    h = HELPERS
    wait, xdo, owned, focused, deliver = (h[k] for k in ("wait", "xdo", "owned", "focused", "deliver"))
    home = base / theme
    home.mkdir(mode=0o700)
    env = {
        "PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
        "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
        "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
        "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": theme,
    }
    for key in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        directory = home / key
        directory.mkdir(mode=0o700)
        env[key] = str(directory)
    with subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL) as proc:
        try:
            def startup():
                try:
                    match = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                                "--name", r"^Symul \| Start$").splitlines()
                    if len(match) == 1 and match[0].isdecimal():
                        xid = int(match[0])
                        return xid if 0 < xid < 2**32 and owned(xid, proc.pid) else None
                except subprocess.SubprocessError:
                    return None
                return None

            PHASE = f"{theme}: start one exact owned loopback tab"
            xid = wait(startup)
            assert owned(xid, proc.pid)
            xdo("windowactivate", "--sync", xid)

            def keys(*sequence):
                deliver(xid, proc.pid, "key", "--clearmodifiers", *sequence)

            def title(caption):
                return focused(xid, proc.pid) and xdo("getwindowname", xid) == caption

            def resize(width, height=HEIGHT):
                deliver(xid, proc.pid, "windowsize", xid, width, height)
                wait(lambda: focused(xid, proc.pid) and
                     frame.bounds(xid) == (width, height, 24))

            def edge(width):
                if not title(h["FIXTURE_TITLE"]) or frame.bounds(xid) != (width, HEIGHT, 24):
                    return None
                rail = 252 if width >= 720 else 0
                edges = []
                for offset in (rail + 4, width - 12):
                    stripe = frame.capture(xid, width, offset, 42, 8, 325)
                    solid = [all(pixel == h["GREEN"] for pixel in row) for row in stripe]
                    begin = next((i for i in range(300) if all(solid[i:i + 12])), None)
                    if begin is None or not all(solid[-12:]):
                        return None
                    edges.append(42 + begin)
                return edges[0] if edges[0] == edges[1] else None

            def traffic():
                with server.guard:
                    assert server.ledger == ["paint"] * count

            resize(WIDTH)
            keys("ctrl+l", "ctrl+a")
            deliver(xid, proc.pid, "type", "--clearmodifiers",
                    f"http://127.0.0.1:{server.server_port}/paint")
            keys("Return")
            wait(lambda: title(h["FIXTURE_TITLE"]))
            traffic()

            PHASE = f"{theme}: find the exact read-only summary in owned wide Menu chrome"
            baseline = wait(lambda: edge(WIDTH))
            keys("alt+f")
            expanded = wait(lambda: (n := edge(WIDTH)) and n - baseline >= 128 and n)
            wait(lambda: title(h["FIXTURE_TITLE"]) and edge(WIDTH) == expanded and
                 summary_painted(frame, xid, baseline, theme))
            PHASE = f"{theme}: passive hint ignores owned pointer activation"
            deliver(xid, proc.pid, "mousemove", "--window", xid, 52, baseline + 16)
            deliver(xid, proc.pid, "click", 1)
            assert focused(xid, proc.pid) and edge(WIDTH) == expanded
            traffic()

            PHASE = f"{theme}: hide only the extra row immediately below its width threshold"
            resize(WIDTH - 1)
            wait(lambda: edge(WIDTH - 1) == expanded - 32)
            resize(WIDTH)
            wait(lambda: edge(WIDTH) == expanded and summary_painted(frame, xid, baseline, theme))
            keys("Escape")
            wait(lambda: edge(WIDTH) == baseline)
            keys("Return")
            wait(lambda: edge(WIDTH) == expanded)
            keys("Escape")
            wait(lambda: edge(WIDTH) == baseline)
            traffic()

            PHASE = f"{theme}: preserve compact Menu geometry and Escape/Return focus"
            resize(NARROW)
            narrow = wait(lambda: edge(NARROW))
            keys("alt+f")
            narrow_menu = wait(lambda: (n := edge(NARROW)) and 98 <= n - narrow <= 106 and n)
            keys("Escape")
            wait(lambda: edge(NARROW) == narrow)
            keys("Return")
            wait(lambda: edge(NARROW) == narrow_menu)
            keys("Escape")
            wait(lambda: edge(NARROW) == narrow)

            PHASE = f"{theme}: advertised Ctrl+T and Ctrl+Tab keep real behavior"
            keys("ctrl+t")
            wait(lambda: title("Symul | Start"))
            keys("ctrl+Tab")
            wait(lambda: title(h["FIXTURE_TITLE"]))
            traffic()

            PHASE = f"{theme}: close the real owner normally"
            keys("alt+F4")
            assert proc.wait(timeout=h["TIMEOUT"]) == 0
            traffic()
        finally:
            h["close_child"](proc)


if __name__ == "__main__":
    try:
        HELPERS = load_helpers()
        HELPERS["exercise"] = exercise
        HELPERS["Source"] = Source
        with redirect_stdout(io.StringIO()):
            HELPERS["main"](sys.argv[1:])
    except (AssertionError, KeyError, OSError, RuntimeError, ValueError, subprocess.SubprocessError):
        sys.exit(f"Native Shortcut Help fixture stopped: {PHASE}")
    print("Shortcut Help captions, inert pointer input, unchanged compact focus, real tab "
          "keys, exact local ledger and normal close verified in both palettes.")
