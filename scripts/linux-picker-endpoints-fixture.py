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
GREEN, HIGHLIGHT = 0x17AC79, 0xE7DEF4
LABELS = {
    "/a": "Amber Signal", "/b": "Boreal", "/c": "Cedar Signal",
    "/d": "Dahlia", "/e": "Elm Signal", "/f": "Fawn",
}
PHASE = "authenticate isolated fixture"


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
            'if(!e.isTrusted||e.repeat||e.altKey||e.ctrlKey||e.shiftKey||e.metaKey||'
            'e.target!==document.body||document.activeElement!==document.body)return;'
            'if(e.key==="b")document.title=title+" Body";'
            'if(e.key==="v")document.title=title;});</script>'
        ).encode("ascii")
        self.send_response(200 if valid else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(page)))
        self.end_headers()
        self.wfile.write(page)


def text_tokens(rows, psm):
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
    return re.findall("[a-z]+", output.lower())


def painted_selection(frame, xid, width, height):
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
    if len(runs) != 1:
        return None
    top, bottom = runs[0]
    words = text_tokens(frame.capture(xid, width, 9, top, 235, bottom - top), 7)
    return "".join(words), top, bottom


def exercise(binary, lib, scratch, frame, server, width, check_clip):
    global PHASE
    PHASE = f"ordinary owned launch at {width}px"
    home = scratch / str(width)
    home.mkdir(mode=0o700)
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": "light"}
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
        with server.guard:
            assert server.ledger[initial:] == expected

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
        PHASE = f"six same-window synthetic sources at {width}px"
        for index, (route, caption) in enumerate(LABELS.items()):
            if index:
                keys("ctrl+t")
                wait(lambda: title("Start"))
            keys("ctrl+l", "ctrl+a")
            write(f"http://127.0.0.1:{server.server_port}{route}")
            keys("Return")
            wait(lambda: title(caption))
            expected.append(route)
            traffic()

        def highlighted(label, caption, w=width, height=620):
            expected_label = re.sub("[^a-z]", "", label.lower())

            def exact():
                if not focused(xid, proc.pid) or not title(caption):
                    return None
                row = painted_selection(frame, xid, w, height)
                return row if row and row[0] == expected_label else None

            hit = wait(exact)
            traffic()
            return hit

        def query(caption, edit_from_middle=False):
            keys("ctrl+shift+a")
            highlighted(caption, caption)
            if edit_from_middle:
                write("igna")
                keys("Home")
                write("S")
                keys("End")
                write("l")
            else:
                write("Signal")
            highlighted("Amber Signal", caption)
            # Isolate the mounted Search header from all matching result rows.
            h = 82 if width >= 720 else 86
            wait(lambda: focused(xid, proc.pid)
                 and "signal" in text_tokens(frame.capture(xid, width, 8, h + 2, width - 16, 35), 11))

        PHASE = f"filtered exact endpoints and ordinary caret editing at {width}px"
        keys("Page_Down")  # outside Search cannot change the active tab
        assert title("Fawn")
        query("Fawn", edit_from_middle=True)
        keys("Page_Down")
        highlighted("Elm Signal", "Fawn")
        keys("ctrl+Page_Up")  # modified input is not an endpoint command
        highlighted("Elm Signal", "Fawn")
        keys("Page_Up")
        highlighted("Amber Signal", "Fawn")
        keys("End")
        write("z")  # focus retained; native End edits Signal → Signalz
        time.sleep(0.15)
        assert focused(xid, proc.pid) and title("Fawn")
        assert painted_selection(frame, xid, width, 620) is None
        keys("Page_Down")  # empty results cannot change the source
        assert title("Fawn")
        keys("BackSpace")
        highlighted("Amber Signal", "Fawn")
        keys("Return")
        wait(lambda: title("Amber Signal"))
        traffic()
        query("Amber Signal")
        keys("Page_Down")
        highlighted("Elm Signal", "Amber Signal")
        keys("Return")
        wait(lambda: title("Elm Signal"))
        traffic()

        if check_clip:
            PHASE = "exact physically clipped sixth row at 720x300"
            resize(720, 300)
            keys("ctrl+shift+a")
            _, top, bottom = highlighted("Elm Signal", "Elm Signal", 720, 300)
            # Elm is the fifth row in the exact six-tab order. Its native
            # paint and the existing 4px row gap prove whether a full next
            # equally-sized row could fit; otherwise no clipped proof.
            assert bottom + 4 + (bottom - top) > 300
            keys("Page_Down")
            highlighted("Elm Signal", "Elm Signal", 720, 300)
            keys("Escape")
            resize(width)

        PHASE = f"ordinary second owner isolation at {width}px"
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
        assert title("Start", other) and title("Elm Signal")
        traffic()
        keys("alt+F4", target=other)
        wait(lambda: focused(xid, proc.pid))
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
                    finally:
                        server.shutdown()
                        worker.join(timeout=2)
            finally:
                frame.close()
        finally:
            H["close_child"](wm)
    print("Native live Search endpoints: 320/900, caret, clipped target, independent window, no extra requests.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, KeyError, OSError, ValueError, RuntimeError,
            subprocess.SubprocessError):
        sys.exit(f"Picker endpoint fixture did not prove: {PHASE}.")
