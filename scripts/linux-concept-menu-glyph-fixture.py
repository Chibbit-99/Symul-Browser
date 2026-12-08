#!/usr/bin/env python3
"""Native wide Menu paint, pointer ownership, focus and compact fallback."""

from collections import Counter
import ctypes as c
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
NativeFrame, wait, xdo = H["NativeFrame"], H["wait"], H["xdo"]
owned, focused, deliver = H["owned"], H["focused"], H["deliver"]
WIDTH, HEIGHT = 900, 620
TRIGGER = (860, 44, 32, 30)
HIT = (876, 59)
GREEN = H["GREEN"]
DARK_COMPACT_CANVAS = 0x181620
PALETTE = {
    "light": (0xFFFFFF, 0xE8EAED, 0xDADCE0, 0xCFD3DA, 0x202124),
    "dark": (0x35363A, 0x2B2C30, 0x3C4043, 0x2B2C30, 0xE8EAED),
}
PHASE = "authenticated private display"


def rgb(pixel):
    return (pixel >> 16, (pixel >> 8) & 255, pixel & 255)


def trigger_crop(frame, xid):
    return frame.capture(xid, WIDTH, *TRIGGER)


def dot_profile(pixels, fill, text):
    rgb0 = rgb(fill)
    maximum = max(abs(a - b) for a, b in zip(rgb0, rgb(text)))
    groups = []
    current = []
    ready = 0
    for y, row in enumerate(pixels):
        # Observe only the glyph interior; the existing focus ring is separate.
        if not 6 <= y <= 23:
            continue
        dark_or_light_ink = [(x, y) for x, pixel in enumerate(row)
                             if 8 <= x <= 23 and
                             max(abs(a - b) for a, b in zip(rgb(pixel), rgb0)) * 4 >= maximum]
        if dark_or_light_ink:
            current.extend(dark_or_light_ink)
        elif current:
            groups.append(current)
            current = []
        ready += bool(dark_or_light_ink)
    if current:
        groups.append(current)
    return ready, [(min(x for x, _ in p), max(x for x, _ in p),
                    min(y for _, y in p), max(y for _, y in p)) for p in groups]


def qualifies_trigger(pixels, fill, text):
    # Both side bands belong to the existing same-size LabelButton. In the old
    # Linux capture they were grey even though the adjacent toolbar was white.
    bands = [p for row in pixels[5:25] for p in row[4:9] + row[23:28]]
    if sum(p == fill for p in bands) < 180:
        return False
    ink, boxes = dot_profile(pixels, fill, text)
    if len(boxes) != 3 or not 6 <= ink <= 12:
        return False
    if not all(2 <= r - l + 1 <= 5 and 2 <= b - t + 1 <= 5
               and 29 <= l + r <= 33 for l, r, t, b in boxes):
        return False
    return 25 <= boxes[0][2] + boxes[2][3] <= 32


def has_trigger_focus(frame, xid):
    # The paint is confined to the documented native trigger's own ring.
    # Its actual neutral fill/dots don't satisfy this saturated-blue test.
    def blue(p):
        r, g, b = rgb(p)
        return b >= 125 and b - r >= 52 and b - g >= 25

    rows = frame.capture(xid, WIDTH, 853, 38, 46, 42)
    def vertical(columns):
        return any(sum(blue(rows[y][x]) for y in range(12, 28)) >= 8 for x in columns)
    return vertical(range(0, 11)) and vertical(range(35, 46))


def pointer_is_on(frame, xid, point):
    # Same bounded real X11 pointer ancestry used by the native concept rail
    # proof. A matching PID/title or targeted xdotool motion alone isn't proof.
    int_p = c.POINTER(c.c_int)
    win_p = c.POINTER(c.c_ulong)
    frame.x.XDefaultRootWindow.argtypes = [c.c_void_p]
    frame.x.XDefaultRootWindow.restype = c.c_ulong
    frame.x.XQueryPointer.argtypes = [
        c.c_void_p, c.c_ulong, win_p, win_p, int_p, int_p, int_p, int_p, c.POINTER(c.c_uint),
    ]
    frame.x.XQueryPointer.restype = c.c_int
    current = frame.x.XDefaultRootWindow(frame.display)
    for _ in range(8):
        root, child = c.c_ulong(), c.c_ulong()
        rx, ry, wx, wy = (c.c_int() for _ in range(4))
        flags = c.c_uint()
        if not frame.x.XQueryPointer(frame.display, current, *(
                c.byref(v) for v in (root, child, rx, ry, wx, wy, flags))):
            return False
        if current == xid:
            return child.value == 0 and point == (wx.value, wy.value)
        if child.value in (0, current):
            return False
        current = child.value
    return False


