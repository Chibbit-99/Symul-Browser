#!/usr/bin/env python3
"""Detached native concept-rail witness using the exact stock CEF hover fixture."""

import hashlib
from pathlib import Path
import subprocess
import sys

STOCK = "ef6f1be8fd98f66cce95a34e68de0d09df7ad43b"
POINTER = "bdc4d8df854c13e65be0ff645daf36bedad2d759"


def exact_blob(path, expected):
    raw = path.read_bytes()
    header = f"blob {len(raw)}\0".encode("ascii")
    if hashlib.sha1(header + raw).hexdigest() != expected:
        raise RuntimeError("native rail helper pin mismatch")
    return raw.decode("utf-8")


def insert_once(source, anchor, code):
    if source.count(anchor) != 1:
        raise RuntimeError("missing exact native rail fixture anchor")
    return source.replace(anchor, code + anchor)


# The card's middle band spans x8..159; at x16 the native image slot starts.
# Keep all 48 pixels of each fill probe inside the inset blank strip. The
# unchanged stock hover/Close pointer locations are deliberately independent.
FILL_PROBES = (
    ("ALPHA = (104, 102, 8, 8)", "ALPHA = (10, 102, 6, 8)"),
    ("BETA = (104, 138, 8, 8)", "BETA = (10, 138, 6, 8)"),
    ("((105, 106), (105, 142),", "((12, 106), (12, 142),"),
)


MEASURE = r'''
def _concept_face(rows, outside, inside):
    return (all(p == outside for p in rows[0][:5] + rows[0][-5:]
                + rows[31][:5] + rows[31][-5:])
            and all(p == inside for p in rows[0][7:145] + rows[31][7:145]
                    + [rows[9][0], rows[9][-1], rows[22][0], rows[22][-1]]))


def _concept_mark(frame, xid, top, background):
    # Separate the neutral image from the native label area.
    rows = frame.capture(xid, WIDTH, 16, top + 7, 16, 18)
    ink = []
    canvas = ((background >> 16) & 255, (background >> 8) & 255, background & 255)
    for row in rows:
        ink.append([
            x for x, pixel in enumerate(row)
            if max(abs(a - b) for a, b in zip(
                ((pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255), canvas)) >= 40
        ])
    # Positive witness: two edges with a hollow center across 3 adjacent rows.
    hollow = {i for i, x in enumerate(ink) if x and min(x) >= 1 and max(x) <= 14
              and len(x) <= 6 and max(x) - min(x) >= 6 and not {7, 8} & set(x)}
    return any({i, i + 1, i + 2} <= hollow for i in hollow)


def _concept_title(frame, xid, top, wanted, theme):
    rows = frame.capture(xid, WIDTH, 34, top + 5, 98, 22)
    scale = bytearray()
    for row in rows:
        line = bytearray()
        for pixel in row:
            red, green, blue = (pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255
            luma = (2 * red + 5 * green + blue) // 8
            line.extend(bytes((255 - luma if theme == "dark" else luma,)) * 3)
        scale.extend(line * 3)
    ocr = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7"],
        input=b"P5\n294 66\n255\n" + scale, capture_output=True, check=True, timeout=5,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    ).stdout.decode("utf-8")
    return tuple(re.findall("[a-z]+", ocr.lower())) == wanted


'''

IDLE = r'''
        def shaped_tab(top, fill):
            return _concept_face(frame.capture(xid, WIDTH, 8, top, 152, 32), canvas, fill)

        def readable():
            return (title("Beta Page") and frame.chrome(xid, WIDTH, theme)
                    and shaped_tab(127, selected)
                    and _concept_mark(frame, xid, 91, canvas)
                    and _concept_mark(frame, xid, 127, selected)
                    and _concept_title(frame, xid, 91, ("alpha", "page"), theme)
                    and _concept_title(frame, xid, 127, ("beta", "page"), theme))

        PHASE = f"{theme}: selected face, local glyph and legible exact titles"
        wait(readable)
        traffic()
'''

HOVER = r'''
        PHASE = f"{theme}: quiet exterior preserves the hovered card shape"
        wait(lambda: title("Beta Page") and shaped_tab(91, hover) and shaped_tab(127, selected))
        traffic()
'''

RESIZE = r'''
        PHASE = f"{theme}: exact wide/compact threshold and mounted page"
        for width in (720, 719, 320, 900):
            deliver(xid, proc.pid, "windowsize", xid, width, HEIGHT)
            wait(lambda: title("Beta Page") and frame.chrome(xid, width, theme))
            traffic()
        wait(readable)
'''

CLOSE = r'''
        PHASE = f"{theme}: actual tab selection and physical owned Close"
        keys("ctrl+Tab")
        paint("Beta Page", canvas, selected, selected, canvas)
        move(152, 145)
        paint("Beta Page", canvas, selected, close_hover, canvas)
        if not title("Beta Page") or not POINTER_IS_ON(frame, xid, (152, 145)):
            raise RuntimeError("Close lacks independent pointer ownership")
        deliver(xid, proc.pid, "click", "1")
        move(420, 338)
        paint("Alpha Page", selected, canvas, canvas, selected)
        wait(lambda: title("Alpha Page") and shaped_tab(91, selected)
             and matches((8, 127, 152, 32), canvas))
        traffic()
'''


def harness(stock):
    for before, after in FILL_PROBES:
        if stock.count(before) != 1:
            raise RuntimeError("missing exact native rail fill probe")
        stock = stock.replace(before, after)
    for anchor, content in (
        ("def exercise(", MEASURE),
        ('        PHASE = f"{theme}: Alpha hover, Beta remains active"', IDLE),
        ('        PHASE = f"{theme}: clear inactive hover by moving into content"', HOVER),
        ('        PHASE = f"{theme}: prior page remains selectable without a reload"', RESIZE),
        ('        PHASE = f"{theme}: normal close of the exact live window"', CLOSE),
    ):
        stock = insert_once(stock, anchor, content)
    return stock


def main(argv):
    here = Path(__file__).resolve().parent
    stock = exact_blob(here / "linux-rail-hover-fixture.py", STOCK)
    pointer = exact_blob(here / "linux-concept-menu-glyph-fixture.py", POINTER)
    shared = {"__file__": str(here / "linux-concept-menu-glyph-fixture.py"),
              "__name__": "concept_rail_pointer_helper"}
    exec(compile(pointer, shared["__file__"], "exec"), shared)
    scope = {"__file__": str(here / "linux-rail-hover-fixture.py"),
             "__name__": "concept_rail_native_harness", "POINTER_IS_ON": shared["pointer_is_on"]}
    exec(compile(harness(stock), scope["__file__"], "exec"), scope)
    try:
        scope["main"](argv)
    except (AssertionError, KeyError, OSError, ValueError, RuntimeError,
            subprocess.SubprocessError) as error:
        sys.exit(f"Could not prove native concept rail ({scope['PHASE']}; {type(error).__name__}).")
    print("Concept rail: real rounded faces, visible labels, exact owned Close and viewport seam.")


if __name__ == "__main__":
    main(sys.argv[1:])
