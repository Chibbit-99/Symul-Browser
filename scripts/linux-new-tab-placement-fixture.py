#!/usr/bin/env python3
"""Verify window-local blank tab placement in authenticated Ubuntu Xvfb."""

from http.server import ThreadingHTTPServer
import os
from pathlib import Path
import re
import runpy
import subprocess
import sys
import tempfile
import threading

HERE = Path(__file__).resolve().parent
RAIL_FIXTURE = runpy.run_path(str(HERE / "linux-rail-new-tab-fixture.py"))
TOOLS = RAIL_FIXTURE["TOOLS"]
Fixture, PAGES, text = (RAIL_FIXTURE[name] for name in ("Fixture", "PAGES", "text"))
RAIL, GREEN = (RAIL_FIXTURE[name] for name in ("RAIL", "GREEN"))
wait, xdo, deliver = (TOOLS[name] for name in ("wait", "xdo", "deliver"))
owned, focused = TOOLS["owned"], TOOLS["focused"]
PHASE = "authenticate placement fixture display"


def exercise(binary, lib, home, frame, server):
    global PHASE
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": "light"}
    for key in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME",
                "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        target = home / key
        target.mkdir(mode=0o700)
        env[key] = str(target)
    proc = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    expected = []

    def traffic():
        with server.lock:
            assert server.visits == expected, server.visits
        return True

    def exact(win, caption):
        return owned(win, proc.pid) and xdo("getwindowname", win) == f"Symul | {caption}"

    def lookup(caption):
        def unique():
            try:
                hits = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                           "--name", rf"^Symul \| {re.escape(caption)}$").splitlines()
                if len(hits) == 1 and hits[0].isdecimal() and exact(int(hits[0]), caption):
                    return int(hits[0])
            except subprocess.SubprocessError:
                pass
            return None
        return wait(unique)

    def keys(win, *items):
        deliver(win, proc.pid, "key", "--clearmodifiers", *items)

    def pointer(win, x, y):
        deliver(win, proc.pid, "mousemove", "--window", win, x, y)

    def resize(win, w, h):
        deliver(win, proc.pid, "windowsize", win, w, h)
        wait(lambda: frame.bounds(win) == (w, h, 24) and focused(win, proc.pid))

    def visit(win, route):
        key_url = f"http://127.0.0.1:{server.server_port}/{route}"
        keys(win, "ctrl+l", "ctrl+a")
        deliver(win, proc.pid, "type", "--clearmodifiers", key_url)
        keys(win, "Return")
        wait(lambda: exact(win, PAGES[route]))
        expected.append(route)
        traffic()

    WIDE = 1080
    SNAPSHOT = 900
    TALL = 620
    BASE = 83
    MENU_X, MENU_Y = 914, BASE + 18

    def click(win, px, py):
        assert focused(win, proc.pid)
        pointer(win, px, py)
        deliver(win, proc.pid, "click", 1)

    def slot(win, at, caption):
        click(win, 575, 420)
        keys(win, f"ctrl+{at}")
        wait(lambda: exact(win, caption))
        traffic()

    def current_width(win):
        width, height, depth = frame.bounds(win)
        assert height == TALL and depth == 24
        assert width in (SNAPSHOT, 1039, WIDE)
        return width

    def rows(win, titles):
        width = current_width(win)
        if not focused(win, proc.pid):
            return False
        if frame.pixel(win, width, 251, 610) != RAIL:
            return False
        return all(
            text(frame.capture(win, width, 34, 95 + 36 * index, 98, 24))
            == "".join(title.lower().split())
            for index, title in enumerate(titles)
        )

    def menu_closed(win):
        width = current_width(win)
        return focused(win, proc.pid) and frame.pixel(win, width, 500, BASE + 1) == GREEN

    def setting(win, caption):
        return (focused(win, proc.pid) and current_width(win) == WIDE
                and text(frame.capture(win, WIDE, 836, BASE + 5, 144, 26)) == caption)

    def open_setting(win, context, caption):
        global PHASE
        PHASE = f"{context}: closed green page before opening Menu"
        wait(lambda: menu_closed(win))
        PHASE = f"{context}: physical Alt+F routes to the ordinary window"
        keys(win, "alt+f")
        PHASE = f"{context}: exact native {caption} caption paints"
        wait(lambda: setting(win, caption))
        PHASE = f"{context}: exact loopback request ledger after opening Menu"
        traffic()

    def diagnose_wide(win):
        # Sample only the same authenticated, foreground synthetic client.
        # The second crop is wholly inside the nominal x=834..981 button.
        try:
            actual = frame.bounds(win)
            active = focused(win, proc.pid)
            print(f"Wide placement: geometry={actual!r}, exact owner focus={active!r}",
                  file=sys.stderr)
            if actual != (WIDE, TALL, 24) or not active:
                return
            guide = frame.capture(win, WIDE, 678, BASE + 5, 145, 26)
            original = frame.capture(win, WIDE, 845, BASE + 5, 138, 26)
            inside = frame.capture(win, WIDE, 836, BASE + 5, 144, 26)
            ink = [(836 + x, BASE + 5 + y) for y, row in enumerate(inside)
                   for x, pixel in enumerate(row) if pixel < 0x808080]
            extent = ((min(x for x, _ in ink), max(x for x, _ in ink),
                       min(y for _, y in ink), max(y for _, y in ink)) if ink else None)
            print(f"Wide placement: green seam={menu_closed(win)!r}, "
                  f"original tab={exact(win, 'Pointer Page')!r}, "
                  f"Guide OCR={text(guide)[:48]!r}, original placement OCR={text(original)[:48]!r}, "
                  f"inside placement OCR={text(inside)[:48]!r}, absolute ink box={extent!r}",
                  file=sys.stderr)
        except (AssertionError, OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
            print(f"Wide placement: diagnostic unavailable ({type(error).__name__})", file=sys.stderr)

    def pin(win, title, expected_order):
        resize(win, SNAPSHOT, TALL)
        wait(lambda: menu_closed(win) and exact(win, title))
        keys(win, "ctrl+shift+a")
        wait(lambda: focused(win, proc.pid)
             and text(frame.capture(win, SNAPSHOT, 11, BASE + 8, 128, 26)) == "pincurrenttab")
        click(win, 73, BASE + 19)
        wait(lambda: menu_closed(win) and exact(win, title) and rows(win, expected_order))
        traffic()

    def blank(win):
        keys(win, "ctrl+t")
        wait(lambda: exact(win, "Start"))
        traffic()

    try:
        PHASE = "seed three independent tabs in an ordinary primary window"
        win = lookup("Start")
        xdo("windowactivate", "--sync", win)
        resize(win, SNAPSHOT, TALL)
        visit(win, "source")
        blank(win)
        visit(win, "pointer")
        blank(win)
        visit(win, "keyboard")
        wait(lambda: rows(win, ["Source Page", "Pointer Page", "Keyboard Page"]))

        PHASE = "make two pinned tabs and select the first pinned owner"
        slot(win, 2, "Pointer Page")
        pin(win, "Pointer Page", ["Pointer Page", "Source Page", "Keyboard Page"])
        slot(win, 3, "Keyboard Page")
        pin(win, "Keyboard Page", ["Pointer Page", "Keyboard Page", "Source Page"])
        slot(win, 1, "Pointer Page")
        keys(win, "ctrl+shift+a")
        wait(lambda: focused(win, proc.pid)
             and text(frame.capture(win, SNAPSHOT, 11, BASE + 8, 128, 26)) == "unpincurrenttab")
        keys(win, "Escape")
        wait(lambda: menu_closed(win))

        try:
            PHASE = "1039: exact owned resize and focus"
            resize(win, 1039, TALL)
            PHASE = "1039: closed green page before opening Menu"
            wait(lambda: menu_closed(win))
            PHASE = "1039: physical Alt+F routes to the ordinary window"
            keys(win, "alt+f")
            PHASE = "1039: exact existing New tabs Guide caption paints"
            # The Guide button occupies x=676..827. Its first painted glyph
            # starts at x=683; keep its leading pixels and both blank margins.
            wait(lambda: text(frame.capture(win, 1039, 678, BASE + 5, 145, 26)) == "newtabsguide")
            PHASE = "1039: uniform empty placement slot"
            empty = frame.capture(win, 1039, 845, BASE + 5, 164, 26)
            unequal = [index for index, row in enumerate(empty)
                       if any(pixel != row[-1] for pixel in row[:138])]
            assert not unequal, f"placement slot has ink on native crop rows {unequal}"
            PHASE = "1039: physical Escape closes Menu over the same green page"
            keys(win, "Escape")
            wait(lambda: menu_closed(win))
        except (AssertionError, OSError, RuntimeError, ValueError, subprocess.SubprocessError):
            # Keep the failed predicate. Sample only bounded synthetic client
            # regions and never make a second UI gesture for diagnostics.
            try:
                actual = frame.bounds(win)
                active = focused(win, proc.pid)
                print(f"Below cut-off: geometry={actual!r}, exact owner focus={active!r}", file=sys.stderr)
                if actual == (1039, TALL, 24) and active:
                    deck = frame.capture(win, 1039, 500, 79, 1, 44)
                    green = [79 + index for index, row in enumerate(deck) if row[0] == GREEN]
                    guide = frame.capture(win, 1039, 678, BASE + 5, 145, 26)
                    wider = frame.capture(win, 1039, 655, BASE + 2, 176, 34)
                    ink = [(x, y) for y, row in enumerate(wider)
                           for x, pixel in enumerate(row) if pixel < 0x808080]
                    extent = ((min(x for x, _ in ink), max(x for x, _ in ink),
                               min(y for _, y in ink), max(y for _, y in ink)) if ink else None)
                    print(f"Below cut-off: green page at x=500 rows={green}; "
                          f"wider-guide crop ink box={extent!r}; "
                          f"Guide OCR exact={text(guide)[:48]!r}, wider={text(wider)[:72]!r}",
                          file=sys.stderr)
            except (AssertionError, OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
                print(f"Below cut-off: diagnostic unavailable ({type(error).__name__})", file=sys.stderr)
            raise

        try:
            PHASE = "1080: exact owned resize and focus"
            resize(win, WIDE, TALL)
            open_setting(win, "1080 before press", "blanktabsend")
            PHASE = "1080: physical pointer activation at the placement button"
            click(win, MENU_X, MENU_Y)
            PHASE = "1080 after press: Menu closes over the green page"
            wait(lambda: menu_closed(win))
            PHASE = "1080 after press: original native Pointer Page is still active"
            wait(lambda: menu_closed(win) and exact(win, "Pointer Page"))
            PHASE = "1080 after press: pinned prefix and original row order are unchanged"
            assert rows(win, ["Pointer Page", "Keyboard Page", "Source Page"]), "exact row order"
            PHASE = "1080 after press: exact loopback request ledger"
            assert traffic()
            open_setting(win, "1080 after press", "blanktabsbeside")
            PHASE = "1080: physical Escape closes Menu over the same green page"
            keys(win, "Escape")
            wait(lambda: menu_closed(win))
        except (AssertionError, OSError, RuntimeError, ValueError, subprocess.SubprocessError):
            diagnose_wide(win)
            raise

        PHASE = "Ctrl+T inserts after the entire real native pinned prefix"
        blank(win)
        wait(lambda: rows(win, ["Pointer Page", "Keyboard Page", "Start", "Source Page"]))
        slot(win, 2, "Keyboard Page")
        slot(win, 3, "Start")
        visit(win, "four")
        wait(lambda: rows(win, ["Pointer Page", "Keyboard Page", "Fourth Page", "Source Page"]))

        PHASE = "real rail footer insertion beside an ordinary tab, not at the old tail"
        wait(lambda: focused(win, proc.pid)
             and text(frame.capture(win, WIDE, 75, 588, 102, 30)) == "newtab")
        click(win, 126, 604)
        wait(lambda: exact(win, "Start"))
        wait(lambda: rows(win, ["Pointer Page", "Keyboard Page", "Fourth Page", "Start", "Source Page"]))
        traffic()
        slot(win, 4, "Start")
        slot(win, 5, "Source Page")

        PHASE = "a second ordinary window stays explicitly End and keeps its old order"
        click(win, 575, 420)
        keys(win, "ctrl+n")
        other = lookup("Start")
        assert other != win
        xdo("windowactivate", "--sync", other)
        resize(other, WIDE, TALL)
        visit(other, "other")
        blank(other)
        visit(other, "five")
        slot(other, 1, "Other Page")
        open_setting(other, "second ordinary window", "blanktabsend")
        keys(other, "Escape")
        wait(lambda: menu_closed(other))
        blank(other)
        wait(lambda: rows(other, ["Other Page", "Fifth Page", "Start"]))
        assert exact(win, "Source Page") and traffic()

        PHASE = "normal close of two exact ordinary windows"
        keys(other, "alt+F4")
        xdo("windowactivate", "--sync", win)
        keys(win, "alt+F4")
        assert proc.wait(timeout=12) == 0 and traffic()
    finally:
        TOOLS["close_child"](proc)


def main(args):
    TOOLS["assert_private_display"]()
    binary, lib = (Path(arg).resolve(strict=True) for arg in args)
    assert binary.name == "symul" and os.access(binary, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    with tempfile.TemporaryDirectory(prefix="symul-blank-placement-", dir="/tmp") as folder:
        root = Path(folder)
        ready = root / "wm"
        wm = subprocess.Popen([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                               "start", ready, "/usr/bin/openbox"],
                              stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL)
        try:
            wait(lambda: ready.exists() and ready.stat().st_size > 0)
            pid = ready.read_text(encoding="ascii").strip()
            assert re.fullmatch(r"[1-9][0-9]{0,9}", pid)
            subprocess.run([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                            "verify", pid], check=True, timeout=4, stdout=subprocess.DEVNULL)
            frame = TOOLS["NativeFrame"]()
            try:
                with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
                    server.lock, server.visits = threading.Lock(), []
                    worker = threading.Thread(target=server.serve_forever, daemon=True)
                    worker.start()
                    try:
                        exercise(binary, lib, root, frame, server)
                    finally:
                        server.shutdown()
                        worker.join(timeout=2)
            finally:
                frame.close()
        finally:
            TOOLS["close_child"](wm)
    print("Blank placement: native setting, pinned prefix, keyboard and rail pointer, independent default, exact traffic.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, OSError, RuntimeError, ValueError, subprocess.SubprocessError) as err:
        sys.exit(f"Blank placement fixture stopped: {PHASE}: {err}")
