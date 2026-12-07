#!/usr/bin/env python3
"""Pinned state in owned native Search results; disposable loopback pages only."""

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
P = runpy.run_path(str(HERE / "linux-picker-endpoints-fixture.py"))
H = P["H"]
OPTICAL = runpy.run_path(str(HERE / "linux-history-text.py"))["optical_line"]
wait, xdo, owned, focused, deliver = (H[k] for k in ("wait", "xdo", "owned", "focused", "deliver"))
SAME = "Harbor Alpine Cedar Meadow Violet Timber Willow River Lighthouse"
ROUTES = {"/harbor": ("127.0.0.1", SAME, "Harbor Body"),
          "/twin": ("localhost", SAME, "Twin Body"),
          "/ridge": ("127.0.0.1", "Ridge Beta", "Ridge Body"),
          "/side": ("127.0.0.1", "Side Window", "Side Body")}
PHASE = "authenticate private display and isolated browser"
DETAIL = "awaiting owned native witness"


class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        host, title, body = ROUTES.get(self.path, ("", "Unexpected", "Unexpected Body"))
        valid = bool(host) and self.headers.get("Host") == f"{host}:{self.server.server_port}"
        with self.server.guard:
            self.server.ledger.append(self.path if valid else "unexpected")
        page = (
            f'<!doctype html><meta charset="utf-8"><title>{title}</title>'
            '<link rel="icon" href="data:,"><meta http-equiv="Content-Security-Policy" '
            'content="default-src \'none\'; style-src \'unsafe-inline\'; img-src data:; '
            'script-src \'nonce-pinMarkerBody\'">'
            '<style>html,body{margin:0;width:100%;height:100%;background:#17ac79}</style>'
            '<body tabindex="0"><script nonce="pinMarkerBody">'
            'const t=document.title;document.addEventListener("keydown",e=>{'
            'if(!e.isTrusted||e.repeat||e.altKey||e.ctrlKey||e.shiftKey||e.metaKey||'
            'e.target!==document.body||document.activeElement!==document.body)return;'
            f'if(e.key==="b")document.title="{body}";if(e.key==="v")document.title=t;'
            '});</script>'
        ).encode("ascii")
        self.send_response(200 if valid else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(page)))
        self.end_headers()
        self.wfile.write(page)


