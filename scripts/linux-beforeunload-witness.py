#!/usr/bin/env python3
"""Read test-only Cancel/Leave labels in a previously verified Xvfb transient.

The caller establishes XID, ownership, exact title and foreground state. This
helper deliberately refuses to guess if it cannot prove both rendered buttons.
"""

from collections import Counter, deque
import csv
import ctypes as ct
import io
import os
import re
import subprocess
import sys

SCALE = 3
PAD = 12


def capture(xid):
    x11 = ct.CDLL("libX11.so.6")
    ptr, wid = ct.c_void_p, ct.c_ulong
    x11.XOpenDisplay.argtypes, x11.XOpenDisplay.restype = [ct.c_char_p], ptr
    x11.XCloseDisplay.argtypes, x11.XCloseDisplay.restype = [ptr], ct.c_int
    x11.XGetGeometry.argtypes = [
        ptr, wid, ct.POINTER(wid), ct.POINTER(ct.c_int), ct.POINTER(ct.c_int),
        ct.POINTER(ct.c_uint), ct.POINTER(ct.c_uint), ct.POINTER(ct.c_uint),
        ct.POINTER(ct.c_uint),
    ]
    x11.XGetGeometry.restype = ct.c_int
    x11.XGetImage.argtypes, x11.XGetImage.restype = [
        ptr, wid, ct.c_int, ct.c_int, ct.c_uint, ct.c_uint, wid, ct.c_int,
    ], ptr
    x11.XGetPixel.argtypes, x11.XGetPixel.restype = [ptr, ct.c_int, ct.c_int], wid
    x11.XDestroyImage.argtypes, x11.XDestroyImage.restype = [ptr], ct.c_int

    display = x11.XOpenDisplay(None)
    if not display:
        raise ValueError("the private Xvfb display is unavailable")
    try:
        root, left, top = wid(), ct.c_int(), ct.c_int()
        width, height, border, depth = [ct.c_uint() for _ in range(4)]
        if not x11.XGetGeometry(
            display, xid, ct.byref(root), ct.byref(left), ct.byref(top),
            ct.byref(width), ct.byref(height), ct.byref(border), ct.byref(depth),
        ):
            raise ValueError("the owned transient geometry is unavailable")
        width, height = width.value, height.value
        if not 180 <= width <= 660 or not 65 <= height <= 340 or depth.value != 24:
            raise ValueError("the owned transient has unexpected Xvfb geometry")
        pixmap = x11.XGetImage(display, xid, 0, 0, width, height, wid(-1), 2)
        if not pixmap:
            raise ValueError("the owned transient's client pixels are unavailable")
        try:
            pixels = [
                [x11.XGetPixel(pixmap, col, row) & 0xffffff for col in range(width)]
                for row in range(height)
            ]
        finally:
            x11.XDestroyImage(pixmap)
        return width, height, pixels
    finally:
        x11.XCloseDisplay(display)


def pixels_to_pgm(pixel_at, width, height, inverted=False):
    wide, tall = width * SCALE + 2 * PAD, height * SCALE + 2 * PAD
    margin = b"\xff" * PAD
    blank = b"\xff" * (wide * PAD)
    rows = []
    for row in range(height):
        gray = []
        for col in range(width):
            p = pixel_at(col, row) & 0xffffff
            luminance = (77 * (p >> 16) + 150 * ((p >> 8) & 255) + 29 * (p & 255)) >> 8
            gray.append(bytes([255 - luminance if inverted else luminance]) * SCALE)
        scaled = margin + b"".join(gray) + margin
        rows.extend([scaled] * SCALE)
    return f"P5\n{wide} {tall}\n255\n".encode("ascii") + blank + b"".join(rows) + blank


def read_ocr(image, segmentation=11):
    p = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", str(segmentation),
         "--dpi", "300", "tsv"],
        input=image,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        env=dict(os.environ, OMP_THREAD_LIMIT="1"),
        timeout=2.5,
        check=True,
    )
    return list(csv.DictReader(io.StringIO(p.stdout.decode("utf-8")), delimiter="\t"))


def owns_prompt(words):
    text = " ".join(re.findall(r"[a-z]+", " ".join(w["text"] for w in words).lower()))
    return "changes you made may not be saved" in text


class UnreadableButtons(ValueError):
    """No paired button labels were recovered by this OCR strategy."""


def label_pair(candidates):
    pairs = [
        (cancel, leave)
        for cancel in candidates["cancel"]
        for leave in candidates["leave"]
        if abs(cancel[1] - leave[1]) <= 8 and abs(cancel[0] - leave[0]) >= 38
    ]
    if not pairs:
        raise UnreadableButtons("no painted Cancel and Leave pair")
    if len(pairs) != 1:
        raise ValueError("more than one painted Cancel and Leave pair")
    return pairs[0]


