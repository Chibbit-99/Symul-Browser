#!/usr/bin/env python3
"""Inspect only known synthetic pane colors on the owned fixture display."""
import ctypes as c
from itertools import groupby
import os
import sys

GREEN, BLUE, GUTTER = 0x1D7358, 0x29689D, 0xCD50D8
RAIL = 168
RAIL_COLORS = (0xDEE1E6, 0x1F1F23)


def main():
    if (len(sys.argv) not in (3, 5) or not sys.argv[1].isascii()
            or not sys.argv[1].isdecimal() or not os.environ.get("DISPLAY")):
        raise SystemExit("invalid split fixture probe input")
    xid = int(sys.argv[1])
    x = c.CDLL("libX11.so.6")
    pointer, window, integer, unsigned = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
    x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], pointer
    x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [pointer], integer
    x.XGetGeometry.argtypes = [
        pointer, window, c.POINTER(window), c.POINTER(integer), c.POINTER(integer),
        c.POINTER(unsigned), c.POINTER(unsigned), c.POINTER(unsigned), c.POINTER(unsigned),
    ]
    x.XGetGeometry.restype = integer
    x.XGetImage.argtypes = [pointer, window, integer, integer, unsigned, unsigned, window, integer]
    x.XGetImage.restype = pointer
    x.XGetPixel.argtypes, x.XGetPixel.restype = [pointer, integer, integer], window
    x.XDestroyImage.argtypes, x.XDestroyImage.restype = [pointer], integer
    display = x.XOpenDisplay(None)
    if not display:
        raise SystemExit("could not open synthetic split display")

    def sample(left, top, wide, tall):
        img = x.XGetImage(display, xid, left, top, wide, tall, window(-1), 2)
        if not img:
            raise SystemExit("could not read owned split fixture")
        try:
            return [[x.XGetPixel(img, a, b) & 0xffffff for a in range(wide)] for b in range(tall)]
        finally:
            x.XDestroyImage(img)

    try:
        root, left, top = window(), integer(), integer()
        width, height, border, depth = [unsigned() for _ in range(4)]
        if not x.XGetGeometry(display, xid, c.byref(root), c.byref(left), c.byref(top),
                              c.byref(width), c.byref(height), c.byref(border), c.byref(depth)):
            raise SystemExit("could not measure split fixture geometry")
        wide, tall = width.value, height.value
        if wide not in (1168, 1088, 489, 488, 487, 320) or not 480 <= tall <= 740 or depth.value != 24:
            raise SystemExit("unexpected split fixture geometry")
        deck_left = RAIL if wide in (1168, 1088) else 0
        deck_width = wide - deck_left
        stripe = sample(deck_left + 4, 42, 4, 188)
        edge = next((index + 42 for index in range(len(stripe) - 9)
                     if all(pixel == GREEN for row in stripe[index:index + 10] for pixel in row)), None)
        if edge is None:
            raise SystemExit("first fixture page has not painted")
        if deck_left:
            rail_pixels = sample(deck_left - 4, edge, 4, 10)
            page_pixels = sample(deck_left, edge, 4, 10)
            rail_color = rail_pixels[0][0]
            rail_ok = (rail_color in RAIL_COLORS
                       and all(pixel == rail_color for row in rail_pixels for pixel in row))
            page_ok = all(pixel == GREEN for row in page_pixels for pixel in row)
            if not (rail_ok and page_ok):
                # Bounded synthetic pixels only. Distinguish a rail-edge
                # paint failure from a plausible one-pixel page border.
                def spans(row):
                    return [(f"{color:06x}", sum(1 for _ in run))
                            for color, run in groupby(row)][:8]

                seam = [(row, spans(sample(deck_left - 8, row, 16, 1)[0]))
                        for row in (edge, edge + 4, edge + 9, edge + 16, tall - 12)]
                deck = spans(sample(deck_left, edge + 16, deck_width, 1)[0])
                raise SystemExit(
                    f"split fixture rail and live deck do not meet at the exact seam; "
                    f"client={wide}x{tall} deck_left={deck_left} edge={edge} "
                    f"rail_ok={rail_ok} page_ok={page_ok} seam_from_x{deck_left - 8}={seam} "
                    f"interior_deck={deck}"
                )
        if len(sys.argv) == 3:
            if sys.argv[2] != "edge":
                raise SystemExit("unexpected split edge operation")
            print(edge)
            return
        expected_width, left_span, right_span = map(int, sys.argv[2:])
        expected = ([GREEN] * left_span + [GUTTER] * 8 + [BLUE] * right_span
                    if right_span else [GREEN] * left_span)
        if expected_width != deck_width or len(expected) != deck_width:
            raise SystemExit("split fixture width does not match the expected partition")
        for row in (edge + 16, (edge + tall) // 2, tall - 12):
            pixels = sample(deck_left, row, deck_width, 1)[0]
            if pixels != expected:
                groups = [(f"{color:06x}", sum(1 for _ in span))
                          for color, span in groupby(pixels)]
                raise SystemExit(
                    f"live split fixture row {row} did not match exact partition; "
                    f"synthetic color spans {groups[:8]}"
                )
        print(edge)
    finally:
        x.XCloseDisplay(display)


if __name__ == "__main__":
    main()
