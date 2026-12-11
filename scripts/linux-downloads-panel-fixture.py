#!/usr/bin/env python3
"""Use real native chrome and a loopback attachment; no test-only product hooks."""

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
SUPPORT = runpy.run_path(str(HERE / "linux-omnibox-surface-fixture.py"))
VIEWPORT_TOP = runpy.run_path(str(HERE / "linux-deck-paint.py"))["viewport_top"]
WIDTH, HEIGHT = 900, 620
EMPTY = "no recorded downloads"
CANCELED = "1 attachment not saved"
PHASE = "private display setup"


def need(condition):
    if not condition:
        raise RuntimeError("downloads witness guard failed")


class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        allowed = self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        allowed = allowed and self.path in ("/start", "/after", "/attachment")
        with self.server.guard:
            self.server.ledger.append(self.path if allowed else "unexpected")
        if allowed and self.path == "/attachment":
            body = b"synthetic attachment witness\n"
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Disposition", 'attachment; filename="fixture-not-saved.txt"')
        else:
            page = "Download Witness" if self.path == "/start" else "Download Control"
            link = '<a href="/attachment">Request fixture attachment</a>' if self.path == "/start" else ""
            body = (
                '<!doctype html><meta charset="utf-8">'
                '<meta http-equiv="Content-Security-Policy" content="default-src '
                "'none'; style-src 'unsafe-inline'; img-src data:\">"
                '<link rel="icon" href="data:,">'
                f"<title>{page}</title>"
                "<style>html{background:#17ac79}a{position:absolute;left:24%;top:15%;"
                "width:60%;height:50%;display:block}</style>"
                f"{link}"
            ).encode("ascii")
            self.send_response(200 if allowed else 404)
            self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def native_words(frame, xid):
    # The fixture is the only foreground content. Inspect client pixels after
    # exact XID ownership and settled geometry, never root or personal pixels.
    image = frame.capture(xid, WIDTH, 4, 80, 476, 144)
    data = bytearray()
    for row in image:
        line = bytearray()
        for px in row:
            red, green, blue = (px >> 16) & 255, (px >> 8) & 255, px & 255
            line.extend(bytes(((2 * red + 5 * green + blue) // 8,)) * 2)
        data.extend(line * 2)
    words = subprocess.run(
        ["/usr/bin/tesseract", "stdin", "stdout", "-l", "eng", "--psm", "11"],
        input=b"P5\n952 288\n255\n" + data, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        check=True, timeout=4, env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    ).stdout.decode("utf-8")
    return " ".join(re.findall(r"[0-9a-z]+", words.lower()))


def exercise(binary, lib, frame, server, private, right_inset, toolbar_y):
    global PHASE
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_PRELOAD": str(lib), "LD_LIBRARY_PATH": str(lib.parent),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": "light"}
    for key in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        folder = private / key
        folder.mkdir(mode=0o700)
        env[key] = str(folder)
    destination = Path(env["HOME"]) / "Downloads"
    destination.mkdir(mode=0o700)
    (Path(env["XDG_CONFIG_HOME"]) / "user-dirs.dirs").write_text(
        'XDG_DOWNLOAD_DIR="$HOME/Downloads"\n', encoding="ascii",
    )
    env["XDG_DOWNLOAD_DIR"] = str(destination)
    url = f"http://127.0.0.1:{server.server_port}"
    proc = subprocess.Popen(
        [binary, f"--start-url={url}/start"], env=env, stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    xdo, wait, focused = (SUPPORT[name] for name in ("xdo", "wait", "focused"))
    expected = ["/start"]

    def traffic():
        with server.guard:
            need(server.ledger == expected)

    def lookup(title):
        try:
            names = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                        "--name", "^Symul \\| " + title + "$").splitlines()
            if len(names) == 1 and names[0].isdecimal():
                xid = int(names[0])
                if 0 < xid < 2**32 and SUPPORT["owned"](xid, proc.pid):
                    return xid
        except subprocess.SubprocessError:
            pass
        return None

    def action(xid, *args):
        SUPPORT["deliver"](xid, proc.pid, *args)

    def keys(xid, *values):
        action(xid, "key", "--clearmodifiers", *values)

    def settled(xid, title):
        return (focused(xid, proc.pid)
                and xdo("getwindowname", xid) == f"Symul | {title}"
                and frame.bounds(xid) == (WIDTH, HEIGHT, 24))

    def size(xid, title):
        xdo("windowactivate", "--sync", xid)
        action(xid, "windowsize", xid, WIDTH, HEIGHT)
        wait(lambda: settled(xid, title))

    def click_downloads(xid):
        action(xid, "mousemove", "--window", xid, WIDTH - right_inset, toolbar_y)
        action(xid, "click", "1")

    def check_panel(xid, title, text):
        return settled(xid, title) and text in native_words(frame, xid)

    def exact_reset(xid, title, observation=None):
        def no_reset(reason):
            if observation is not None:
                observation["reset_caption"] = reason
            return None

        if not settled(xid, title):
            return no_reset("exact owner/title/geometry did not settle")
        words = native_words(frame, xid)
        if CANCELED not in words:
            return no_reset(f"count not recognized in panel paint {words[:160]!r}")
        # Native three 24px rows plus two 2px gaps. Both owned page
        # stripes give the same deck edge; the Reset slot is left of Done.
        green = 0x17AC79
        edge = VIEWPORT_TOP(frame.capture(xid, WIDTH, 256, 0, 8, 260),
                            frame.capture(xid, WIDTH, WIDTH-12, 0, 8, 260), green)
        if edge is None or not 149 <= edge <= 195:
            return no_reset(f"owned deck edge {edge}, expected 149..195")
        y = edge-76
        x, w, h = WIDTH-12-62-6-112, 112, 24
        rows = frame.capture(xid, WIDTH, x, y, w, h)
        ink = [(u, v) for v, row in enumerate(rows) for u, p in enumerate(row)
               if max(p >> 16, (p >> 8)&255, p&255) < 160]
        if len(ink) < 12:
            return no_reset(f"complete caption crop at {(x, y, w, h)} has {len(ink)} ink pixels")
        left, first = min(u for u, _ in ink), min(v for _, v in ink)
        right, last = max(u for u, _ in ink), max(v for _, v in ink)
        if not (1 < left < right < w-2 and 0 < first < last < h-1):
            return no_reset(f"caption ink {(left, first, right, last)} escapes {(x, y, w, h)}")
        scale, pad = 4, 16
        width = (right-left+1)*scale+2*pad
        border = b"\xff"*pad
        bitmap = [b"\xff"*width]*pad
        for row in rows[first:last+1]:
            gray = b"".join(bytes([(77*(p >> 16) + 150*((p >> 8)&255) + 29*(p&255)) >> 8])*scale
                            for p in row[left:right+1])
            bitmap.extend([border + gray + border]*scale)
        bitmap.extend([b"\xff"*width]*pad)
        output = subprocess.run(
            ["/usr/bin/tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7", "--dpi", "300"],
            input=f"P5\n{width} {len(bitmap)}\n255\n".encode("ascii")+b"".join(bitmap),
            capture_output=True, timeout=4, check=True,
        ).stdout.decode("utf-8")
        actual = " ".join(re.findall("[a-z]+", output.casefold()))
        if actual != "reset count":
            return no_reset(f"strict OCR yielded {actual[:80]!r} at {(x, y, w, h)}")
        return (x+(left+right)//2, y+(first+last)//2)

    def pointer_state(xid):
        query = frame.x.XQueryPointer
        ptr, wid, i, u = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
        query.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(wid),
                          *([c.POINTER(i)]*4), c.POINTER(u)]
        query.restype = i
        root, child = wid(), wid()
        rx, ry, x, y, mask = i(), i(), i(), i(), u()
        need(query(frame.display, xid, *(c.byref(value) for value in
                                        (root, child, rx, ry, x, y, mask))))
        return x.value, y.value, mask.value

    def check_hidden(xid, title):
        if not settled(xid, title):
            return False
        words = native_words(frame, xid)
        return EMPTY not in words and CANCELED not in words

    try:
        PHASE = "the real toolbar initially opens an empty, window-local panel"
        xid = wait(lambda: lookup("Download Witness"))
        size(xid, "Download Witness")
        wait(lambda: frame.chrome(xid, WIDTH, "light"))
        traffic()
        click_downloads(xid)
        wait(lambda: check_panel(xid, "Download Witness", EMPTY))
        traffic()
        keys(xid, "Escape")
        wait(lambda: check_hidden(xid, "Download Witness"))
        keys(xid, "Return")
        wait(lambda: check_panel(xid, "Download Witness", EMPTY))
        keys(xid, "Escape")
        wait(lambda: check_hidden(xid, "Download Witness"))
        traffic()

        PHASE = "one real attachment is canceled and appears in the toolbar panel"
        # Preserve the original deck-local hit with the 252px rail.
        action(xid, "mousemove", "--window", xid, 464, 280)
        action(xid, "click", "1")
        expected.append("/attachment")
        def got_attachment():
            with server.guard:
                return server.ledger == expected
        wait(got_attachment)

        def shows_cancellation_notice():
            return (settled(xid, "Download Witness")
                    and subprocess.run(
                        [sys.executable, "-IB", str(HERE / "linux-chrome-colors.py"),
                         str(xid), "attachment-visible", "--concept-rail"],
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=4,
                    ).returncode == 0)

        # Cancellation must settle while the original page owns the browser.
        # Chromium may stage briefly; only a retained artifact fails this proof.
        wait(lambda: not any(destination.iterdir()) and shows_cancellation_notice())
        click_downloads(xid)
        wait(lambda: check_panel(xid, "Download Witness", CANCELED))
        traffic()
        need(not any(destination.iterdir()))
        keys(xid, "Escape")
        wait(lambda: check_hidden(xid, "Download Witness"))
        keys(xid, "ctrl+l", "ctrl+a")
        action(xid, "type", "--clearmodifiers", f"{url}/after")
        keys(xid, "Return")
        expected.append("/after")
        wait(lambda: settled(xid, "Download Control"))
        click_downloads(xid)
        wait(lambda: check_panel(xid, "Download Control", CANCELED))
        traffic()
        keys(xid, "Escape")
        wait(lambda: check_hidden(xid, "Download Control"))

        PHASE = "a distinct live window cannot see the recorded cancellation"
        action(xid, "mousemove", "--window", xid, 500, 515)
        action(xid, "click", "1")
        keys(xid, "ctrl+n")
        other = wait(lambda: lookup("Start"))
        need(other != xid)
        size(other, "Start")
        click_downloads(other)
        wait(lambda: check_panel(other, "Start", EMPTY))
        need(not check_panel(other, "Start", CANCELED))
        traffic()
        keys(other, "Escape")
        wait(lambda: check_hidden(other, "Start"))
        xdo("windowactivate", "--sync", xid)
        wait(lambda: settled(xid, "Download Control"))

        PHASE = "a held old Reset action is revoked by genuine window deactivation"
        click_downloads(xid)
        hit_x, hit_y = wait(lambda: exact_reset(xid, "Download Control"))
        action(xid, "mousemove", "--window", xid, hit_x, hit_y)
        need(pointer_state(xid) == (hit_x, hit_y, 0))
        action(xid, "mousedown", "1")
        try:
            need(pointer_state(xid) == (hit_x, hit_y, 256))
            xdo("windowactivate", "--sync", other)
            wait(lambda: settled(other, "Start") and not focused(xid, proc.pid))
            xdo("windowactivate", "--sync", xid)
            wait(lambda: check_hidden(xid, "Download Control"))
            # Keep the original action coordinates and demonstrably held button.
            need(pointer_state(xid) == (hit_x, hit_y, 256))
        finally:
            xdo("mouseup", "1")
        need(pointer_state(xid) == (hit_x, hit_y, 0))
        wait(lambda: check_hidden(xid, "Download Control"))
        traffic()

        PHASE = "a real focused key resets only the still-open owned activity count"
        click_downloads(xid)
        wait(lambda: exact_reset(xid, "Download Control"))  # stale input did not reset
        # Open normally focuses Done; Shift+Tab reaches the sole Reset control.
        keys(xid, "shift+Tab", "space")
        wait(lambda: check_panel(xid, "Download Control", EMPTY))
        need(not check_panel(xid, "Download Control", CANCELED))
        keys(xid, "Escape")
        wait(lambda: check_hidden(xid, "Download Control"))
        click_downloads(xid)
        wait(lambda: check_panel(xid, "Download Control", EMPTY))
        traffic()

        observation = {}

        def renewed_receipt():
            observation["destination_empty"] = not any(destination.iterdir())
            observation["terminal_notice"] = (
                observation["destination_empty"] and shows_cancellation_notice()
            )
            return observation["terminal_notice"]

        def renewed_panel(text):
            if not settled(xid, "Download Witness"):
                observation["panel_paint"] = "exact owner/title/geometry did not settle"
                return False
            words = native_words(frame, xid)
            observation["panel_paint"] = words[:160]
            return text in words

        try:
            PHASE = "renewed cancellation: Escape dismisses the old empty panel"
            keys(xid, "Escape")
            wait(lambda: check_hidden(xid, "Download Control"))
            PHASE = "renewed cancellation: explicit navigation settles in the original XID"
            keys(xid, "ctrl+l", "ctrl+a")
            action(xid, "type", "--clearmodifiers", f"{url}/start")
            keys(xid, "Return")
            expected.append("/start")
            wait(lambda: settled(xid, "Download Witness"))
            PHASE = "renewed cancellation: physical link click gives the exact request ledger"
            action(xid, "mousemove", "--window", xid, 464, 280)
            action(xid, "click", "1")
            expected.append("/attachment")
            wait(got_attachment)
            PHASE = "renewed cancellation: exact owned terminal notice and no destination entry"
            wait(renewed_receipt)
            PHASE = "renewed cancellation: exact single count and complete Reset caption"
            click_downloads(xid)
            hit_x, hit_y = wait(lambda: exact_reset(xid, "Download Witness", observation))
            PHASE = "renewed cancellation: physical reset shows empty in the same owned panel"
            action(xid, "mousemove", "--window", xid, hit_x, hit_y)
            action(xid, "click", "1")
            wait(lambda: renewed_panel(EMPTY))
            PHASE = "renewed cancellation: no additional request from the pointer reset"
            traffic()
        except (AssertionError, RuntimeError, subprocess.SubprocessError):
            # This server stores only three fixture paths or the literal "unexpected".
            # The frame samples above come only from the authenticated fixture window.
            with server.guard:
                actual = server.ledger[:12]
                extra = len(server.ledger) - len(actual)
            print(f"Downloads synthetic evidence: ledger={actual!r}; extra={extra}; "
                  f"expected={expected!r}; last checks={observation!r}", file=sys.stderr)
            raise

        PHASE = "the independent window stayed empty and both close normally"
        xdo("windowactivate", "--sync", other)
        wait(lambda: settled(other, "Start"))
        click_downloads(other)
        wait(lambda: check_panel(other, "Start", EMPTY))
        need(not check_panel(other, "Start", CANCELED))
        keys(other, "alt+F4")
        wait(lambda: lookup("Start") is None)
        xdo("windowactivate", "--sync", xid)
        wait(lambda: settled(xid, "Download Witness"))
        keys(xid, "alt+F4")
        need(proc.wait(timeout=SUPPORT["TIMEOUT"]) == 0)
        traffic()
        need(not any(destination.iterdir()))
    finally:
        SUPPORT["close_child"](proc)


def main(args):
    SUPPORT["assert_private_display"]()
    need(len(args) in (2, 4))
    binary, lib = (Path(value).resolve(strict=True) for value in args[:2])
    need(binary.name == "symul" and os.access(binary, os.X_OK))
    need(lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file())
    need((lib.parent / "locales").is_dir())
    inset, y = (96, 59) if len(args) == 2 else tuple(map(int, args[2:]))
    need(32 <= inset <= 200 and 35 <= y <= 75)
    with tempfile.TemporaryDirectory(prefix="symul-dl-", dir="/tmp") as folder:
        private = Path(folder)
        ready = private / "wm.ready"
        setup = [sys.executable, "-IB", str(HERE / "linux-offline-x11-ready.py")]
        wm = subprocess.Popen([*setup, "start", ready, "/usr/bin/openbox"],
                              stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL)
        try:
            SUPPORT["wait"](lambda: ready.is_file() and ready.stat().st_size > 0)
            owner = ready.read_text(encoding="ascii").strip()
            need(re.fullmatch(r"[1-9][0-9]{0,9}", owner))
            verify = [*setup, "verify", owner]
            subprocess.run(verify, check=True, timeout=4, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL)
            frame = SUPPORT["NativeFrame"]()
            try:
                with ThreadingHTTPServer(("127.0.0.1", 0), Source) as server:
                    server.ledger, server.guard = [], threading.Lock()
                    listener = threading.Thread(target=server.serve_forever, daemon=True)
                    listener.start()
                    try:
                        exercise(binary, lib, frame, server, private, inset, y)
                    finally:
                        server.shutdown()
                        listener.join(timeout=2)
            finally:
                frame.close()
            subprocess.run(verify, check=True, timeout=4, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL)
        finally:
            SUPPORT["close_child"](wm)
    print("Native Downloads: confirmed cancellation, exact count reset by keys and pointer, "
          "stale release and window isolation, no destination file, and normal close.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, KeyError, OSError, ValueError, RuntimeError,
            subprocess.SubprocessError) as error:
        sys.exit(f"Native Downloads withheld ({PHASE}; {type(error).__name__}).")
