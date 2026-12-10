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


def opening_snapshot_matches(text, width, height):
    # Tesseract can read Chromium's multiplication sign as x, =, « or ».
    # Only those glyphs are aliases; the label, decimal values, units and
    # single physical detail band remain exact.
    match = re.fullmatch(
        r"Viewport[ \t]+before[ \t]+panel[ \t]*:[ \t]*"
        r"([0-9]+)[ \t]*[×x=«»][ \t]*([0-9]+)[ \t]+DIP",
        text.strip(),
        re.IGNORECASE | re.ASCII,
    )
    return match is not None and match.groups() == (str(width), str(height))


def comparison_matches(text, width, height, ref_width, ref_height):
    # Require all six numbers, signed deltas, labels and units. The
    # multiplication glyphs may look like x or «; a printed middle dot
    # can OCR as a hyphen only between the complete DIP clauses.
    match = re.fullmatch(
        r"Viewport[ \t]*:[ \t]*([0-9]+)[ \t]*[×x=«»][ \t]*([0-9]+)[ \t]+DIP"
        r"[ \t]*[·•|.-]?[ \t]*Reference[ \t]+"
        r"([0-9]+)[ \t]*[×x=«»][ \t]*([0-9]+)[ \t]+DIP"
        r"[ \t]*[·•|.-]?[ \t]*Change[ \t]+"
        r"([+−-][0-9]+)[ \t]*[×x=«»][ \t]*([+−-][0-9]+)[ \t]+DIP",
        text.strip(),
        re.IGNORECASE | re.ASCII,
    )
    if match is None:
        return False
    *sizes, delta_width, delta_height = match.groups()
    # Normalize a Unicode minus only in the two parsed signed deltas.
    return (
        *sizes, delta_width.replace("−", "-"), delta_height.replace("−", "-"),
    ) == (
        str(width), str(height), str(ref_width), str(ref_height),
        f"{width - ref_width:+}", f"{height - ref_height:+}",
    )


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
            if server.ledger != expected:
                # This listener records only the two fixed fixture route names
                # or "unrecognized", never received URLs, headers, or text.
                print(f"Synthetic viewport ledger: expected {expected}, "
                      f"observed {server.ledger[:8]}", file=sys.stderr)
                raise AssertionError("native viewport request ledger differs")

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

    def recognized(xid, w, x, y, cols, rows, wanted, observations=None, *,
                   snapshot=None, comparison=None):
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
        decoded = proc_ocr.stdout.decode("utf-8")
        if snapshot is not None:
            return opening_snapshot_matches(decoded, *snapshot)
        if comparison is not None:
            observed = decoded.strip()[:115]
            if observations is not None and len(observations) < 8 and observed not in observations:
                observations.append(observed)
            return comparison_matches(decoded, *comparison)
        text = re.sub(r"[^a-z0-9]+", "", decoded.lower())
        if observations is not None and len(observations) < 8 and text not in observations:
            observations.append(text[:64])
        return text == wanted

    def opening_snapshot(xid, caption, w, h, closed):
        width, height = w - 252, h - closed
        wait(lambda: focused(xid, proc.pid) and title(xid, caption)
             and recognized(xid, w, 8, 146, 306, 28, None, snapshot=(width, height)))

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

    def set_reference(xid, caption, w):
        wait(lambda: focused(xid, proc.pid) and title(xid, caption)
             and recognized(xid, w, w-130, 146, 122, 28, "setreference"))
        point(xid, caption, w-69, 160)

    def closed_geometry(xid, caption, w, h, *, wide_edge=None):
        observations = []

        def sample():
            if not (focused(xid, proc.pid) and title(xid, caption)):
                observed = ("owned focus/title not ready",)
            else:
                size = frame.bounds(xid)
                if size != (w, h, 24):
                    observed = ("window bounds", size)
                else:
                    top = edge(xid, caption, w, h)
                    if top is None:
                        observed = ("right content edge not painted",)
                    elif wide_edge is None:
                        # Right-edge paint can be ready while the old left rail
                        # is still present. Wait for both original compact
                        # assertions together, not just for the X window resize.
                        left = frame.capture(xid, w, 8, top+12, 8, 1)[0]
                        bottom = frame.pixel(xid, w, w-28, h-2)
                        if (all(p == GREEN for p in left) and bottom == GREEN
                                and edge(xid, caption, w, h) == top):
                            return top
                        observed = ("compact paint", top, left.count(GREEN), f"{bottom:06x}")
                    else:
                        seam = frame.capture(xid, w, 248, top+34, 8, 1)[0]
                        bottom = frame.pixel(xid, w, w//2, h-2)
                        if (top == wide_edge and all(p != GREEN for p in seam[:4])
                                and all(p == GREEN for p in seam[4:]) and bottom == GREEN
                                and edge(xid, caption, w, h) == top):
                            return top
                        observed = ("wide paint", top, seam[:4].count(GREEN),
                                    seam[4:].count(GREEN), f"{bottom:06x}")
            if observed not in observations and len(observations) < 8:
                observations.append(observed)
            return None

        try:
            return wait(sample)
        except RuntimeError:
            print(f"Synthetic viewport closed geometry: expected {w}x{h}x24 "
                  f"wide_edge={wide_edge}, observations={observations}", file=sys.stderr)
            raise

    def compact_geometry(xid, caption, w, h):
        return closed_geometry(xid, caption, w, h)

    def readout(xid, caption, w, h, without_readout, *, reference=None):
        top = wait(lambda: (e := edge(xid, caption, w, h)) is not None
                   and e == without_readout + 34 and e)
        # Independently observe the native content's left boundary and its
        # bottom. The green test page does not set size based on reported DIP.
        across = frame.capture(xid, w, 248, top+34, 8, 1)[0]
        assert all(p != GREEN for p in across[:4]), "native viewport starts before x252"
        assert all(p == GREEN for p in across[4:]), "native viewport starts after x252"
        assert frame.pixel(xid, w, w//2, h-2) == GREEN, "native viewport bottom did not paint"
        current = (w - 252, h - top)
        wanted = f"viewport{current[0]}x{current[1]}dip"
        comparison = (*current, *reference) if reference is not None else None
        observations = []
        try:
            wait(lambda: focused(xid, proc.pid) and title(xid, caption)
                 and recognized(xid, w, 8, top-31, 590 if comparison else 225, 28,
                                wanted, observations, comparison=comparison))
        except (RuntimeError, subprocess.SubprocessError):
            if focused(xid, proc.pid) and title(xid, caption):
                if comparison is not None:
                    w_live, h_live, w_ref, h_ref = comparison
                    expected = f"{comparison}, changes {w_live-w_ref:+}/{h_live-h_ref:+} DIP"
                else:
                    expected = wanted
                print(f"Synthetic viewport readout: expected {expected}, "
                      f"observed {observations}", file=sys.stderr)
            raise
        traffic()
        return current

    try:
        PHASE = "owned-first-page-and-draft"
        CHECKPOINT = "find-owned-start-window"
        first = wait(start)
        front(first, "Start")
        CHECKPOINT = "initial-wide-x-geometry"
        resize(first, 900, 620)
        CHECKPOINT = "first-document-and-request-ledger"
        go(first, "/first")
        CHECKPOINT = "compact-x-geometry"
        resize(first, 700, 560)
        CHECKPOINT = "compact-owned-full-width-paint"
        compact_baseline = compact_geometry(first, "Viewport First", 700, 560)
        CHECKPOINT = "restore-wide-x-geometry"
        resize(first, 900, 620)
        CHECKPOINT = "restored-wide-edge-seam-and-bottom-paint"
        baseline = closed_geometry(first, "Viewport First", 900, 620, wide_edge=83)
        CHECKPOINT = "owned-web-draft-pointer-and-key-delivery"
        point(first, "Viewport First", 314, baseline+42)
        deliver(first, proc.pid, "type", "--clearmodifiers", "draft-stays")
        CHECKPOINT = "trusted-input-draft-title"
        caption = "Viewport First Draft"
        wait(lambda: title(first, caption))
        traffic()

        PHASE = "toolbar-enable-and-native-geometry"
        CHECKPOINT = "phase-entry"
        panel_top = show_picker(first, caption, 900, 620, baseline)
        CHECKPOINT = "enable-control"
        toggle(first, caption, 900, "enable")
        CHECKPOINT = "open-live-readout"
        original = readout(first, caption, 900, 620, panel_top)
        CHECKPOINT = "snapshot-after-enable"
        opening_snapshot(first, caption, 900, 620, baseline)
        CHECKPOINT = "explicit-reference-without-moving-the-page"
        set_reference(first, caption, 900)
        assert readout(first, caption, 900, 620, panel_top, reference=original) == original
        opening_snapshot(first, caption, 900, 620, baseline)
        CHECKPOINT = "close-and-live-readout"
        key(first, "Escape")
        current = readout(first, caption, 900, 620, baseline, reference=original)
        assert current[0] == original[0] and current[1] > original[1]

        PHASE = "real-resize-updates-visible-readout"
        CHECKPOINT = "phase-entry"
        resize(first, 780, 560)
        current = readout(first, caption, 780, 560, baseline, reference=original)
        assert current[0] < original[0] and current[1] > original[1]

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
        other_top = show_picker(other, "Viewport Second", 860, 580, baseline)
        wait(lambda: recognized(other, 860, 686, 116, 80, 28, "enable"))
        toggle(other, "Viewport Second", 860, "enable")
        readout(other, "Viewport Second", 860, 580, other_top)  # No inherited reference.
        toggle(other, "Viewport Second", 860, "disable")
        wait(lambda: edge(other, "Viewport Second", 860, 580) == other_top)
        key(other, "Escape")
        assert wait(lambda: edge(other, "Viewport Second", 860, 580)) == baseline

        PHASE = "original-readout-untouched-and-disable"
        CHECKPOINT = "phase-entry"
        front(first, caption)
        readout(first, caption, 780, 560, baseline, reference=original)
        panel_top = show_picker(first, caption, 780, 560, baseline+34) - 34
        repin = readout(first, caption, 780, 560, panel_top, reference=original)
        assert repin != original
        set_reference(first, caption, 780)
        assert readout(first, caption, 780, 560, panel_top, reference=repin) == repin
        toggle(first, caption, 780, "disable")
        wait(lambda: edge(first, caption, 780, 560) == baseline+124)
        opening_snapshot(first, caption, 780, 560, baseline+34)
        toggle(first, caption, 780, "enable")
        readout(first, caption, 780, 560, panel_top)  # Disable cleared the saved reference.
        toggle(first, caption, 780, "disable")
        wait(lambda: edge(first, caption, 780, 560) == baseline+124)
        key(first, "Escape")
        wait(lambda: edge(first, caption, 780, 560) == baseline)
        resize(first, 700, 560)
        assert compact_geometry(first, caption, 700, 560) == compact_baseline
        resize(first, 780, 560)
        closed_geometry(first, caption, 780, 560, wide_edge=baseline)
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
    print("Native Viewport Size: pre-panel snapshot, signed reference comparisons, explicit reset, "
          "unchanged compact geometry, isolated windows, retained draft and exact ledger.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, RuntimeError, OSError, subprocess.SubprocessError) as error:
        if isinstance(error, AssertionError) and str(error).startswith("native viewport"):
            print(str(error), file=sys.stderr)
        print(f"VIEWPORT_ADDON_NO_GO {PHASE} checkpoint={CHECKPOINT} ({type(error).__name__})", file=sys.stderr)
        raise SystemExit(1) from None
