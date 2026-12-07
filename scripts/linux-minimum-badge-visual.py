#!/usr/bin/env python3
"""Nonmerge visual probe: two exact 20x20 native tab-count badge crops."""

import hashlib
import inspect
import os
from pathlib import Path
import shlex
import struct
import subprocess
import sys
import tempfile
import zlib

FIXTURE = "linux-concept-native-chrome-fixture.sh"
HELPER = "linux-offline-x11-ready.py"
BLOBS = {
    FIXTURE: "c715f987a7539a809f5f2e1f03b30a7118b2bd78",
    HELPER: "8c015722c4a8f43ece84512565bf9eeb2183bb6a",
}
NAMES = ("badge-after-six-select.png", "badge-after-six-close.png")


def require(ok):
    if not ok:
        raise ValueError("visual probe guard failed")


def checked_source(path):
    raw = path.read_bytes()
    header = f"blob {len(raw)}\0".encode("ascii")
    require(hashlib.sha1(header + raw).hexdigest() == BLOBS[path.name])
    return raw.decode("utf-8")


def badge_png(read_pixels, badge_bounds):
    # Same exact client-local titlebar probe as stock. Use the very same
    # sample for badge identification and final encoding, with no second read.
    sample = read_pixels(225, 5, 39, 26)
    left, right, upper, lower = badge_bounds(sample)
    if not (1 <= left < right <= 38 and 1 <= upper < lower <= 25
            and (right-left, lower-upper) == (18, 18)):
        raise ValueError("badge exceeds the bounded titlebar probe")
    rows = [row[left-1:right+1] for row in sample[upper-1:lower+1]]
    neutral = (0xDEE1E6, 0xDADCE0)
    raw = bytearray()
    for y, row in enumerate(rows):
        raw.append(0)
        for x, value in enumerate(row):
            r, g, b = value >> 16, (value >> 8) & 255, value & 255
            on_margin = y in (0, 19) or x in (0, 19)
            # Only native titlebar/card neutrals or the expected light-mode
            # badge palette; no neighboring label ink or web content.
            if (on_margin and value not in neutral
                    or not on_margin and value not in neutral
                    and not (26 <= r <= g <= b and g >= 115 and b >= 232)):
                raise ValueError("badge crop contains unexpected chroma")
            raw.extend((r, g, b))

    def chunk(label, data):
        return (struct.pack(">I", len(data)) + label + data
                + struct.pack(">I", zlib.crc32(label + data)))

    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">2I5B", 20, 20, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


def with_capture(source, staged):
    def insert_before(old, extra):
        nonlocal source
        require(source.count(old) == 1)
        source = source.replace(old, extra + old, 1)

    insert_before("\ndef badge_digit(rows, expected):\n",
                  "\nimport struct\nimport zlib\n\n" + inspect.getsource(badge_png))
    paths = tuple(str(staged / name) for name in NAMES)
    insert_before('        if mode in ("wide", "wide-focused"):\n',
                  '        if mode == "minimum-visual-badge":\n'
                  '            if len(sys.argv) != 5 or sys.argv[4] not in ("6", "5"):\n'
                  '                raise SystemExit("bad fixture visual stage")\n'
                  '            try:\n'
                  '                data = badge_png(pixels, badge_bounds)\n'
                  f'                with open({paths!r}[0 if sys.argv[4] == "6" else 1], "xb") as output:\n'
                  '                    output.write(data)\n'
                  '            except (OSError, ValueError):\n'
                  '                raise SystemExit("bounded badge visual capture rejected") from None\n')

    def hook(count, title):
        caption = shlex.quote(title)
        return (f"  phase='private badge visual crop at stage {count}'\n"
                f'  owns_wm && minimum_geometry && minimum_title {caption} && requests_exact &&\n'
                f'    probe "$primary" 720 minimum-visual-badge {count} >/dev/null &&\n'
                f'    owns_wm && minimum_title {caption} && requests_exact ||\n'
                '    diagnostic_failure "The visual crop failed its bound or ownership guard."\n\n')

    # Six: after expected selection by both real pointer and keyboard.
    insert_before("  phase='physical keyboard traversal to sixth close without activating'\n",
                  hook(6, "Fox Page"))
    # Five: after normal keyboard close and all five captions independently read.
    insert_before('  minimum_geometry && requests_exact && front "$primary" && key "$primary" alt+F4 &&\n',
                  hook(5, "Echo Page"))
    return source


def produce(binary, lib, output):
    scripts = Path(__file__).resolve().parent
    output = Path(output)
    require(os.geteuid() != 0 and output.name == "minimum-badge-visual")
    parent = output.parent
    require(parent == parent.resolve(strict=True) and parent.is_dir()
            and parent.stat().st_uid == os.geteuid() and parent.stat().st_mode & 0o077 == 0
            and not output.exists() and not output.is_symlink())
    fixture = checked_source(scripts / FIXTURE)
    helper = checked_source(scripts / HELPER)
    with tempfile.TemporaryDirectory(prefix="private-badge-crop-", dir=parent) as scratch:
        root = Path(scratch)
        stage = root / "images"
        stage.mkdir(mode=0o700)
        (root / FIXTURE).write_text(with_capture(fixture, stage), encoding="utf-8")
        (root / HELPER).write_text(helper, encoding="utf-8")
        # Inherit the same authenticated private Xvfb as the existing fixture.
        # That fixture still must finish normal close, clean exit and exact
        # ledger validation before the two crops can move out of staging.
        subprocess.run(["/bin/bash", str(root / FIXTURE), binary, lib, "--minimum-six-behavior"],
                       timeout=220, check=True)
        require({file.name for file in stage.iterdir()} == set(NAMES))
        for file in stage.iterdir():
            require(file.is_file() and not file.is_symlink() and 45 < file.stat().st_size <= 1400)
            require(file.read_bytes()[:29] == b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"
                    + struct.pack(">2I5B", 20, 20, 8, 2, 0, 0, 0))
        stage.rename(output)
    print("Two 20x20 native badge crops staged after exact fixture close and ledger checks.")


if __name__ == "__main__":
    os.umask(0o077)
    try:
        require(len(sys.argv) == 4)
        produce(*sys.argv[1:])
    except (OSError, ValueError, subprocess.SubprocessError):
        raise SystemExit("Native badge visual diagnostic failed; no crop published.") from None