def deck_edge(frame, xid, width):
    left = 256 if width >= 720 else 4
    edges = []
    for x in (left, width - 12):
        rows = frame.capture(xid, width, x, 40, 6, 215)
        pure = [all(p == GREEN for p in row) for row in rows]
        edge = next((y + 40 for y in range(len(pure) - 9)
                     if all(pure[y:y + 10])), None)
        if edge is None or frame.pixel(xid, width, x, HEIGHT - 12) != GREEN:
            return None
        edges.append(edge)
    return edges[0] if edges[0] == edges[1] else None


def label_tokens(clip, invert=False):
    w, h = len(clip[0]), len(clip)
    data = bytearray()
    for row in clip:
        scan = bytes((255 - v if invert else v) for p in row for v in rgb(p) * 3)
        data.extend(scan * 3)
    ocr = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7"],
        input=f"P6\n{3*w} {3*h}\n255\n".encode("ascii") + data,
        capture_output=True, check=True, timeout=5,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    ).stdout.decode("utf-8")
    return re.findall(r"[a-z]+", ocr.lower())


def label_at(frame, xid, width, x, y, w, h, want):
    clip = frame.capture(xid, width, x, y, w, h)
    return "".join(label_tokens(clip)) == want


def compact_text_menu(frame, xid, edge, theme):
    # Current compact strip: 8px padding, 204px summary and 6px gap;
    # the existing 70×30 stock Menu is x218..287 in this exact shell.
    # Callers have already qualified the exact owned, closed 320px deck.
    if theme != "dark":
        return label_at(frame, xid, 320, 222, edge - 30, 62, 25, "menu")
    clip = frame.capture(xid, 320, 222, edge - 30, 62, 25)
    matching = sum(pixel == DARK_COMPACT_CANVAS for row in clip for pixel in row)
    if matching * 2 <= 62 * 25:
        return False
    # CI observed the stock dark crop parse only with inverted polarity.
    # Preserve every pixel and require one exact token; never fall back to raw.
    return label_tokens(clip, invert=True) == ["menu"]

def compact_diagnostic(frame, xid, edge, closed):
    print(f"Owned compact deck edge={edge}, observed closed edge={closed}", file=sys.stderr)
    if edge is None or edge != closed:
        return
    # Run only after the exact owner and closed native deck are revalidated.
    # Emit finite classes and a dominant palette sample, not OCR or pixels.
    clip = frame.capture(xid, 320, 222, closed - 30, 62, 25)
    fill, population = Counter(p for row in clip for p in row).most_common(1)[0]

    def classify(tokens):
        return "MENU" if "".join(tokens) == "menu" else "OTHER" if tokens else "EMPTY"

    try:
        ordinary = classify(label_tokens(clip))
        inverted = classify(label_tokens(clip, invert=True))
    except (subprocess.SubprocessError, UnicodeError) as error:
        print(f"Owned compact OCR diagnostic unavailable ({type(error).__name__})", file=sys.stderr)
        return
    print(f"Owned compact crop majority=0x{fill:06x}/{population}; "
          f"original OCR={ordinary}, polarity-only diagnostic={inverted}",
          file=sys.stderr)


