#!/usr/bin/env python3
"""Prospective native omnibox paint and draft witness on an isolated Linux Xvfb."""

from contextlib import contextmanager
import ctypes as c
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import threading
import time


GREEN = 0x17AC79
TOOLBAR = {"light": 0xFFFFFF, "dark": 0x35363A}
# Stock Ubuntu/CEF Light stays visibly distinct from a pure-white suggestion.
COMPACT_TOOLBAR = {"light": 0xF6F5F4, "dark": 0x35363A}
COMPACT_DARK_FOCUS = 0x8AB4F8
RAIL = {"light": 0xDEE1E6, "dark": 0x1F1F23}
FIXTURE_TITLE = "Symul | Omnibox Fixture"
TIMEOUT = 12
WITNESS_ERRORS = (AssertionError, KeyError, OSError, ValueError, RuntimeError,
                  subprocess.SubprocessError)
MATTE_ANCHORS = ((164, 42), (165, 42), (166, 43),
                 (164, 44), (164, 75), (165, 75))


class WitnessFailure(RuntimeError):
    pass


@contextmanager
def witness(theme, phase, diagnostic=None):
    # Only fixed test phase names, bounded match counts, and known exception
    # classes can leave this isolated fixture. Never print native IDs, raw
    # pixels, command lines, paths, page text, OCR output or host configuration.
    try:
        yield
    except WitnessFailure:
        raise
    except WITNESS_ERRORS as error:
        detail = ""
        if diagnostic is not None:
            try:
                detail = f" {diagnostic()}"
            except WITNESS_ERRORS:
                detail = " class=not-attested"
        raise WitnessFailure(
            f"theme={theme} phase={phase} error={type(error).__name__}{detail}"
        ) from None
    print(f"OMNIBOX_WITNESS passed theme={theme} phase={phase}", flush=True)


def wait(predicate):
    deadline = time.monotonic() + TIMEOUT
    while time.monotonic() < deadline:
        result = predicate()
        if result:
            return result
        time.sleep(0.12)
    raise RuntimeError("the current native witness did not settle")


def proc_args(pid):
    path = Path("/proc") / str(pid)
    assert path.stat().st_uid == os.geteuid()
    raw = (path / "cmdline").read_bytes()
    assert 0 < len(raw) <= 8192 and raw.endswith(b"\0")
    return raw[:-1].split(b"\0")


def assert_private_display():
    assert os.getuid() == os.geteuid() != 0 and os.getgid() == os.getegid()
    display = os.environ["DISPLAY"].split(".")[0]
    assert re.fullmatch(r":[0-9]{1,6}", display)
    auth = Path(os.environ["XAUTHORITY"]).resolve(strict=True)
    assert auth.stat().st_uid == os.geteuid() and stat.S_ISREG(auth.stat().st_mode)
    pid = os.getppid()
    for _ in range(5):
        assert pid > 1
        if any(Path(os.fsdecode(a)).name == "xvfb-run" for a in proc_args(pid)[:2]):
            children = (Path("/proc") / str(pid) / "task" / str(pid) / "children").read_text().split()
            assert len(children) <= 16
            exact = 0
            for child in children:
                try:
                    args = proc_args(int(child))
                except FileNotFoundError:
                    continue
                pairs = tuple(zip(args, args[1:]))
                if (Path(os.fsdecode(args[0])).name == "Xvfb"
                    and display.encode() in args and b"-listen" not in args
                    and (b"-nolisten", b"tcp") in pairs
                    and [Path(os.fsdecode(value)).resolve(strict=True)
                         for key, value in pairs if key == b"-auth"] == [auth]):
                    exact += 1
            assert exact == 1
            return
        now = (Path("/proc") / str(pid) / "stat").read_text().rsplit(")", 1)[1].split()
        pid = int(now[1])
    raise RuntimeError("not in the exact authenticated private Xvfb")


