#!/usr/bin/env python3
"""Native bundled Viewport Size acceptance, under the stock private Xvfb."""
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
H = runpy.run_path(str(HERE / "linux-omnibox-surface-fixture.py"))
wait, xdo, focused, deliver = (H[k] for k in ("wait", "xdo", "focused", "deliver"))
GREEN = 0x17AC79
ROUTES = {"/first": "Viewport First", "/second": "Viewport Second"}
PHASE = "private-display"
CHECKPOINT = "setup"


class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        caption = ROUTES.get(self.path)
        valid = caption and self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        with self.server.guard:
            self.server.ledger.append(self.path if valid else "unrecognized")
        if not valid:
            self.send_error(404)
            return
        page = (f'<!doctype html><meta charset=utf-8><title>{caption}</title>'
                '<link rel=icon href="data:,">'
                '<meta http-equiv=Content-Security-Policy content="default-src \'none\'; '
                'style-src \'unsafe-inline\'; img-src data:; script-src \'nonce-test-draft\'">'
                '<style>html,body{margin:0;width:100%;height:100%;background:#17ac79}'
                'input{position:absolute;left:36px;top:32px;width:112px}</style>'
                '<body tabindex=0><input aria-label="Synthetic draft">'
                '<script nonce=test-draft>const field=document.querySelector("input");'
                'const name=document.title;'
                'field.addEventListener("input",e=>{if(e.isTrusted&&field.value==="draft-stays")'
                'document.title=name+" Draft"});'
                'document.addEventListener("keydown",e=>{if(e.isTrusted&&e.key==="k"&&'
                'e.target===document.body&&field.value==="draft-stays")document.title=name+" Retained"});'
                '</script>').encode("ascii")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(page)))
        self.end_headers()
        self.wfile.write(page)


def snapshot_category(text, width, height):
    """Summarize the synthetic OCR label without logging texts or pixels."""
    if not text:
        return "empty"
    if text == "viewportbeforepanelunavailable":
        return "unavailable-label"
    match = re.fullmatch(r"viewportbeforepanel([1-9][0-9]{0,4})x([1-9][0-9]{0,4})dip", text)
    if not match:
        return "other-text"
    seen_width, seen_height = map(int, match.groups())
    if seen_width != width:
        return "wrong-width-and-height" if seen_height != height else "wrong-width"
    if seen_height == height:
        return "exact-dimensions"
    # The real +124px dock is already required before opening_snapshot.
    if seen_height == height - 124:
        return "matches-post-dock-height"
    return "wrong-height"


def snapshot_row_category(words, width, height):
    plain = words.lower().replace("×", "x")
    token = re.sub(r"[^a-z0-9]+", "", plain)
    known = {
        "viewportsize": "stock-action-title",
        "nativecontentviewsizeindip": "stock-detail-label",
        "chromeextensionsarentsupported": "stock-compatibility-label",
    }
    category = snapshot_category(token, width, height)
    if category != "other-text":
        return category
    if token in known:
        return known[token]
    if re.findall(r"\d+", plain) == [str(width), str(height)]:
        return "expected-digits-ocr-form-mismatch"
    if token.startswith("viewportbeforepanel"):
        return "snapshot-prefix-only-or-malformed"
    return "other-text"


def snapshot_row_bands(tsv, width, height):
    """Assign synthetic TSV words to their physical panel rows; don't log words."""
    bands = [[] for _ in range(3)]
    cross = False
    for line in tsv.splitlines()[1:]:
        fields = line.split("\t", 11)
        if len(fields) != 12 or fields[0] != "5" or not fields[11].strip():
            continue
        y, span = int(fields[7]), int(fields[9])
        if y < 0 or span <= 0:
            raise ValueError("invalid OCR row bounds")
        # The capture starts at y116; each CEF row is 28px with 2px gaps.
        # Scale is 3×. A glyph crossing a row cannot become a row label.
        index = y // 90
        if index < 3 and y + span <= index * 90 + 84:
            bands[index].append(fields[11])
        else:
            cross = True
    labels = [snapshot_row_category(" ".join(words), width, height) for words in bands]
    return ",".join(labels) + ("; cross-band" if cross else "")