def choose(words, width, height, wanted):
    candidates = {"cancel": [], "leave": []}
    for word in words:
        # Require exact button words, not the dialog title or fuzzy OCR.
        target = word["text"].strip().lower()
        if target not in candidates or float(word["conf"]) < 45:
            continue
        x = (int(word["left"]) + int(word["width"]) // 2 - PAD) // SCALE
        y = (int(word["top"]) + int(word["height"]) // 2 - PAD) // SCALE
        if 12 <= x < width - 12 and height // 2 <= y < height - 6:
            candidates[target].append((x, y))

    # An isolated pair on the button row is required. "Leave" from the
    # heading, an invisible button, or a changed widget cannot satisfy it.
    return label_pair(candidates)[0 if wanted == "cancel" else 1]


def colored_button_bounds(pixels, width, height):
    # Chrome's preferred action may be light text on a solid accent and
    # sparse whole-window OCR can ignore both buttons. The bounding boxes
    # here come from actual contours on the lower half, never preset clicks.
    start = height // 2
    channels = (16, 8, 0)
    background, _ = Counter(
        pixels[y][x]
        for y in range(start, height - 4)
        for x in (5, 8, width - 9, width - 6)
    ).most_common(1)[0]
    bg = tuple((background >> shift) & 255 for shift in channels)
    marks = bytearray((height - start) * width)
    for y in range(start, height - 4):
        for x in range(9, width - 9):
            rgb = pixels[y][x]
            marks[(y - start) * width + x] = int(
                max(abs(((rgb >> shift) & 255) - level)
                    for shift, level in zip(channels, bg)) >= 18
            )
    found = []
    for origin, mark in enumerate(marks):
        if not mark:
            continue
        queue = deque((origin,))
        marks[origin] = 0
        gy, gx = divmod(origin, width)
        x0 = x1 = gx
        y0 = y1 = gy
        while queue:
            i = queue.popleft()
            y, x = divmod(i, width)
            x0, x1 = min(x0, x), max(x1, x)
            y0, y1 = min(y0, y), max(y1, y)
            # The first/last column and the bottom rows are always clear.
            for n in (
                i - 1, i + 1, i - width - 1, i - width, i - width + 1,
                i + width - 1, i + width, i + width + 1,
            ):
                if 0 <= n < len(marks) and marks[n]:
                    marks[n] = 0
                    queue.append(n)
        if 44 <= x1 - x0 <= 240 and 16 <= y1 - y0 <= 58:
            found.append((x0, y0 + start, x1, y1 + start))
    if len(found) > 4:
        raise ValueError("multiple indistinguishable colored control outlines")
    return found


def color_label_pair(pixels, width, height):
    candidates = {"cancel": [], "leave": []}
    for left, top, right, bottom in colored_button_bounds(pixels, width, height):
        # Crop inside the visible border. Median brightness selects the
        # polarity per real button, including an accent-filled Leave label.
        left, top, right, bottom = left + 7, top + 4, right - 6, bottom - 3
        rgb_samples = [pixels[y][x] for y in range(top, bottom) for x in range(left, right)]
        sample = sorted(
            (77 * (p >> 16) + 150 * ((p >> 8) & 255) + 29 * (p & 255)) >> 8
            for p in rgb_samples
        )
        image = pixels_to_pgm(
            lambda x, y: pixels[top + y][left + x],
            right - left, bottom - top, inverted=sample[len(sample) // 2] < 150,
        )
        words = read_ocr(image, 7)
        tokens = [
            w for w in words
            if re.fullmatch(r"[a-zA-Z]+", w["text"].strip()) and float(w["conf"]) >= 45
        ]
        if len(tokens) != 1:
            continue
        token = tokens[0]
        target = token["text"].strip().lower()
        if target not in candidates:
            continue
        x = left + (int(token["left"]) + int(token["width"]) // 2 - PAD) // SCALE
        y = top + (int(token["top"]) + int(token["height"]) // 2 - PAD) // SCALE
        if left <= x < right and top <= y < bottom:
            candidates[target].append((x, y))
    return label_pair(candidates)


def main():
    if (
        len(sys.argv) != 3
        or not re.fullmatch(r"[1-9][0-9]{0,9}", sys.argv[1])
        or sys.argv[2] not in ("cancel", "leave")
        or not os.environ.get("DISPLAY")
    ):
        raise SystemExit("usage: linux-beforeunload-witness.py OWNED_MODAL_XID cancel|leave")
    try:
        width, height, pixels = capture(int(sys.argv[1]))
        image = pixels_to_pgm(lambda x, y: pixels[y][x], width, height)
        words = read_ocr(image)
        if not owns_prompt(words):
            raise ValueError("the expected beforeunload prompt text was not painted")
        desired = sys.argv[2]
        try:
            x, y = choose(words, width, height, desired)
        except UnreadableButtons:
            x, y = color_label_pair(pixels, width, height)[0 if desired == "cancel" else 1]
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Default beforeunload paint was not verified: {error}") from None
    print(x, y)


if __name__ == "__main__":
    main()
