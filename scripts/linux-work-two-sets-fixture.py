#!/usr/bin/env python3
"""Native two Work sets: only ordinary product controls on private Ubuntu Xvfb."""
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

HERE = Path(__file__).resolve().parent
H = runpy.run_path(str(HERE / "linux-omnibox-surface-fixture.py"))
wait, xdo, deliver, focused, owned = (H[k] for k in ("wait", "xdo", "deliver", "focused", "owned"))
GREEN = 0x17AC79
PAGES = {"/alpha": "Alpha Report", "/beta": "Beta Report", "/other": "Other Report"}
PHASE = "private Xvfb"


class Page(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        valid = (self.path in PAGES
                 and self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}")
        with self.server.guard:
            self.server.ledger.append(self.path if valid else "unexpected")
        title = PAGES.get(self.path, "Unexpected")
        html = (
            f'<!doctype html><meta charset=utf-8><title>{title}</title>'
            '<link rel=icon href="data:,">'
            '<style>html,body{margin:0;height:100%;background:#17ac79}'
            'input{position:absolute;left:80px;top:270px;width:190px}</style>'
            '<body tabindex=0><input id=draft autocomplete=off><script>'
            'const d=document.querySelector("input"), baseline=document.title;'
            'document.addEventListener("keydown",e=>{'
            'if(!e.isTrusted||e.repeat||e.ctrlKey||e.altKey||e.shiftKey||e.metaKey)return;'
            'if(e.key==="F2" && e.target===d && d.value==="keep this research draft")'
            '{document.title="Draft Retained";e.preventDefault();}'
            'if(e.key==="F2" && e.target===document.body && document.activeElement===document.body)'
            '{document.title="Noneditable Body Focus";e.preventDefault();}'
            'if(e.key==="F4"){document.title=baseline;e.preventDefault();}});</script>'
        ).encode("ascii")
        self.send_response(200 if valid else 409)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(html)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(html)


def read_hit(rows, label):
    scale = 3
    ppm = bytearray()
    for row in rows:
        scan = bytes(v for p in row for v in (((p >> 16)&255, (p >> 8)&255, p&255)*scale))
        ppm.extend(scan * scale)
    r = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7", "tsv"],
        input=f"P6\n{len(rows[0])*scale} {len(rows)*scale}\n255\n".encode() + ppm,
        capture_output=True, check=True, timeout=3, env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    )
    words = [a for line in r.stdout.decode().splitlines()
             if len(a := line.split("\t")) == 12 and a[0] == "5" and a[11].strip()]
    actual = " ".join(re.findall("[a-z0-9]+", " ".join(a[11] for a in words).lower()))
    if actual != label:
        return None
    boxes = [tuple(int(a[k]) for k in (6, 7, 8, 9)) for a in words]
    if not boxes or not all(0 < x < x+w < len(rows[0])*scale
                            and 0 < y < y+h < len(rows)*scale for x,y,w,h in boxes):
        return None
    x, y, w, h = boxes[0]
    return (x+w//2)//scale, (y+h//2)//scale


def exercise(binary, lib, root, frame, server):
    global PHASE
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8", "DISPLAY": os.environ["DISPLAY"],
           "XAUTHORITY": os.environ["XAUTHORITY"], "LD_LIBRARY_PATH": str(lib.parent),
           "LD_PRELOAD": str(lib), "SYMUL_CEF_RESOURCES": str(lib.parent),
           "SYMUL_CHROME_THEME": "light"}
    for key in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        path = root / key
        path.mkdir(mode=0o700)
        env[key] = str(path)
    proc = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    expected = []

    def traffic():
        with server.guard:
            assert server.ledger == expected, "controlled loopback ledger changed"
        return True

    def title(win, label):
        return owned(win, proc.pid) and xdo("getwindowname", win) == f"Symul | {label}"

    def window(label):
        def exact():
            try:
                hits = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                           "--name", rf"^Symul \| {re.escape(label)}$").splitlines()
                if len(hits) == 1 and hits[0].isdecimal() and title(int(hits[0]), label):
                    return int(hits[0])
            except subprocess.SubprocessError:
                pass
            return None
        return wait(exact)

    def key(win, *keys):
        deliver(win, proc.pid, "key", "--clearmodifiers", *keys)

    def write(win, value):
        deliver(win, proc.pid, "type", "--clearmodifiers", value)

    def move(win, pos):
        deliver(win, proc.pid, "mousemove", "--window", win, *pos)

    def click(win, pos):
        move(win, pos)
        deliver(win, proc.pid, "click", 1)

    def resize(win, width):
        deliver(win, proc.pid, "windowsize", win, width, 620)
        wait(lambda: frame.bounds(win) == (width, 620, 24) and focused(win, proc.pid))

    def visit(win, route):
        key(win, "ctrl+l", "ctrl+a")
        write(win, f"http://127.0.0.1:{server.server_port}{route}")
        key(win, "Return")
        wait(lambda: title(win, PAGES[route]))
        expected.append(route)
        traffic()

    def edge(win, width):
        if frame.bounds(win) != (width, 620, 24) or not focused(win, proc.pid):
            return None
        left = 256 if width >= 720 else 4
        starts = []
        for x in (left, width-12):
            stripe = frame.capture(win, width, x, 40, 8, 300)
            solid = [all(p == GREEN for p in row) for row in stripe]
            y = next((i+40 for i in range(len(solid)-9) if all(solid[i:i+10])), None)
            if y is None or not all(p == GREEN for row in
                                   frame.capture(win, width, x, 608, 8, 8) for p in row):
                return None
            starts.append(y)
        return starts[0] if starts[0] == starts[1] else None

    def hit(win, width, rect, label):
        if not focused(win, proc.pid) or frame.bounds(win) != (width, 620, 24):
            return None
        x, y, _, _ = rect
        observed = read_hit(frame.capture(win, width, *rect), label)
        return (x+observed[0], y+observed[1]) if observed else None

    def group_hit(win, base, label, width=900):
        return hit(win, width, (width-328, base+10, 223, 22), label)

    def move_hit(win, base, label, second):
        # The exact 160px slot starts at 318 with Merge or 514 without:
        # right inset 8; Name 92; Switch 218; optional Merge 192; gaps 4.
        # Keep the OCR crop strictly within that slot, not the heading.
        left = 320 if second else 516
        return hit(win, 1000, (left, base+10, 156, 22), label)

    def merge_hit(win, base, label):
        # The new sibling sits to the left of the unchanged Switch/Name controls.
        return hit(win, 900, (369, base+10, 203, 22), label)

    def heading(win, base, label, width=900, heading_right=360):
        return hit(win, width, (12, base+10, heading_right-12, 22), label)

    def work_row(win, base, ordinal, label, width=900):
        return hit(win, width, (12, base+10+33*ordinal, width-48, 22), label)

    def observe(label, predicate):
        try:
            return wait(predicate)
        except RuntimeError as err:
            raise RuntimeError(f"{label}: {err}") from err

    def verify_work(win, base, current, rows, page, width=900, heading_right=360):
        assert traffic()
        observe(f"owned exact {width}px deck and link-free Work heading {current!r}",
                lambda: edge(win, width) == base+110+33*len(rows)
                and title(win, page) and heading(win, base, current, width, heading_right))
        for ordinal, item in enumerate(rows, 3):
            observe(f"exact {width}px Work row {ordinal}: {item}",
                    lambda: work_row(win, base, ordinal, item, width))
        assert traffic()

    def arm_merge(win, base):
        click(win, wait(lambda: merge_hit(win, base, "merge into first")))
        verify_work(win, base, "remove second grouping and name", ["tab 2 beta report"], "Alpha Report")
        return wait(lambda: merge_hit(win, base, "keep tabs open and merge"))

    def open_work(win, count, width=900):
        base = observe(f"base deck at {width}px before opening Work",
                       lambda: 83 if edge(win, width) == 83 else None)
        key(win, "ctrl+shift+a")
        observe(f"stock Search deck with {count} row(s)", lambda: edge(win, width) == base+44+32*count)
        control = observe("real Work tabs trigger in stock Search",
                          lambda: hit(win, width, (width-301, base+7, 114, 27), "work tabs"))
        click(win, control)
        return base

    def arm_move(win, base, destination, rows, second):
        click(win, observe("exact visible Move current tab",
                           lambda: move_hit(win, base, "move current tab", second)))
        # Only the new review hides Merge, so even a long destination fits.
        # Confirm consequently occupies the same slot in either direction.
        verify_work(win, base, f"move tab to {destination}", rows, "Alpha Report",
                    width=1000, heading_right=508)
        return observe("exact Confirm move alongside the named destination",
                       lambda: move_hit(win, base, "confirm move", second=False))

    def rename(win, base, name, width=900):
        click(win, wait(lambda: hit(win, width, (width-100, base+10, 84, 22), "name")))
        apply = wait(lambda: hit(win, width, (width-196, base+10, 84, 22), "apply"))
        key(win, "ctrl+a")
        write(win, name)
        click(win, apply)

    def held(win, exp):
        x = frame.x
        w, i, u, ptr = c.c_ulong, c.c_int, c.c_uint, c.c_void_p
        x.XQueryPointer.argtypes = [ptr, w, c.POINTER(w), c.POINTER(w),
                                    *([c.POINTER(i)]*4), c.POINTER(u)]
        x.XQueryPointer.restype = i
        xr, child, rx, ry, lx, ly, mask = w(), w(), i(), i(), i(), i(), u()
        assert focused(win, proc.pid), "pointer witness lost its owned foreground/focus window"
        assert x.XQueryPointer(frame.display, win, *(c.byref(v) for v in
                               (xr, child, rx, ry, lx, ly, mask))), "pointer left the X screen"
        expected_mask = 0x100 if exp else 0
        assert mask.value == expected_mask, (
            f"pointer at {(lx.value, ly.value)}, X mask {mask.value:#x}, "
            f"wanted Button1-only/no modifiers {expected_mask:#x}"
        )
        return lx.value, ly.value

    def held_key(win, point, chord):
        # xdotool --clearmodifiers releases held mouse buttons as well as keys.
        # Use raw XTEST keyboard input inside this one uninterrupted hold.
        x = frame.x
        x.XQueryKeymap.argtypes = [c.c_void_p, c.POINTER(c.c_char)]
        x.XQueryKeymap.restype = c.c_int
        for side in ("before", "after"):
            pos = held(win, True)
            assert pos == point, f"{side} held {chord}: pointer moved from {point} to {pos}"
            keys = c.create_string_buffer(32)
            assert x.XQueryKeymap(frame.display, keys), "XQueryKeymap failed"
            assert not any(keys.raw), f"{side} held {chord}: unexpected down key: {keys.raw.hex()}"
            if side == "before":
                deliver(win, proc.pid, "key", chord)

    def search_rings(win, width, base):
        if edge(win, width) != base+44+32*2:
            return False
        # The actual native Search field, not the window's X focus alone.
        pix = frame.capture(win, width, 150, base+2, 96, 38)
        blue = 0x0B57D0
        return (any(all(p == blue for p in row[10:88]) for row in pix[1:4])
                and any(all(p == blue for p in row[10:88]) for row in pix[34:37]))

    def held_detail(win, base):
        if not owned(win, proc.pid):
            return "native source no longer owned"
        size = frame.bounds(win)
        active = xdo("getactivewindow") == str(win)
        focus = xdo("getwindowfocus", "-f") == str(win)
        detail = f"actual geometry={size}, foreground={active}, input-focus={focus}"
        if not (active and focus and size in ((899, 620, 24), (900, 620, 24))):
            return detail
        width = size[0]
        observed = edge(win, width)
        ring = search_rings(win, width, base) if observed == base+44+32*2 else None
        return (f"{detail}, deck edge={observed}, original Beta={title(win, 'Beta Report')}, "
                f"stock Search focus rings={ring}")

    try:
        PHASE = "seed mounted pages and a real unsubmitted draft"
        win = window("Start")
        xdo("windowactivate", "--sync", win)
        resize(win, 900)
        visit(win, "/alpha")
        wait(lambda: edge(win, 900) == 83)
        click(win, (380, 361))
        write(win, "keep this research draft")
        key(win, "F2")
        wait(lambda: title(win, "Draft Retained"))
        key(win, "F4")
        wait(lambda: title(win, "Alpha Report"))
        base = open_work(win, 1)
        click(win, wait(lambda: work_row(win, base, 2, "add current tab")))
        wait(lambda: edge(win, 900) == base+44+32)
        key(win, "Escape")
        key(win, "ctrl+t")
        wait(lambda: title(win, "Start"))
        visit(win, "/beta")

        PHASE = "name the first set; create the second without selecting it or losing members"
        base = open_work(win, 2)
        verify_work(win, base, "work tabs", ["tab 1 alpha report"], "Beta Report")
        rename(win, base, "Research")
        verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Beta Report")
        click(win, wait(lambda: group_hit(win, base, "create second set")))
        verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Beta Report")
        switch = wait(lambda: group_hit(win, base, "switch to second set"))

        try:
            PHASE = "held switch: physical Button1 down on the exact original group command"
            move(win, switch)
            assert held(win, False) == switch, "old exact pointer point is not owned before Down"
            deliver(win, proc.pid, "mousedown", 1)
            assert held(win, True) == switch, "old exact pointer point did not stay held"
            PHASE = "held switch: 899px geometry and native foreground"
            resize(win, 899)
            PHASE = "held switch: 899px returns to stock two-row Search"
            wait(lambda: edge(win, 899) == base+44+32*2)
            held(win, True)
            PHASE = "held switch: restored 900px geometry and native foreground"
            resize(win, 900)
            PHASE = "held switch: restored stock two rows and exact Work tabs trigger"
            wait(lambda: edge(win, 900) == base+44+32*2)
            wait(lambda: hit(win, 900, (599, base+7, 114, 27), "work tabs"))
            assert title(win, "Beta Report") and traffic() and held(win, True) == switch
            PHASE = "held switch: close and explicitly refocus the stock Search editor"
            # Resize retires Work and repaints Search, but it does not promise
            # editor focus. Use the stock Escape/shortcut, with no pointer release.
            held_key(win, switch, "Escape")
            wait(lambda: edge(win, 900) == base)
            assert title(win, "Beta Report"), "dismissing stock Search changed the active page"
            assert traffic()
            assert held(win, True) == switch, "pointer moved after closing stock Search"
            held_key(win, switch, "ctrl+shift+a")
            wait(lambda: search_rings(win, 900, base))
            wait(lambda: hit(win, 900, (599, base+7, 114, 27), "work tabs"))
            assert title(win, "Beta Report"), "reopening stock Search changed the active page"
            assert traffic()
            assert held(win, True) == switch, "pointer moved after reopening stock Search"
            PHASE = "held switch: recreate Research through native Tab and Space"
            # Tab order from focused Search is Work, +, Recent at this width.
            held_key(win, switch, "Tab")
            held_key(win, switch, "space")
            verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Beta Report")
            PHASE = "held switch: recreated command at the identical owned pointer point"
            assert wait(lambda: group_hit(win, base, "switch to second set")) == switch
            assert held(win, True) == switch
            PHASE = "held switch: old release does not change Research or Beta"
            deliver(win, proc.pid, "mouseup", 1)
            assert held(win, False) == switch
            verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Beta Report")
        except (AssertionError, OSError, RuntimeError, subprocess.SubprocessError) as err:
            try:
                detail = held_detail(win, base)
            except (AssertionError, OSError, RuntimeError, subprocess.SubprocessError) as trace:
                detail = f"bounded native trace unavailable ({type(trace).__name__})"
            raise RuntimeError(f"{err}; {detail}") from err

        PHASE = "switch to an independent empty set, reject duplicate name, name and mark it"
        click(win, switch)
        verify_work(win, base, "work tabs second set", [], "Beta Report")
        rename(win, base, "research")
        cancel = wait(lambda: hit(win, 900, (800, base+10, 84, 22), "cancel"))
        click(win, cancel)
        verify_work(win, base, "work tabs second set", [], "Beta Report")
        rename(win, base, "Writing")
        verify_work(win, base, "work tabs writing", [], "Beta Report")
        click(win, wait(lambda: work_row(win, base, 2, "add current tab")))
        wait(lambda: edge(win, 900) == base+44+32*2)
        key(win, "Escape")
        base = open_work(win, 2)
        verify_work(win, base, "work tabs writing", ["tab 2 beta report"], "Beta Report")

        PHASE = "deliberate switch back preserves Beta until selecting exact mounted Alpha"
        click(win, wait(lambda: group_hit(win, base, "switch to research")))
        verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Beta Report")
        click(win, wait(lambda: work_row(win, base, 3, "tab 1 alpha report")))
        wait(lambda: title(win, "Alpha Report") and edge(win, 900) == base)
        click(win, (380, 361))
        key(win, "F2")
        wait(lambda: title(win, "Draft Retained"))
        key(win, "F4")
        wait(lambda: title(win, "Alpha Report"))

        PHASE = "leave Alpha's confirmed editor before the page-owned normal window shortcut"
        # F4 restored the title, not focus; CEF deliberately ignores Ctrl+N in a DOM editor.
        click(win, (700, 470))
        key(win, "F2")
        observe("trusted key reached the noneditable Alpha body",
                lambda: focused(win, proc.pid) and title(win, "Noneditable Body Focus")
                and edge(win, 900) == base)
        key(win, "F4")
        observe("restore Alpha title without moving focus",
                lambda: focused(win, proc.pid) and title(win, "Alpha Report"))
        assert traffic()
        PHASE = "stock Ctrl+N opens a distinct owned offline Start window"
        key(win, "ctrl+n")
        other = window("Start")
        assert other != win, "normal window shortcut did not produce an independent owner"
        assert traffic()
        PHASE = "independent Start window has native foreground and exact 900px bounds"
        xdo("windowactivate", "--sync", other)
        resize(other, 900)
        PHASE = "independent window loads its exact synthetic page"
        visit(other, "/other")
        PHASE = "independent window opens the real Work control from its one-row Search"
        second_base = open_work(other, 1)
        PHASE = "independent Work window has no inherited names or marked tabs"
        try:
            verify_work(other, second_base, "work tabs no marked tabs", [], "Other Report")
        except RuntimeError as err:
            raise RuntimeError(f"{err}; geometry={frame.bounds(other)}, "
                               f"owner focused={focused(other, proc.pid)}, "
                               f"deck edge={edge(other, 900)}, "
                               f"exact page title={title(other, 'Other Report')}") from err
        observe("independent Work window still offers Create second set",
                lambda: group_hit(other, second_base, "create second set"))
        assert title(win, "Alpha Report"), "opening the other Work view changed Alpha's title"
        assert traffic()
        key(other, "Escape")
        observe("the independent normal window remains open without its picker",
                lambda: focused(other, proc.pid) and edge(other, 900) == second_base
                and title(other, "Other Report"))
        xdo("windowactivate", "--sync", win)

        PHASE = "exact 1000px transfer preview names Writing without moving Alpha"
        resize(win, 1000)
        base = open_work(win, 2, width=1000)
        verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Alpha Report",
                    width=1000, heading_right=508)
        confirm_move = arm_move(win, base, "writing", ["tab 1 alpha report"], second=False)

        PHASE = "held transfer confirmation is retired at 999px, even after restoring 1000px"
        move(win, confirm_move)
        assert held(win, False) == confirm_move
        deliver(win, proc.pid, "mousedown", 1)
        try:
            assert held(win, True) == confirm_move
            resize(win, 999)
            wait(lambda: edge(win, 999) == base+44+32*2)
            assert held(win, True) == confirm_move and traffic()
            resize(win, 1000)
            wait(lambda: edge(win, 1000) == base+44+32*2)
            assert held(win, True) == confirm_move and traffic()
        finally:
            deliver(win, proc.pid, "mouseup", 1)
        assert held(win, False) == confirm_move and traffic()
        key(win, "Escape")
        base = open_work(win, 2, width=1000)
        verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Alpha Report",
                    width=1000, heading_right=508)

        PHASE = "Escape cancels the exact transfer without changing either live Work set"
        arm_move(win, base, "writing", ["tab 1 alpha report"], second=False)
        key(win, "Escape")
        wait(lambda: edge(win, 1000) == base and title(win, "Alpha Report"))
        base = open_work(win, 2, width=1000)
        verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Alpha Report",
                    width=1000, heading_right=508)

        PHASE = "the independent foreground window retires a physical held transfer"
        confirm_move = arm_move(win, base, "writing", ["tab 1 alpha report"], second=False)
        move(win, confirm_move)
        assert held(win, False) == confirm_move
        deliver(win, proc.pid, "mousedown", 1)
        try:
            assert held(win, True) == confirm_move
            xdo("windowactivate", "--sync", other)
            wait(lambda: focused(other, proc.pid) and not focused(win, proc.pid)
                 and edge(other, 900) == second_base and title(other, "Other Report"))
            assert title(win, "Alpha Report") and traffic()
            xdo("windowactivate", "--sync", win)
            wait(lambda: edge(win, 1000) == base and title(win, "Alpha Report"))
            assert held(win, True) == confirm_move
        finally:
            if not focused(win, proc.pid):
                xdo("windowactivate", "--sync", win)
            deliver(win, proc.pid, "mouseup", 1)
        assert held(win, False) == confirm_move and traffic()
        base = open_work(win, 2, width=1000)
        verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Alpha Report",
                    width=1000, heading_right=508)
        click(win, wait(lambda: group_hit(win, base, "switch to writing", width=1000)))
        verify_work(win, base, "work tabs writing", ["tab 2 beta report"], "Alpha Report",
                    width=1000, heading_right=476)
        click(win, wait(lambda: group_hit(win, base, "switch to research", width=1000)))

        PHASE = "one fresh confirmation transfers only Alpha while Research and Alpha stay current"
        click(win, arm_move(win, base, "writing", ["tab 1 alpha report"], second=False))
        verify_work(win, base, "work tabs research", [], "Alpha Report",
                    width=1000, heading_right=672)
        click(win, wait(lambda: group_hit(win, base, "switch to writing", width=1000)))
        verify_work(win, base, "work tabs writing", ["tab 1 alpha report", "tab 2 beta report"],
                    "Alpha Report", width=1000, heading_right=312)
        assert title(other, "Other Report") and traffic()
        key(win, "Escape")
        wait(lambda: edge(win, 1000) == base and title(win, "Alpha Report"))
        click(win, (380, 361))
        key(win, "F2")
        wait(lambda: title(win, "Draft Retained"))
        key(win, "F4")
        wait(lambda: title(win, "Alpha Report"))
        assert traffic()

        PHASE = "the reverse review visibly fits an exact maximum-length destination"
        base = open_work(win, 2, width=1000)
        click(win, wait(lambda: group_hit(win, base, "switch to research", width=1000)))
        verify_work(win, base, "work tabs research", [], "Alpha Report",
                    width=1000, heading_right=672)
        long_destination = "Research Group Level"
        assert len(long_destination.encode("ascii")) == 20
        rename(win, base, long_destination, width=1000)
        verify_work(win, base, "work tabs research group level", [], "Alpha Report",
                    width=1000, heading_right=672)
        click(win, wait(lambda: group_hit(win, base, "switch to writing", width=1000)))
        confirm_move = arm_move(
            win, base, long_destination.lower(), ["tab 1 alpha report", "tab 2 beta report"],
            second=True,
        )

        PHASE = "explicit reverse confirmation restores membership without disturbing sibling Beta"
        click(win, confirm_move)
        verify_work(win, base, "work tabs writing", ["tab 2 beta report"], "Alpha Report",
                    width=1000, heading_right=476)
        click(win, wait(lambda: group_hit(win, base, "switch to research group level", width=1000)))
        verify_work(win, base, "work tabs research group level", ["tab 1 alpha report"],
                    "Alpha Report", width=1000, heading_right=508)
        rename(win, base, "Research", width=1000)
        verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Alpha Report",
                    width=1000, heading_right=508)
        key(win, "Escape")
        resize(win, 900)

        PHASE = "review second-set merge without closing, activating or requesting a tab"
        base = open_work(win, 2)
        verify_work(win, base, "work tabs research", ["tab 1 alpha report"], "Alpha Report")
        click(win, wait(lambda: group_hit(win, base, "switch to writing")))
        verify_work(win, base, "work tabs writing", ["tab 2 beta report"], "Alpha Report")
        confirmation = arm_merge(win, base)
        assert traffic()

        PHASE = "a held confirmation becomes stale on the existing 899px cutoff"
        move(win, confirmation)
        assert held(win, False) == confirmation
        deliver(win, proc.pid, "mousedown", 1)
        try:
            assert held(win, True) == confirmation
            resize(win, 899)
            wait(lambda: edge(win, 899) == base+44+32*2)
            assert held(win, True) == confirmation and traffic()
        finally:
            deliver(win, proc.pid, "mouseup", 1)
        assert title(win, "Alpha Report") and traffic()
        resize(win, 900)
        key(win, "Escape")
        base = open_work(win, 2)
        verify_work(win, base, "work tabs writing", ["tab 2 beta report"], "Alpha Report")

        PHASE = "Tab moves between Work controls without retiring the armed review"
        arm_merge(win, base)
        for chord in ("Tab", "shift+Tab"):
            key(win, chord)
            verify_work(win, base, "remove second grouping and name",
                        ["tab 2 beta report"], "Alpha Report")
            wait(lambda: merge_hit(win, base, "keep tabs open and merge"))

        PHASE = "Escape retires the armed owned review before an old button release"
        confirmation = wait(lambda: merge_hit(win, base, "keep tabs open and merge"))
        move(win, confirmation)
        assert held(win, False) == confirmation
        deliver(win, proc.pid, "mousedown", 1)
        try:
            held_key(win, confirmation, "Escape")
            observe("Escape hid both native picker and review",
                    lambda: edge(win, 900) == base and title(win, "Alpha Report"))
            assert held(win, True) == confirmation and traffic()
        finally:
            deliver(win, proc.pid, "mouseup", 1)
        assert held(win, False) == confirmation
        assert edge(win, 900) == base and traffic()
        base = open_work(win, 2)
        verify_work(win, base, "work tabs writing", ["tab 2 beta report"], "Alpha Report")
        wait(lambda: merge_hit(win, base, "merge into first"))

        PHASE = "deactivation to the other owned window retires the armed review"
        confirmation = arm_merge(win, base)
        move(win, confirmation)
        assert held(win, False) == confirmation
        deliver(win, proc.pid, "mousedown", 1)
        try:
            assert held(win, True) == confirmation
            xdo("windowactivate", "--sync", other)
            observe("the other exact foreground window retains its own page and deck",
                    lambda: focused(other, proc.pid) and not focused(win, proc.pid)
                    and edge(other, 900) == second_base and title(other, "Other Report"))
            assert title(win, "Alpha Report") and traffic()
            xdo("windowactivate", "--sync", win)
            observe("reactivation sees a closed picker before the stale release",
                    lambda: focused(win, proc.pid) and edge(win, 900) == base
                    and title(win, "Alpha Report"))
            assert held(win, True) == confirmation
        finally:
            if not focused(win, proc.pid):
                xdo("windowactivate", "--sync", win)
            deliver(win, proc.pid, "mouseup", 1)
        assert held(win, False) == confirmation
        assert edge(win, 900) == base and title(other, "Other Report") and traffic()
        base = open_work(win, 2)
        verify_work(win, base, "work tabs writing", ["tab 2 beta report"], "Alpha Report")
        wait(lambda: merge_hit(win, base, "merge into first"))

        PHASE = "fresh explicit confirmation merges both live memberships without changing Alpha"
        click(win, arm_merge(win, base))
        verify_work(win, base, "work tabs research", ["tab 1 alpha report", "tab 2 beta report"],
                    "Alpha Report")
        wait(lambda: group_hit(win, base, "create second set"))
        click(win, wait(lambda: work_row(win, base, 4, "tab 2 beta report")))
        wait(lambda: title(win, "Beta Report") and edge(win, 900) == base)
        assert traffic()

        PHASE = "merged Alpha still owns the original mounted editor draft"
        base = open_work(win, 2)
        click(win, wait(lambda: work_row(win, base, 3, "tab 1 alpha report")))
        wait(lambda: title(win, "Alpha Report") and edge(win, 900) == base)
        click(win, (380, 361))
        key(win, "F2")
        wait(lambda: title(win, "Draft Retained"))
        key(win, "F4")
        wait(lambda: title(win, "Alpha Report"))
        assert traffic()

        PHASE = "normal close of the independent surviving window does not touch Alpha"
        xdo("windowactivate", "--sync", other)
        assert focused(other, proc.pid) and title(other, "Other Report") and traffic()
        key(other, "alt+F4")
        xdo("windowactivate", "--sync", win)
        assert focused(win, proc.pid) and title(win, "Alpha Report") and traffic()

        resize(win, 320)
        PHASE = "320px keeps the stock live Search and never exposes a group action"
        compact_base = wait(lambda: (y if (y:=edge(win,320)) in (86,87) else None))
        key(win, "ctrl+shift+a")
        wait(lambda: edge(win, 320) == compact_base+44+32*2)
        wait(lambda: hit(win, 320, (198, compact_base+7, 114, 27), "recently closed"))
        assert traffic()
        key(win, "Escape", "alt+F4")
        assert proc.wait(timeout=12) == 0 and traffic()
    finally:
        H["close_child"](proc)


def main(args):
    H["assert_private_display"]()
    binary, lib = (Path(a).resolve(strict=True) for a in args)
    assert binary.name == "symul" and os.access(binary, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    with tempfile.TemporaryDirectory(prefix="symul-work-sets-", dir="/tmp") as directory:
        root = Path(directory)
        ready = root / "wm"
        wm = subprocess.Popen([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                               "start", ready, "/usr/bin/openbox"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            wait(lambda: ready.exists() and ready.stat().st_size > 0)
            owner = ready.read_text(encoding="ascii").strip()
            assert re.fullmatch("[1-9][0-9]{0,9}", owner)
            subprocess.run([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                            "verify", owner], check=True, timeout=4, stdout=subprocess.DEVNULL)
            frame = H["NativeFrame"]()
            try:
                with ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
                    server.guard, server.ledger = threading.Lock(), []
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
            H["close_child"](wm)
    print("Native Work sets: explicit create/switch, isolated labels and live pages, stale input, no GETs.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, OSError, RuntimeError, ValueError, subprocess.SubprocessError) as err:
        sys.exit(f"Work sets did not verify: {PHASE}: {err}")
