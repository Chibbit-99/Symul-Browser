#!/usr/bin/env python3
"""Measure the full extent of a solid synthetic page in the owned Xvfb window."""

import ctypes
import os
import sys

PALETTES = {"one": 0x1d7358, "two": 0x29689d}
X_OFFSETS = 8
SCAN_ROWS = 220
CONFIRM_ROWS = 10
CONCEPT_RAIL_WIDTH = 168
CONCEPT_RAIL_COLORS = {0xDEE1E6, 0x1F1F23}


def viewport_top(left, right, color):
    """Both outside edges must enter the same colored page on the same row."""
    def start(stripe):
        for i in range(38, len(stripe) - CONFIRM_ROWS + 1):
            if all(pixel == color for row in stripe[i:i + CONFIRM_ROWS] for pixel in row):
                return i
        return None

    top = start(left)
    return top if top is not None and start(right) == top else None


def viewport_columns(width, rail_width):
    # The page's center is relative to its own deck, not to the whole window.
    return rail_width + 4, width - 12, (rail_width + width) // 2 - 4


def exact_rail_boundary(sample, page_top, client_height, page_color):
    """A real wide viewport terminates at the left rail, not window x=0."""
    rail_color = sample(4, page_top + 12, 8, 1)[0][0]
    if rail_color not in CONCEPT_RAIL_COLORS:
        return False
    for top in (page_top + 12, client_height - 12):
        rail_side = sample(CONCEPT_RAIL_WIDTH - 1, top, 1, 8)
        page_side = sample(CONCEPT_RAIL_WIDTH, top, 1, 8)
        if (not all(pixel == rail_color for row in rail_side for pixel in row)
                or not all(pixel == page_color for row in page_side for pixel in row)):
            return False
    return True


def main():
    concept_rail = len(sys.argv) == 5 and sys.argv[4] == "--concept-rail"
    if ((len(sys.argv) != 4 and not concept_rail) or not sys.argv[1].isdecimal()
            or sys.argv[2] not in ("320", "1000") or sys.argv[3] not in PALETTES
            or (concept_rail and sys.argv[2] != "1000")
            or not os.environ.get("DISPLAY")):
        raise SystemExit("usage: linux-deck-paint.py OWNED_XVFB_XID 320|1000 one|two [--concept-rail]")
    window = int(sys.argv[1])
    target_width = int(sys.argv[2])
    expected = PALETTES[sys.argv[3]]
    x = ctypes.CDLL("libX11.so.6")
    ptr, xid = ctypes.c_void_p, ctypes.c_ulong
    x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [ctypes.c_char_p], ptr
    x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [ptr], ctypes.c_int
    x.XGetGeometry.argtypes = [
        ptr, xid, ctypes.POINTER(xid), ctypes.POINTER(ctypes.c_int),
        ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_uint),
        ctypes.POINTER(ctypes.c_uint), ctypes.POINTER(ctypes.c_uint),
        ctypes.POINTER(ctypes.c_uint),
    ]
    x.XGetGeometry.restype = ctypes.c_int
    x.XGetImage.argtypes = [
        ptr, xid, ctypes.c_int, ctypes.c_int, ctypes.c_uint, ctypes.c_uint,
        xid, ctypes.c_int,
    ]
    x.XGetImage.restype = ptr
    x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ctypes.c_int, ctypes.c_int], xid
    x.XDestroyImage.argtypes, x.XDestroyImage.restype = [ptr], ctypes.c_int

    display = x.XOpenDisplay(None)
    if not display:
        raise SystemExit("could not open the dedicated fixture display")

    def sample(left, top, width, height):
        image = x.XGetImage(display, window, left, top, width, height, xid(-1), 2)
        if not image:
            raise SystemExit("could not read the owned fixture window")
        try:
            return [[x.XGetPixel(image, a, b) & 0xffffff for a in range(width)]
                    for b in range(height)]
        finally:
            x.XDestroyImage(image)

    try:
        root, left, top = xid(), ctypes.c_int(), ctypes.c_int()
        width, height, border, depth = [ctypes.c_uint() for _ in range(4)]
        if not x.XGetGeometry(display, window, ctypes.byref(root), ctypes.byref(left),
                              ctypes.byref(top), ctypes.byref(width), ctypes.byref(height),
                              ctypes.byref(border), ctypes.byref(depth)):
            raise SystemExit("could not measure the owned fixture window")
        if width.value != target_width or not 300 <= height.value <= 1000 or depth.value != 24:
            raise SystemExit("fixture window geometry is not settled at the requested 24-bit width")

        rail_width = CONCEPT_RAIL_WIDTH if concept_rail else 0
        left_edge, right_edge, center = viewport_columns(width.value, rail_width)
        sides = [sample(left, 0, X_OFFSETS, SCAN_ROWS) for left in (left_edge, right_edge)]
        start = viewport_top(*sides, expected)
        if start is None:
            raise SystemExit("the same native web fixture is not painted at both viewport edges")
        # A full-height view paints to the bottom at both sides and in the
        # center; a displaced, half-height or half-width child fails.
        if concept_rail and not exact_rail_boundary(sample, start, height.value, expected):
            raise SystemExit("fixture paint does not meet the exact native rail boundary")
        for left in (left_edge, right_edge, center):
            for top in (start + 12, height.value - 12):
                if any(pixel != expected for row in sample(left, top, X_OFFSETS, 8) for pixel in row):
                    raise SystemExit("the web fixture does not fill the entire expected viewport")
        print(start, height.value - start)
    finally:
        x.XCloseDisplay(display)


if __name__ == "__main__":
    main()
