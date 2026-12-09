#!/usr/bin/env python3
"""Exercise the native wide rail New tab control in authenticated Ubuntu Xvfb."""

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
TOOLS = runpy.run_path(str(HERE / "linux-omnibox-surface-fixture.py"))
wait, xdo, deliver = (TOOLS[name] for name in ("wait", "xdo", "deliver"))
owned, focused = TOOLS["owned"], TOOLS["focused"]
BLUE, RAIL, GREEN = 0x0B57D0, 0xDEE1E6, 0x17AC79
PAGES = dict(source="Source Page", pointer="Pointer Page", keyboard="Keyboard Page",
             four="Fourth Page", five="Fifth Page", six="Sixth Page", other="Other Page")
PHASE = "authenticate display"


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        route = self.path.removeprefix("/")
        title = PAGES.get(route)
        valid = (title is not None and self.path == "/" + route and
                 self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}")
        with self.server.lock:
            self.server.visits.append(route if valid else "unexpected")
        prefix = ('<!doctype html><meta charset=utf-8><link rel=icon href="data:,">'
                  f'<title>{title if valid else "Unexpected"}</title>'
                  '<style>html,body{margin:0;height:100%;background:#17ac79}'
                  'input{position:absolute;left:60px;top:35px;width:200px}</style>')
        js = ('''<body tabindex="0"><input id="draft"><script>
const editor = document.getElementById("draft");
const initial = document.title;
document.addEventListener("keydown", e => {
    if (!e.isTrusted || e.ctrlKey || e.altKey || e.shiftKey || e.metaKey) return;
    if (e.key === " " && e.repeat && e.target === document.body) {
        e.preventDefault(); document.title = "Repeat Page";
    }
    if (e.repeat) return;
    // Non-text controls never turn a typed draft character into a witness.
    if (e.key === "F2") {
        e.preventDefault(); document.title = "Owned Page";
    }
    if (e.key === "k" && e.target === editor && editor.value === "keep my draft") {
        e.preventDefault(); document.title = "Draft Retained";
    }
    if (e.key === "F4") {
        e.preventDefault(); document.title = initial;
    }
});
</script>''')
        payload = (prefix + js).encode("ascii")
        self.send_response(200 if valid else 409)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


