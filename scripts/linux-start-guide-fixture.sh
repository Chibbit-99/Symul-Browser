#!/usr/bin/env bash
# Sourced by linux-smoke.sh. Use the owned loopback server and disposable Xvfb only.
start_guide_paint() {
  python3 - "$window" "$1" "$2" <<'PY'
import csv
import ctypes as ct
from io import StringIO
import os
import re
import subprocess
import sys

x = ct.CDLL("libX11.so.6")
ptr, xid_type, num = ct.c_void_p, ct.c_ulong, ct.c_uint
x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [ct.c_char_p], ptr
x.XCloseDisplay.argtypes = [ptr]
x.XGetGeometry.argtypes = [ptr, xid_type, ct.POINTER(xid_type),
    ct.POINTER(ct.c_int), ct.POINTER(ct.c_int), *([ct.POINTER(num)] * 4)]
x.XGetImage.argtypes = [ptr, xid_type, ct.c_int, ct.c_int, num, num, xid_type, ct.c_int]
x.XGetImage.restype = ptr
x.XGetPixel.argtypes, x.XGetPixel.restype = [ptr, ct.c_int, ct.c_int], xid_type
x.XDestroyImage.argtypes = [ptr]

xid = int(sys.argv[1])
phase = sys.argv[2]
expected_width = int(sys.argv[3])
display = x.XOpenDisplay(None)
if not display or phase not in {"blank", "closed", "open"} or expected_width not in {320, 900}:
    raise SystemExit("Missing owned Xvfb display or invalid Start phase.")
scale = 2 if expected_width == 320 else 1
try:
    root, left, top = xid_type(), ct.c_int(), ct.c_int()
    width, height, border, depth = [num() for _ in range(4)]
    if not x.XGetGeometry(display, xid, ct.byref(root), ct.byref(left), ct.byref(top),
                          *(ct.byref(v) for v in (width, height, border, depth))):
        raise SystemExit("Cannot inspect the owned Quick start window.")
    if width.value != expected_width or not 570 <= height.value <= 620 or depth.value != 24:
        raise SystemExit("The owned Start viewport is not at the requested test geometry.")
    image = x.XGetImage(display, xid, 0, 0, expected_width, height.value, xid_type(-1), 2)
    if not image:
        raise SystemExit("The Quick start viewport did not paint.")
    try:
        def pixel_at(xx, yy):
            return x.XGetPixel(image, xx, yy) & 0xffffff

        stripes = (6, 9, 12, expected_width - 44, expected_width - 40, expected_width - 36)
        palette = {pixel_at(xx, yy) for xx in (7, expected_width - 24)
                   for yy in (height.value // 3, height.value // 2, 3 * height.value // 4)}
        if len(palette) != 1 or not palette <= {0xffffff, 0x202124}:
            raise SystemExit("Start canvas did not match the reference light or dark palette.")
        canvas = palette.pop()
        dark = canvas == 0x202124
        crop_top = 74  # Historical scrolled-guide OCR crop.
        if phase == "blank":
            # Start from known-deep page canvas and trace the stable left and
            # right quiet stripes back toward the chrome. Neither the heading
            # location nor the expected native toolbar height defines this edge.
            crop_top = 180
            while crop_top > 45 and all(pixel_at(xx, crop_top - 1) == canvas for xx in stripes):
                crop_top -= 1
            if not 46 <= crop_top <= 150 or any(
                pixel_at(xx, yy) != canvas for xx in stripes
                for yy in range(crop_top, min(crop_top + 70, height.value))
            ):
                raise SystemExit("The native chrome-to-page canvas edge was not independently visible.")
        tall = height.value - crop_top
        raster = bytearray()
        blank_ink = []
        for row in range(tall):
            line = bytearray()
            for col in range(expected_width):
                pixel = pixel_at(col, row + crop_top)
                gray = (77 * ((pixel >> 16) & 255) + 150 * ((pixel >> 8) & 255)
                        + 29 * (pixel & 255)) >> 8
                line.extend(bytes((255 - gray if dark else gray,)) * scale)
                if (phase == "blank" and 12 <= col < expected_width - 22
                        and 0 <= row < tall - 12 and pixel != canvas):
                    blank_ink.append((col, row))
            raster.extend(line * scale)
    finally:
        x.XDestroyImage(image)
finally:
    x.XCloseDisplay(display)

def recognize(pixels, width, height, mode):
    header = f"P5\n{width} {height}\n255\n".encode("ascii")
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", str(mode), "tsv"],
        input=header + pixels, capture_output=True, check=True, timeout=3,
        env=dict(os.environ, OMP_THREAD_LIMIT="1"),
    )
    lines = {}
    for row in csv.DictReader(StringIO(result.stdout.decode("utf-8")), delimiter="\t"):
        words = re.findall(r"[a-z0-9]+", row["text"].lower())
        if words:
            key = tuple(row[field] for field in ("block_num", "par_num", "line_num"))
            lines.setdefault(key, []).extend((word, row) for word in words)
    return lines.values()


def with_phrase(lines, phrase):
    words = phrase.split()
    for rows in lines:
        for idx in range(len(rows) - len(words) + 1):
            subset = rows[idx:idx + len(words)]
            if [word for word, _ in subset] == words:
                yield [row for _, row in subset]


def box(rows):
    left = min(int(row["left"]) for row in rows)
    top = min(int(row["top"]) for row in rows)
    right = max(int(row["left"]) + int(row["width"]) for row in rows)
    bottom = max(int(row["top"]) + int(row["height"]) for row in rows)
    return left, top, right, bottom


def summary_centers(lines, x_offset=0, y_offset=0):
    for match in with_phrase(lines, "quick start"):
        left, top, right, bottom = box(match)
        xx = (left + right + 2 * x_offset) // (2 * scale)
        yy = crop_top + (top + bottom + 2 * y_offset) // (2 * scale)
        if 20 <= xx < expected_width - 20 and crop_top < yy < height.value:
            yield xx, yy


width_scaled, height_scaled = expected_width * scale, tall * scale
lines = list(recognize(raster, width_scaled, height_scaled, 11))
visible = [" ".join(word for word, _ in words) for words in lines]

if phase == "blank":
    title = list(with_phrase(lines, "new tab"))
    hint = list(with_phrase(lines, "type a web address in the bar above"))
    if len(title) != 1 or len(hint) != 1:
        raise SystemExit("The exact offline heading and address hint did not paint together.")
    h_left, h_top, h_right, h_bottom = box(title[0])
    p_left, p_top, p_right, p_bottom = box(hint[0])
    # The measured standalone mock's CSS box starts at the page edge;
    # visible glyphs begin within its first few rows, not at viewport center.
    if (h_top > 11 * scale or p_bottom > 54 * scale
            or not 14 * scale <= h_bottom - h_top <= 24 * scale
            or not 10 * scale <= p_bottom - p_top <= 20 * scale
            or h_bottom >= p_top or p_top - h_bottom > 18 * scale
            or any(abs((l + r) / (2 * scale) - expected_width / 2) > 11
                   for l, r in ((h_left, h_right), (p_left, p_right)))):
        raise SystemExit("The Start words did not occupy the compact top-centered reference band.")
    # This native screenshot witness checks all interior ink, not OCR absence
    # alone. The pixel-measured chrome edge and scrollbar gutter are excluded.
    if not blank_ink or any(
        not (min(h_left, p_left) / scale - 10 <= xx <= max(h_right, p_right) / scale + 10
             and h_top / scale - 8 <= yy <= p_bottom / scale + 8)
        for xx, yy in blank_ink
    ):
        raise SystemExit("Unexplained paint appeared outside the first-viewport heading and hint.")
    print(expected_width, canvas, crop_top)
    raise SystemExit(0)

summary = list(summary_centers(lines))
narrow_status = "not needed"
if not summary:
    # If sparse OCR skips the disclosure, use the adjacent real heading
    # in the scrolled viewport to bound a second same-raster text reading.
    below = "find an open tab" if phase == "open" else "browser shortcuts"
    followers = list(with_phrase(lines, below))
    narrow_status = f"{below!r} anchors: {len(followers)}"
    if len(followers) == 1:
        lower = box(followers[0])[1] - 3 * scale
        upper = max(0, lower - 82 * scale)
        left, right = 22 * scale, 248 * scale
        if 0 <= upper < lower <= height_scaled and 12 * scale <= lower - upper:
            cropped = b"".join(
                raster[row * width_scaled + left:row * width_scaled + right]
                for row in range(upper, lower)
            )
            narrow = recognize(cropped, right - left, lower - upper, 11)
            summary = list(summary_centers(narrow, left, upper))
tasks = tuple(any(f" {target} " in f" {line} " for line in visible)
              for target in ("find an open tab", "find a phrase"))
required = (True, True) if phase == "open" else (False, False)
if len(summary) != 1 or "browser shortcuts" not in visible or tasks != required:
    raise SystemExit(f"Quick start {phase} witness did not match: {visible!r}; narrow: {narrow_status}")
print(*summary[0])
PY
}

wait_start_guide() {
  local phase="$1" stage="$2" width="${3:-320}" sample='' previous='' attempt
  for attempt in {1..16}; do
    if [[ "$(xdotool getactivewindow)" == "$window" &&
          "$(xdotool getwindowpid "$window")" == "$browser_pid" &&
          "$(xdotool getwindowname "$window")" == 'Symul | Start' ]] &&
       sample="$(start_guide_paint "$phase" "$width" 2>"$scratch/start-guide-paint.log")"; then
      if [[ "$sample" == "$previous" ]]; then
        printf '%s\n' "$sample"
        return 0
      fi
      previous="$sample"
    else
      previous=''
    fi
    sleep 0.12
  done
  cat "$scratch/start-guide-paint.log" >&2 || true
  printf 'Could not confirm Start %s at %s in the owned %spx window.\n' "$phase" "$stage" "$width" >&2
  return 1
}

reveal_start_guide() {
  local stage="$1"
  # Click inert page interior, not a product control. Native Page Down, not a
  # browser API or CSS test flag, reveals the same document's help region.
  [[ "$(xdotool getactivewindow)" == "$window" &&
     "$(xdotool getwindowpid "$window")" == "$browser_pid" &&
     "$(xdotool getwindowname "$window")" == 'Symul | Start' ]] || return 1
  xdotool mousemove --window "$window" 18 190 click 1
  xdotool key --clearmodifiers Page_Down
  wait_start_guide closed "$stage"
}

linux_start_guide_smoke() {
  local baseline coords x y
  [[ -z "$browser_pid" ]] || { echo "The previous browser fixture is still registered." >&2; return 1; }
  baseline="$(wc -c < "$scratch/fixture.log")"
  # Existing helper launches a fresh no-start-url process and confirms its 320px window.
  folder_launch "$1" "$2"
  wait_start_guide blank first-start-320 320 >/dev/null
  timeout 5 xdotool windowsize --sync "$window" 900 600
  wait_start_guide blank same-start-900 900 >/dev/null
  timeout 5 xdotool windowsize --sync "$window" 320 600
  wait_start_guide blank same-start-320 320 >/dev/null
  coords="$(reveal_start_guide first-start-guide)"
  read -r x y <<< "$coords"
  xdotool mousemove --window "$window" "$x" "$y" click 1
  coords="$(wait_start_guide open pointer-open)"
  read -r x y <<< "$coords"
  xdotool mousemove --window "$window" "$x" "$y" click 1
  wait_start_guide closed pointer-close >/dev/null
  # The summary now owns actual page focus from the two physical clicks.
  xdotool key --clearmodifiers space
  wait_start_guide open space-open >/dev/null
  xdotool key --clearmodifiers space
  wait_start_guide closed space-close >/dev/null
  xdotool key --clearmodifiers space
  wait_start_guide open space-reopen >/dev/null
  xdotool key --clearmodifiers ctrl+t
  wait_start_guide blank second-start-clean >/dev/null
  reveal_start_guide second-start-guide >/dev/null
  # The fresh Start is closed; selecting the other live Start proves the
  # advertised switcher action using their distinct disclosure states.
  xdotool key --clearmodifiers --delay 100 ctrl+shift+a Down Return
  wait_start_guide open switcher-original >/dev/null
  xdotool key --clearmodifiers ctrl+Tab
  wait_start_guide closed cycle-second >/dev/null
  xdotool key --clearmodifiers ctrl+w
  wait_start_guide open close-second >/dev/null
  timeout 5 xdotool windowactivate --sync "$window" key alt+F4
  wait_browser_exit 'optional offline Quick start fixture'
  [[ "$(wc -c < "$scratch/fixture.log")" == "$baseline" ]] || {
    echo 'Optional Start guide changed the local HTTP fixture log.' >&2
    return 1
  }
  echo 'Offline Start at 320px and 900px: top-centered heading/hint only. Quick start below the viewport: physical click and focused Space toggled it, a new tab started closed, and Ctrl+Shift+A switched to the open guide with no fixture request.'
}
