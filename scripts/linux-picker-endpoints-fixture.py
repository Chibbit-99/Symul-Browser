#!/usr/bin/env python3
"""Focused live Search endpoints on the ordinary sandboxed Linux product."""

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
H = runpy.run_path(str(HERE / "linux-omnibox-surface-fixture.py"))
frame_type, wait, xdo = H["NativeFrame"], H["wait"], H["xdo"]
owned, focused, deliver = H["owned"], H["focused"], H["deliver"]
GREEN, HIGHLIGHT, FOCUS = 0x17AC79, 0xE7DEF4, 0x0B57D0
CANVAS = {"light": 0xF3F2F8, "dark": 0x181620}
FACE = {"light": HIGHLIGHT, "dark": 0x392E50}
LABELS = {
    "/a": "Amber Signal", "/b": "Boreal", "/c": "Cedar Signal",
    "/d": "Dahlia", "/e": "Elm Signal", "/f": "Fawn",
}
PHASE = "authenticate isolated fixture"
DETAIL = "not started"


class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        caption = LABELS.get(self.path)
        valid = caption is not None and self.headers.get("Host") == (
            f"127.0.0.1:{self.server.server_port}"
        )
        with self.server.guard:
            self.server.ledger.append(self.path if valid else "unexpected")
        policy = ("default-src 'none'; style-src 'unsafe-inline'; img-src data:; "
                  "script-src 'nonce-JZOjo3oG8nTE'")
        page = (
            f'<!doctype html><meta charset="utf-8"><title>{caption or "Unexpected"}</title>'
            '<link rel="icon" href="data:,">'
            f'<meta http-equiv="Content-Security-Policy" content="{policy}">'
            '<style>html,body{margin:0;width:100%;height:100%;background:#17ac79}</style>'
            '<body tabindex="0"><script nonce="JZOjo3oG8nTE">'
            'const title=document.title;document.addEventListener("keydown",e=>{'
            'if(!e.isTrusted||e.altKey||e.ctrlKey||e.shiftKey||e.metaKey||'
            'e.target!==document.body||document.activeElement!==document.body)return;'
            'if(e.repeat){if(e.key==="Enter")document.title=title+" Repeat";return;}'
            'if(e.key==="b")document.title=title+" Body";'
            'if(e.key==="v")document.title=title;});</script>'
        ).encode("ascii")
        self.send_response(200 if valid else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(page)))
        self.end_headers()
        self.wfile.write(page)


def text_tokens(rows, psm, pattern="[a-z]+"):
    w = len(rows[0]) * 2
    data = bytearray()
    for row in rows:
        scan = bytes(v for p in row for v in (((p >> 16) & 255, (p >> 8) & 255, p & 255) * 2))
        data.extend(scan * 2)
    output = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", str(psm)],
        input=f"P6\n{w} {len(rows)*2}\n255\n".encode("ascii") + data,
        capture_output=True, check=True, timeout=4,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    ).stdout.decode("utf-8")
    return re.findall(pattern, output.lower())


def green_edge(frame, xid, width):
    if frame.bounds(xid) != (width, 620, 24):
        return None
    starts = []
    for x in (256 if width >= 720 else 4, width - 12):
        stripe = frame.capture(xid, width, x, 40, 8, 360)
        solid = [all(px == GREEN for px in row) for row in stripe]
        y = next((40 + j for j in range(351) if all(solid[j:j + 10])), None)
        if y is None or not all(px == GREEN for row in
                                frame.capture(xid, width, x, 608, 8, 8) for px in row):
            return None
        starts.append(y)
    return starts[0] if starts[0] == starts[1] else None


def selected_bands(frame, xid, width, height):
    if frame.bounds(xid) != (width, height, 24):
        return None
    col = frame.capture(xid, width, width - 22, 75, 1, height - 75)
    runs = []
    first = None
    for y, row in enumerate(col + [[0]], 75):
        if row[0] == HIGHLIGHT:
            if first is None:
                first = y
        elif first is not None:
            if 24 <= y - first <= 34:
                runs.append((first, y))
            first = None
    return runs


