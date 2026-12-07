#!/usr/bin/env python3
"""Inspect only known synthetic pane colors on the owned fixture display."""
import ctypes as c
from itertools import groupby
import os
import sys

GREEN, BLUE, GUTTER = 0x1D7358, 0x29689D, 0xCD50D8
RAIL = 168
RAIL_COLORS = (0xDEE1E6, 0x1F1F23)


def solid_rail(pixels):
    """Require one exact known rail color, never a broadly similar pixel."""
    color = pixels[0]
    return color if color in RAIL_COLORS and all(p == color for p in pixels) else None


def green_top(stripe, rail_columns):
    # Only the exact left edge of the active fixture, not a later inset, can
    # locate the deck. The compact probe retains its original four columns.
    return next((y for y in range(len(stripe) - 9)
                 if all(p == GREEN for row in stripe[y:y + 10] for p in row[rail_columns:])), None)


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
    x.XGetInputFocus.argtypes = [pointer, c.POINTER(window), c.POINTER(integer)]
    x.XGetInputFocus.restype = integer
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
        rail_columns = 4 if deck_left else 0
        if len(sys.argv) == 3 and sys.argv[2] == "observe-wide":
            # Branch-only synthetic diagnostics. All bands below come from
            # one owned client raster; no full image or XID is exported.
            if wide != 1168 or tall != 650:
                raise SystemExit("wide diagnostic requires the exact split client")
            raster = x.XGetImage(display, xid, 0, 0, wide, tall, window(-1), 2)
            if not raster:
                raise SystemExit("could not read the owned split diagnostic")
            try:
                def row(y, start=0, end=wide):
                    return [x.XGetPixel(raster, pos, y) & 0xffffff for pos in range(start, end)]

                def spans(pixels):
                    return [(f"{color:06x}", sum(1 for _ in group))
                            for color, group in groupby(pixels)][:16]

                band_start = 42
                top_rows = [row(y, 164, 176) for y in range(band_start, band_start + 188)]
                first = green_top(top_rows, rail_columns)
                edge = first + band_start if first is not None else None
                band_y = edge if edge is not None else 113
                narrow = [(y, spans(row(y, 164, 176))) for y in range(band_y, band_y + 10)]
                body = [(y, spans(row(y))) for y in (band_y, band_y + 16, (band_y + tall) // 2, tall - 12)]
                header = [(y, spans(row(y, 2, 164))) for y in (12, 45, 80)]
                focused, revert = window(), integer()
                client_focus = bool(x.XGetInputFocus(display, c.byref(focused), c.byref(revert))
                                    and focused.value == xid)
                print(f"Split diagnostic: client={wide}x{tall} edge={edge} exact_client_focus={client_focus}")
                print(f"Split diagnostic: header_x2={header}")
                print(f"Split diagnostic: seam_x164={narrow}")
                print(f"Split diagnostic: body_x0={body}")
            finally:
                x.XDestroyImage(raster)
            return

        stripe = (sample(deck_left - rail_columns, 42, rail_columns + 8, 188)
                  if deck_left else sample(4, 42, 4, 188))
        top = green_top(stripe, rail_columns)
        if top is None:
            raise SystemExit("first fixture page has not painted")
        edge = top + 42
        if len(sys.argv) == 3:
            if sys.argv[2] != "edge":
                raise SystemExit("unexpected split edge operation")
            # Qualify the pre-Apply click from the same sampled stripe as
            # the first green page. Do not take a second asynchronous image.
            if deck_left and solid_rail([p for row in stripe[top:top + 10]
                                        for p in row[:rail_columns]]) is None:
                raise SystemExit("split fixture rail and live deck do not meet at the exact seam")
            print(edge)
            return
        expected_width, left_span, right_span = map(int, sys.argv[2:])
        expected = ([GREEN] * left_span + [GUTTER] * 8 + [BLUE] * right_span
                    if right_span else [GREEN] * left_span)
        if expected_width != deck_width or len(expected) != deck_width:
            raise SystemExit("split fixture width does not match the expected partition")
        rail_color = None
        for row in (edge + 16, (edge + tall) // 2, tall - 12):
            # Keep the exact original deck partition. Check its adjacent
            # rail seam on this very same raster, not a separate XGetImage.
            pixels = sample(deck_left - rail_columns, row, deck_width + rail_columns, 1)[0]
            if deck_left:
                color = solid_rail(pixels[:rail_columns])
                if color is None or (rail_color is not None and color != rail_color):
                    raise SystemExit(f"split fixture rail seam did not paint at interior row {row}")
                rail_color = color
            pixels = pixels[rail_columns:]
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