def exercise(binary, lib, base, frame, server, theme, ordinal, mode):
    global PHASE
    PHASE = f"{theme}: fresh owned native window"
    idle, hover, pressed, opened, text = PALETTE[theme]
    home = base / theme
    home.mkdir(mode=0o700)
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": theme}
    for name in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                 "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        folder = home / name
        folder.mkdir(mode=0o700)
        env[name] = str(folder)
    proc = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def start():
        try:
            ids = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                      "--name", r"^Symul \| Start$").splitlines()
            if len(ids) == 1 and ids[0].isdecimal():
                xid = int(ids[0])
                if 0 < xid < 2**32 and owned(xid, proc.pid):
                    return xid
        except subprocess.SubprocessError:
            pass
        return None

    def traffic():
        with server.guard:
            if server.ledger != ["paint"] * ordinal:
                raise RuntimeError("the synthetic request ledger changed")

    try:
        xid = wait(start)
        xdo("windowactivate", "--sync", xid)

        def keys(*items):
            deliver(xid, proc.pid, "key", "--clearmodifiers", *items)

        def move(point):
            deliver(xid, proc.pid, "mousemove", "--window", xid, *point)

        def live(width):
            return (focused(xid, proc.pid) and frame.bounds(xid) == (width, HEIGHT, 24)
                    and xdo("getwindowname", xid) == H["FIXTURE_TITLE"])

        def native_edge(width):
            return deck_edge(frame, xid, width) if live(width) else None

        def resize(width):
            deliver(xid, proc.pid, "windowsize", xid, width, HEIGHT)
            wait(lambda: frame.bounds(xid) == (width, HEIGHT, 24))

        def paint(fill, want_open=False, focus=False):
            def exact():
                edge = native_edge(WIDTH)
                if edge is None or not (178 <= edge <= 196 if want_open else edge == 83):
                    return False
                if not frame.chrome(xid, WIDTH, theme):
                    return False
                return (qualifies_trigger(trigger_crop(frame, xid), fill, text)
                        and (not focus or has_trigger_focus(frame, xid))
                        # Existing first normal window-row control x8..119;
                        # prove its visible label, not just an overlay's edge.
                        and (not want_open or
                             label_at(frame, xid, WIDTH, 14, 90, 102, 21, "newwindow")))

            try:
                wait(exact)
            except RuntimeError:
                if live(WIDTH):
                    crop = trigger_crop(frame, xid)
                    print(f"Owned trigger interior corner 0x{crop[6][6]:06x}, "
                          f"glyph row/box profile {dot_profile(crop, fill, text)}",
                          file=sys.stderr)
                raise
            traffic()

        def compact():
            global PHASE
            closed = None
            try:
                PHASE = f"{theme}: resize to exact owned 320px compact client"
                resize(320)
                PHASE = f"{theme}: paint the closed compact deck"
                closed = wait(lambda: native_edge(320))
                if not 72 <= closed <= 96:
                    raise RuntimeError("compact base deck edge outside the stock band")
                PHASE = f"{theme}: read exact stock compact Menu before opening"
                wait(lambda: native_edge(320) == closed and compact_text_menu(frame, xid, closed, theme))
                PHASE = f"{theme}: Alt+F opens the stock compact Menu at exact height"
                keys("alt+f")
                wait(lambda: (edge := native_edge(320)) is not None
                     and 98 <= edge - closed <= 106)
                PHASE = f"{theme}: Escape restores exact compact deck and stock Menu"
                keys("Escape")
                wait(lambda: native_edge(320) == closed)
                PHASE = f"{theme}: read exact stock compact Menu after Escape"
                wait(lambda: native_edge(320) == closed and compact_text_menu(frame, xid, closed, theme))
                PHASE = f"{theme}: verify compact request ledger"
                traffic()
            except RuntimeError:
                if live(320):
                    compact_diagnostic(frame, xid, native_edge(320), closed)
                else:
                    print("Exact owned compact 320px client unavailable; no capture", file=sys.stderr)
                raise

        resize(WIDTH)
        move((420, 340))
        keys("ctrl+l", "ctrl+a")
        deliver(xid, proc.pid, "type", "--clearmodifiers",
                f"http://127.0.0.1:{server.server_port}/paint")
        keys("Return")
        wait(lambda: native_edge(WIDTH) == 83 and frame.chrome(xid, WIDTH, theme))
        traffic()

        if mode in ("--baseline", "--stock-compact"):
            PHASE = f"{theme}: measure the unmodified native baseline"
            crop = trigger_crop(frame, xid)
            if qualifies_trigger(crop, idle, text):
                raise RuntimeError("old native paint unexpectedly meets the proposed glyph contract")
            print(f"{theme} baseline interior 0x{crop[6][6]:06x}; "
                  f"old dots {dot_profile(crop, idle, text)}")
            if mode == "--stock-compact":
                # Match the candidate's preceding stock keyboard close, not
                # its new pointer paint. This is a read-only comparison of
                # the unchanged compact product, not candidate acceptance.
                PHASE = f"{theme}: stock control Alt+F then Escape before compact"
                keys("alt+f")
                wait(lambda: (edge := native_edge(WIDTH)) is not None
                     and 178 <= edge <= 196
                     and label_at(frame, xid, WIDTH, 14, 90, 102, 21, "newwindow"))
                keys("Escape")
                wait(lambda: native_edge(WIDTH) == 83 and has_trigger_focus(frame, xid))
                traffic()
                compact()
        else:
            PHASE = f"{theme}: idle dots are centered in the unchanged trigger"
            paint(idle)
            PHASE = f"{theme}: actual same-window pointer hover"
            move(HIT)
            paint(hover)
            if not pointer_is_on(frame, xid, HIT):
                raise RuntimeError("pointer does not belong to the painted Menu trigger")
            PHASE = f"{theme}: held pointer makes pressed paint without opening"
            deliver(xid, proc.pid, "mousedown", "1")
            held = True
            try:
                paint(pressed)
                if not pointer_is_on(frame, xid, HIT):
                    raise RuntimeError("pressed pointer no longer owns the Menu trigger")
                PHASE = f"{theme}: release opens the existing Menu"
                deliver(xid, proc.pid, "mouseup", "1")
                held = False
            finally:
                if held:
                    # After a failed press proof, never release into a live
                    # control. Retire only this disposable fixture process,
                    # then reset the button on the verified private display.
                    H["close_child"](proc)
                    xdo("mouseup", "1")
            move((420, 340))
            paint(opened, want_open=True)

            PHASE = f"{theme}: Escape visibly restores the native trigger focus"
            keys("Escape")
            paint(idle, focus=True)
            keys("Return")
            paint(opened, want_open=True)
            keys("Escape")
            paint(idle, focus=True)
            PHASE = f"{theme}: unchanged Alt+F and Escape"
            keys("alt+f")
            paint(opened, want_open=True)
            keys("Escape")
            paint(idle, focus=True)

            compact()
            PHASE = f"{theme}: restoration to the original wide client"
            resize(WIDTH)
            paint(idle)

        PHASE = f"{theme}: normal close of the exact owned browser"
        keys("alt+F4")
        if proc.wait(timeout=H["TIMEOUT"]) != 0:
            raise RuntimeError("normal close did not finish")
        traffic()
    finally:
        H["close_child"](proc)


