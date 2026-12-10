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
    def number(value):
        return value.isascii() and value.isdecimal() and len(value) <= 10

    if len(sys.argv) not in (4, 6) or not os.environ.get("DISPLAY") or not all(
        number(value) for value in sys.argv[1:3]
    ):
        raise SystemExit("invalid synthetic split marker input")
    xid, edge = map(int, sys.argv[1:3])
    mode = sys.argv[3]
    if len(sys.argv) == 6 and mode == "renderer" and all(map(number, sys.argv[4:6])):
        client, pane = map(int, sys.argv[4:6])
        if (client, pane) not in {(1252, 252), (1252, 756), (489, 0), (489, 249),
                                   (488, 0), (488, 248), (487, 0), (320, 0)}:
            raise SystemExit("invalid synthetic renderer marker coordinates")
    elif len(sys.argv) == 4 and mode in EXPECTED:
        client, pane = WIDTH, None
    else:
        raise SystemExit("invalid synthetic marker mode")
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

    def sample(left, top, size=MARK, tall=MARK):
        image = x.XGetImage(display, xid, left, top, size, tall, window(-1), 2)
        if not image:
            raise SystemExit("could not read the owned split fixture markers")
        try:
            return [[x.XGetPixel(image, a, b) & 0xffffff for a in range(size)]
                    for b in range(tall)]
        finally:
            x.XDestroyImage(image)

    try:
        root, left, top = window(), c.c_int(), c.c_int()
        width, height, border, depth = (uint() for _ in range(4))
        if not x.XGetGeometry(display, xid, c.byref(root), c.byref(left), c.byref(top),
                              c.byref(width), c.byref(height), c.byref(border), c.byref(depth)):
            raise SystemExit("could not measure the owned split fixture window")
        if (width.value != client or not 480 <= height.value <= 740 or depth.value != 24
                or not 42 <= edge <= 218):
            raise SystemExit("split focus fixture geometry is unsettled")
        if pane is not None:
            words = []
            # One read of all tiles, so counters can't come from different
            # compositor frames around a native resize or key delivery.
            pixels = sample(pane + 24, edge + 116, 84, 4)
            for i in range(7):
                offset = 4 + i * 12
                first = pixels[0][offset]
                if first >> 16 != 0xc8 or any(
                    p != first for row in pixels for p in row[offset:offset + 4]
                ):
                    raise SystemExit("synthetic renderer receipt not painted yet")
                words.append(first & 0xffff)
            print(*words)
        elif not markers_match(sample, edge, EXPECTED[mode]):
            raise SystemExit(f"synthetic split focus marker did not reach {mode}")
    finally:
        x.XCloseDisplay(display)


if __name__ == "__main__":
    main()