def exercise(binary, lib, scratch, frame, server, toolbar_right, toolbar_y):
    global PHASE, CHECKPOINT
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": "light"}
    for name in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME",
                 "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "XDG_STATE_HOME"):
        path = scratch / name
        path.mkdir(mode=0o700)
        env[name] = str(path)
    proc = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    expected = []

    def traffic():
        with server.guard:
            assert server.ledger == expected

    def title(xid, wanted):
        return H["owned"](xid, proc.pid) and xdo("getwindowname", xid) == f"Symul | {wanted}"

    def start():
        try:
            matches = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                          "--name", r"^Symul \| Start$").splitlines()
            if len(matches) == 1 and matches[0].isdecimal():
                xid = int(matches[0])
                if title(xid, "Start"):
                    return xid
        except subprocess.SubprocessError:
            return None

    def key(xid, *items):
        return deliver(xid, proc.pid, "key", "--clearmodifiers", *items)

    def front(xid, caption):
        assert title(xid, caption)
        xdo("windowactivate", "--sync", xid)
        wait(lambda: focused(xid, proc.pid) and title(xid, caption))

    def point(xid, caption, x, y):
        assert title(xid, caption) and focused(xid, proc.pid)
        deliver(xid, proc.pid, "mousemove", "--window", xid, x, y)
        assert title(xid, caption) and focused(xid, proc.pid)
        deliver(xid, proc.pid, "click", "1")

    def resize(xid, w, h):
        deliver(xid, proc.pid, "windowsize", xid, w, h)
        wait(lambda: focused(xid, proc.pid) and frame.bounds(xid) == (w, h, 24))

    def go(xid, route):
        key(xid, "ctrl+l", "ctrl+a")
        deliver(xid, proc.pid, "type", "--clearmodifiers",
                f"http://127.0.0.1:{server.server_port}{route}")
        key(xid, "Return")
        expected.append(route)
        wait(lambda: focused(xid, proc.pid) and title(xid, ROUTES[route]))
        traffic()

    def edge(xid, caption, w, h):
        if not (focused(xid, proc.pid) and title(xid, caption)
                and frame.bounds(xid) == (w, h, 24)):
            return None
        # At 780px the wider rail moves the real draft input across x390.
        # Read an empty document column instead of mistaking the input's
        # intentional non-green paint for an incomplete viewport.
        column = [r[0] for r in frame.capture(xid, w, w-28, 72, 1, 234)]
        first = next((i for i, ink in enumerate(column) if ink == GREEN), None)
        if first is None or any(ink != GREEN for ink in column[first:]):
            return None
        return 72 + first

    def recognized(xid, w, x, y, cols, rows, wanted, observations=None, *, snapshot=False):
        pixels = frame.capture(xid, w, x, y, cols, rows)
        scale = 3
        raw = bytearray()
        for row in pixels:
            data = bytes(v for p in row for v in
                         ((p>>16)&255, (p>>8)&255, p&255)*scale)
            raw.extend(data*scale)
        pnm = f"P6\n{cols*scale} {rows*scale}\n255\n".encode("ascii") + raw
        proc_ocr = subprocess.run(
            ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7"],
            input=pnm, capture_output=True, check=True, timeout=4,
            env={**os.environ, "OMP_THREAD_LIMIT": "1"},
        )
        decoded = proc_ocr.stdout.decode("utf-8").lower()
        if snapshot:
            # OCR may preserve the very multiplication glyph this label paints.
            decoded = decoded.replace("×", "x")
        text = re.sub(r"[^a-z0-9]+", "", decoded)
        if observations is not None and len(observations) < 8 and text not in observations:
            observations.append(text[:64])
        return text == wanted

    def diagnostic_panel_rows(xid, w, width, height):
        # One diagnostic-only OCR of the three bounded, synthetic label rows
        # together. Physical y bounds distinguish a shifted or mixed capture.
        pixels = frame.capture(xid, w, 8, 116, 512, 88)
        raw = bytearray()
        for row in pixels:
            data = bytes(v for p in row for v in
                         ((p>>16)&255, (p>>8)&255, p&255)*3)
            raw.extend(data*3)
        pnm = b"P6\n1536 264\n255\n" + raw
        proc_ocr = subprocess.run(
            ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "6", "tsv"],
            input=pnm, capture_output=True, check=True, timeout=4,
            env={**os.environ, "OMP_THREAD_LIMIT": "1"},
        )
        return snapshot_row_bands(proc_ocr.stdout.decode("utf-8"), width, height)

    def opening_snapshot(xid, caption, w, h, closed):
        width, height = w - 252, h - closed
        wanted = f"viewportbeforepanel{width}x{height}dip"
        observed = set()

        def matches():
            if not focused(xid, proc.pid) or not title(xid, caption):
                return False
            sample = []
            matched = recognized(xid, w, 8, 146, 306, 28, wanted, sample, snapshot=True)
            if sample:
                observed.add(snapshot_category(sample[0], width, height))
            return matched

        try:
            wait(matches)
        except (RuntimeError, subprocess.SubprocessError):
            alternate = "no-owned-window"
            try:
                if (focused(xid, proc.pid) and title(xid, caption)
                        and frame.bounds(xid) == (w, h, 24)):
                    rows = diagnostic_panel_rows(xid, w, width, height)
                    if (focused(xid, proc.pid) and title(xid, caption)
                            and frame.bounds(xid) == (w, h, 24)):
                        alternate = rows
                    else:
                        alternate = "lost-owned-window"
            except (AssertionError, RuntimeError, ValueError, subprocess.SubprocessError):
                alternate = "observation-failed"
            categories = ",".join(sorted(observed)) or "no-eligible-sample"
            print(f"Viewport snapshot OCR categories: primary={categories}; "
                  f"panel rows (action,detail,compatibility)={alternate}", file=sys.stderr)
            # The diagnostic is not an alternate pass path.
            raise

    def show_picker(xid, caption, w, h, closed):
        global CHECKPOINT
        CHECKPOINT = "pre-panel-geometry"
        # Observe actual pre-panel width and height, independently of text.
        assert wait(lambda: edge(xid, caption, w, h)) == closed
        seam = frame.capture(xid, w, 248, closed+34, 8, 1)[0]
        assert all(pixel != GREEN for pixel in seam[:4])
        assert all(pixel == GREEN for pixel in seam[4:])
        assert frame.pixel(xid, w, w//2, h-2) == GREEN
        CHECKPOINT = "toolbar-glyph-and-open"
        # Exact installed toolbar coordinate plus a nonempty physical glyph.
        tx = w - toolbar_right
        probe = frame.capture(xid, w, tx-10, toolbar_y-10, 20, 20)
        assert sum(p == 0x202124 for row in probe for p in row) >= 4
        point(xid, caption, tx, toolbar_y)
        opened = wait(lambda: (e := edge(xid, caption, w, h)) is not None and
                      e > closed + 80 and e)
        assert opened - closed == 124
        CHECKPOINT = "existing-panel-labels"
        wait(lambda: recognized(xid, w, 8, 86, 210, 28, "builtinsymulextension"))
        wait(lambda: recognized(xid, w, 8, 116, 182, 28, "viewportsize"))
        wait(lambda: recognized(xid, w, 8, 176, 285, 28, "chromeextensionsarentsupported"))
        CHECKPOINT = "initial-opening-snapshot"
        opening_snapshot(xid, caption, w, h, closed)
        CHECKPOINT = "open-request-ledger"
        traffic()
        return opened

    def toggle(xid, caption, w, label):
        wait(lambda: focused(xid, proc.pid) and title(xid, caption) and
             recognized(xid, w, w-174, 116, 80, 28, label))
        point(xid, caption, w-134, 130)

    def readout(xid, caption, w, h, without_readout):
        top = wait(lambda: (e := edge(xid, caption, w, h)) is not None
                   and e == without_readout + 34 and e)
        # Independently observe the native content's left boundary and its
        # bottom. The green test page does not set size based on reported DIP.
        across = frame.capture(xid, w, 248, top+34, 8, 1)[0]
        assert all(p != GREEN for p in across[:4]), "native viewport starts before x252"
        assert all(p == GREEN for p in across[4:]), "native viewport starts after x252"
        assert frame.pixel(xid, w, w//2, h-2) == GREEN, "native viewport bottom did not paint"
        wanted = f"viewport{w-252}x{h-top}dip"
        observations = []
        try:
            wait(lambda: focused(xid, proc.pid) and title(xid, caption)
                 and recognized(xid, w, 8, top-31, 225, 28, wanted, observations))
        except (RuntimeError, subprocess.SubprocessError):
            if focused(xid, proc.pid) and title(xid, caption):
                print(f"Synthetic viewport readout: expected {wanted}, observed {observations}",
                      file=sys.stderr)
            raise
        traffic()

    try:
        PHASE = "owned-first-page-and-draft"
        CHECKPOINT = "phase-entry"
        first = wait(start)
        front(first, "Start")
        resize(first, 900, 620)
        go(first, "/first")
        baseline = wait(lambda: edge(first, "Viewport First", 900, 620))
        assert baseline == 83
        point(first, "Viewport First", 314, baseline+42)
        deliver(first, proc.pid, "type", "--clearmodifiers", "draft-stays")
        caption = "Viewport First Draft"
        wait(lambda: title(first, caption))

        PHASE = "toolbar-enable-and-native-geometry"
        CHECKPOINT = "phase-entry"
        panel_top = show_picker(first, caption, 900, 620, baseline)
        CHECKPOINT = "enable-control"
        toggle(first, caption, 900, "enable")
        CHECKPOINT = "open-live-readout"
        readout(first, caption, 900, 620, panel_top)
        CHECKPOINT = "snapshot-after-enable"
        opening_snapshot(first, caption, 900, 620, baseline)
        CHECKPOINT = "close-and-live-readout"
        key(first, "Escape")
        readout(first, caption, 900, 620, baseline)

        PHASE = "real-resize-updates-visible-readout"
        CHECKPOINT = "phase-entry"
        resize(first, 780, 560)
        readout(first, caption, 780, 560, baseline)

        PHASE = "second-window-starts-off"
        CHECKPOINT = "phase-entry"
        point(first, caption, 460, baseline+125)
        key(first, "ctrl+n")
        other = wait(start)
        assert other != first
        front(other, "Start")
        resize(other, 860, 580)
        go(other, "/second")
        assert wait(lambda: edge(other, "Viewport Second", 860, 580)) == baseline
        show_picker(other, "Viewport Second", 860, 580, baseline)
        wait(lambda: recognized(other, 860, 686, 116, 80, 28, "enable"))
        key(other, "Escape")
        assert wait(lambda: edge(other, "Viewport Second", 860, 580)) == baseline

        PHASE = "original-readout-untouched-and-disable"
        CHECKPOINT = "phase-entry"
        front(first, caption)
        readout(first, caption, 780, 560, baseline)
        show_picker(first, caption, 780, 560, baseline+34)
        toggle(first, caption, 780, "disable")
        wait(lambda: edge(first, caption, 780, 560) == baseline+124)
        opening_snapshot(first, caption, 780, 560, baseline+34)
        key(first, "Escape")
        wait(lambda: edge(first, caption, 780, 560) == baseline)
        point(first, caption, 460, baseline+125)
        key(first, "k")
        wait(lambda: title(first, "Viewport First Retained"))
        traffic()

        PHASE = "normal-independent-close"
        CHECKPOINT = "phase-entry"
        front(other, "Viewport Second")
        key(other, "alt+F4")
        wait(lambda: focused(first, proc.pid))
        key(first, "alt+F4")
        assert proc.wait(timeout=12) == 0
        traffic()
    finally:
        H["close_child"](proc)


def main(argv):
    H["assert_private_display"]()
    assert len(argv) in (2, 4)
    browser, lib = (Path(a).resolve(strict=True) for a in argv[:2])
    assert browser.name == "symul" and os.access(browser, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    toolbar_right, toolbar_y = (map(int, argv[2:]) if len(argv) == 4 else (132, 59))
    assert 48 <= toolbar_right <= 195 and 43 <= toolbar_y <= 77
    with tempfile.TemporaryDirectory(prefix="symul-extension-size-", dir="/tmp") as tmp, ExitStack() as stack:
        root = Path(tmp)
        ready = root / "wm"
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
        exercise(browser, lib, root, frame, server, toolbar_right, toolbar_y)
    print("Native Viewport Size: pre-panel snapshot, live resize, isolated windows, retained draft and exact ledger.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, RuntimeError, OSError, subprocess.SubprocessError) as error:
        if isinstance(error, AssertionError) and str(error).startswith("native viewport"):
            print(str(error), file=sys.stderr)
        print(f"VIEWPORT_ADDON_NO_GO {PHASE} checkpoint={CHECKPOINT} ({type(error).__name__})", file=sys.stderr)
        raise SystemExit(1) from None
