#!/usr/bin/env python3
"""Check pixels only in Symul's disposable Xvfb fixture window."""
import collections
import ctypes
import hashlib
import os
import sys

if len(sys.argv) != 3 or not sys.argv[1].isdecimal() or sys.argv[2] not in ("light", "dark", "find-metrics"):
    raise SystemExit("usage: linux-chrome-colors.py WINDOW_XID light|dark|find-metrics")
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

try:
    if not x.XGetGeometry(display, window, ctypes.byref(root), ctypes.byref(left),
                          ctypes.byref(top), ctypes.byref(width), ctypes.byref(height),
                          ctypes.byref(border), ctypes.byref(depth)):
        raise SystemExit("could not query the owned Symul fixture window")
    if width.value < 420 or height.value < 230 or depth.value != 24:
        raise SystemExit("fixture needs a visible 24-bit window at least 420x230")
    if theme == "find-metrics":
        # Sample only synthetic palette pixels, from the owned local fixture.
        image = x.XGetImage(display, window, 0, 0, width.value, min(height.value, 390), id_type(-1), 2)
        if not image:
            raise SystemExit("could not read the owned Find fixture")
        try:
            def pixel(a, b):
                return x.XGetPixel(image, a, b) & 0xffffff
            sample_x = width.value - 55
            origin = next((b for b in range(40, 210)
                           if all(pixel(sample_x, b + d) == 0x17ac79 for d in range(10))), None)
            if origin is None:
                raise SystemExit("the green synthetic Find page hasn't painted")
            checksum = hashlib.blake2b(digest_size=8)
            hits = 0
            active_pixels = []
            for b in range(origin, min(height.value, 390), 2):
                for a in range(16, min(width.value - 40, 370), 2):
                    rgb = pixel(a, b)
                    if rgb == 0xff9632:
                        active_pixels.append((a, b))
                    red, green, blue = rgb >> 16, (rgb >> 8) & 255, rgb & 255
                    if red >= 190 and green >= 70 and blue <= 140 and red >= green - 8 and red > blue + 50:
                        checksum.update(f"{a}:{b}:{rgb};".encode("ascii"))
                        hits += 1
            active_top = min((b for _, b in active_pixels), default=-1)
            active_span = (max(a for a, _ in active_pixels) - min(a for a, _ in active_pixels)
                           if active_pixels else 0)
            print(origin, hits, checksum.hexdigest(), active_top, active_span)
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
