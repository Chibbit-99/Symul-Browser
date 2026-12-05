#!/usr/bin/env python3
"""Check pixels only in Symul's disposable Xvfb fixture window."""
import collections
import ctypes
import hashlib
import os
import sys

if len(sys.argv) != 3 or not sys.argv[1].isdecimal() or sys.argv[2] not in ("light", "dark", "failure", "neutral", "find-metrics", "find-case-metrics", "load-button", "menu-metrics", "narrow-tab-light", "narrow-tab-dark", "summary-muted", "summary-unmuted", "attachment-visible", "attachment-hidden"):
    raise SystemExit("usage: linux-chrome-colors.py WINDOW_XID light|dark|failure|neutral|find-metrics|find-case-metrics|load-button|menu-metrics|narrow-tab-light|narrow-tab-dark|summary-muted|summary-unmuted|attachment-visible|attachment-hidden")
if not os.environ.get("DISPLAY"):
    raise SystemExit("this test requires a dedicated Xvfb display")
window = int(sys.argv[1])
theme = sys.argv[2]

x = ctypes.CDLL("libX11.so.6")
ptr, id_type = ctypes.c_void_p, ctypes.c_ulong
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [ctypes.c_char_p], ptr
x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [ptr], ctypes.c_int
x.XGetGeometry.argtypes = [
    ptr, id_type, ctypes.POINTER(id_type), ctypes.POINTER(ctypes.c_int),
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_uint),
    ctypes.POINTER(ctypes.c_uint), ctypes.POINTER(ctypes.c_uint),
    ctypes.POINTER(ctypes.c_uint),
]
x.XGetGeometry.restype = ctypes.c_int
x.XGetImage.argtypes = [
    ptr, id_type, ctypes.c_int, ctypes.c_int, ctypes.c_uint, ctypes.c_uint,
    id_type, ctypes.c_int,
]
x.XGetImage.restype = ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ctypes.c_int, ctypes.c_int], id_type
x.XDestroyImage.argtypes, x.XDestroyImage.restype = [ptr], ctypes.c_int

display = x.XOpenDisplay(None)
if not display:
    raise SystemExit("could not open the dedicated fixture display")
root, left, top = id_type(), ctypes.c_int(), ctypes.c_int()
width, height, border, depth = [ctypes.c_uint() for _ in range(4)]

def counts(left, top, width, height):
    # Xvfb uses a 24-bit RGB screen; capture only this window client region.
    image = x.XGetImage(display, window, left, top, width, height, id_type(-1), 2)
    if not image:
        raise SystemExit("could not read pixels from the owned Symul fixture")
    try:
        return collections.Counter(
            x.XGetPixel(image, a, b) & 0xffffff
            for a in range(width) for b in range(height)
        )
    finally:
        x.XDestroyImage(image)

# Shared with the fixed-layout synthetic fixture in linux-smoke.sh.
FIND_GREEN = 0x17ac79
FIND_ROW_HEIGHT = 56
MIN_SPAN = 18
MIN_SCANLINES = 4
MIN_FILL_PIXELS = 96


def find_row_fill(pixel, top, right):
    """Measure contiguous non-background fill, not the glyph's isolated strokes."""
    fills = collections.Counter()
    widths = {}
    support = collections.Counter()
    for b in range(top + 4, top + FIND_ROW_HEIGHT - 4):
        scanned = set()
        left = 18
        shade = pixel(left, b)
        for a in range(left + 1, right + 1):
            next_shade = pixel(a, b) if a < right else -1
            if next_shade == shade:
                continue
            span = a - left
            if shade != FIND_GREEN and span >= MIN_SPAN:
                fills[shade] += span
                widths[shade] = max(widths.get(shade, 0), span)
                scanned.add(shade)
            left, shade = a, next_shade
        support.update(scanned)
    if not fills:
        return (0, 0, 0, 0)
    shade, count = max(fills.items(), key=lambda row: (
        support[row[0]] >= MIN_SCANLINES and row[1] >= MIN_FILL_PIXELS,
        row[1], support[row[0]], widths[row[0]],
    ))
    return (shade, count, widths[shade], support[shade])


def is_filled(row):
    _, count, span, lines = row
    return count >= MIN_FILL_PIXELS and span >= MIN_SPAN and lines >= MIN_SCANLINES


def color_distance(first, second):
    return max(abs(((first >> bit) & 255) - ((second >> bit) & 255)) for bit in (16, 8, 0))


def classify_find_rows(rows):
    filled = sum(is_filled(row) for row in rows[:3])
    control = int(is_filled(rows[3]))
    marker = 0
    if filled == 3 and not control:
        shades = [row[0] for row in rows[:3]]
        for i, shade in enumerate(shades):
            one, two = [shades[j] for j in range(3) if j != i]
            if (color_distance(one, two) <= 20
                    and min(color_distance(shade, one), color_distance(shade, two)) >= 32):
                marker = i + 1
                break
    return filled, marker, control