def exercise(browser, lib, home, frame, server):
    global PHASE, DETAIL

    def stage(value):
        global DETAIL
        DETAIL = value

    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": "light"}
    for name in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                 "XDG_RUNTIME_DIR", "XDG_STATE_HOME"):
        directory = home / name
        directory.mkdir(mode=0o700)
        env[name] = str(directory)
    proc = subprocess.Popen([browser], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    expected = []

    def traffic():
        with server.guard:
            if server.ledger != expected:
                stage("exact loopback navigation ledger changed")
                raise AssertionError

    def title(win, caption):
        return owned(win, proc.pid) and xdo("getwindowname", win) == f"Symul | {caption}"

    def same(win, caption):
        return focused(win, proc.pid) and title(win, caption)

    def start():
        try:
            ids = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                      "--name", r"^Symul \| Start$").splitlines()
            if len(ids) == 1 and ids[0].isdecimal() and owned(int(ids[0]), proc.pid):
                return int(ids[0])
        except subprocess.SubprocessError:
            pass
        return None

    def activate(win):
        stage("activate exact browser-process XID")
        assert owned(win, proc.pid)
        xdo("windowactivate", "--sync", win)
        stage("await exact foreground and keyboard focus")
        wait(lambda: focused(win, proc.pid))

    def keys(win, *seq):
        deliver(win, proc.pid, "key", "--clearmodifiers", *seq)

    def write(win, s):
        deliver(win, proc.pid, "type", "--clearmodifiers", s)

    def point(win, x, y):
        deliver(win, proc.pid, "mousemove", "--window", win, x, y)
        deliver(win, proc.pid, "click", "1")

    def resize(win, width):
        stage(f"physical resize of exact owner to {width}x620")
        deliver(win, proc.pid, "windowsize", win, width, 620)

        def measured():
            bounds = frame.bounds(win)
            stage(f"await native client geometry {width}x620x24; observed {bounds}")
            return bounds == (width, 620, 24)

        wait(measured)

    def load(win, route):
        host, caption, _ = ROUTES[route]
        expected.append(route)
        keys(win, "ctrl+l", "ctrl+a")
        write(win, f"http://{host}:{server.server_port}{route}")
        keys(win, "Return")
        wait(lambda: same(win, caption))
        traffic()

    def body(win, width, route):
        _, caption, focused_title = ROUTES[route]
        point(win, width//2, 430)
        keys(win, "b")
        wait(lambda: same(win, focused_title))
        keys(win, "v")
        wait(lambda: same(win, caption))

    def edge(win, width, caption):
        if not same(win, caption):
            stage("exact owned foreground and synthetic source title not jointly witnessed")
            return None
        value = P["green_edge"](frame, win, width)
        stage(f"exact page palette dual-stripe deck boundary {value}")
        return value

    def open_picker(win, width, caption, rows):
        base = wait(lambda: edge(win, width, caption))
        stage(f"closed native boundary at y={base}; validate exact width-specific geometry")
        assert (base == 83) if width == 900 else (85 <= base <= 88)
        stage("physical Ctrl+Shift+A from exact owner")
        keys(win, "ctrl+shift+a")
        expected_edge = base+44+32*rows

        def opened():
            actual = edge(win, width, caption)
            if actual is not None:
                stage(f"live picker {rows} rows: expected deck y={expected_edge}; observed y={actual}")
            return actual == expected_edge

        wait(opened)
        traffic()
        return base

    def close_picker(win, width, caption, base):
        keys(win, "Escape")
        wait(lambda: edge(win, width, caption) == base)
        traffic()

    def row(win, width, caption, base, index, selected, legend, exact=False):
        def normalize(observed):
            return re.sub(r"\b127 *0 *0 *1\b", "127001", observed)

        def known_caption(observed):
            expected = legend.split()
            got = observed.split()
            prefix = next((i for i, (a, b) in enumerate(zip(expected, got)) if a != b),
                          min(len(expected), len(got)))
            return f"prefix {prefix}/{len(expected)}, expected-token flags {[t in got for t in expected]}"

        def witnessed():
            if not same(win, caption) or frame.bounds(win) != (width, 620, 24):
                stage(f"row {index+1}: exact owned foreground, source or client lost")
                return False
            top = base+42+32*index
            stage(f"row {index+1}: exact ownership; capture native 28px palette")
            stripe = frame.capture(win, width, width-22, top, 1, 28)
            color = 0xE7DEF4 if selected else 0xF3F2F8
            count = sum(line[0] == color for line in stripe)
            if count != 28:
                stage(f"row {index+1}: expected {'selected' if selected else 'plain'} paint "
                      f"y={top}..{top+27}, exact pixels {count}/28")
                return False
            stage(f"row {index+1}: exact palette; capture original title crop and OCR")
            sample = frame.capture(win, width, 8, top+3, 304, 22)
            observed = normalize(OPTICAL(sample, {**os.environ, "OMP_THREAD_LIMIT": "1"}))
            if observed == legend or not exact and observed.startswith(legend+" "):
                return True
            # Independent OCR and bounds only describe failure; the original
            # native crop/classifier above still exclusively decides success.
            alternate = normalize(" ".join(P["text_tokens"](sample, 7, "[a-z0-9]+")))
            ink = [x for pixels in sample for x, p in enumerate(pixels)
                   if max((p >> 16) & 255, (p >> 8) & 255, p & 255) < 156]
            bounds = f"{min(ink)}..{max(ink)}/304" if ink else "none"
            stage(f"row {index+1}: exact palette; stock OCR {known_caption(observed)}; "
                  f"alternate {known_caption(alternate)}; exact crop dark ink x={bounds}")
            return False
        wait(witnessed)
        traffic()

    def pin_action(win, caption, base, label):
        # Existing wide native Pin slot at exactly 900px; exact caption in
        # the same stock panel. No click without the real painted control.
        wait(lambda: same(win, caption) and P["text_tokens"](
            frame.capture(win, 900, 11, base+8, 128, 26), 7) == label.split())
        point(win, 76, base+20)
        wait(lambda: edge(win, 900, caption) == base)
        traffic()

    try:
        main = wait(start)
        activate(main)
        resize(main, 900)
        PHASE = "exact wide body mute and existing native pointer Pin"
        load(main, "/harbor")
        body(main, 900, "/harbor")
        keys(main, "ctrl+shift+m")
        base = open_picker(main, 900, SAME, 1)
        row(main, 900, SAME, base, 0, True, "muted harbor alpine")
        pin_action(main, SAME, base, "pin current tab")

        PHASE = "same-title peer on exact different loopback hostname and unrelated active tab"
        for route in ("/twin", "/ridge"):
            keys(main, "ctrl+t")
            wait(lambda: same(main, "Start"))
            load(main, route)
        body(main, 900, "/ridge")
        keys(main, "ctrl+n")
        other = wait(start)
        assert main != other and title(main, "Ridge Beta")
        activate(other)
        resize(other, 320)
        load(other, "/side")
        base = open_picker(other, 320, "Side Window", 1)
        row(other, 320, "Side Window", base, 0, True, "side window", exact=True)
        close_picker(other, 320, "Side Window", base)

        for width in (900, 320):
            PHASE = f"same pinned muted background with exact host and readable title at {width}px"
            activate(main)
            resize(main, width)
            base = open_picker(main, width, "Ridge Beta", 3)
            row(main, width, "Ridge Beta", base, 0, False, "pinned muted 127001 harbor alpine")
            row(main, width, "Ridge Beta", base, 1, False, "localhost harbor alpine")
            row(main, width, "Ridge Beta", base, 2, True, "ridge beta", exact=True)
            if width == 320:
                PHASE = "Pinned is a visual state, not fabricated searchable title text"
                write(main, "Pinned")
                def no_results():
                    panel_end = edge(main, 320, "Ridge Beta")
                    if panel_end is None or not base+48 < panel_end < base+108:
                        return False
                    rows = frame.capture(main, 320, 8, base+42, 304, panel_end-base-48)
                    return OPTICAL(rows, {**os.environ, "OMP_THREAD_LIMIT": "1"}) == "no matching tabs"
                wait(no_results)
                traffic()
            close_picker(main, width, "Ridge Beta", base)

        PHASE = "existing wide pointer Unpin on the exact original tab"
        resize(main, 900)
        body(main, 900, "/ridge")
        keys(main, "ctrl+1")
        wait(lambda: same(main, SAME))
        body(main, 900, "/harbor")  # Independent page-body identity despite duplicate title.
        base = open_picker(main, 900, SAME, 3)
        row(main, 900, SAME, base, 0, True, "pinned muted 127001 harbor alpine")
        pin_action(main, SAME, base, "unpin current tab")
        body(main, 900, "/harbor")
        keys(main, "ctrl+3")
        wait(lambda: same(main, "Ridge Beta"))

        PHASE = "compact background after Unpin retains only mute and host"
        resize(main, 320)
        base = open_picker(main, 320, "Ridge Beta", 3)
        row(main, 320, "Ridge Beta", base, 0, False, "muted 127001 harbor alpine")
        row(main, 320, "Ridge Beta", base, 1, False, "localhost harbor alpine")
        row(main, 320, "Ridge Beta", base, 2, True, "ridge beta", exact=True)
        close_picker(main, 320, "Ridge Beta", base)

        PHASE = "independent owner remains unpinned and exact request ledger"
        activate(other)
        base = open_picker(other, 320, "Side Window", 1)
        row(other, 320, "Side Window", base, 0, True, "side window", exact=True)
        close_picker(other, 320, "Side Window", base)
        keys(other, "alt+F4")
        wait(lambda: same(main, "Ridge Beta"))
        keys(main, "alt+F4")
        assert proc.wait(timeout=12) == 0
        traffic()
    finally:
        H["close_child"](proc)


def main(args):
    H["assert_private_display"]()
    browser, lib = (Path(path).resolve(strict=True) for path in args)
    assert browser.name == "symul" and os.access(browser, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    assert (lib.parent / "locales").is_dir()
    with tempfile.TemporaryDirectory(prefix="symul-pin-label-", dir="/tmp") as folder, ExitStack() as stack:
        scratch = Path(folder)
        ready = scratch / "wm"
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
        exercise(browser, lib, scratch, frame, server)
    print("Native pinned labels: 320/900, exact live states/hosts, pointer Pin/Unpin, separate window, no extra requests.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        sys.exit(f"Native pinned marker fixture did not prove: {PHASE}; {DETAIL}; {type(error).__name__}")
