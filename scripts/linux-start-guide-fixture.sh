#!/usr/bin/env bash
# Sourced by linux-smoke.sh. Use the owned loopback server and disposable Xvfb only.
start_guide_paint() {
  python3 - "$window" "$1" <<'PY'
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
display = x.XOpenDisplay(None)
if not display or phase not in {"closed", "open"}:
    raise SystemExit("Missing owned Xvfb display or invalid Quick start phase.")
crop_top, scale = 74, 2  # Read only below the native header in this 320px fixture.
try:
    root, left, top = xid_type(), ct.c_int(), ct.c_int()
    width, height, border, depth = [num() for _ in range(4)]
    if not x.XGetGeometry(display, xid, ct.byref(root), ct.byref(left), ct.byref(top),
                          *(ct.byref(v) for v in (width, height, border, depth))):
        raise SystemExit("Cannot inspect the owned Quick start window.")
    if width.value != 320 or not 570 <= height.value <= 620 or depth.value != 24:
        raise SystemExit("The owned Quick start window is not at 320px test geometry.")
    tall = height.value - crop_top
    image = x.XGetImage(display, xid, 0, crop_top, 320, tall, xid_type(-1), 2)
    if not image:
        raise SystemExit("The Quick start viewport did not paint.")
    try:
        raster = bytearray()
        for row in range(tall):
            line = bytearray()
            for col in range(320):
                pixel = x.XGetPixel(image, col, row)
                gray = (77 * ((pixel >> 16) & 255) + 150 * ((pixel >> 8) & 255)
                        + 29 * (pixel & 255)) >> 8
                line.extend(bytes((gray,)) * scale)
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
        if 20 <= xx < 300 and crop_top < yy < height.value:
            yield xx, yy


width_scaled, height_scaled = 320 * scale, tall * scale
lines = recognize(raster, width_scaled, height_scaled, 11)
visible = [" ".join(word for word, _ in words) for words in lines]
summary = list(summary_centers(lines))
narrow_status = "not needed"
if not summary:
    # Sparse OCR can skip the summary. The centered page shifts when opening,
    # so anchor a same-raster single-line read to the labels in this state.
    after_summary = "find an open tab" if phase == "open" else "browser shortcuts"
    hints = list(with_phrase(lines, "address bar above"))
    followers = list(with_phrase(lines, after_summary))
    narrow_status = f"address anchors: {len(hints)}; {after_summary!r} anchors: {len(followers)}"
    if len(hints) == len(followers) == 1:
        upper = box(hints[0])[3] + 3 * scale
        lower = box(followers[0])[1] - 3 * scale
        narrow_status = f"anchor strip y={upper // scale}:{lower // scale}"
        left, right = 25 * scale, 248 * scale
        if 0 <= upper < lower <= height_scaled and 12 * scale <= lower - upper <= 82 * scale:
            cropped = b"".join(
                raster[row * width_scaled + left:row * width_scaled + right]
                for row in range(upper, lower)
            )
            narrow = recognize(cropped, right - left, lower - upper, 7)
            narrow_status += ": " + repr([" ".join(w for w, _ in row) for row in narrow])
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
  local phase="$1" stage="$2" sample='' previous='' attempt
  for attempt in {1..16}; do
    if [[ "$(xdotool getactivewindow)" == "$window" &&
          "$(xdotool getwindowpid "$window")" == "$browser_pid" &&
          "$(xdotool getwindowname "$window")" == 'Symul | Start' ]] &&
       sample="$(start_guide_paint "$phase" 2>"$scratch/start-guide-paint.log")"; then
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
  printf 'Could not confirm Quick start %s at stage %s in the owned compact window.\n' "$phase" "$stage" >&2
  return 1
}

linux_start_guide_smoke() {
  local baseline coords x y
  [[ -z "$browser_pid" ]] || { echo "The previous browser fixture is still registered." >&2; return 1; }
  baseline="$(wc -c < "$scratch/fixture.log")"
  # Existing helper launches a fresh no-start-url process and confirms its 320px window.
  folder_launch "$1" "$2"
  coords="$(wait_start_guide closed first-start)"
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
  wait_start_guide closed second-start >/dev/null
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
  echo 'Optional Quick start at 320px: physical click and focused Space toggled it, a new tab started closed, and Ctrl+Shift+A switched to the open guide with no fixture request.'
}