try:
    if not x.XGetGeometry(display, window, ctypes.byref(root), ctypes.byref(left),
                          ctypes.byref(top), ctypes.byref(width), ctypes.byref(height),
                          ctypes.byref(border), ctypes.byref(depth)):
        raise SystemExit("could not query the owned Symul fixture window")
    minimum_width = 300 if theme in ("menu-metrics", "find-case-metrics") or theme.startswith(("narrow-tab-", "summary-")) else 420
    if width.value < minimum_width or height.value < 230 or depth.value != 24:
        raise SystemExit("fixture needs a visible 24-bit window at least 420x230")
    if theme.startswith("summary-"):
        # Inside the closed native current-tab button, away from the pointer.
        # Only a confirmed CEF mute flag selects this palette when closed.
        summary = counts(16, 53, 22, 14)
        expected = 0xe7def4 if theme == "summary-muted" else 0xf3f2f8
        if summary[expected] < 100:
            raise SystemExit(f"{theme}: expected tab summary paint, got {summary.most_common(5)}")
        print(f"{theme}: native summary marker verified.")
        raise SystemExit(0)
    if theme.startswith("narrow-tab-"):
        # At 320px, sample the native strip's outer padding, outside its controls.
        # A separate plain fixture patch below the open menu must remain white.
        expected = 0xf3f2f8 if theme == "narrow-tab-light" else 0x181620
        strip = counts(2, 47, 4, 30)
        page = counts(width.value - 64, 205, 12, 16)
        if strip[expected] < 55 or page[0xffffff] < 184:
            raise SystemExit(f"{theme}: tab strip or fixed web page did not match: {strip}, {page}")
        print(f"{theme}: native tab strip matched and web fixture stayed white.")
        raise SystemExit(0)
    if theme == "menu-metrics":
        # Follow the synthetic fixture edge rather than a hardcoded menu Y.
        # Measure the painted native interior above the web-content boundary.
        column = width.value - 24
        # The extra New window row can put the page edge near y188. Sample a
        # bounded point below it and leave room to confirm 12 full page rows.
        stripe_height = min(height.value, 240)
        image = x.XGetImage(display, window, column, 0, 4, stripe_height, id_type(-1), 2)
        if not image:
            raise SystemExit("could not read the owned Menu fixture")
        try:
            rows = [[x.XGetPixel(image, a, b) & 0xffffff for a in range(4)] for b in range(stripe_height)]
            background = rows[stripe_height - 13][0]
            if background not in (0xffffff, FIND_GREEN):
                raise SystemExit("synthetic Menu fixture has not painted")
            viewport = next((b for b in range(44, stripe_height - 11)
                             if all(shade == background for row in rows[b:b+12] for shade in row)), None)
            if viewport is None:
                raise SystemExit("synthetic Menu fixture boundary is not yet visible")
            sample = collections.Counter(shade for row in rows[viewport - 20:viewport] for shade in row)
            print(viewport, sample[0xf3f2f8], sample[0x181620])
        finally:
            x.XDestroyImage(image)
        raise SystemExit(0)
    if theme == "load-button":
        # Exact native label crop, with the pointer outside the toolbar.
        print(sorted(counts(184, 14, 52, 18).items()))
        raise SystemExit(0)
    if theme in ("attachment-visible", "attachment-hidden"):
        ink = counts(width.value - 48, 72, 14, 106)[0x263b59]
        if (theme == "attachment-visible" and ink < 300) or (theme == "attachment-hidden" and ink != 0):
            raise SystemExit("fixed native attachment notice did not match expected visibility")
        print("attachment notice paint verified")
        raise SystemExit(0)
    if theme in ("failure", "neutral"):
        # Look only at a narrow left-edge slice of the owned native fixture.
        # The status row uses this opaque color, outside the web page.
        present = counts(5, 63, 8, 66)[0x7a251a] >= 128
        if present != (theme == "failure"):
            raise SystemExit(f"fixed native failure row did not match {theme}")
        print(f"{theme}: native page-load status paint verified.")
        raise SystemExit(0)
    if theme in ("find-metrics", "find-case-metrics"):
        # Read only the owned synthetic viewport, never arbitrary page content.
        image_height = min(height.value, 460)
        image = x.XGetImage(display, window, 0, 0, width.value, image_height, id_type(-1), 2)
        if not image:
            raise SystemExit("could not read the owned Find fixture")
        try:
            def pixel(a, b):
                return x.XGetPixel(image, a, b) & 0xffffff
            sample_x = width.value - 55
            origin = next((b for b in range(40, min(210, image_height - 9))
                           if all(pixel(sample_x, b + d) == FIND_GREEN for d in range(10))), None)
            if origin is None:
                raise SystemExit("the green synthetic Find page hasn't painted")
            if origin + 4 * FIND_ROW_HEIGHT > image_height:
                raise SystemExit("the full fixed-layout Find fixture is not visible")
            rows = [find_row_fill(pixel, origin + i * FIND_ROW_HEIGHT, 170) for i in range(4)]
            if theme == "find-case-metrics":
                # Case fixture returns a mask of the exact matching rows and
                # a digest only over the static right portion of native Find.
                mask = sum(1 << i for i, row in enumerate(rows) if is_filled(row))
                chrome = hashlib.blake2s(digest_size=6)
                for y in range(origin - 27, origin - 7):
                    for x_pos in range(width.value - 145, width.value - 17):
                        chrome.update(pixel(x_pos, y).to_bytes(3, "big"))
                print(origin, mask, chrome.hexdigest())
                raise SystemExit(0)
            filled, marker, control = classify_find_rows(rows)
            # Stable bounded tuple for the shell to log only on a failed assertion.
            details = ",".join(f"{shade:06x}:{count}:{span}:{lines}"
                               for shade, count, span, lines in rows)
            print(origin, filled, marker, control, details)
        finally:
            x.XDestroyImage(image)
        raise SystemExit(0)
    expected = 0xf3f2f8 if theme == "light" else 0x181620
    strip = counts(width.value - 72, 44, 22, 50)
    page = counts(width.value - 72, 146, 22, 20)
    if strip[expected] < 250 or page[0xffffff] < 400:
        raise SystemExit(f"{theme}: expected strip and unchanged white fixture; "
                         f"strip={strip.most_common(5)}, page={page.most_common(5)}")
    print(f"{theme}: Symul tab-strip color and unchanged white fixture verified.")
finally:
    x.XCloseDisplay(display)