def rounded_plate(frame, xid, x, y, width, height, theme):
    # Sample native pixels at both top/bottom paired corner cuts and the
    # unchanged full-width center. Nothing outside the owned client is read.
    rows = frame.capture(xid, 320, x, y, width, height)
    outside, fill = CANVAS[theme], FACE[theme]
    for index, inset in ((0, 4), (1, 2), (2, 1), (3, 0),
                         (height - 4, 0), (height - 3, 1),
                         (height - 2, 2), (height - 1, 4)):
        row = rows[index]
        if (row[:inset] != [outside] * inset
                or row[width - inset:] != [outside] * inset
                or row[inset] != fill or row[width - 1 - inset] != fill):
            return False
    return rows[height // 2][-12:] == [fill] * 12


def stays(predicate):
    # A negative must still be true after the physical event can repaint.
    deadline = time.monotonic() + 0.30
    while True:
        assert predicate()
        if time.monotonic() >= deadline:
            return
        time.sleep(0.06)


def exercise(binary, lib, scratch, frame, server, width, check_clip,
             *, theme="light", shape_only=False):
    global PHASE, DETAIL
    PHASE = f"ordinary owned launch at {width}px ({theme})"
    home = scratch / f"{width}-{theme}"
    home.mkdir(mode=0o700)
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": theme}
    for key in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME",
                "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        part = home / key
        part.mkdir(mode=0o700)
        env[key] = str(part)
    proc = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    initial = len(server.ledger)
    expected = []

    def traffic():
        global DETAIL
        with server.guard:
            if server.ledger[initial:] != expected:
                DETAIL = "loopback request ledger differs from the expected requests"
                raise AssertionError

    def start():
        try:
            hits = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                       "--name", r"^Symul \| Start$").splitlines()
            if len(hits) == 1 and hits[0].isdecimal() and owned(int(hits[0]), proc.pid):
                return int(hits[0])
        except subprocess.SubprocessError:
            pass
        return None

    try:
        xid = wait(start)
        xdo("windowactivate", "--sync", xid)

        def keys(*items, target=xid):
            deliver(target, proc.pid, "key", "--clearmodifiers", *items)

        def write(text):
            deliver(xid, proc.pid, "type", "--clearmodifiers", text)

        def title(caption, target=xid):
            return owned(target, proc.pid) and xdo("getwindowname", target) == f"Symul | {caption}"

        def resize(new_width, new_height=620):
            deliver(xid, proc.pid, "windowsize", xid, new_width, new_height)
            wait(lambda: frame.bounds(xid) == (new_width, new_height, 24))

        resize(width)
        routes = list(LABELS.items())
        if shape_only:
            routes = routes[:2]
        PHASE = f"{len(routes)} same-window synthetic sources at {width}px"
        for index, (route, caption) in enumerate(routes):
            if index:
                keys("ctrl+t")
                wait(lambda: title("Start"))
            keys("ctrl+l", "ctrl+a")
            write(f"http://127.0.0.1:{server.server_port}{route}")
            keys("Return")
            wait(lambda: title(caption))
            expected.append(route)
            traffic()

        def phase(name, viewport=f"{width}px"):
            global PHASE, DETAIL
            PHASE, DETAIL = f"{name} at {viewport}", "waiting for native witness"

        def same_source(caption):
            global DETAIL
            if not focused(xid, proc.pid):
                DETAIL = "owned client not focused"
                return False
            if not title(caption):
                DETAIL = "active browser title does not match source"
                return False
            return True

        def exact_edge(caption, expected_edge):
            global DETAIL
            if not same_source(caption):
                return False
            actual = green_edge(frame, xid, width)
            if not expected_edge(actual):
                DETAIL = "page boundary unavailable" if actual is None else f"page boundary {actual}"
                return False
            traffic()
            return actual

        def highlighted(label, caption, w=width, height=620, row_top=None, unchanged=False):
            expected_label = re.sub("[^a-z]", "", label.lower())

            def exact():
                global DETAIL
                if not same_source(caption):
                    return None
                bands = selected_bands(frame, xid, w, height)
                if bands is None:
                    DETAIL = "client size or depth changed"
                    return None
                if len(bands) != 1:
                    DETAIL = f"highlight band count {len(bands)}"
                    return None
                if row_top is not None and bands != [(row_top, row_top + 28)]:
                    DETAIL = f"single highlight at {bands[0]}, expected row y={row_top}"
                    return None
                top, bottom = bands[0]
                words = text_tokens(frame.capture(xid, w, 9, top, 235, bottom - top), 7)
                if "".join(words) != expected_label:
                    DETAIL = "exact highlight band; caption not recognized"
                    return None
                return expected_label, top, bottom

            hit = wait(exact)
            if unchanged:
                stays(exact)
            traffic()
            return hit

        def search_text(caption, base, expected_text, w=width, height=620, start=None):
            # Compact has no Pin; at 900 the 136px Pin precedes the Search field.
            def exact():
                global DETAIL
                if not same_source(caption) or frame.bounds(xid) != (w, height, 24):
                    return False
                x = start if start is not None else (8 if w < 720 else 150)
                panel = frame.capture(xid, w, x, base + 2, 96, 38)
                top = any(all(px == FOCUS for px in row[10:88]) for row in panel[1:4])
                bottom = any(all(px == FOCUS for px in row[10:88]) for row in panel[34:37])
                pattern = "[0-9]+" if expected_text in ("12", "127") else "[a-z]+"
                words = text_tokens([row[4:90] for row in panel[6:31]], 7, pattern)
                if not top or not bottom:
                    DETAIL = ("exact query; stock Search rails not witnessed" if
                              "".join(words) == expected_text else
                              "neither exact query nor stock Search rails witnessed")
                    return False
                if "".join(words) != expected_text:
                    DETAIL = "exact Search rails; query not recognized"
                    return False
                return True

            wait(exact)
            traffic()

        def compact_rounded(caption, base, top, count):
            return exact_edge(caption, lambda y: y == base + 44 + 32 * count) and (
                rounded_plate(frame, xid, 8, base - 33, 204, 30, theme)
                and rounded_plate(frame, xid, 8, top, 304, 28, theme)
            )

        if shape_only:
            assert width == 320 and theme == "dark"
            phase("dark compact Search uses the real rounded summary and selected result")
            base = wait(lambda: exact_edge("Boreal", lambda y: y in (86, 87)))
            keys("ctrl+shift+a")
            wait(lambda: compact_rounded("Boreal", base, base + 42 + 32, 2))
            phase("dark rounded row still retains visible focused Search input")
            write("Signal")
            search_text("Boreal", base, "signal")
            top = base + 42
            wait(lambda: compact_rounded("Boreal", base, top, 1))
            phase("a transparent rounded corner retains the complete native pointer hit")
            deliver(xid, proc.pid, "mousemove", "--window", xid, 9, top + 1)
            deliver(xid, proc.pid, "click", 1)
            wait(lambda: exact_edge("Amber Signal", lambda y: y == base))
            traffic()
            keys("alt+F4")
            assert proc.wait(timeout=12) == 0
            traffic()
            return

        def query(caption, edit_from_middle=False):
            phase("closed live page boundary")
            base = wait(lambda: exact_edge(caption, lambda y: y is not None and
                        (85 <= y <= 88 if width == 320 else y == 83)))
            phase("Ctrl+Shift+A keeps owner and paints exactly six live rows")
            keys("ctrl+shift+a")
            wait(lambda: exact_edge(caption, lambda y: y == base + 44 + 32 * 6))
            phase("initial active tab highlighted in the six-row picker")
            highlighted(caption, caption, row_top=base + 42 + 32 * (5 if caption == "Fawn" else 0))
            if edit_from_middle:
                phase("trusted typing reaches focused native Search")
                write("igna")
                search_text(caption, base, "igna")
                phase("Home caret edit keeps exact focused Search text")
                keys("Home")
                write("S")
                search_text(caption, base, "signa")
                phase("End caret edit keeps exact focused Search text")
                keys("End")
                write("l")
            else:
                phase("trusted complete query reaches Search")
                write("Signal")
            search_text(caption, base, "signal")
            phase("exactly three of six live rows remain after filtering")
            wait(lambda: exact_edge(caption, lambda y: y == base + 44 + 32 * 3))
            phase("first filtered caption and one highlight painted")
            highlighted("Amber Signal", caption, row_top=base + 42)
            if width == 320:
                phase("light compact Search keeps visible focus and rounds the summary and result")
                wait(lambda: compact_rounded(caption, base, base + 42, 3))
                search_text(caption, base, "signal")
            return base

        if width == 320:
            phase("calibrate real held Enter in the exact focused Fawn document")
            compact_base = wait(lambda: exact_edge("Fawn", lambda y: y in (86, 87)))

            def point(x, y):
                deliver(xid, proc.pid, "mousemove", "--window", xid, x, y)
                deliver(xid, proc.pid, "click", 1)

            point(160, 470)
            deliver(xid, proc.pid, "keydown", "--clearmodifiers", "Return")
            try:
                # Only a trusted repeated Enter reaching Fawn's focused body
                # can change this title. Keep the same physical key held.
                wait(lambda: exact_edge("Fawn Repeat", lambda y: y == compact_base))
                phase("move the calibrated repeating Enter into the live Search field")
                words = text_tokens(
                    frame.capture(xid, width, 8, compact_base - 33, 204, 30),
                    7,
                    "[a-z0-9]+",
                )
                assert words == ["fawn", "repeat", "6", "tabs"], words
                point(110, compact_base - 18)

                def search_stays_open():
                    if not exact_edge("Fawn Repeat", lambda y: y == compact_base + 44 + 32 * 6):
                        return False
                    # Native Search focus rings, not only the window's X focus.
                    panel = frame.capture(xid, width, 8, compact_base + 2, 96, 38)
                    return (any(all(px == FOCUS for px in row[10:88]) for row in panel[1:4])
                            and any(all(px == FOCUS for px in row[10:88]) for row in panel[34:37]))

                wait(search_stays_open)
                stays(search_stays_open)
                highlighted("Fawn Repeat", "Fawn Repeat", row_top=compact_base + 42 + 32 * 5)
            finally:
                # Release even on failure so the calibration never leaves X input held.
                xdo("keyup", "Return")
            phase("a released key followed by deliberate Enter selects the exact other page")
            keys("Page_Up")
            highlighted("Amber Signal", "Fawn Repeat", row_top=compact_base + 42)
            keys("Return")
            wait(lambda: exact_edge("Amber Signal", lambda y: y == compact_base))
            keys("ctrl+6")
            wait(lambda: exact_edge("Fawn Repeat", lambda y: y == compact_base))
            point(160, 470)
            keys("v")
            wait(lambda: exact_edge("Fawn", lambda y: y == compact_base))
            traffic()

        phase("Page Down outside Search does not switch tab")
        keys("Page_Down")
        stays(lambda: same_source("Fawn"))
        traffic()
        base = query("Fawn", edit_from_middle=True)
        phase("physical Page Down highlights last match without switching")
        keys("Page_Down")
        highlighted("Elm Signal", "Fawn", row_top=base + 42 + 2 * 32)
        phase("modified Page Up keeps the last match and source")
        keys("ctrl+Page_Up")
        highlighted("Elm Signal", "Fawn", row_top=base + 42 + 2 * 32, unchanged=True)
        phase("physical Page Up highlights first match without switching")
        keys("Page_Up")
        highlighted("Amber Signal", "Fawn", row_top=base + 42)
        phase("after endpoint jumps, native End and typing preserve Search focus")
        keys("End")
        write("z")
        search_text("Fawn", base, "signalz")

        def empty_search():
            global DETAIL
            if not same_source("Fawn"):
                return False
            edge = green_edge(frame, xid, width)
            if edge is None or not base + 48 < edge < base + 44 + 32 * 3:
                DETAIL = "no positive empty-result panel boundary"
                return False
            if selected_bands(frame, xid, width, 620) != []:
                DETAIL = "empty-result panel still has highlight or invalid client"
                return False
            words = text_tokens(frame.capture(xid, width, 9, base + 42, 235,
                                               edge - 6 - (base + 42)), 7)
            if words != ["no", "matching", "tabs"]:
                DETAIL = "empty panel boundary painted; exact no-results caption not recognized"
                return False
            return True

        phase("exact empty Search result, before any endpoint input")
        wait(empty_search)
        phase("Page Down with exact empty results leaves source and panel unchanged")
        keys("Page_Down")
        stays(empty_search)
        traffic()
        phase("Backspace restores exact three matching rows and first highlight")
        keys("BackSpace")
        search_text("Fawn", base, "signal")
        wait(lambda: exact_edge("Fawn", lambda y: y == base + 44 + 32 * 3))
        highlighted("Amber Signal", "Fawn", row_top=base + 42)
        phase("explicit Enter activates first match without another request")
        keys("Return")
        wait(lambda: exact_edge("Amber Signal", lambda y: y == base))
        base = query("Amber Signal")
        phase("second physical Page Down highlights last match without switching")
        keys("Page_Down")
        highlighted("Elm Signal", "Amber Signal", row_top=base + 42 + 2 * 32)
        phase("explicit Enter activates last match without another request")
        keys("Return")
        wait(lambda: exact_edge("Elm Signal", lambda y: y == base))

        phase("independent modified Search key check starts from the original Fawn tab")
        keys("ctrl+Tab")
        wait(lambda: exact_edge("Fawn", lambda y: y == base))
        base = query("Fawn")
        phase("plain Down highlights the interior match without switching")
        keys("Down")
        middle = base + 42 + 32
        highlighted("Cedar Signal", "Fawn", row_top=middle)
        for chord in ("shift+Up", "shift+Down", "ctrl+Up", "ctrl+Down"):
            phase(f"{chord} keeps the same interior highlight and source")
            keys(chord)
            highlighted("Cedar Signal", "Fawn", row_top=middle, unchanged=True)
        # Native modified arrows may select editor text. End only collapses
        # that selection so the existing paint probe can read the same query.
        keys("End")
        search_text("Fawn", base, "signal")
        phase("Shift+Enter leaves Search focused and does not accept the highlighted tab")
        keys("shift+Return")
        highlighted("Cedar Signal", "Fawn", row_top=middle, unchanged=True)
        search_text("Fawn", base, "signal")
        phase("plain Enter accepts that same interior match without an extra request")
        keys("Return")
        wait(lambda: exact_edge("Cedar Signal", lambda y: y == base))

        phase("restore the Elm owner for the existing isolation and resize cases")
        keys("ctrl+Tab")
        wait(lambda: exact_edge("Dahlia", lambda y: y == base))
        keys("ctrl+Tab")
        wait(lambda: exact_edge("Elm Signal", lambda y: y == base))

        phase("ordinary second owner isolation")
        deliver(xid, proc.pid, "mousemove", "--window", xid, width // 2, 450)
        deliver(xid, proc.pid, "click", "1")
        keys("b")
        wait(lambda: title("Elm Signal Body"))
        keys("v")
        wait(lambda: title("Elm Signal"))
        keys("ctrl+n")
        other = wait(start)
        assert other != xid and owned(other, proc.pid)
        xdo("windowactivate", "--sync", other)
        keys("Page_Down", target=other)  # ordinary secondary is not a focused Search
        stays(lambda: focused(other, proc.pid) and title("Start", other) and title("Elm Signal"))
        traffic()
        keys("alt+F4", target=other)
        wait(lambda: focused(xid, proc.pid))
        if check_clip:
            phase("calibrate same owned 720x620 picker with six live rows")
            resize(720)

            def exact_720_edge(accept):
                global DETAIL
                if not same_source("Elm Signal"):
                    return None
                y = green_edge(frame, xid, 720)
                if not accept(y):
                    DETAIL = "720px deck edge unavailable" if y is None else f"720px deck edge {y}"
                    return None
                return y

            base_720 = wait(lambda: exact_720_edge(lambda y: y == 83))
            keys("ctrl+shift+a")
            wait(lambda: exact_720_edge(lambda y: y == base_720 + 44 + 32 * 6))
            first = base_720 + 42
            highlighted("Elm Signal", "Elm Signal", 720, row_top=first + 4 * 32)
            phase("tall 720px Search common loopback host query keeps all six results")
            write("127")
            search_text("Elm Signal", base_720, "127", 720)
            wait(lambda: exact_720_edge(lambda y: y == base_720 + 44 + 32 * 6))
            keys("Up", "Up")
            highlighted("Cedar Signal", "Elm Signal", 720, row_top=first + 2 * 32)
            short = "720x300 client"
            phase("same focused Search and early highlight after shrinking", short)
            resize(720, 300)
            highlighted("Cedar Signal", "Elm Signal", 720, 300, row_top=first + 2 * 32)
            # Resizing revokes the tall Pin receipt; Search now begins at x=8.
            search_text("Elm Signal", base_720, "127", 720, 300, start=8)

            phase("ordinary Down changes visible match without switching", short)
            keys("Down")
            row = first + 3 * 32
            highlighted("Dahlia", "Elm Signal", 720, 300, row_top=row)
            search_text("Elm Signal", base_720, "127", 720, 300, start=8)

            phase("short Page Down does not move the interior highlight", short)
            keys("Page_Down")
            highlighted("Dahlia", "Elm Signal", 720, 300, row_top=row, unchanged=True)
            search_text("Elm Signal", base_720, "127", 720, 300, start=8)

            phase("short Page Up does not move the interior highlight", short)
            keys("Page_Up")
            highlighted("Dahlia", "Elm Signal", 720, 300, row_top=row, unchanged=True)
            search_text("Elm Signal", base_720, "127", 720, 300, start=8)

            phase("short Search keeps native End, Backspace and typing", short)
            keys("End", "BackSpace")
            search_text("Elm Signal", base_720, "12", 720, 300, start=8)
            write("7")
            search_text("Elm Signal", base_720, "127", 720, 300, start=8)
            highlighted("Dahlia", "Elm Signal", 720, 300, row_top=row)

            phase("short explicit Enter still activates the highlighted match", short)
            keys("Return")
            wait(lambda: same_source("Dahlia"))
            traffic()
            resize(width)
            wait(lambda: exact_edge("Dahlia", lambda y: y == base))

        keys("alt+F4")
        assert proc.wait(timeout=12) == 0
        traffic()
    finally:
        H["close_child"](proc)


def main(args):
    H["assert_private_display"]()
    browser, lib = (Path(v).resolve(strict=True) for v in args)
    assert browser.name == "symul" and os.access(browser, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    assert (lib.parent / "locales").is_dir()
    with tempfile.TemporaryDirectory(prefix="symul-picker-ends-", dir="/tmp") as folder:
        scratch = Path(folder)
        ready = scratch / "ready"
        wm = subprocess.Popen([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                               "start", ready, "/usr/bin/openbox"],
                              stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL)
        try:
            wait(lambda: ready.exists() and ready.stat().st_size > 0)
            owner = ready.read_text(encoding="ascii").strip()
            assert re.fullmatch(r"[1-9][0-9]{0,9}", owner)
            subprocess.run([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                            "verify", owner], check=True, timeout=4,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            frame = frame_type()
            try:
                with ThreadingHTTPServer(("127.0.0.1", 0), Source) as server:
                    server.guard, server.ledger = threading.Lock(), []
                    worker = threading.Thread(target=server.serve_forever, daemon=True)
                    worker.start()
                    try:
                        exercise(browser, lib, scratch, frame, server, 320, False)
                        exercise(browser, lib, scratch, frame, server, 900, True)
                        exercise(browser, lib, scratch, frame, server, 320, False,
                                 theme="dark", shape_only=True)
                    finally:
                        server.shutdown()
                        worker.join(timeout=2)
            finally:
                frame.close()
        finally:
            H["close_child"](wm)
    print("Native live Search endpoints: 320/900, calibrated held Enter at 320, "
          "caret, inert Page keys at 720x300, independent windows, no extra requests.")
    print("Native compact picker: light/dark rounded summary and rows, visible Search focus,"
          " same exact tab after a corner click, no extra requests.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, KeyError, OSError, ValueError, RuntimeError,
            subprocess.SubprocessError):
        sys.exit(f"Picker endpoint fixture did not prove: {PHASE}; {DETAIL}.")
