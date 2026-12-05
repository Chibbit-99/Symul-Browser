#!/usr/bin/env python3
"""Read a known row in the disposable 320px Session Links Xvfb fixture."""

import ctypes as ct
import importlib.util
import os
from pathlib import Path
import re
import subprocess
import sys

# Reuse the OCR normalization of the existing light-theme native fixture.
sys.dont_write_bytecode = True
module_spec = importlib.util.spec_from_file_location(
    "symul_history_text", Path(__file__).with_name("linux-history-text.py")
)
if module_spec is None or module_spec.loader is None:
    raise SystemExit("missing native OCR helper")
ocr = importlib.util.module_from_spec(module_spec)
module_spec.loader.exec_module(ocr)


def read_line(xid, origin, slot, *, entry_only=False, folder_caption_only=False):
    x11 = ct.CDLL("libX11.so.6")
    ptr, window = ct.c_void_p, ct.c_ulong
    x11.XOpenDisplay.argtypes, x11.XOpenDisplay.restype = [ct.c_char_p], ptr
    x11.XCloseDisplay.argtypes = [ptr]
    x11.XGetGeometry.argtypes = [
        ptr, window, ct.POINTER(window), ct.POINTER(ct.c_int), ct.POINTER(ct.c_int),
        ct.POINTER(ct.c_uint), ct.POINTER(ct.c_uint), ct.POINTER(ct.c_uint), ct.POINTER(ct.c_uint),
    ]
    x11.XGetGeometry.restype = ct.c_int
    x11.XGetImage.argtypes = [ptr, window, ct.c_int, ct.c_int, ct.c_uint, ct.c_uint, window, ct.c_int]
    x11.XGetImage.restype = ptr
    x11.XGetPixel.argtypes, x11.XGetPixel.restype = [ptr, ct.c_int, ct.c_int], window
    x11.XDestroyImage.argtypes = [ptr]
    display = x11.XOpenDisplay(None)
    if not display:
        raise SystemExit("missing Xvfb display")
    try:
        root, left, top = window(), ct.c_int(), ct.c_int()
        width, height, border, depth = [ct.c_uint() for _ in range(4)]
        if not x11.XGetGeometry(
            display, xid, ct.byref(root), ct.byref(left), ct.byref(top),
            ct.byref(width), ct.byref(height), ct.byref(border), ct.byref(depth),
        ) or width.value != 320 or not 480 <= height.value <= 720 or depth.value != 24:
            raise SystemExit("Session Links fixture geometry is unsettled")
        # Group rows share the 26 px control height, 2 px gap and 4 px top inset.
        y = origin + 6 + 28 * slot
        if not 40 <= y <= 430:
            raise SystemExit("Session Links fixture row is out of bounds")
        # The caption and Rename button are independent native children:
        # 304 px inside the panel, minus the rightmost 82 px control and 6 px gap.
        row_width = 216 if folder_caption_only else 304
        image = x11.XGetImage(display, xid, 8, y, row_width, 22, window(-1), 2)
        if not image:
            raise SystemExit("cannot read Session Links fixture pixels")
        try:
            pixels = [
                [x11.XGetPixel(image, col, row) for col in range(row_width)]
                for row in range(22)
            ]
        finally:
            x11.XDestroyImage(image)
    finally:
        x11.XCloseDisplay(display)
    if folder_caption_only:
        # The existing rasterizer expects a 304 px canvas. Reconstruct only
        # the background to the right; no pixels from the neighbor are read.
        pixels = [row + [row[-1]] * (304 - row_width) for row in pixels]
    if entry_only:
        # The middle label is separated from Prev/Next by 50px controls and
        # 6px gaps. Mask the neighbors before recognizing the exact count.
        pixels = [[0xFFFFFF] * 56 + row[56:-56] + [0xFFFFFF] * 56 for row in pixels]
    return ocr.optical_line(pixels, dict(os.environ, OMP_THREAD_LIMIT="1"))


if __name__ == "__main__":
    if len(sys.argv) != 5 or not all(re.fullmatch(r"[0-9]{1,10}", s) for s in sys.argv[1:4]):
        raise SystemExit("usage: linux-session-links-text.py XID ORIGIN SLOT PHRASE")
    if not 0 <= int(sys.argv[3]) <= 6 or not re.fullmatch(r"[a-z0-9 ]{1,56}", sys.argv[4]):
        raise SystemExit("invalid synthetic row selection")
    phrase = sys.argv[4]
    folder_caption_only = sys.argv[3] == "2" and phrase.startswith("folder ")
    try:
        line = read_line(
            *(int(s) for s in sys.argv[1:4]), folder_caption_only=folder_caption_only
        )
    except (OSError, subprocess.SubprocessError, UnicodeError):
        raise SystemExit("native Session Links OCR witness did not run") from None
    line = re.sub(r"\b127 *0 *0 *1\b", "127001", line)
    if folder_caption_only:
        if line != phrase:
            raise SystemExit(f"Expected exact synthetic folder caption {phrase!r}, saw {line!r}")
        raise SystemExit(0)
    fixture_address = re.fullmatch(r"http localhost ([0-9]{1,5})", phrase)
    if sys.argv[3] == "3" and fixture_address:
        # This row is paired with exact loopback GET assertions. Permit the
        # observed double-l OCR artifact only at the same synthetic port.
        port = fixture_address[1]
        line = re.sub(rf"\bhttp locallhost {port}\b", phrase, line)
    if phrase == "foldered links":
        # The pinned Xvfb font sometimes makes the first o look like an a.
        line = re.sub(r"\bfaldered links\b", phrase, line)
    if phrase in {"root 1 of 2 part 1 of 1", "root 2 of 2 part 1 of 1"}:
        # Here only, disambiguate known 1 glyphs and OCR-joined separators.
        # Do not normalize the 2s, root ordering, or address rows.
        line = re.sub(
            r"\broot ([12il]) *of +2 +part *[1il] *of *[1il]\b",
            lambda match: f"root {match[1].translate(str.maketrans('il', '11'))} of 2 part 1 of 1",
            line,
        )
    if f" {phrase} " not in f" {line} ":
        if sys.argv[3] == "3" and re.fullmatch(r"[1-6] [1-6]", phrase):
            try:
                entry = read_line(*(int(s) for s in sys.argv[1:4]), entry_only=True)
            except (OSError, subprocess.SubprocessError, UnicodeError):
                raise SystemExit("native Session Links count witness did not run") from None
            prefix = re.match(r"^([1-6il]) *([1-6il])\b", entry)
            if prefix and " ".join(prefix.groups()).translate(str.maketrans("il", "11")) == phrase:
                raise SystemExit(0)
            raise SystemExit(f"Expected count {phrase!r}, saw {line!r}; isolated label {entry!r}")
        raise SystemExit(f"Expected synthetic phrase {phrase!r}, saw {line!r}")
