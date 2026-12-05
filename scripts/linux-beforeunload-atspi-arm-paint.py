#!/usr/bin/env python3
"""Measure the sole painted arm control in the exact synthetic page, read-only."""

import importlib.util
from pathlib import Path
import re
import sys

sys.dont_write_bytecode = True

ARM_COLOR = 0xC3317E
PAGE_COLOR = 0xF9FBFD
BEFORE_ARM = "Symul | AX Beforeunload Ready"


def measured_rect(pixels, width, height):
    if not (320 <= width <= 1024 and 300 <= height <= 768):
        raise ValueError("the owned page client is too small or large")
    if len(pixels) != height or any(len(row) != width for row in pixels):
        raise ValueError("the owned page client has incomplete paint")

    bands = []
    for y, row in enumerate(pixels):
        columns = [x for x, pixel in enumerate(row) if pixel == ARM_COLOR]
        if not columns:
            continue
        left, right = columns[0], columns[-1] + 1
        bands.append((y, left, right, len(columns)))
        if len(bands) > 54:
            raise ValueError("the synthetic arm color is not unique")
    if not 42 <= len(bands) <= 54:
        raise ValueError("no complete painted synthetic arm control")
    top, left, right, _ = bands[0]
    bottom = bands[-1][0] + 1
    button_width, button_height = right - left, bottom - top
    if not (
        96 <= button_width <= 320
        and 4 <= left < right <= width - 4
        and 4 <= top < bottom <= height - 4
        and button_height == len(bands)
        and bands[0][3] == bands[-1][3] == button_width
    ):
        raise ValueError("the synthetic arm extent does not fit its measured page")
    for y, row_left, row_right, count in bands:
        if row_left != left or row_right != right or 4 * count < 3 * button_width:
            raise ValueError("the synthetic arm paint is fragmented or ambiguous")
        if any(pixels[y][x] != ARM_COLOR for x in (left + 1, right - 2)):
            raise ValueError("the synthetic arm does not have crisp owned edges")

    cx, cy = (left + right) // 2, (top + bottom) // 2
    outside = ((left - 3, cy), (right + 2, cy), (cx, top - 3), (cx, bottom + 2))
    if any(pixels[y][x] != PAGE_COLOR for x, y in outside):
        raise ValueError("the arm paint is not surrounded by the synthetic page")
    # Select an interior pixel known to be inside the control's fill, without
    # depending on glyph positions or hardcoding absolute/window coordinates.
    x = left + button_width // 8
    if pixels[cy][x] != ARM_COLOR:
        raise ValueError("the measured safe interior is not painted")
    return x, cy, left, top, button_width, button_height


def load_witness():
    path = Path(__file__).with_name("linux-beforeunload-witness.py")
    spec = importlib.util.spec_from_file_location("symul_owned_beforeunload_arm", path)
    if spec is None or spec.loader is None:
        raise ValueError("the owned X11 witness is unavailable")
    witness = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = witness
    spec.loader.exec_module(witness)
    return witness


def check_original(witness, window, pid):
    if (
        witness.exact_client_ids() != {window}
        or witness.exact_active() != window
        or witness.client_owner_and_visibility(window) != (pid, True)
        or witness.command("xdotool", "getwindowname", str(window)).rstrip("\n") != BEFORE_ARM
    ):
        raise ValueError("the exact unarmed synthetic page is not the sole owned foreground client")


def main():
    if len(sys.argv) != 3 or not all(re.fullmatch(r"[1-9][0-9]{0,9}", v) for v in sys.argv[1:]):
        raise SystemExit("invalid synthetic arm witness identities")
    window, pid = map(int, sys.argv[1:])
    if window > 0xffffffff or pid > 0x7fffffff:
        raise SystemExit("synthetic arm identities exceed supported bounds")
    try:
        witness = load_witness()
        check_original(witness, window, pid)
        width, height, pixels = witness.capture(window, diagnostic=True)
        measured = measured_rect(pixels, width, height)
        check_original(witness, window, pid)
    except (ImportError, KeyError, OSError, ValueError) as error:
        raise SystemExit(f"arm paint not verified: {error}") from None
    print(*measured)


if __name__ == "__main__":
    main()