def text(rows):
    pixels = bytearray()
    for row in rows:
        gray = []
        for p in row:
            gray.append((2*((p >> 16) & 255) + 5*((p >> 8) & 255) + (p & 255)) // 8)
        pixels.extend(bytes(v for v in gray for _ in range(3)) * 3)
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7"],
        input=f"P5\n{len(rows[0])*3} {len(rows)*3}\n255\n".encode() + pixels,
        capture_output=True, check=True, timeout=3,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    )
    return "".join(re.findall("[a-z]", result.stdout.decode().lower()))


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

    def rail_paint(win, h):
        if frame.bounds(win) != (900, h, 24) or not focused(win, proc.pid):
            return False
        return (frame.pixel(win, 900, 251, h-10) == RAIL
                and frame.pixel(win, 900, 252, h-10) == GREEN)

    def row(win, index, title, h=620):
        top = 91 + 36*index
        return (rail_paint(win, h)
                and text(frame.capture(win, 900, 34, top+4, 98, min(24, h-top-4)))
                    == "".join(title.lower().split()))

    def footer(win):
        return (rail_paint(win, 620)
                and text(frame.capture(win, 900, 75, 588, 102, 30)) == "newtab")

    def footer_focus(win):
        if not footer(win):
            return False
        pix = frame.capture(win, 900, 3, 584, 246, 36)
        roof = any(all(p == BLUE for p in row[25:215]) for row in pix[:8])
        walls = all(any(all(pix[y][x] == BLUE for y in range(15, 24))
                        for x in xs) for xs in (range(0, 12), range(234, 246)))
        return roof and walls

    def focus_footer(win, caption):
        pointer(win, 530, 420)
        keys(win, "ctrl+l")
        for _ in range(20):
            if footer_focus(win):
                return
            assert exact(win, caption) and traffic()
            keys(win, "Tab")
            time.sleep(0.08)
        raise AssertionError("native footer focus ring not observed")

    def pointer_mask(win, point=None):
        # Inspect the real X state, not xdotool's exit status. Before the
        # press and after growing, require the pointer over this window's
        # own framed ancestor at the exact native footer point.
        x = frame.x
        wid, ii, uu, ptr = c.c_ulong, c.c_int, c.c_uint, c.c_void_p
        x.XQueryPointer.argtypes = [
            ptr, wid, c.POINTER(wid), c.POINTER(wid), *([c.POINTER(ii)] * 4), c.POINTER(uu),
        ]
        x.XQueryPointer.restype = ii
        x.XQueryTree.argtypes = [
            ptr, wid, c.POINTER(wid), c.POINTER(wid), c.POINTER(ptr), c.POINTER(uu),
        ]
        x.XQueryTree.restype = ii
        x.XFree.argtypes = [ptr]
        x.XFree.restype = ii

        def sample(target):
            root, child, rx, ry, lx, ly, mask = wid(), wid(), ii(), ii(), ii(), ii(), uu()
            assert x.XQueryPointer(frame.display, target, *(
                c.byref(value) for value in (root, child, rx, ry, lx, ly, mask)
            )), "could not sample the private native pointer"
            return root.value, child.value, (lx.value, ly.value), bool(mask.value & 0x100)

        assert focused(win, proc.pid), "native pointer receipt lost the foreground source"
        root, _, here, held = sample(win)
        if point is not None:
            assert here == point, f"wrong local pointer position: {here}"
            ancestor = win
            for _ in range(6):
                tree_root, parent, children, count = wid(), wid(), ptr(), uu()
                assert x.XQueryTree(frame.display, ancestor, *(
                    c.byref(value) for value in (tree_root, parent, children, count)
                )), "cannot identify the owned pointer ancestor"
                if children:
                    x.XFree(children)
                assert tree_root.value == root and parent.value, "wrong native ancestor root"
                if parent.value == root:
                    break
                ancestor = parent.value
            else:
                raise AssertionError("unexpected native pointer ancestry depth")
            tracked_root, child, _, check_held = sample(root)
            assert (tracked_root, child, check_held) == (root, ancestor, held), (
                "root pointer lies over another window or changed state"
            )
        return held

    def trace_held_failure(win):
        if not owned(win, proc.pid):
            return "source ownership lost; no pixels sampled"
        geometry = frame.bounds(win)
        front = xdo("getactivewindow") == str(win)
        focus = xdo("getwindowfocus", "-f") == str(win)
        detail = f"geometry={geometry}, foreground={front}, input-focus={focus}"
        if not (front and focus) or geometry not in ((900, 300, 24), (900, 620, 24)):
            return detail
        height = geometry[1]
        samples = tuple(f"{frame.pixel(win, 900, x, height-10):06x}" for x in (251, 252))
        row_text = text(frame.capture(win, 900, 34, 95, 98, 24))
        footer_text = text(frame.capture(win, 900, 75, height-32, 102, 30))
        return (f"{detail}, seam={samples}, exact-source-title={exact(win, 'Source Page')}, "
                f"source-row={row_text!r}, footer-band={footer_text!r}, held={pointer_mask(win)}")

    def stable(win, caption):
        for _ in range(4):
            assert focused(win, proc.pid) and exact(win, caption)
            traffic()
            time.sleep(0.1)

    try:
        PHASE = "owned source page, initial rail and unsubmitted draft"
        win = lookup("Start")
        xdo("windowactivate", "--sync", win)
        resize(win, 900, 620)
        visit(win, "source")
        wait(lambda: footer(win) and row(win, 0, "Source Page"))
        pointer(win, 350, 132)
        deliver(win, proc.pid, "click", 1)
        deliver(win, proc.pid, "type", "--clearmodifiers", "keep my draft")

        PHASE = "held resize: qualify the old footer before sending Button1"
        hit = (126, 604)
        pointer(win, *hit)
        assert focused(win, proc.pid), "owned client lost foreground or native input focus"
        assert frame.bounds(win) == (900, 620, 24), "wide native client geometry changed"
        assert exact(win, "Source Page"), "the original Source Page title changed after draft entry"
        assert rail_paint(win, 620), "the exact bottom rail/deck seam changed during footer hover"
        label = text(frame.capture(win, 900, 75, 588, 102, 30))
        assert label == "newtab", f"exact hovered footer caption not recognized: {label!r}"
        traffic()
        assert not pointer_mask(win, hit), "Button1 was already down at the old footer"
        PHASE = "held resize: authentic pointer down on the qualified old footer"
        deliver(win, proc.pid, "mousedown", 1)
        # On failure, do not release onto an unqualified view. The outer
        # cleanup stops this owned browser and ends the isolated X session.
        try:
            assert pointer_mask(win, hit), "no physical Button1 down at the qualified old footer"
            PHASE = "held resize: short same-width geometry and foreground focus"
            resize(win, 900, 300)
            PHASE = "held resize: short source row and blank retired footer band"
            wait(lambda: row(win, 0, "Source Page", h=300))
            assert all(p == RAIL for line in frame.capture(win, 900, 65, 268, 120, 26)
                       for p in line), "short footer band is not bare rail"
            assert exact(win, "Source Page") and traffic() and pointer_mask(win)
            PHASE = "held resize: restored geometry and foreground focus"
            resize(win, 900, 620)
            PHASE = "held resize: exact restored footer and old owned pointer point"
            wait(lambda: footer(win))
            assert exact(win, "Source Page") and traffic() and pointer_mask(win, hit)
        except (RuntimeError, AssertionError, subprocess.SubprocessError) as err:
            try:
                detail = trace_held_failure(win)
            except (RuntimeError, AssertionError, subprocess.SubprocessError) as trace_err:
                detail = f"bounded trace unavailable ({type(trace_err).__name__})"
            raise RuntimeError(f"{err}; {detail}") from err
        PHASE = "held resize: one release is ignored on the verified restored footer"
        deliver(win, proc.pid, "mouseup", 1)
        assert not pointer_mask(win, hit)
        stable(win, "Source Page")

        PHASE = "hiding the focused footer returns input to the same live page"
        focus_footer(win, "Source Page")
        resize(win, 900, 300)
        keys(win, "F2")
        wait(lambda: exact(win, "Owned Page"))
        keys(win, "F4")
        wait(lambda: exact(win, "Source Page"))
        resize(win, 900, 620)
        wait(lambda: footer(win))
        traffic()

        PHASE = "one pointer Start without requests, existing source survives"

        def click():
            deliver(win, proc.pid, "click", 1)

        pointer(win, 126, 604)
        click()
        wait(lambda: exact(win, "Start"))
        traffic()
        visit(win, "pointer")
        wait(lambda: row(win, 1, "Pointer Page") and footer(win))
        keys(win, "ctrl+1")
        wait(lambda: exact(win, "Source Page"))
        pointer(win, 350, 132)
        click()
        keys(win, "k")
        wait(lambda: exact(win, "Draft Retained"))
        keys(win, "F4")
        wait(lambda: exact(win, "Source Page"))

        PHASE = "calibrate trusted physical repeat in the owned fixture renderer"
        pointer(win, 530, 420)
        click()
        deliver(win, proc.pid, "keydown", "--clearmodifiers", "space")
        try:
            wait(lambda: exact(win, "Repeat Page"))
        finally:
            xdo("keyup", "space")
        keys(win, "F4")
        wait(lambda: exact(win, "Source Page"))

        PHASE = "actual footer keyboard focus and one held Space creates one Start"
        focus_footer(win, "Source Page")
        deliver(win, proc.pid, "keydown", "--clearmodifiers", "space")
        try:
            time.sleep(1.4)
        finally:
            xdo("keyup", "space")
        wait(lambda: exact(win, "Start"))
        traffic()
        visit(win, "keyboard")
        wait(lambda: row(win, 2, "Keyboard Page"))
        assert all(p == RAIL for line in frame.capture(win, 900, 66, 91+36*3, 120, 24)
                   for p in line)

        PHASE = "separate normal client and scoped footer focus"
        keys(win, "ctrl+n")
        other = lookup("Start")
        assert other != win
        xdo("windowactivate", "--sync", other)
        visit(other, "other")
        xdo("windowactivate", "--sync", win)
        stable(win, "Keyboard Page")
        assert exact(other, "Other Page")

        PHASE = "a held footer does not cross an ordinary window focus change"
        wait(lambda: footer(win))
        pointer(win, 126, 604)
        deliver(win, proc.pid, "mousedown", 1)
        try:
            xdo("windowactivate", "--sync", other)
            wait(lambda: focused(other, proc.pid) and exact(other, "Other Page"))
        finally:
            xdo("mouseup", 1)
        stable(other, "Other Page")
        assert exact(win, "Keyboard Page")
        xdo("windowactivate", "--sync", win)
        stable(win, "Keyboard Page")

        PHASE = "tall disabled capacity and all six labels at short height"
        for route in ("four", "five", "six"):
            keys(win, "ctrl+t")
            wait(lambda: exact(win, "Start"))
            visit(win, route)
        wait(lambda: footer(win))
        pointer(win, 126, 604)
        click()
        stable(win, "Sixth Page")
        titles = [PAGES[route] for route in ("source", "pointer", "keyboard", "four", "five", "six")]
        for index, title in enumerate(titles):
            wait(lambda: row(win, index, title))
        resize(win, 900, 300)
        for index, title in enumerate(titles):
            wait(lambda: row(win, index, title, h=300))
        assert exact(other, "Other Page") and traffic()

        PHASE = "ordinary shutdown"
        xdo("windowactivate", "--sync", other)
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
    with tempfile.TemporaryDirectory(prefix="symul-rail-new-tab-", dir="/tmp") as folder:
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
    print("Rail New tab: one owned pointer/keyboard Start, short/retired/capacity gates, exact traffic.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, OSError, RuntimeError, ValueError, subprocess.SubprocessError) as err:
        sys.exit(f"Rail New tab fixture stopped: {PHASE}: {err}")
