#!/usr/bin/env python3
"""Read only the two fixed synthetic key-paint markers from owned Xvfb."""

import ctypes as c
import os
import sys

BASE_A, BASE_B = 0x1D7358, 0x29689D
KEY_A, KEY_B = 0xF9D65C, 0xEF72A7
EXPECTED = {"initial": (BASE_A, BASE_B), "right": (BASE_A, KEY_B), "both": (KEY_A, KEY_B)}
MARK, DECK_LEFT, RIGHT_ORIGIN = 12, 252, 504
WIDTH = DECK_LEFT + 1000


def markers_match(sample, edge, expected):
    return all(
        all(pixel == color for row in sample(DECK_LEFT + left, edge + 82) for pixel in row)
        for left, color in zip((24, RIGHT_ORIGIN + 24), expected)
    )


def main():
    if (len(sys.argv) != 4 or not os.environ.get("DISPLAY")
            or not all(s.isascii() and s.isdecimal() and len(s) <= 10 for s in sys.argv[1:3])
            or sys.argv[3] not in EXPECTED):
        raise SystemExit("usage: linux-split-focus-marker.py OWNED_XVFB_XID EDGE initial|right|both")
    xid, edge = map(int, sys.argv[1:3])
    mode = sys.argv[3]
    x = c.CDLL("libX11.so.6")
    ptr, window, uint = c.c_void_p, c.c_ulong, c.c_uint
    x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], ptr
    x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [ptr], c.c_int
    x.XGetGeometry.argtypes = [
        ptr, window, c.POINTER(window), c.POINTER(c.c_int), c.POINTER(c.c_int),
        c.POINTER(uint), c.POINTER(uint), c.POINTER(uint), c.POINTER(uint),
    ]
    x.XGetGeometry.restype = c.c_int
    x.XGetImage.argtypes = [ptr, window, c.c_int, c.c_int, uint, uint, window, c.c_int]
    x.XGetImage.restype = ptr
    x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, c.c_int, c.c_int], window
    x.XDestroyImage.argtypes, x.XDestroyImage.restype = [ptr], c.c_int

    display = x.XOpenDisplay(None)
    if not display:
        raise SystemExit("could not open the dedicated split fixture display")

    def sample(left, top):
        image = x.XGetImage(display, xid, left, top, MARK, MARK, window(-1), 2)
        if not image:
            raise SystemExit("could not read the owned split fixture markers")
        try:
            return [[x.XGetPixel(image, a, b) & 0xffffff for a in range(MARK)]
                    for b in range(MARK)]
        finally:
            x.XDestroyImage(image)

    try:
        root, left, top = window(), c.c_int(), c.c_int()
        width, height, border, depth = (uint() for _ in range(4))
        if not x.XGetGeometry(display, xid, c.byref(root), c.byref(left), c.byref(top),
                              c.byref(width), c.byref(height), c.byref(border), c.byref(depth)):
            raise SystemExit("could not measure the owned split fixture window")
        if (width.value != WIDTH or not 480 <= height.value <= 740 or depth.value != 24
                or not 42 <= edge <= 218):
            raise SystemExit("split focus fixture geometry is unsettled")
        if not markers_match(sample, edge, EXPECTED[mode]):
            raise SystemExit(f"synthetic split focus marker did not reach {mode}")
    finally:
        x.XCloseDisplay(display)


if __name__ == "__main__":
    main()
