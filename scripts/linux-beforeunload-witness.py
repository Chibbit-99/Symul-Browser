#!/usr/bin/env python3
"""Read test-only Cancel/Leave labels in a previously verified Xvfb transient.

The caller establishes XID, ownership, exact title and foreground state. This
helper deliberately refuses to guess if it cannot prove both rendered buttons.
"""

from collections import Counter, deque
import csv
import ctypes as ct
import hashlib
import io
import os
import re
import subprocess
import sys
from typing import NamedTuple

SCALE = 3
PAD = 12


def capture(xid, diagnostic=False):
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
        max_width, max_height = (1024, 768) if diagnostic else (660, 340)
        if not 180 <= width <= max_width or not 65 <= height <= max_height or depth.value != 24:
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


def read_ocr(image, segmentation=11, letters_only=False):
    arguments = [
        "tesseract", "stdin", "stdout", "-l", "eng", "--psm", str(segmentation), "--dpi", "300",
    ]
    if letters_only:
        arguments.extend((
            "-c", "tessedit_char_whitelist=ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz",
        ))
    p = subprocess.run(
        [*arguments, "tsv"],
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


WARNING_TOKENS = ("changes", "you", "made", "may", "not", "be", "saved")
BUTTON_NAMES = ("cancel", "leave")


class Ink(NamedTuple):
    label: str
    left: int
    top: int
    right: int
    bottom: int
    confidence: float

    @property
    def center(self):
        return (self.left + self.right) // 2, (self.top + self.bottom) // 2


def word_ink(word, label, x_offset=0, y_offset=0):
    confidence = float(word["conf"])
    left = int(word["left"]) - PAD
    top = int(word["top"]) - PAD
    right = left + int(word["width"])
    bottom = top + int(word["height"])
    return Ink(
        label, x_offset + left // SCALE, y_offset + top // SCALE,
        x_offset + (right + SCALE - 1) // SCALE,
        y_offset + (bottom + SCALE - 1) // SCALE, confidence,
    )


def warning_bottom(words, width, height):
    positioned = []
    for word in words:
        token = re.findall(r"[a-z]+", word["text"].lower())
        if len(token) == 1:
            positioned.append(word_ink(word, token[0]))
    matches = []
    for i in range(len(positioned) - len(WARNING_TOKENS) + 1):
        phrase = positioned[i:i + len(WARNING_TOKENS)]
        if tuple(item.label for item in phrase) != WARNING_TOKENS:
            continue
        top = min(item.top for item in phrase)
        bottom = max(item.bottom for item in phrase)
        if (
            all(0 <= item.left < item.right <= width for item in phrase)
            and 0 <= top < bottom < height
            and bottom - top <= 56
        ):
            matches.append(bottom)
    if len(matches) != 1:
        raise UnreadableButtons("no unique positioned beforeunload warning to anchor the actions")
    return matches[0]


def button_ink(words, x_offset=0, y_offset=0):
    # Only allowlisted labels are retained for diagnostics; no raw OCR text.
    result = []
    for word in words:
        token = re.findall(r"[a-z]+", word["text"].lower())
        if len(token) == 1 and token[0] in BUTTON_NAMES:
            result.append(word_ink(word, token[0], x_offset, y_offset))
            if len(result) > 12:
                raise ValueError("too many painted control label candidates")
    return result


def in_action_band(ink, band, width, height):
    return (
        7 <= ink.left < ink.right <= width - 7
        and band <= ink.top < ink.bottom <= height - 4
        and 12 <= ink.right - ink.left <= 110
        and 6 <= ink.bottom - ink.top <= 34
    )


def pair_geometry(first, second):
    left, right = sorted((first, second), key=lambda item: item.left)
    first_height = first.bottom - first.top
    second_height = second.bottom - second.top
    overlap_y = min(first.bottom, second.bottom) - max(first.top, second.top)
    return (
        right.left - left.right >= 7  # distinct text regions, no overlapping clicks
        and overlap_y >= max(2, min(first_height, second_height) // 4)
        and abs(first.bottom - second.bottom) <= max(4, min(first_height, second_height) // 2)
    )


def glyph_overlap(first, second):
    return (
        first.label == second.label
        and abs(first.center[0] - second.center[0]) <= 5
        and abs(first.center[1] - second.center[1]) <= 4
    )


def diverse_inks(inks):
    seen = []
    for ink in sorted(inks, key=lambda item: -item.confidence):
        if not any(glyph_overlap(ink, prior) for prior in seen):
            seen.append(ink)
    return seen


def ink_pairs(inks):
    return [
        (first, second)
        for first in inks if first.label == "cancel"
        for second in inks if second.label == "leave"
        if pair_geometry(first, second)
    ]


def cropped_label(pixels, seed, band, width, height, trace):
    # The crop is pinned to an OCR-proposed glyph box, never assumed widget
    # coordinates. It cannot include the warning or a second action label.
    left = max(0, seed.left - 4)
    top = max(band, seed.top - 4)
    right = min(width, seed.right + 4)
    bottom = min(height, seed.bottom + 4)
    gray = sorted(
        (77 * (p >> 16) + 150 * ((p >> 8) & 255) + 29 * (p & 255)) >> 8
        for row in pixels[top:bottom] for p in row[left:right]
    )
    invert = gray[len(gray) // 2] < 150
    for segmentation in (8, 7):
        image = pixels_to_pgm(
            lambda x, y: pixels[top + y][left + x],
            right - left, bottom - top, inverted=invert,
        )
        words = read_ocr(image, segmentation, letters_only=segmentation == 7)
        trace[f"crop-{seed.label}-{segmentation}"] = button_ink(words, left, top)
        # Ignore standalone line/border punctuation, not other alphabetic
        # words or a misspelled label. This must be a new exact OCR receipt.
        lexical = [word for word in words if re.search(r"[a-z]", word["text"], re.IGNORECASE)]
        if len(lexical) != 1 or lexical[0]["text"].strip().lower() != seed.label:
            continue
        fresh = word_ink(lexical[0], seed.label, left, top)
        if (
            fresh.confidence >= 45
            and in_action_band(fresh, band, width, height)
            and glyph_overlap(seed, fresh)
        ):
            return fresh
    return None


def witnessed_action_pair(pixels, width, height, words, trace):
    trace["whole"] = button_ink(words)
    band = max(3 * height // 8, warning_bottom(words, width, height) + 5)
    if band > height - 18:
        raise UnreadableButtons("there is no bounded action row below the warning")
    trace["band-top"] = band

    inks = [
        item for item in trace["whole"] if in_action_band(item, band, width, height)
    ]
    if not ink_pairs(inks):
        # One measured lower-band pass can recover an exact seed that sparse
        # whole-window OCR missed. No left/right screen coordinates are fixed.
        left = 7
        crop = pixels_to_pgm(
            lambda x, y: pixels[band + y][left + x],
            width - 2 * left, height - band - 3,
        )
        trace["action-band"] = button_ink(read_ocr(crop, 11), left, band)
        inks.extend(
            item for item in trace["action-band"] if in_action_band(item, band, width, height)
        )

    plausible = ink_pairs(diverse_inks(inks))
    if not plausible:
        raise UnreadableButtons("no two exact labels share the witnessed action row")
    if len(plausible) != 1:
        raise ValueError("ambiguous painted labels within the witnessed action row")
    first, second = plausible[0]
    if first.right + 8 > second.left and second.right + 8 > first.left:
        raise UnreadableButtons("the label verification crops would overlap")
    verified = [
        cropped_label(pixels, seed, band, width, height, trace) for seed in (first, second)
    ]
    if any(item is None for item in verified):
        raise UnreadableButtons("both action labels lack independent exact glyph receipts")
    first, second = verified
    if not pair_geometry(first, second):
        raise UnreadableButtons("independently read controls do not occupy distinct aligned boxes")
    trace["verified"] = [first, second]
    return first.center, second.center


def show_known_bounds(trace):
    for kind, value in trace.items():
        if isinstance(value, int):
            print(f"beforeunload {kind}={value}", file=sys.stderr)
            continue
        for item in value:
            print(
                f"beforeunload {kind} {item.label} "
                f"box=({item.left},{item.top})-({item.right},{item.bottom}) "
                f"confidence={item.confidence:.1f}",
                file=sys.stderr,
            )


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


def foreground_mask(pixels, left, top, right, bottom):
    # Convert a painted fill contour into dark glyphs on white without
    # assuming a particular accent or assigning meaning to its color.
    histogram = Counter(pixels[y][x] for y in range(top, bottom) for x in range(left, right))
    background, samples = histogram.most_common(1)[0]
    if 2 * samples < (right - left) * (bottom - top):
        raise UnreadableButtons("paint contour lacks a coherent fill")
    channels = (16, 8, 0)
    rgb = tuple((background >> shift) & 255 for shift in channels)

    def glyph(x, y):
        color = pixels[top + y][left + x]
        distance = max(abs(((color >> shift) & 255) - level) for shift, level in zip(channels, rgb))
        return (255 - distance) * 0x010101

    return pixels_to_pgm(glyph, right - left, bottom - top)


def contour_label(pixels, bounds, band, width, height, trace):
    x0, y0, x1, y1 = bounds
    left, top, right, bottom = x0 + 6, y0 + 3, x1 - 5, y1 - 2
    trace["leave-contour-width"] = x1 - x0
    trace["leave-contour-height"] = y1 - y0
    gray = sorted(
        (77 * (p >> 16) + 150 * ((p >> 8) & 255) + 29 * (p & 255)) >> 8
        for row in pixels[top:bottom] for p in row[left:right]
    )
    direct = pixels_to_pgm(
        lambda x, y: pixels[top + y][left + x],
        right - left, bottom - top, inverted=gray[len(gray) // 2] < 150,
    )
    masked = foreground_mask(pixels, left, top, right, bottom)
    # Two derivations of this exact measured region, both requiring the
    # complete English action word. Neither the title nor the fill names it.
    verified = []
    for kind, image, segmentation in (("contrast", direct, 8), ("fill", masked, 7)):
        words = read_ocr(image, segmentation, letters_only=True)
        trace[f"contour-{kind}"] = button_ink(words, left, top)
        lexical = [word for word in words if re.search(r"[a-z]", word["text"], re.IGNORECASE)]
        if len(lexical) != 1 or lexical[0]["text"].strip().lower() != "leave":
            raise UnreadableButtons("the measured contour does not name a single Leave action")
        ink = word_ink(lexical[0], "leave", left, top)
        if (
            ink.confidence < 45
            or not in_action_band(ink, band, width, height)
            or not (left <= ink.left < ink.right <= right and top <= ink.top < ink.bottom <= bottom)
        ):
            raise UnreadableButtons("the Leave ink did not fit the witnessed contour")
        verified.append(ink)
    if not glyph_overlap(*verified):
        raise UnreadableButtons("the independent Leave renderings disagree")
    return verified[0]


def mixed_label_pair(pixels, width, height, words, trace):
    band = max(3 * height // 8, warning_bottom(words, width, height) + 5)
    seeds = diverse_inks([
        ink
        for scope in ("whole", "action-band")
        for ink in trace.get(scope, ())
        if ink.label == "cancel" and in_action_band(ink, band, width, height)
    ])
    if len(seeds) != 1:
        raise UnreadableButtons("Cancel does not have one measured below-warning label")
    cancel = cropped_label(pixels, seeds[0], band, width, height, trace)
    if cancel is None:
        raise UnreadableButtons("Cancel did not have independent exact glyph receipts")

    contours = [
        (left, top, right, bottom)
        for left, top, right, bottom in colored_button_bounds(pixels, width, height)
        if (
            band <= top < bottom <= height - 4
            and top + 3 <= cancel.center[1] <= bottom - 3
            and (right + 6 <= cancel.left or cancel.right + 6 <= left)
        )
    ]
    if len(contours) != 1:
        raise UnreadableButtons("no unique painted contour separate from the measured Cancel label")
    leave = contour_label(pixels, contours[0], band, width, height, trace)
    if not pair_geometry(cancel, leave):
        raise UnreadableButtons("Cancel and Leave are not independently painted on the same action row")
    return cancel.center, leave.center

XID_HEX = re.compile(r"\b0x[0-9a-fA-F]{1,8}\b")
X11_PROPS = (
    "_NET_WM_PID", "WM_TRANSIENT_FOR", "WM_CLASS", "_NET_WM_NAME",
    "WM_NAME", "WM_WINDOW_ROLE", "_NET_WM_WINDOW_TYPE", "_NET_WM_STATE",
)
SAFE_LABELS = {
    "Symul | Beforeunload Ready", "Symul | Beforeunload Trusted Arm",
    "Symul | Beforeunload Survived One Attempt", "Leave site?", "Leave app?",
    "Symul", "symul", "CEF", "cef", "Chromium", "chromium", "Chrome",
    "chrome", "Openbox", "openbox", "browser", "dialog", "pop-up", "popup",
}


def command(*arguments):
    try:
        result = subprocess.run(
            arguments, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            timeout=0.55, text=True, errors="replace", check=False,
        )
        return result.stdout[:8000] if result.returncode == 0 else ""
    except (OSError, subprocess.TimeoutExpired):
        return ""


def unique_xids(values, limit):
    unique = []
    for value in values:
        if 0 < value <= 0xffffffff and value not in unique:
            unique.append(value)
            if len(unique) == limit:
                break
    return unique


def xids_in(text):
    return [int(match, 16) for match in XID_HEX.findall(text)]


def redact_label(value):
    if value in SAFE_LABELS:
        return value
    body = value.encode("utf-8", errors="replace")
    return f"redacted(len={len(body)},sha256={hashlib.sha256(body).hexdigest()[:16]})"


def extract_properties(text):
    properties = {}
    for line in text.splitlines():
        name = line.split("(", 1)[0].split(":", 1)[0].strip()
        if name not in X11_PROPS:
            continue
        if name == "_NET_WM_PID":
            match = re.search(r"=\s*(\d{1,10})\s*$", line)
            if match:
                properties[name] = int(match[1])
        elif name == "WM_TRANSIENT_FOR":
            ids = xids_in(line)
            if ids:
                properties[name] = ids[0]
        elif name in ("_NET_WM_WINDOW_TYPE", "_NET_WM_STATE"):
            atoms = re.findall(r"\b_NET_WM_(?:STATE|WINDOW_TYPE)_[A-Z_]{1,32}\b", line)
            properties[name] = atoms[:8]
        else:
            # xprop escapes strings. Never reproduce arbitrary title/class
            # text from a window simply because it happens to be on Xvfb.
            raw = re.findall(r'"([^"]{0,320})"', line)[:2]
            if raw:
                properties[name] = [redact_label(value) for value in raw]
    return properties


def extract_geometry(text):
    names = {
        "Absolute upper-left X": "x", "Absolute upper-left Y": "y",
        "Width": "width", "Height": "height", "Depth": "depth",
        "Border width": "border", "Map State": "map",
    }
    facts = []
    for line in text.splitlines():
        key, sep, value = line.strip().partition(":")
        value = value.strip()
        if sep and key in names and re.fullmatch(
            r"-?[0-9]{1,6}|IsViewable|IsUnViewable|IsUnmapped", value
        ):
            facts.append(f"{names[key]}={value}")
    return ",".join(facts) or "unavailable"


def diagnose_pixels(xid):
    width, height, pixels = capture(xid, diagnostic=True)
    digest = hashlib.sha256(f"{width}x{height}:".encode("ascii"))
    for row in pixels:
        digest.update(b"".join(pixel.to_bytes(3, "big") for pixel in row))
    print(f"diag pixels xid={xid} size={width}x{height} rgb_sha256={digest.hexdigest()}", flush=True)
    try:
        image = pixels_to_pgm(lambda x, y: pixels[y][x], width, height)
        words = read_ocr(image)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"diag OCR xid={xid} unavailable={type(error).__name__}", flush=True)
        return
    tokens = re.findall(r"[a-z]+", " ".join(w["text"] for w in words).lower())
    print(
        f"diag OCR xid={xid} expected-warning={owns_prompt(words)} "
        f"cancel-word={'cancel' in tokens} leave-word={'leave' in tokens} "
        f"arm-page-words={'arm synthetic unload' in ' '.join(tokens)} "
        f"survivor-page-words={'witness still here' in ' '.join(tokens)}",
        flush=True,
    )


def diagnose(original, browser_pid, last):
    root_text = command(
        "xprop", "-root", "_NET_ACTIVE_WINDOW", "_NET_CLIENT_LIST", "_NET_CLIENT_LIST_STACKING"
    )
    root_ids = {}
    for line in root_text.splitlines():
        key = line.split("(", 1)[0].split(":", 1)[0].strip()
        if key in ("_NET_ACTIVE_WINDOW", "_NET_CLIENT_LIST", "_NET_CLIENT_LIST_STACKING"):
            root_ids[key] = unique_xids(xids_in(line), 16)
    root_xinfo = command("xwininfo", "-root")
    root_xid = [
        xid for line in root_xinfo.splitlines() if "Window id:" in line
        for xid in xids_in(line)
    ]
    live_active = command("xdotool", "getactivewindow").strip()
    live_active = int(live_active) if re.fullmatch(r"[0-9]{1,10}", live_active) else 0
    print(
        f"diag display root={root_xid[:1]} original={original} browserPID={browser_pid} "
        f"lastActive={last} currentActive={live_active} rootGeometry={extract_geometry(root_xinfo)} "
        f"rootClientIDs={root_ids}",
        flush=True,
    )

    owned_visible = command(
        "xdotool", "search", "--all", "--onlyvisible", "--pid", str(browser_pid), "--name", ".+"
    )
    named_visible = command(
        "xdotool", "search", "--onlyvisible", "--name", "^Leave (site|app)[?]$"
    )
    owned = [int(item) for item in owned_visible.split() if re.fullmatch(r"[0-9]{1,10}", item)]
    named = [int(item) for item in named_visible.split() if re.fullmatch(r"[0-9]{1,10}", item)]
    print(f"diag visible owned={unique_xids(owned, 12)} named={unique_xids(named, 12)}", flush=True)
    candidates = unique_xids(
        [original, last, live_active, *root_ids.get("_NET_ACTIVE_WINDOW", []),
         *named, *owned, *root_ids.get("_NET_CLIENT_LIST_STACKING", []),
         *root_ids.get("_NET_CLIENT_LIST", [])],
        8,
    )
    snapshots = []
    for xid in candidates:
        props = extract_properties(command("xprop", "-id", str(xid), *X11_PROPS))
        geom = extract_geometry(command("xwininfo", "-id", str(xid)))
        owner_match = props.get("_NET_WM_PID") == browser_pid
        transient_match = props.get("WM_TRANSIENT_FOR") == original
        title_match = any(
            "Leave site?" in props.get(key, []) for key in ("_NET_WM_NAME", "WM_NAME")
        )
        print(
            f"diag candidate={xid} sameOriginal={xid == original} pidMatch={owner_match} "
            f"transientMatch={transient_match} titleMatch={title_match} {geom} props={props}",
            flush=True,
        )
        # Only capture a currently viewable window owned by the exact PID
        # started in this synthetic-only Xvfb; never capture the root screen.
        if owner_match and "map=IsViewable" in geom:
            snapshots.append(xid)
    snapshots = unique_xids(
        [xid for xid in (last, original, *snapshots) if xid in snapshots], 2
    )
    for xid in snapshots:
        try:
            diagnose_pixels(xid)
        except (OSError, ValueError) as error:
            print(f"diag pixels xid={xid} unavailable={type(error).__name__}", flush=True)


# This ownership fallback is valid only for the isolated one-document
# smoke world. It is not a general-purpose way to recognize a modal.
ARMED_TITLES = {
    "Symul | Beforeunload Trusted Arm",
    "Symul | Beforeunload Survived One Attempt",
}


def exact_client_ids():
    raw = command("xprop", "-root", "_NET_CLIENT_LIST").strip()
    pattern = r"_NET_CLIENT_LIST\(WINDOW\):\s*window id #\s*"
    if not re.fullmatch(pattern + r"0x[0-9a-fA-F]{1,8}(?:,\s*0x[0-9a-fA-F]{1,8})*", raw):
        raise ValueError("the complete X11 client list could not be read")
    ids = xids_in(raw)
    if not 1 <= len(ids) <= 16 or 0 in ids or len(set(ids)) != len(ids):
        raise ValueError("the complete X11 client list is ambiguous")
    return set(ids)


def exact_active():
    live = command("xdotool", "getactivewindow").strip()
    if not re.fullmatch(r"[1-9][0-9]{0,9}", live) or int(live) > 0xffffffff:
        raise ValueError("no exact foreground XID")
    return int(live)


def client_owner_and_visibility(xid):
    props = command("xprop", "-id", str(xid), "_NET_WM_PID")
    owner = extract_properties(props).get("_NET_WM_PID")
    geometry = command("xwininfo", "-id", str(xid))
    states = re.findall(
        r"^\s*Map State:\s*(IsViewable|IsUnViewable|IsUnmapped)\s*$",
        geometry, re.MULTILINE,
    )
    if not isinstance(owner, int) or owner <= 0 or len(states) != 1:
        raise ValueError("an X11 client has indeterminate ownership or visibility")
    return owner, states[0] == "IsViewable"


def ownership_snapshot(original, browser_pid, document_title, dialog=None, prior=None):
    if original <= 0 or browser_pid <= 0 or document_title not in ARMED_TITLES:
        raise ValueError("invalid controlled ownership fixture")
    if original > 0xffffffff or (dialog is not None and not 0 < dialog <= 0xffffffff):
        raise ValueError("invalid fixture XID")
    expected_active = original if dialog is None else dialog
    if exact_active() != expected_active:
        raise ValueError("the intended X11 client is not active")
    all_clients = exact_client_ids()
    wanted = {original}
    if dialog is not None:
        if dialog == original or prior is None or original not in prior or dialog in prior:
            raise ValueError("the dialog is not a fresh separate client")
        if all_clients != prior | {dialog}:
            raise ValueError("another client appeared or disappeared during beforeunload")
        wanted.add(dialog)

    records = {xid: client_owner_and_visibility(xid) for xid in all_clients}
    visible = {xid for xid, (_, shown) in records.items() if shown}
    owned = {xid for xid, (pid, _) in records.items() if pid == browser_pid}
    if visible != wanted or owned != wanted:
        raise ValueError("the isolated X11 client world did not match")
    if command("xdotool", "getwindowname", str(original)).rstrip("\n") != document_title:
        raise ValueError("the exact armed main document is no longer present")

    mode = None
    if dialog is not None:
        if command("xdotool", "getwindowname", str(dialog)).rstrip("\n") != "Leave site?":
            raise ValueError("not the exact default beforeunload dialog title")
        hint = command("xprop", "-id", str(dialog), "WM_TRANSIENT_FOR").strip()
        match = re.fullmatch(
            r"WM_TRANSIENT_FOR\(WINDOW\):\s*window id #\s*(0x[0-9a-fA-F]{1,8})", hint,
        )
        if match and int(match[1], 16) == original:
            mode = "wm-transient"
        elif re.fullmatch(r"WM_TRANSIENT_FOR:\s*not found\.", hint):
            mode = "isolated-causal-no-transient"
        else:
            raise ValueError("a foreign or unrecognized native transient property")

    # Re-read the complete client list and active client after the title,
    # owner and transient queries, never substitute an earlier UI sample.
    if all_clients != exact_client_ids() or exact_active() != expected_active:
        raise ValueError("the X11 client world changed during ownership verification")
    return all_clients, mode


def ownership_cli(arguments):
    before = len(arguments) == 4 and arguments[0] == "--before-close"
    modal = len(arguments) == 6 and arguments[0] == "--own-modal"
    if not before and not modal:
        raise SystemExit("invalid isolated ownership arguments")
    if not os.environ.get("DISPLAY") or not all(
        re.fullmatch(r"[1-9][0-9]{0,9}", value) for value in arguments[1:3]
    ):
        raise SystemExit("isolated ownership needs a private Xvfb and numeric fixture identities")
    original, browser_pid = map(int, arguments[1:3])
    try:
        if before:
            clients, _ = ownership_snapshot(original, browser_pid, arguments[3])
            print(",".join(str(xid) for xid in sorted(clients)))
        else:
            raw_prior, raw_dialog = arguments[4:6]
            if not re.fullmatch(r"[1-9][0-9]{0,9}(?:,[1-9][0-9]{0,9}){0,15}", raw_prior):
                raise ValueError("invalid pre-close client snapshot")
            if not re.fullmatch(r"[1-9][0-9]{0,9}", raw_dialog):
                raise ValueError("invalid candidate dialog identity")
            listed = list(map(int, raw_prior.split(",")))
            if len(listed) != len(set(listed)) or max(listed) > 0xffffffff:
                raise ValueError("ambiguous pre-close client snapshot")
            _, mode = ownership_snapshot(
                original, browser_pid, arguments[3], int(raw_dialog), set(listed)
            )
            print(mode)
    except ValueError as error:
        raise SystemExit(f"Beforeunload ownership not verified: {error}") from None



def verify_pointer(dialog, want_x, want_y):
    # Follow the real topmost child under the pointer from the X root down
    # through any WM decoration frame. An active sibling cannot satisfy this.
    x11 = ct.CDLL("libX11.so.6")
    ptr, xid, number = ct.c_void_p, ct.c_ulong, ct.c_int
    x11.XOpenDisplay.argtypes, x11.XOpenDisplay.restype = [ct.c_char_p], ptr
    x11.XCloseDisplay.argtypes, x11.XCloseDisplay.restype = [ptr], number
    x11.XDefaultRootWindow.argtypes, x11.XDefaultRootWindow.restype = [ptr], xid
    x11.XQueryPointer.argtypes = [
        ptr, xid, ct.POINTER(xid), ct.POINTER(xid),
        *([ct.POINTER(number)] * 4), ct.POINTER(ct.c_uint),
    ]
    x11.XQueryPointer.restype = number
    display = x11.XOpenDisplay(None)
    if not display:
        raise ValueError("the isolated X11 pointer is unavailable")
    try:
        root = x11.XDefaultRootWindow(display)
        current = root
        first_point = None
        seen = set()
        for _ in range(8):
            if not current or current in seen:
                break
            seen.add(current)
            queried_root, child = xid(), xid()
            rx, ry, local_x, local_y = number(), number(), number(), number()
            mask = ct.c_uint()
            if not x11.XQueryPointer(
                display, current, ct.byref(queried_root), ct.byref(child),
                ct.byref(rx), ct.byref(ry), ct.byref(local_x), ct.byref(local_y),
                ct.byref(mask),
            ) or queried_root.value != root:
                break
            point = (rx.value, ry.value)
            if first_point is not None and first_point != point:
                break
            first_point = point
            if current == dialog:
                if (local_x.value, local_y.value) == (want_x, want_y):
                    return
                break
            current = child.value
        raise ValueError("the measured label point does not hit the exact modal XID")
    finally:
        x11.XCloseDisplay(display)


def main():
    if len(sys.argv) == 5 and sys.argv[1] == "--verify-pointer":
        if (
            not os.environ.get("DISPLAY")
            or not re.fullmatch(r"[1-9][0-9]{0,9}", sys.argv[2])
            or not all(re.fullmatch(r"[0-9]{1,4}", value) for value in sys.argv[3:])
        ):
            raise SystemExit("invalid controlled modal pointer arguments")
        dialog, x, y = map(int, sys.argv[2:])
        if dialog > 0xffffffff:
            raise SystemExit("invalid controlled modal XID")
        try:
            verify_pointer(dialog, x, y)
        except (OSError, ValueError) as error:
            raise SystemExit(f"Beforeunload pointer not verified: {error}") from None
        return
    if len(sys.argv) >= 2 and sys.argv[1] in ("--before-close", "--own-modal"):
        ownership_cli(sys.argv[1:])
        return
    if len(sys.argv) == 5 and sys.argv[1] == "--diagnose":
        if not os.environ.get("DISPLAY") or not all(
            re.fullmatch(r"[0-9]{1,10}", value) for value in sys.argv[2:]
        ):
            raise SystemExit("diagnostics require a private Xvfb and numeric fixture identities")
        original, browser_pid, last = map(int, sys.argv[2:])
        if original <= 0 or browser_pid <= 0:
            raise SystemExit("diagnostics require a known owned process and window")
        diagnose(original, browser_pid, last)
        return
    if (
        len(sys.argv) != 3
        or not re.fullmatch(r"[1-9][0-9]{0,9}", sys.argv[1])
        or sys.argv[2] not in ("cancel", "leave")
        or not os.environ.get("DISPLAY")
    ):
        raise SystemExit("usage: linux-beforeunload-witness.py OWNED_MODAL_XID cancel|leave")
    trace = {}
    try:
        width, height, pixels = capture(int(sys.argv[1]))
        image = pixels_to_pgm(lambda x, y: pixels[y][x], width, height)
        words = read_ocr(image)
        trace["whole"] = button_ink(words)
        if not owns_prompt(words):
            raise ValueError("the expected beforeunload prompt text was not painted")
        desired = sys.argv[2]
        try:
            x, y = choose(words, width, height, desired)
        except UnreadableButtons:
            try:
                pair = witnessed_action_pair(pixels, width, height, words, trace)
            except UnreadableButtons:
                pair = mixed_label_pair(pixels, width, height, words, trace)
            x, y = pair[0 if desired == "cancel" else 1]
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        show_known_bounds(trace)
        raise SystemExit(f"Default beforeunload paint was not verified: {error}") from None
    print(x, y)


if __name__ == "__main__":
    main()