class NativeFrame:
    def __init__(self):
        self.x = c.CDLL("libX11.so.6")
        ptr, wid, i, u = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
        for name, args, result in (
            ("XOpenDisplay", [c.c_char_p], ptr),
            ("XCloseDisplay", [ptr], i),
            ("XGetGeometry", [ptr, wid, c.POINTER(wid), c.POINTER(i), c.POINTER(i),
                              *([c.POINTER(u)] * 4)], i),
            ("XGetImage", [ptr, wid, i, i, u, u, wid, i], ptr),
            ("XGetPixel", [ptr, i, i], wid),
            ("XDestroyImage", [ptr], i),
        ):
            fn = getattr(self.x, name)
            fn.argtypes, fn.restype = args, result
        self.display = self.x.XOpenDisplay(None)
        assert self.display

    def close(self):
        self.x.XCloseDisplay(self.display)

    def bounds(self, xid):
        root, gx, gy = c.c_ulong(), c.c_int(), c.c_int()
        width, height, border, depth = (c.c_uint() for _ in range(4))
        assert self.x.XGetGeometry(self.display, xid, *(c.byref(x) for x in (
            root, gx, gy, width, height, border, depth)))
        return width.value, height.value, depth.value

    def capture(self, xid, client, x, y, w, h):
        assert 0 <= x < x + w <= client and 0 <= y < y + h <= 620
        img = self.x.XGetImage(self.display, xid, x, y, w, h, c.c_ulong(-1).value, 2)
        assert img
        try:
            return [[self.x.XGetPixel(img, col, row) & 0xFFFFFF
                     for col in range(w)] for row in range(h)]
        finally:
            self.x.XDestroyImage(img)

    def pixel(self, xid, width, x, y):
        return self.capture(xid, width, x, y, 1, 1)[0][0]

    def chrome(self, xid, width, theme):
        if self.bounds(xid) != (width, 620, 24):
            return False
        color = TOOLBAR[theme]
        if width < 720:
            # These pixels are the untouched top inset of the legacy toolbar,
            # not the native text field, tab row, content, or OS decoration.
            return (self.pixel(xid, width, 12, 265) == GREEN
                    and all(self.pixel(xid, width, x, y) == COMPACT_TOOLBAR[theme]
                            for x in (3, width // 2, width - 4) for y in (2, 3, 4)))
        return (
            self.pixel(xid, width, 251, 265) == RAIL[theme]
            and self.pixel(xid, width, 252, 265) == GREEN
            and all(self.pixel(xid, width, x, 48) == color
                    for x in (150, 155, width - 157, width - 152))
        )

    def ring(self, xid):
        return self.pixel(xid, 900, 164, 59)

    def editor_matte(self, xid, theme):
        # Keep exact exterior anchors. On dark chrome, (166, 43) instead
        # lies on the native antialiased stroke; prove the local geometry
        # from the two exterior neighbors and the inward fill blend.
        anchors = ((164, 42), (165, 42), (166, 43),
                   (164, 44), (164, 75), (165, 75))
        toolbar = TOOLBAR[theme]
        if theme == "light":
            return all(self.pixel(xid, 900, x, y) == toolbar for x, y in anchors)

        fringe = (166, 43)
        exterior = tuple(point for point in anchors if point != fringe) + ((165, 43), (166, 42))
        if any(self.pixel(xid, 900, x, y) != toolbar for x, y in exterior):
            return False
        native_border, native_fill = 0xC7C7C7, 0xFFFFFF
        if self.ring(xid) != native_border or self.pixel(xid, 900, 620, 58) != native_fill:
            return False

        def is_native_blend(pixel, foreground):
            if pixel in {toolbar, foreground, 0xF6F5F4, native_fill}:
                return False

            def channels(color):
                return tuple((color >> shift) & 0xFF for shift in (16, 8, 0))

            background = channels(toolbar)
            ink, observed = channels(foreground), channels(pixel)
            # Exact per-channel source-over at one common partial alpha.
            # Cover high-precision and premultiplied 8-bit Skia rounding;
            # none of these admits an arbitrary RGB distance tolerance.
            for alpha in range(1, 255):
                source = tuple(alpha * value for value in ink)
                dest = tuple((255 - alpha) * value for value in background)
                nearest = tuple((s + d + 127) // 255 for s, d in zip(source, dest))
                premul = tuple((s + 127) // 255 + (d + 127) // 255 for s, d in zip(source, dest))
                fast = tuple((s + 255) // 256 + (d + 255) // 256 for s, d in zip(source, dest))
                if observed in (nearest, premul, fast):
                    return True
            return False

        return (is_native_blend(self.pixel(xid, 900, *fringe), native_border)
                and is_native_blend(self.pixel(xid, 900, 167, 44), native_fill))

    def matte_tally(self, xid, theme):
        toolbar = TOOLBAR[theme]
        pale, white, stock_border = 0xF6F5F4, 0xFFFFFF, 0xC7C7C7
        # Only classify blends when the independent in-field evidence still
        # attests the exact ordinary hosted native fill and idle center stroke.
        can_classify = (self.pixel(xid, 900, 620, 58) == white
                        and self.ring(xid) == stock_border)

        def near_source_over(pixel, bottom, top):
            def channels(color):
                return tuple((color >> shift) & 0xFF for shift in (16, 8, 0))

            observed, low, high = map(channels, (pixel, bottom, top))
            return any(all(abs(o - (lo * (255 - a) + hi * a + 127) // 255) <= 1
                           for o, lo, hi in zip(observed, low, high)) for a in range(1, 255))

        def classify(pixel):
            for color, name in ((toolbar, "toolbar"), (pale, "pale"), (white, "white")):
                if pixel == color:
                    return name
            if can_classify:
                if pixel == stock_border:
                    return "native-border"
                if near_source_over(pixel, toolbar, stock_border):
                    return "border-alpha"
                if near_source_over(pixel, toolbar, white):
                    return "field-alpha"
                if near_source_over(pixel, stock_border, white):
                    return "border-field"
            return "other"

        samples = [self.pixel(xid, 900, x, y) for x, y in MATTE_ANCHORS]
        details = []
        for number, ((x, y), sample) in enumerate(zip(MATTE_ANCHORS, samples), 1):
            if sample == toolbar:
                continue
            toward_center = 1 if y < 59 else -1
            points = ((x - 1, y), (x, y - toward_center), (x + 1, y + toward_center))
            left, outside, inside = (classify(self.pixel(xid, 900, xx, yy)) for xx, yy in points)
            # Anchor numbers index the fixed tuple above; only known paint
            # classes are emitted, never a raw color or image.
            details.append(f"a{number}={classify(sample)}:{left}:{outside}:{inside}")
        return (f"matte_toolbar={samples.count(toolbar)}/6 "
                f"matte_stock_light={samples.count(pale)}/6 "
                f"matte_native_white={samples.count(white)}/6 "
                f"stock_field_and_border={int(can_classify)} "
                f"anchor_class_left_outer_inner={','.join(details) or 'none'}")

    def compact_home_focus(self, xid, theme, focused):
        expected = COMPACT_DARK_FOCUS if focused and theme == "dark" else COMPACT_TOOLBAR[theme]
        # x=140 begins the fourth 38px legacy button; avoid the glyph and
        # native ring by taking pixels inside its top left area.
        return all(self.pixel(xid, 320, x, y) == expected
                   for x in (145, 146, 147) for y in (12, 13, 14))

    def draft(self, xid):
        data = bytearray()
        for row in self.capture(xid, 900, 168, 47, 240, 24):
            scan = bytes(channel for px in row for channel
                         in ((px >> 16) & 255, (px >> 8) & 255, px & 255) * 3)
            data.extend(scan * 3)
        ocr = subprocess.run(
            ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7"],
            input=b"P6\n720 72\n255\n" + data, capture_output=True, check=True, timeout=4,
            env={**os.environ, "OMP_THREAD_LIMIT": "1"},
        ).stdout.decode("utf-8")
        return re.sub("[^a-z]", "", ocr.lower()) == "paintdraft"


def xdo(*args):
    return subprocess.run(["xdotool", *map(str, args)], stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          timeout=4, check=True, text=True).stdout.strip()


def owned(xid, pid):
    return xdo("getwindowpid", xid) == str(pid)


def focused(xid, pid):
    try:
        return owned(xid, pid) and xdo("getactivewindow") == xdo("getwindowfocus", "-f") == str(xid)
    except subprocess.SubprocessError:
        return False


def deliver(xid, pid, *args):
    assert focused(xid, pid)
    xdo(*args)


class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        return

    def do_GET(self):
        valid = self.path == "/paint" and self.headers.get("Host") == (
            f"127.0.0.1:{self.server.server_port}"
        )
        with self.server.guard:
            self.server.ledger.append("paint" if valid else "unexpected")
        body = (b'<!doctype html><meta charset=utf-8><title>Omnibox Fixture</title>'
                b'<meta http-equiv="Content-Security-Policy" content="default-src '
                b"'none'; style-src 'unsafe-inline'; img-src data:\">"
                b'<link rel="icon" href="data:,"><style>html{background:#17ac79}'
                b'@media (prefers-color-scheme: dark){html{background:#b62676}}</style>')
        self.send_response(200 if valid else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def close_child(p):
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(timeout=4)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait(timeout=4)


def exercise(binary, lib, base, frame, server, theme, count):
    profile = base / theme
    profile.mkdir(mode=0o700)
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": theme}
    for var in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        path = profile / var
        path.mkdir(mode=0o700)
        env[var] = str(path)
    p = subprocess.Popen([binary], env=env, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)
    try:
        def start():
            try:
                ids = xdo("search", "--all", "--onlyvisible", "--pid", p.pid, "--name",
                          r"^Symul \| Start$").splitlines()
                if len(ids) == 1:
                    xid = int(ids[0])
                    if 0 < xid < 2**32 and owned(xid, p.pid):
                        return xid
            except subprocess.SubprocessError:
                pass
            return None

        with witness(theme, "exact-owned-start-900"):
            which = wait(start)
            assert owned(which, p.pid)
            xdo("windowactivate", "--sync", which)
            deliver(which, p.pid, "windowsize", which, 900, 620)
            wait(lambda: frame.bounds(which) == (900, 620, 24))
        with witness(theme, "actual-address-to-synthetic-site"):
            deliver(which, p.pid, "key", "--clearmodifiers", "ctrl+l", "ctrl+a")
            deliver(which, p.pid, "type", "--clearmodifiers",
                    f"http://127.0.0.1:{server.server_port}/paint")
            deliver(which, p.pid, "key", "--clearmodifiers", "Return")
            wait(lambda: focused(which, p.pid) and xdo("getwindowname", which) == FIXTURE_TITLE)

        def traffic():
            with server.guard:
                assert server.ledger == ["paint"] * count

        def matte_receipt():
            if not focused(which, p.pid) or frame.bounds(which) != (900, 620, 24):
                return "class=not-attested"
            return frame.matte_tally(which, theme)

        def field_receipt():
            if not focused(which, p.pid) or frame.bounds(which) != (900, 620, 24):
                return "class=not-attested"
            return (f"native_white_center={int(frame.pixel(which, 900, 620, 58) == 0xFFFFFF)} "
                    f"stock_light_border={int(frame.ring(which) == 0xC7C7C7)}")

        with witness(theme, "wide-idle-chrome-and-site-prefers-light"):
            wait(lambda: focused(which, p.pid) and frame.chrome(which, 900, theme))
        with witness(theme, "wide-idle-six-rounded-matte-anchors", matte_receipt):
            wait(lambda: focused(which, p.pid) and frame.editor_matte(which, theme))
        # The hosted desktop is light in both cases. Only app chrome changes:
        # the idle native editor keeps its own fill and the web prefers-light
        # region is still green (not the prefers-dark magenta).
        with witness(theme, "wide-idle-stock-native-field-and-border", field_receipt):
            native_fill = frame.pixel(which, 900, 620, 58)
            assert native_fill == 0xFFFFFF, "native editor no longer has stock light fill"
            idle_ring = frame.ring(which)
            assert idle_ring not in (0, TOOLBAR[theme])
            # Exact light samples are backed by real captures. In dark app
            # chrome the native ring remains owned by the hosted OS theme.
            if theme == "light":
                assert idle_ring == 0xC7C7C7
        with witness(theme, "exact-initial-request-ledger"):
            traffic()
        with witness(theme, "send-physical-address-focus"):
            deliver(which, p.pid, "key", "--clearmodifiers", "ctrl+l")

        def active_ring():
            if not focused(which, p.pid) or not frame.chrome(which, 900, theme):
                return 0
            color = frame.ring(which)
            if color in (0, idle_ring, TOOLBAR[theme]):
                return 0
            return color if theme == "dark" or color == 0x0B57D0 else 0

        with witness(theme, "wide-physical-address-focus-and-stock-ring"):
            on_ring = wait(active_ring)
        with witness(theme, "wide-typed-draft-and-unchanged-ledger"):
            deliver(which, p.pid, "type", "--clearmodifiers", "Paint Draft")
            wait(lambda: focused(which, p.pid) and frame.draft(which))
            traffic()
        for width in (720, 719, 320, 900):
            with witness(theme, f"exact-resize-{width}-toolbar-and-site"):
                deliver(which, p.pid, "windowsize", which, width, 620)
                wait(lambda: focused(which, p.pid) and frame.chrome(which, width, theme))
            with witness(theme, f"exact-resize-{width}-document-and-request-ledger"):
                assert xdo("getwindowname", which) == FIXTURE_TITLE
                traffic()
        with witness(theme, "retained-native-focus-and-draft-after-resize"):
            wait(lambda: focused(which, p.pid) and frame.ring(which) == on_ring
                 and frame.draft(which))
        with witness(theme, "physical-escape-reverted-draft-and-native-focus"):
            deliver(which, p.pid, "key", "--clearmodifiers", "Escape")
            wait(lambda: focused(which, p.pid) and frame.chrome(which, 900, theme)
                 and frame.ring(which) == idle_ring)
            assert xdo("getwindowname", which) == FIXTURE_TITLE
        with witness(theme, "post-escape-six-rounded-matte-anchors", matte_receipt):
            assert frame.editor_matte(which, theme)
        with witness(theme, "post-escape-stock-native-field-and-ledger", field_receipt):
            assert frame.pixel(which, 900, 620, 58) == native_fill
            traffic()

        with witness(theme, "compact-320-idle-toolbar-and-site"):
            deliver(which, p.pid, "windowsize", which, 320, 620)
            wait(lambda: focused(which, p.pid) and frame.chrome(which, 320, theme))
        with witness(theme, "compact-320-idle-home-button-palette"):
            wait(lambda: focused(which, p.pid) and frame.chrome(which, 320, theme)
                 and frame.compact_home_focus(which, theme, False))
        with witness(theme, "compact-320-unchanged-native-field"):
            assert frame.pixel(which, 320, 295, 21) == native_fill
        with witness(theme, "compact-physical-focus-to-home-paint"):
            deliver(which, p.pid, "key", "--clearmodifiers", "ctrl+l", "shift+Tab")
            wait(lambda: focused(which, p.pid) and frame.compact_home_focus(which, theme, True))
        with witness(theme, "compact-focus-retains-document-and-request-ledger"):
            assert xdo("getwindowname", which) == FIXTURE_TITLE
            traffic()
        if theme == "dark":
            with witness(theme, "compact-dark-focus-fill-clears-and-returns"):
                deliver(which, p.pid, "key", "--clearmodifiers", "ctrl+l")
                wait(lambda: focused(which, p.pid) and frame.compact_home_focus(which, theme, False))
                deliver(which, p.pid, "key", "--clearmodifiers", "shift+Tab")
                wait(lambda: focused(which, p.pid) and frame.compact_home_focus(which, theme, True))
        with witness(theme, "compact-focus-did-not-navigate"):
            traffic()
        # Focus itself did not navigate. The first deliberate key on that
        # actual toolbar control is Home, whose default destination is local.
        with witness(theme, "actual-focused-home-enter-opens-offline-start"):
            deliver(which, p.pid, "key", "--clearmodifiers", "Return")
            wait(lambda: focused(which, p.pid) and xdo("getwindowname", which) == "Symul | Start")
            traffic()
        with witness(theme, "normal-owned-close-and-exact-ledger"):
            deliver(which, p.pid, "key", "--clearmodifiers", "alt+F4")
            assert p.wait(timeout=TIMEOUT) == 0
            traffic()
    finally:
        close_child(p)


def main(argv):
    with witness("setup", "authenticated-private-display"):
        assert_private_display()
    with witness("setup", "exact-browser-and-cef-resources"):
        binary, lib = (Path(s).resolve(strict=True) for s in argv)
        assert binary.name == "symul" and os.access(binary, os.X_OK)
        assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
        assert (lib.parent / "locales").is_dir()
    here = Path(__file__).resolve().parent
    with tempfile.TemporaryDirectory(prefix="symul-omnibox-", dir="/tmp") as tmp:
        scratch = Path(tmp)
        ready = scratch / "wm.ready"
        wm = subprocess.Popen([sys.executable, "-IB", here / "linux-offline-x11-ready.py",
                               "start", ready, "/usr/bin/openbox"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                              stdin=subprocess.DEVNULL)
        try:
            with witness("setup", "exact-owned-openbox-and-x11"):
                wait(lambda: ready.exists() and ready.stat().st_size > 0)
                owner = ready.read_text(encoding="ascii").strip()
                assert re.fullmatch(r"[1-9][0-9]{0,9}", owner)
                subprocess.run([sys.executable, "-IB", here / "linux-offline-x11-ready.py",
                                "verify", owner], check=True, timeout=4,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                frame = NativeFrame()
            try:
                with ThreadingHTTPServer(("127.0.0.1", 0), Source) as server:
                    server.ledger, server.guard = [], threading.Lock()
                    t = threading.Thread(target=server.serve_forever, daemon=True)
                    t.start()
                    try:
                        for count, theme in enumerate(("light", "dark"), 1):
                            exercise(binary, lib, scratch, frame, server, theme, count)
                    finally:
                        server.shutdown()
                        t.join(timeout=2)
            finally:
                frame.close()
        finally:
            close_child(wm)
    print("Native omnibox: continuous rounded backing, themed compact toolbar and keyboard focus, "
          "stock native editor and site colors, retained draft and unchanged request ledger.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except WitnessFailure as error:
        sys.exit(f"OMNIBOX_WITNESS failed {error}")
    except WITNESS_ERRORS as error:
        sys.exit(f"OMNIBOX_WITNESS failed phase=outer-fixture error={type(error).__name__}")
