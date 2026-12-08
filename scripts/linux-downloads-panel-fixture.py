#!/usr/bin/env python3
"""Use real native chrome and a loopback attachment; no test-only product hooks."""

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
        keys(other, "alt+F4")
        wait(lambda: lookup("Start") is None)
        xdo("windowactivate", "--sync", xid)
        wait(lambda: settled(xid, "Download Control"))
        click_downloads(xid)
        wait(lambda: check_panel(xid, "Download Control", CANCELED))
        traffic()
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
    print("Native Downloads: exact toolbar, confirmed cancellation, local-window isolation and normal close.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, KeyError, OSError, ValueError, RuntimeError,
            subprocess.SubprocessError) as error:
        sys.exit(f"Native Downloads withheld ({PHASE}; {type(error).__name__}).")
