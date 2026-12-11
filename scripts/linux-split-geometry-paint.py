#!/usr/bin/env python3
"""Inspect only known synthetic pane colors on the owned fixture display."""
import ctypes as c
from itertools import groupby
import os
import sys

GREEN, BLUE, GUTTER = 0x1D7358, 0x29689D, 0xCD50D8
RAIL = 252
WIDE_CLIENTS = (1000 + RAIL, 920 + RAIL)
RAIL_COLORS = (0xDEE1E6, 0x1F1F23)
APPLY_RING = 0x0B57D0


def solid_rail(pixels):
    """Require one exact known rail color, never a broadly similar pixel."""
    color = pixels[0]
    return color if color in RAIL_COLORS and all(p == color for p in pixels) else None


def pane_top(stripe, rail_columns, color):
    # Only the exact left edge of the active fixture, not a later inset, can
    # locate the deck. The compact probe retains its original four columns.
    return next((y for y in range(len(stripe) - 9)
                 if all(p == color for row in stripe[y:y + 10] for p in row[rail_columns:])), None)


def preapply_rail(stripe, top, client_focus):
    # The wide stripe straddles the seam; indexes 4..7 are its last rail pixels.
    rail_rows = [row[4:8] for row in stripe[top:top + 10]]
    if solid_rail([pixel for row in rail_rows for pixel in row]) is not None:
        return True
    # A focused Apply button can outline the top edge of the rail, as
    # observed on compact -> wide. Require both measured ring edges within
    # the same image, exact client focus, and all other rows still neutral.
    return (
        client_focus
        and top >= 33
        and stripe[top - 33][:4] == [APPLY_RING] * 4
        and rail_rows[2:4] == [[APPLY_RING] * 4] * 2
        and all(row == [0xDEE1E6] * 4 for row in rail_rows[:2] + rail_rows[4:])
    )


def main():
    if (len(sys.argv) not in (3, 5, 6) or not sys.argv[1].isascii()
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
        if wide not in (*WIDE_CLIENTS, 489, 488, 487, 320) or not 480 <= tall <= 740 or depth.value != 24:
            raise SystemExit(
                f"unexpected split fixture geometry: owned XID={xid:#x}, "
                f"XGetGeometry width={wide}, height={tall}, depth={depth.value}, "
                f"border={border.value}, root={root.value:#x}"
            )
        deck_left = RAIL if wide in WIDE_CLIENTS else 0
        deck_width = wide - deck_left
        rail_columns = 4 if deck_left else 0
        stripe = (sample(deck_left - 8, 42, 16, 188)
                  if deck_left else sample(4, 42, 4, 188))
        mirror = len(sys.argv) == 6
        if mirror and (sys.argv[2:] != ["487", "487", "0", "B"] or wide != 487):
            raise SystemExit("invalid mirrored split fixture probe")
        first_color = BLUE if mirror else GREEN
        top = pane_top(stripe, 8 if deck_left else 0, first_color)
        if top is None:
            raise SystemExit("first fixture page has not painted")
        edge = top + 42
        if len(sys.argv) == 3:
            if sys.argv[2] != "edge":
                raise SystemExit("unexpected split edge operation")
            # Qualify the pre-Apply click from the same sampled stripe as
            # the first green page. Do not take a second asynchronous image.
            if deck_left:
                focused, revert = window(), integer()
                client_focus = bool(x.XGetInputFocus(display, c.byref(focused), c.byref(revert))
                                    and focused.value == xid)
                if not preapply_rail(stripe, top, client_focus):
                    raise SystemExit("split fixture rail and live deck do not meet at the exact seam")
            print(edge)
            return
        expected_width, left_span, right_span = map(int, sys.argv[2:5])
        expected = ([GREEN] * left_span + [GUTTER] * 8 + [BLUE] * right_span
                    if right_span else [first_color] * left_span)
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
