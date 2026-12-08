#!/usr/bin/env python3
"""Exercise the existing live Symul appearance control on a dedicated Xvfb."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from importlib.util import module_from_spec, spec_from_file_location
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import threading


ROOT = Path(__file__).resolve().parent
SPEC = spec_from_file_location("omnibox_fixture", ROOT / "linux-omnibox-surface-fixture.py")
assert SPEC is not None and SPEC.loader is not None
native = module_from_spec(SPEC)
SPEC.loader.exec_module(native)

TITLES = {
    "/first": "Amber One", "/second": "Amber Two", "/primary": "Palette Primary",
    "/other": "Amber Other", "/secondary": "Palette Secondary",
}
BASE = 83  # The existing exact 900px concept toolbar edge.
WIDTH = 900
PALETTES = {"light": (0xFFFFFF, 0xE7DEF4), "dark": (0x24212F, 0x392E50)}


class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        title = TITLES.get(self.path)
        if self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}":
            title = None
        with self.server.guard:
            self.server.ledger.append(self.path if title else "unexpected")
        payload = (f"<meta charset=utf-8><title>{title or 'Unexpected'}</title>"
                   "<link rel=icon href=data:,>"
                   "<style>html,body{margin:0;background:#17ac79}</style>").encode("ascii")
        self.send_response(200 if title else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; img-src data:")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


def paint_phrase(rows, expected, invert=False):
    # Use the entire little synthetic text band, never write a screenshot.
    scale, width, height = 4, len(rows[0]), len(rows)
    def shade(px):
        r, g, b = (px >> 16) & 255, (px >> 8) & 255, px & 255
        gray = (r * 299 + g * 587 + b * 114) // 1000
        return 255 - gray if invert else gray
    canvas = b"".join(bytes(tone for px in row for tone in [shade(px)] * scale) * scale
                      for row in rows)
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7"],
        input=f"P5\n{width*scale} {height*scale}\n255\n".encode("ascii") + canvas,
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=True, timeout=4,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    )
    return re.sub("[^a-z0-9]", "", result.stdout.decode().casefold()) == expected


def suggestion_paint(frame, win, theme, states):
    plain, selected = PALETTES[theme]
    # Native layout is a 2px top inset, 28px rows, 2px gaps and a
    # 4px bottom inset. Sample interiors, each gap and both outer gutters.
    total = 2 + 28*len(states) + 2*(len(states)-1) + 4
    interior = [
        (2 + 30*index + 3, 22, selected if chosen else plain)
        for index, chosen in enumerate(states)
    ]
    gutters = (0, 1, total-4, total-3, total-2, total-1)
    gaps = tuple(point for i in range(len(states)-1) for point in (30*(i+1), 30*(i+1)+1))
    if not frame.chrome(win, WIDTH, theme):
        return False
    for x in (360, 720):
        pixels = frame.capture(win, WIDTH, x, BASE, 3, total)
        if any(set(pixels[y]) != {plain} for y in gutters + gaps):
            return False
        if any(any(set(scan) != {color} for scan in pixels[y:y+h]) for y, h, color in interior):
            return False
    for x in (4, WIDTH - 5):
        if any(scan != [plain] for scan in frame.capture(win, WIDTH, x, BASE, 1, total)):
            return False
    return frame.pixel(win, WIDTH, 450, BASE + total + 3) == native.GREEN


def exact_survivor(pid, survivor, retired):
    if survivor == retired or not all(0 < xid < 2**32 for xid in (survivor, retired)):
        return False
    try:
        native.xdo("getwindowgeometry", retired)
        return False
    except subprocess.CalledProcessError as exc:
        if exc.returncode != 1:
            return False
    except subprocess.SubprocessError:
        return False
    # A failed geometry probe is not enough: the same display must still
    # return the original, distinct survivor as the only owned visible client.
    try:
        visible = native.xdo("search", "--all", "--onlyvisible", "--pid", pid,
                             "--name", r"^Symul \|").splitlines()
        return visible == [str(survivor)] and native.owned(survivor, pid)
    except subprocess.SubprocessError:
        return False


def exercise(binary, lib, scratch, frame, server):
    private = scratch / "profile"
    private.mkdir(mode=0o700)
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": "light"}
    for key in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        path = private / key
        path.mkdir(mode=0o700)
        env[key] = str(path)
    p = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wanted = []

    def traffic():
        with server.guard:
            return server.ledger == wanted

    def title(win, name):
        return (native.focused(win, p.pid) and
                native.xdo("getwindowname", win) == "Symul | " + name)

    def route(win, *args):
        native.deliver(win, p.pid, *args)

    def key(win, *keys):
        route(win, "key", "--clearmodifiers", *keys)

    def draft(win, text):
        key(win, "ctrl+l", "ctrl+a")
        route(win, "type", "--clearmodifiers", text)

    def wait_current(win, name, check):
        return native.wait(lambda: title(win, name) and traffic() and check())

    def visible_start(exclude=None):
        try:
            ids = native.xdo("search", "--all", "--onlyvisible", "--pid", p.pid,
                             "--name", r"^Symul \| Start$").splitlines()
            if len(ids) != 1:
                return None
            win = int(ids[0])
            if 0 < win < 2**32 and win != exclude and native.owned(win, p.pid):
                return win
        except subprocess.SubprocessError:
            pass
        return None

    def foreground(win):
        assert native.owned(win, p.pid)
        native.xdo("windowactivate", "--sync", win)
        assert native.focused(win, p.pid)

    def resize(win):
        foreground(win)
        route(win, "windowsize", win, WIDTH, 620)
        native.wait(lambda: native.focused(win, p.pid) and frame.bounds(win) == (WIDTH, 620, 24))

    def visit(win, name):
        draft(win, f"http://127.0.0.1:{server.server_port}{name}")
        key(win, "Return")
        wanted.append(name)
        wait_current(win, TITLES[name], lambda: frame.chrome(win, WIDTH, "light"))

    def toggle(win, current, to, name):
        assert title(win, name) and traffic() and frame.chrome(win, WIDTH, current)
        key(win, "alt+f")
        # Require the real page edge to move behind the 102px owned menu,
        # and read the exact appearance control before any physical click.
        def menu_caption(theme):
            return (frame.pixel(win, WIDTH, 540, BASE + 101) != native.GREEN and
                    frame.pixel(win, WIDTH, 540, BASE + 104) == native.GREEN and
                    paint_phrase(frame.capture(win, WIDTH, 16, BASE + 73, 108, 22),
                                 "tabbar" + theme))
        wait_current(win, name, lambda: menu_caption(current))
        route(win, "mousemove", "--window", win, 70, BASE + 84)
        route(win, "click", 1)
        route(win, "mousemove", "--window", win, 450, 310)
        wait_current(win, name, lambda: menu_caption(to) and frame.chrome(win, WIDTH, to))
        key(win, "Escape")
        wait_current(win, name, lambda: frame.pixel(win, WIDTH, 540, BASE + 3) == native.GREEN)

    def suggest(win, name, theme, count):
        draft(win, "Amber")
        wait_current(win, name, lambda: suggestion_paint(frame, win, theme, [False]*count))
        key(win, "Down")
        wait_current(win, name, lambda: suggestion_paint(frame, win, theme, [True]+[False]*(count-1)))

    def calculator(win, name, theme):
        draft(win, "=7+4*2")
        def exact_result():
            return (suggestion_paint(frame, win, theme, [False]) and
                    paint_phrase(frame.capture(win, WIDTH, 8, BASE + 2, 150, 28),
                                 "result15", invert=(theme == "dark")))
        wait_current(win, name, exact_result)
        key(win, "Enter")
        wait_current(win, name, exact_result)
        key(win, "Escape", "Escape")
        wait_current(win, name, lambda: frame.pixel(win, WIDTH, 540, BASE + 3) == native.GREEN)

    phase = "owned primary and secondary windows"
    try:
        first = native.wait(visible_start)
        resize(first)
        visit(first, "/first")
        key(first, "ctrl+t")
        native.wait(lambda: title(first, "Start"))
        visit(first, "/second")
        key(first, "ctrl+t")
        native.wait(lambda: title(first, "Start"))
        visit(first, "/primary")
        # This ordinary shortcut is scoped to the focused live page.
        assert frame.pixel(first, WIDTH, 510, 320) == native.GREEN
        route(first, "mousemove", "--window", first, 510, 320)
        route(first, "click", 1)
        key(first, "ctrl+n")
        second = native.wait(lambda: visible_start(exclude=first))
        resize(second)
        visit(second, "/other")
        key(second, "ctrl+t")
        native.wait(lambda: title(second, "Start"))
        visit(second, "/secondary")
        foreground(first)

        phase = "light suggestions and calculator before toggling"
        suggest(first, TITLES["/primary"], "light", 2)
        calculator(first, TITLES["/primary"], "light")
        phase = "real menu toggles dark without navigation"
        toggle(first, "light", "dark", TITLES["/primary"])
        phase = "dark suggestions and calculator in the same owner"
        suggest(first, TITLES["/primary"], "dark", 2)
        calculator(first, TITLES["/primary"], "dark")
        phase = "independent normal window stays light"
        foreground(second)
        suggest(second, TITLES["/secondary"], "light", 1)
        key(second, "Return")
        wait_current(second, TITLES["/other"], lambda: frame.chrome(second, WIDTH, "light"))

        phase = "secondary closes while the distinct owned primary survives"
        key(second, "alt+F4")
        native.wait(lambda: p.poll() is None and traffic() and exact_survivor(p.pid, first, second))
        phase = "original dark primary returns to the foreground and input focus"
        assert p.poll() is None and native.owned(first, p.pid) and traffic()
        native.xdo("windowactivate", "--sync", first)
        wait_current(first, TITLES["/primary"], lambda: frame.chrome(first, WIDTH, "dark"))

        phase = "surviving primary restores light through the real menu"
        toggle(first, "dark", "light", TITLES["/primary"])
        phase = "surviving primary paints light suggestions and selects the first tab"
        suggest(first, TITLES["/primary"], "light", 2)
        key(first, "Return")
        wait_current(first, TITLES["/first"], lambda: frame.chrome(first, WIDTH, "light"))
        assert traffic() and native.owned(first, p.pid)
        phase = "surviving primary closes normally without extra requests"
        key(first, "alt+F4")
        assert p.wait(timeout=native.TIMEOUT) == 0 and traffic()
    except (AssertionError, OSError, ValueError, RuntimeError, subprocess.SubprocessError) as e:
        raise RuntimeError("unverified native palette phase: " + phase) from e
    finally:
        native.close_child(p)


def main(argv):
    native.assert_private_display()
    binary, lib = (Path(p).resolve(strict=True) for p in argv)
    assert binary.name == "symul" and os.access(binary, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    assert (lib.parent / "locales").is_dir()
    with tempfile.TemporaryDirectory(prefix="symul-address-palette-", dir="/tmp") as tmp:
        scratch = Path(tmp)
        ready = scratch / "wm.ready"
        wm = subprocess.Popen([sys.executable, "-IB", ROOT / "linux-offline-x11-ready.py",
                               "start", ready, "/usr/bin/openbox"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                              stdin=subprocess.DEVNULL)
        try:
            native.wait(lambda: ready.exists() and ready.stat().st_size > 0)
            owner = ready.read_text(encoding="ascii").strip()
            assert re.fullmatch(r"[1-9][0-9]{0,9}", owner)
            subprocess.run([sys.executable, "-IB", ROOT / "linux-offline-x11-ready.py",
                            "verify", owner], check=True, timeout=4,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            frame = native.NativeFrame()
            try:
                with ThreadingHTTPServer(("127.0.0.1", 0), Source) as server:
                    server.ledger, server.guard = [], threading.Lock()
                    thread = threading.Thread(target=server.serve_forever, daemon=True)
                    thread.start()
                    try:
                        exercise(binary, lib, scratch, frame, server)
                    finally:
                        server.shutdown()
                        thread.join(timeout=2)
            finally:
                frame.close()
        finally:
            native.close_child(wm)
    print("Native address suggestions and calculator followed the existing per-window palette toggle.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except RuntimeError as exc:
        if str(exc).startswith("unverified native palette phase: "):
            sys.exit(str(exc))
        sys.exit("Native address palette fixture did not verify its isolated environment.")
    except (AssertionError, KeyError, OSError, ValueError, subprocess.SubprocessError):
        sys.exit("Native address palette fixture did not verify its isolated environment.")