def main(argv):
    H["assert_private_display"]()
    if len(argv) not in (2, 3) or (len(argv) == 3 and
                                  argv[2] not in ("--baseline", "--stock-compact")):
        raise ValueError("expected BINARY LIBCEF [--baseline|--stock-compact]")
    binary, lib = (Path(p).resolve(strict=True) for p in argv[:2])
    mode = argv[2] if len(argv) == 3 else None
    assert binary.name == "symul" and os.access(binary, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    assert (lib.parent / "locales").is_dir()
    ready_script = HERE / "linux-offline-x11-ready.py"
    with tempfile.TemporaryDirectory(prefix="symul-menu-glyphs-", dir="/tmp") as tmp:
        scratch = Path(tmp)
        ready = scratch / "wm.ready"
        wm = subprocess.Popen([sys.executable, "-IB", ready_script,
                               "start", ready, "/usr/bin/openbox"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                              stdin=subprocess.DEVNULL)
        try:
            wait(lambda: ready.exists() and ready.stat().st_size > 0)
            owner = ready.read_text(encoding="ascii").strip()
            assert re.fullmatch(r"[1-9][0-9]{0,9}", owner)
            verify = [sys.executable, "-IB", ready_script, "verify", owner]
            subprocess.run(verify, check=True, timeout=4,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            frame = NativeFrame()
            try:
                with H["ThreadingHTTPServer"](("127.0.0.1", 0), H["Source"]) as server:
                    server.ledger, server.guard = [], threading.Lock()
                    thread = threading.Thread(target=server.serve_forever, daemon=True)
                    thread.start()
                    try:
                        for ordinal, theme in enumerate(("light", "dark"), 1):
                            exercise(binary, lib, scratch, frame, server, theme, ordinal, mode)
                    finally:
                        server.shutdown()
                        thread.join(timeout=2)
            finally:
                frame.close()
            subprocess.run(verify, check=True, timeout=4,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        finally:
            H["close_child"](wm)
    if mode is None:
        print("Native Menu: both themes, real pointer/keyboard/focus, compact fallback and unchanged requests.")
    elif mode == "--stock-compact":
        print("Stock compact control only: both themes; no candidate acceptance.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, KeyError, OSError, ValueError, RuntimeError,
            subprocess.SubprocessError) as error:
        sys.exit(f"Could not prove native Menu ({PHASE}; {type(error).__name__}).")
