#!/usr/bin/env python3
"""Check native History labels only in the owned synthetic Xvfb window."""

import ctypes as ct
import os
import re
import subprocess
import sys

# Fixtures alternate two names of the same isolated loopback server. Start,
# Current, raw paths and the secret-marker query must never match a row.
EXPECTED = {
    "all": (
        "127001 history gamma",
        "localhost history beta",
        "127001 history alpha",
        "3 earlier pages",
    ),
    "beta": ("localhost history beta", "1 match"),
    "none": ("0 matches",),
    "unavailable": ("history unavailable for this page",),
    "empty": ("no earlier pages in this tab",),
}
CLIENT_WIDTH = 320
CONTROL_HEIGHT = 24
PITCH = CONTROL_HEIGHT + 2
LEFT, RIGHT = 8, CLIENT_WIDTH - 8
SCALE, PAD = 4, 16
PAGE_COLOR = 0x17AC79
MIN_EDGE, MAX_EDGE = 42, 280
CONFIRM_ROWS = 10


def optical_line(rgb, env):
    # For these light-theme, noninteractive labels, normalize the gray native
    # background, then enlarge with nearest neighbors. Preserve antialiasing.
    gray = [[(77 * (p >> 16) + 150 * ((p >> 8) & 255) + 29 * (p & 255)) >> 8
             for p in row] for row in rgb]
    ranked = sorted(value for row in gray for value in row)
    dark = ranked[len(ranked) // 200]
    light = ranked[len(ranked) * 3 // 4]
    if light - dark < 24:
        return ""
    contrast = light - dark
    width = (RIGHT - LEFT) * SCALE + 2 * PAD
    border = b"\xff" * PAD
    rows = []
    for row in gray:
        enlarged = b"".join(
            bytes([max(0, min(255, (value - dark) * 255 // contrast))]) * SCALE
            for value in row
        )
        rows.extend([border + enlarged + border] * SCALE)
    pad = b"\xff" * (width * PAD)
    pgm = f"P5\n{width} {len(rows) + 2 * PAD}\n255\n".encode("ascii")
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7",
         "--dpi", "300"],
        input=pgm + pad + b"".join(rows) + pad,
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env,
        timeout=2, check=True,
    )
    # Ignore typographic separators and OCR whitespace, not letters or numbers.
    tokens = " ".join(re.findall(r"[a-z0-9]+", result.stdout.decode("utf-8").lower()))
    return re.sub(r"^127 *0 *0 *1(?= )", "127001", tokens)


def sample_fixture(xid, panel_end, count):
    x = ct.CDLL("libX11.so.6")
    ptr, wid = ct.c_void_p, ct.c_ulong
    x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [ct.c_char_p], ptr
    x.XCloseDisplay.argtypes, x.XCloseDisplay.restype = [ptr], ct.c_int
    x.XGetGeometry.argtypes = [
        ptr, wid, ct.POINTER(wid), ct.POINTER(ct.c_int), ct.POINTER(ct.c_int),
        ct.POINTER(ct.c_uint), ct.POINTER(ct.c_uint), ct.POINTER(ct.c_uint),
        ct.POINTER(ct.c_uint),
    ]
    x.XGetGeometry.restype = ct.c_int
    x.XGetImage.argtypes = [ptr, wid, ct.c_int, ct.c_int, ct.c_uint, ct.c_uint, wid, ct.c_int]
    x.XGetImage.restype = ptr
    x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ct.c_int, ct.c_int], wid
    x.XDestroyImage.argtypes, x.XDestroyImage.restype = [ptr], ct.c_int
    display = x.XOpenDisplay(None)
    if not display:
        raise SystemExit("could not open the dedicated History display")
    try:
        root, left, top = wid(), ct.c_int(), ct.c_int()
        width, height, border, depth = [ct.c_uint() for _ in range(4)]
        if not x.XGetGeometry(display, xid, ct.byref(root), ct.byref(left),
                              ct.byref(top), ct.byref(width), ct.byref(height),
                              ct.byref(border), ct.byref(depth)):
            raise SystemExit("could not read owned History fixture geometry")
        if width.value != CLIENT_WIDTH or not 480 <= height.value <= 720 or depth.value != 24:
            raise SystemExit("History fixture client geometry is unsettled")

        def pixels(left, top, wide, tall):
            image = x.XGetImage(display, xid, left, top, wide, tall, wid(-1), 2)
            if not image:
                raise SystemExit("could not read owned History fixture pixels")
            try:
                return [[x.XGetPixel(image, a, b) & 0xffffff for a in range(wide)]
                        for b in range(tall)]
            finally:
                x.XDestroyImage(image)

        if panel_end is None:
            # The fixture page has the same uninterrupted solid color on both
            # left/right edges. It cannot be confused with white native chrome.
            starts = []
            for offset in (4, CLIENT_WIDTH - 12):
                stripe = pixels(offset, 0, 8, MAX_EDGE + CONFIRM_ROWS)
                start = next((i for i in range(MIN_EDGE, MAX_EDGE + 1)
                              if all(value == PAGE_COLOR
                                     for row in stripe[i:i + CONFIRM_ROWS]
                                     for value in row)), None)
                tail = pixels(offset, height.value - CONFIRM_ROWS, 8, CONFIRM_ROWS)
                if start is None or any(value != PAGE_COLOR for row in tail for value in row):
                    raise SystemExit("the native History fixture page is not painted at both edges")
                starts.append(start)
            if starts[0] != starts[1]:
                raise SystemExit("the native History fixture viewport edges disagree")
            return starts[0]

        crop_height = CONTROL_HEIGHT + (count - 1) * PITCH
        if not MIN_EDGE <= panel_end - crop_height or not panel_end <= MAX_EDGE:
            raise SystemExit("History panel label geometry is unsettled")
        rgb = pixels(LEFT, panel_end - crop_height, RIGHT - LEFT, crop_height)
        # One X image for all ordered labels. Ignore native control borders.
        # The passed page edge prevents sampling the editor or the page.
        return [rgb[i * PITCH + 2:i * PITCH + CONTROL_HEIGHT - 2] for i in range(count)]
    finally:
        x.XCloseDisplay(display)


def ascii_number(value):
    return 1 <= len(value) <= 10 and value.isascii() and value.isdecimal()


def main():
    usage = ("usage: linux-history-text.py OWNED_XVFB_XID edge or "
             "OWNED_XVFB_XID PAGE_EDGE all|beta|none|unavailable|empty")
    if (len(sys.argv) not in (3, 4) or not ascii_number(sys.argv[1])
            or not os.environ.get("DISPLAY")):
        raise SystemExit(usage)
    xid = int(sys.argv[1])
    if len(sys.argv) == 3 and sys.argv[2] == "edge":
        print(sample_fixture(xid, None, 0))
        return
    if len(sys.argv) != 4 or not ascii_number(sys.argv[2]) or sys.argv[3] not in EXPECTED:
        raise SystemExit(usage)
    phase = sys.argv[3]
    expected = EXPECTED[phase]
    env = dict(os.environ, OMP_THREAD_LIMIT="1")
    labels = sample_fixture(xid, int(sys.argv[2]), len(expected))
    for position, (rgb, phrase) in enumerate(zip(labels, expected), 1):
        try:
            matched = optical_line(rgb, env) == phrase
        except (OSError, subprocess.SubprocessError, UnicodeError):
            raise SystemExit("the local synthetic History OCR witness could not run") from None
        if not matched:
            raise SystemExit(f"History {phase} slot {position} did not match its synthetic label")


if __name__ == "__main__":
    main()
