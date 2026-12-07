#!/usr/bin/env python3
"""Read bounded pixels from one attested synthetic window; print coordinates only."""

import csv
import ctypes as c
import io
import os
import re
import subprocess
import sys


LABELS = {
    "stock": "newwindow",
    "preview": "bookmarkpreview",
    "title": "proofbeacon",
    "review": "reviewsavedbookmark",
    "cancel": "cancelbookmarkreview",
    "open": "opensavedbookmarkinthistab",
}
SOURCE = 0x17AC79
FAIL = 3  # acquisition failed, not a positive absent witness
ACTION_HEIGHT = 28  # bookmark_listing.rs: adjacent Cancel/Open label buttons
INK_HALF_HEIGHT = 10  # omit the focus outline at the row boundary


def norm(word):
    return re.sub(r"[^a-z0-9]", "", word.lower())


def matching_control(tsv, expected, width, edge):
    lines = {}
    for row in csv.DictReader(io.StringIO(tsv), delimiter="\t"):
        if row["level"] == "5" and row["text"].strip():
            line = tuple(row[key] for key in ("block_num", "par_num", "line_num"))
            coords = tuple(int(row[key]) for key in ("left", "top", "width", "height"))
            lines.setdefault(line, []).append((norm(row["text"]), coords))
    matches = []
    for items in lines.values():
        items = sorted((item for item in items if item[0]), key=lambda item: item[1][0])
        # OCR may place neighboring chrome commands in the same line group.
        # Walk exact adjacent words without accepting reordered/partial labels.
        for index in range(len(items)):
            text = ""
            boxes = []
            for word, current in items[index:]:
                if boxes and current[0] - (boxes[-1][0] + boxes[-1][2]) > 36:
                    break
                text += word
                boxes.append(current)
                if not expected.startswith(text):
                    break
                if text != expected:
                    continue
                left = min(box[0] for box in boxes)
                top = min(box[1] for box in boxes)
                right = max(box[0] + box[2] for box in boxes)
                bottom = max(box[1] + box[3] for box in boxes)
                if not (2 <= left < right < 2 * (width - 2) and 2 <= top < bottom < 2 * edge - 2):
                    raise ValueError("partial control")
                matches.append(((left + right) // 4, (top + bottom) // 4))
                break
    if len(matches) > 1:
        raise ValueError("ambiguous control")
    return matches[0] if matches else None


def pixels(x, display, xid, left, top, width, height):
    image = x.XGetImage(display, xid, left, top, width, height, c.c_ulong(-1).value, 2)
    if not image:
        raise ValueError("no owned capture")
    try:
        return [[x.XGetPixel(image, u, v) & 0xFFFFFF for u in range(width)]
                for v in range(height)]
    finally:
        x.XDestroyImage(image)


def read_words(region, segmentation):
    """OCR only the exact acquired rectangle; do not log raw text or pixels."""
    width, height = len(region[0]), len(region)
    enlarged = bytearray()
    for row in region:
        scan = bytes(v for p in row for v in (((p >> 16) & 255, (p >> 8) & 255, p & 255) * 2))
        enlarged.extend(scan * 2)
    ppm = f"P6\n{width*2} {height*2}\n255\n".encode("ascii") + enlarged
    return subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", str(segmentation), "-l", "eng", "tsv"],
        input=ppm, capture_output=True, check=True, timeout=4,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    ).stdout.decode("utf-8")


def cancel_crop(region, open_point, recognize=read_words):
    """Prove the full Cancel label in the one exact sibling row.

    Open is independently recognized in the same owned native capture. The
    layout has adjacent equally high Cancel/Open buttons in that order;
    neither an empty crop nor geometry alone may witness a label.
    """
    width, edge = len(region[0]), len(region)
    open_x, open_y = open_point
    center_y = open_y - ACTION_HEIGHT
    left, right = max(12, open_x - 128), min(width - 12, open_x + 128)
    top, bottom = center_y - INK_HALF_HEIGHT, center_y + INK_HALF_HEIGHT + 1
    if not (0 < left < open_x < right < width and right - left >= 144
            and 38 <= top < bottom < open_y < edge):
        return "out-of-geometry", None, "unknown"
    rows = [row[left:right] for row in region[top:bottom]]
    dark = [(x, y) for y, row in enumerate(rows) for x, p in enumerate(row)
            if max(p >> 16, (p >> 8) & 255, p & 255) < 128]
    if not dark:
        return "no-ink", None, "empty"
    ink = ("touches-crop" if any(x in (0, right - left - 1) or y in (0, bottom - top - 1)
                               for x, y in dark) else "interior")
    try:
        hit = matching_control(recognize(rows, 7), LABELS["cancel"], right - left, bottom - top)
    except ValueError:
        return "ambiguous-or-clipped", None, ink
    if hit is None:
        return "not-exact", None, ink
    x, y = hit[0] + left, hit[1] + top
    if abs(x - open_x) > 32 or abs(y - center_y) > 3:
        return "misaligned", None, ink
    return "exact", (x, y), ink


def observed_control(region, output, expected, mode, recognize=read_words):
    width, edge = len(region[0]), len(region)
    if mode == "present" and width == 320 and expected == LABELS["cancel"]:
        # The focused compact label is specifically witnessed in the 28px
        # sibling row above the exact Open label in the same native image.
        stock = matching_control(output, LABELS["stock"], width, edge)
        anchor = matching_control(output, LABELS["open"], width, edge)
        if stock is None or anchor is None:
            return None
        status, hit, ink = cancel_crop(region, anchor, recognize)
        return hit if status == "exact" and ink == "interior" else None
    return matching_control(output, expected, width, edge)


def probe(x, d, xid, width, mode, fields):
    root, left, top = c.c_ulong(), c.c_int(), c.c_int()
    w, h, thick, depth = (c.c_uint() for _ in range(4))
    if not x.XGetGeometry(d, xid, *(c.byref(v) for v in (root, left, top, w, h, thick, depth))):
        raise ValueError("geometry failed")
    if (w.value, h.value, depth.value) != (width, 620, 24):
        raise ValueError("wrong exact geometry")
    if mode == "pointer":
        px, py, held = map(int, fields)
        child, rx, ry, wx, wy, buttons = c.c_ulong(), c.c_int(), c.c_int(), c.c_int(), c.c_int(), c.c_uint()
        same = x.XQueryPointer(d, xid, c.byref(root), c.byref(child), c.byref(rx), c.byref(ry),
                               c.byref(wx), c.byref(wy), c.byref(buttons))
        if not same or (wx.value, wy.value) != (px, py) or bool(buttons.value & (1 << 8)) != bool(held):
            raise ValueError("exact pointer receipt missing")
        return
    # Two stripes in the page region remain available even with the wide rail.
    boundaries = []
    for pos in (width // 2 - 8, width - 14):
        stripe = pixels(x, d, xid, pos, 0, 8, 420)
        if any(p != SOURCE for row in pixels(x, d, xid, pos, 585, 8, 8) for p in row):
            raise ValueError("no independent page paint")
        boundary = max((i + 1 for i, row in enumerate(stripe) if any(p != SOURCE for p in row)), default=0)
        if not 38 <= boundary <= 396:
            raise ValueError("native content edge unknown")
        boundaries.append(boundary)
    if len(set(boundaries)) != 1:
        raise ValueError("inconsistent native content edge")
    edge = boundaries[0]
    if mode == "edge" and not fields:
        print(edge)
        return
    wide_diagnostic = mode == "wide-cancel-diagnostic"
    if wide_diagnostic:
        if width != 720 or fields:
            raise ValueError("diagnostic requires exact 720px and no label input")
        expected = LABELS["cancel"]
    elif mode in ("present", "absent") and len(fields) == 1:
        expected = LABELS[fields[0]]
    else:
        raise ValueError("unknown probe")
    region = pixels(x, d, xid, 0, 0, width, edge)
    output = read_words(region, 11)
    if wide_diagnostic:
        stock = matching_control(output, LABELS["stock"], width, edge)
        anchor = matching_control(output, LABELS["open"], width, edge)
        if stock is None or anchor is None:
            print("BOOKMARK_WIDE_CANCEL anchor-unproven")
        else:
            status, _, ink = cancel_crop(region, anchor)
            print(f"BOOKMARK_WIDE_CANCEL anchored-stock-and-open {status} ink={ink}")
        return
    result = observed_control(region, output, expected, mode)
    if mode == "absent" and matching_control(output, LABELS["stock"], width, edge) is None:
        # An optical acquisition that cannot independently see the
        # genuine menu is not proof an action was absent.
        raise ValueError("stock Menu witness missing")
    if mode == "present":
        if result is None:
            raise SystemExit(1)
        print(*result)
    elif result is not None:
        raise SystemExit(1)


def main():
    raw, expected, mode, *fields = sys.argv[1:]
    xid, width = int(raw), int(expected)
    if width not in (320, 720) or not 0 < xid < 2**32:
        raise ValueError("outside fixture scope")
    x = c.CDLL("libX11.so.6")
    ptr, typ, i, u = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
    for name, args, result in (
        ("XOpenDisplay", [c.c_char_p], ptr),
        ("XCloseDisplay", [ptr], i),
        ("XGetGeometry", [ptr, typ, c.POINTER(typ), c.POINTER(i), c.POINTER(i), *([c.POINTER(u)] * 4)], i),
        ("XGetImage", [ptr, typ, i, i, u, u, typ, i], ptr),
        ("XGetPixel", [ptr, i, i], typ),
        ("XDestroyImage", [ptr], i),
        ("XQueryPointer", [ptr, typ, c.POINTER(typ), c.POINTER(typ), *([c.POINTER(i)] * 4), c.POINTER(u)], i),
    ):
        getattr(x, name).argtypes = args
        getattr(x, name).restype = result
    display = x.XOpenDisplay(None)
    if not display:
        raise ValueError("missing fixture display")
    try:
        probe(x, display, xid, width, mode, fields)
    finally:
        x.XCloseDisplay(display)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError):
        sys.exit(FAIL)
