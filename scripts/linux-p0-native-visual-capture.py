#!/usr/bin/env python3
"""Capture an owned dark Symul client, wide and compact, using two synthetic tabs."""

from contextlib import redirect_stdout
import ctypes as c
import hashlib
import io
import json
import os
from pathlib import Path
import re
import secrets
import stat
import struct
import subprocess
import sys
import tempfile
import zlib

HERE = Path(__file__).resolve().parent
PINS = {
    "linux-concept-rail-fixture.py": "685a46376e32c4ffeffdbba6fef1106a0f0ba55e",
    "linux-rail-hover-fixture.py": "ef6f1be8fd98f66cce95a34e68de0d09df7ad43b",
    "linux-concept-menu-glyph-fixture.py": "b4768d41624ad1e296cf596bed2d6f4610539b2c",
    "linux-omnibox-surface-fixture.py": "eb30062f8cec8be59eb9b899144957aa816ccaca",
    "linux-offline-x11-ready.py": "8c015722c4a8f43ece84512565bf9eeb2183bb6a",
}
WIDTH, HEIGHT = 1920, 1152
NEUTRAL = 0x181818
WIDE_NAME = "symul-current-wide-1920x1152.png"
COMPACT_NAME = "symul-current-compact-320x620.png"
SEARCH_NAME = "symul-current-compact-search-320x620.png"
NAMES = (WIDE_NAME, COMPACT_NAME, SEARCH_NAME)
COMPACT_WIDTH, COMPACT_HEIGHT = 320, 620
HOOK = '        PHASE = f"{theme}: actual tab selection and physical owned Close"'
BODY = "<style>html{background:#17ac79}</style>"
LAUNCH = '    proc = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,'
CLOSED = '            raise RuntimeError("owned browser did not close normally")\n        traffic()'
TEXT = 0xE8EAED
ACCENT = 0x8AB4F8
MAX_ARTIFACT = 2 * 1024 * 1024
# Same concept layout invariants as navigation.rs and toolbar_actions.rs.
FIELD_LEFT = 8 + 4 * (32 + 4) + 12
CAPSULE_RIGHT = WIDTH - 8 - 140 - 4 - 6
STAR_LEFT = CAPSULE_RIGHT - 28
NATIVE_WHITE = 0xFFFFFF
TOOLBAR = 0x35363A
COMPACT_CANVAS = 0x181620
COMPACT_SELECTED = 0x392E50
COMPACT_FOCUS = 0x8AB4F8
NATIVE_SEARCH_FOCUS = 0x0B57D0
WIDE_MATTE_CORNERS = (
    (164, 42), (165, 42), (164, 44), (164, 75), (165, 75), (165, 43), (166, 42),
)


def require(condition, label=None):
    if not condition:
        if label is not None:
            raise VisualGuard(label)
        raise RuntimeError("capture guard failed")


class VisualGuard(RuntimeError):
    """Finite diagnostics for already owned synthetic surface checks."""


def checked_visual(stage, check):
    try:
        return check()
    except VisualGuard as error:
        raise VisualGuard(f"{stage}: {error}") from None
    except (AssertionError, AttributeError, KeyError, RuntimeError, OSError, ValueError,
            subprocess.SubprocessError) as error:
        raise VisualGuard(f"{stage} ({type(error).__name__})") from None


class DisposableBookmarks:
    def __init__(self, home, port):
        require(type(port) is int and 1 <= port <= 65535 and home.is_dir())
        self.home = home.resolve(strict=True)
        self.directory = self.home / "bookmark-source-capture"
        self.directory.mkdir(mode=0o700)
        self.file = self.directory / "bookmarks.json"
        # Same v1 nesting/order/schema as the ordinary stock Bookmark fixture.
        nonce = secrets.token_hex(12)
        data = {
            "version": 1,
            "records": [
                {"kind": "folder", "id": 1, "parent": None, "order": 0, "title": "Proof Folder"},
                {"kind": "link", "id": 2, "parent": 1, "order": 0, "title": "Proof Alpha",
                 "url": f"http://127.0.0.1:{port}/trap/{nonce}/alpha"},
                {"kind": "link", "id": 3, "parent": None, "order": 1, "title": "Proof Beta",
                 "url": f"http://127.0.0.1:{port}/trap/{nonce}/beta"},
            ],
        }
        self.body = json.dumps(data, ensure_ascii=True, separators=(",", ":")).encode("ascii")
        with self.file.open("xb") as output:
            output.write(self.body)
        self.snapshot = self.inventory()
        self.verify()
        self.option = "--bookmarks-dir=" + str(self.directory)

    def inventory(self):
        require(self.directory == self.directory.resolve(strict=True)
                and self.directory.parent == self.home)
        directory = self.directory.lstat()
        require(stat.S_ISDIR(directory.st_mode) and stat.S_IMODE(directory.st_mode) == 0o700
                and directory.st_uid == os.geteuid())
        require(list(self.directory.iterdir()) == [self.file])
        fd = os.open(self.file, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
        with os.fdopen(fd, "rb") as source:
            before = os.fstat(source.fileno())
            require(stat.S_ISREG(before.st_mode) and stat.S_IMODE(before.st_mode) == 0o600
                    and before.st_uid == os.geteuid() and before.st_nlink == 1
                    and before.st_size == len(self.body) <= 4096)
            require(source.read(len(self.body) + 1) == self.body)
            after = os.fstat(source.fileno())

        def receipt(info):
            return (info.st_dev, info.st_ino, info.st_mtime_ns, info.st_ctime_ns,
                    info.st_mode, info.st_uid, info.st_nlink, info.st_size)

        require(receipt(before) == receipt(after) == receipt(self.file.lstat()))
        return (receipt(directory), receipt(before))

    def verify(self):
        require(self.inventory() == self.snapshot)


def exact_source(name):
    data = (HERE / name).read_bytes()
    require(hashlib.sha1(f"blob {len(data)}\0".encode("ascii") + data).hexdigest() == PINS[name])
    return data.decode("utf-8")


def load(source, name, **additions):
    path = str(HERE / name)
    scope = {"__file__": path, "__name__": "detached_native_dark_capture", **additions}
    exec(compile(source, path, "exec"), scope)
    return scope


def native_raster(frame, xid, width, height):
    require((width, height) in ((WIDTH, HEIGHT), (COMPACT_WIDTH, COMPACT_HEIGHT)))
    require(frame.bounds(xid) == (width, height, 24))
    image = frame.x.XGetImage(frame.display, xid, 0, 0, width, height, c.c_ulong(-1).value, 2)
    require(image)
    try:
        scan = bytearray()
        word = frame.x.XGetPixel
        for y in range(height):
            scan.append(0)
            for x in range(width):
                value = word(image, x, y)
                scan.extend(((value >> 16) & 255, (value >> 8) & 255, value & 255))
    finally:
        frame.x.XDestroyImage(image)
    return Raster(scan, width, height)


class Raster:
    def __init__(self, scan, width, height):
        require(len(scan) == height * (1 + 3 * width))
        self.scan, self.width, self.height = scan, width, height

    def pixel(self, _xid, width, x, y):
        require(width == self.width and 0 <= x < width and 0 <= y < self.height)
        left = y * (1 + 3 * width) + 1 + 3 * x
        return int.from_bytes(self.scan[left:left + 3], "big")

    def capture(self, xid, width, left, top, w, h):
        require(width == self.width and 0 <= left < left + w <= width
                and 0 <= top < top + h <= self.height)
        return [[self.pixel(xid, width, x, y) for x in range(left, left + w)]
                for y in range(top, top + h)]


def png(raster):
    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data
                + struct.pack(">I", zlib.crc32(kind + data)))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">2I5B", raster.width, raster.height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raster.scan)) + chunk(b"IEND", b""))


def gray_ocr(gray, psm, *, digits=False):
    height, width = len(gray), len(gray[0])
    require(0 < height <= 36 and 0 < width <= 180 and all(len(row) == width for row in gray))
    scale, pad = (5, 16) if digits else (4, 12)
    side = 2 * pad + scale * width
    lines = [bytes([255]) * side] * pad
    for row in gray:
        expanded = b"".join(bytes([pixel]) * scale for pixel in row)
        lines.extend([bytes([255]) * pad + expanded + bytes([255]) * pad] * scale)
    lines.extend([bytes([255]) * side] * pad)
    args = ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", str(psm)]
    if digits:
        args.extend(["-c", "tessedit_char_whitelist=123456"])
    result = subprocess.run(
        args, input=f"P5\n{side} {len(lines)}\n255\n".encode("ascii") + b"".join(lines),
        capture_output=True, check=True, timeout=5, env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    )
    return result.stdout.decode("utf-8")


def badge_two(frame, xid):
    # One isolated accent badge after the title card; exclude the brand/icon.
    rows = frame.capture(xid, WIDTH, 222, 3, 68, 31)
    paint = [(x, y) for y, row in enumerate(rows) for x, pixel in enumerate(row) if pixel == ACCENT]
    require(len(paint) >= 240)
    lo_x, hi_x = min(x for x, _ in paint), max(x for x, _ in paint)
    lo_y, hi_y = min(y for _, y in paint), max(y for _, y in paint)
    size = hi_x - lo_x + 1
    require(size == hi_y - lo_y + 1 == 20 and lo_x >= 3 and hi_x <= 64)
    insets = (5, 3, 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 3, 5)
    for y, inset in enumerate(insets):
        row = rows[lo_y + y][lo_x:hi_x + 1]
        require(row[:inset] + row[size-inset:] == [0x1F1F23] * (2*inset))
        require(row[inset] == row[size-1-inset] == ACCENT)
    center = (size - 1) / 2
    radius = size / 2 - 1.6
    gray = []
    for y in range(size):
        line = []
        for x in range(size):
            red = (rows[lo_y + y][lo_x + x] >> 16) & 255
            line.append(min(255, max(0, (red - 32) * 255 // 106))
                        if (x - center) ** 2 + (y - center) ** 2 <= radius ** 2 else 255)
        gray.append(line)
    ink = [x for row in gray for x, gray_pixel in enumerate(row) if gray_pixel <= 128]
    require(len(ink) >= 12 and min(ink) >= 3 and max(ink) <= size - 4
            and abs(min(ink) - (size - 1 - max(ink))) <= 3)
    require(gray_ocr(gray, 10, digits=True).strip() == "2")
    return 222 + hi_x + 1


def title_card(frame, xid):
    right = badge_two(frame, xid) + 4
    rows = frame.capture(xid, WIDTH, 140, 4, right - 140, 28)
    insets = (5, 3, 2, 1, 1) + (0,) * 18 + (1, 1, 2, 3, 5)
    outside, border = 0x1F1F23, 0x3C4043
    for y, (row, inset) in enumerate(zip(rows, insets, strict=True)):
        require(row[:inset] + row[len(row)-inset:] == [outside] * (2*inset))
        require(row[inset] == row[len(row)-1-inset] == border)
        if y in (0, 27):
            require(all(p == border for p in row[inset:len(row)-inset]))


def exact_dark_title(frame, xid, top, expected):
    rows = frame.capture(xid, WIDTH, 34, top + 5, 98, 22)
    def luma(pixel):
        return (2 * ((pixel >> 16) & 255) + 5 * ((pixel >> 8) & 255) + (pixel & 255)) // 8

    gray = [[255 - luma(pixel) for pixel in row] for row in rows]
    received = tuple(re.findall("[a-z]+", gray_ocr(gray, 7).lower()))
    require(received == expected)


def editor_regions(source, xid):
    # Probe the actual editor away from text and both sides of the join.
    interior = [(x, y) for x in (448, 640, 960, 1280, 1536) for y in (50, 59, 68)]
    join = [(x, y) for x in (STAR_LEFT - 4, STAR_LEFT - 1, STAR_LEFT, STAR_LEFT + 2,
                           CAPSULE_RIGHT - 7) for y in (54, 65)]
    return tuple(tuple(source.pixel(xid, WIDTH, x, y) for x, y in region)
                 for region in (interior, join))


def ink_over_white(pixel):
    # Lower bound actual sampled contrast over the positively verified
    # #fff field. Do not assume CEF emits Symul's contrasting icon ink.
    def linear(value):
        value = value / 255.0
        return value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4

    luminance = sum(weight * linear((pixel >> shift) & 255)
                    for weight, shift in ((0.2126, 16), (0.7152, 8), (0.0722, 0)))
    return 1.05 / (luminance + 0.05) >= 4.5


def white_bookmark(frame, xid):
    # This glyph is inside the white cap (not dark-chrome light text).
    # Retain the native star's hollow center and spread across both axes.
    rows = frame.capture(xid, WIDTH, STAR_LEFT + 4, 47, 20, 24)
    ink = [(x, y) for y, row in enumerate(rows) for x, pixel in enumerate(row)
           if ink_over_white(pixel)]
    require(12 <= len(ink) <= 100, "white bookmark cap has distinct 4.5:1 ink")
    xs, ys = zip(*ink)
    require(7 <= max(xs) - min(xs) + 1 <= 16 and 7 <= max(ys) - min(ys) + 1 <= 18
            and 0 < min(xs) <= max(xs) < 19 and 0 < min(ys) <= max(ys) < 23,
            "white bookmark has a contained native star footprint")
    require(rows[12][10] == NATIVE_WHITE, "white bookmark center stays unfilled")


def toolbar_actions(frame, xid, mixed):
    def strong_ink(center, label, minimum_width, minimum_height):
        # Isolate this physical slot. The exact shape is visually checked
        # before delivery; antialiased stroke pixels can vary across runners.
        left, top = center - 14, 47
        rows = frame.capture(xid, WIDTH, left, top, 28, 24)
        hits = [(x, y) for y, row in enumerate(rows) for x, pixel in enumerate(row)
                if min((pixel >> shift) & 255 for shift in (16, 8, 0)) >= 164]
        if not hits:
            raise RuntimeError(label + " icon has no visible ink")
        xs, ys = zip(*hits)
        width, height = max(xs) - min(xs) + 1, max(ys) - min(ys) + 1
        if not (8 <= len(hits) <= 125 and minimum_width <= width <= 18
                and minimum_height <= height <= 19
                and min(xs) > 0 and max(xs) < 27):
            raise RuntimeError(f"{label} icon bounds: {width}x{height}, {len(hits)} ink pixels")

    # The bookmark shape now belongs to the address capsule.
    if mixed:
        white_bookmark(frame, xid)
    else:
        strong_ink(WIDTH - 172, "Bookmarks", 7, 7)
    strong_ink(WIDTH - 132, "Extensions", 7, 7)
    strong_ink(WIDTH - 96, "Downloads", 7, 7)
    about = frame.capture(xid, WIDTH, 1844, 43, 32, 32)
    require(sum(pixel == 0x6E54EC for row in about for pixel in row) >= 250
            and sum(pixel == 0xFFFFFF for row in about for pixel in row) >= 12
            and all(about[y][x] != 0x6E54EC for y, x in ((0, 0), (0, 31), (31, 0), (31, 31))))
    menu = frame.capture(xid, WIDTH, 1888, 49, 16, 20)
    rows_with_dots = [y for y, row in enumerate(menu) if TEXT in row]
    groups = sum(i == 0 or y > rows_with_dots[i - 1] + 1 for i, y in enumerate(rows_with_dots))
    require(groups == 3)


def stage_png(raster, staged):
    data = png(raster)
    require(data[:24] == b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"
            + struct.pack(">2I", raster.width, raster.height))
    require(0 < len(data) <= MAX_ARTIFACT)
    with staged.open("xb") as output:
        output.write(data)


def compact_edge(source, xid, *, tail=False):
    width = COMPACT_WIDTH
    # Same two fixed client columns used by the native Search endpoints
    # fixture. The synthetic content is neutral, never a sampled real page.
    starts = []
    for x in (4, width - 12):
        stripe = source.capture(xid, width, x, 40, 8, 240)
        solid = [all(px == NEUTRAL for px in row) for row in stripe]
        start = next((40 + j for j in range(len(solid)-9)
                      if all(solid[j:j+10])), None)
        if start is None:
            return None
        if tail and not all(p == NEUTRAL for row in
                            source.capture(xid, width, x, 608, 8, 8) for p in row):
            return None
        starts.append(start)
    return starts[0] if starts[0] == starts[1] else None


def compact_toolbar(source, xid):
    # Exact untouched legacy toolbar inset and idle Home face, not the
    # native text field, content or window decorations.
    return (all(source.pixel(xid, COMPACT_WIDTH, x, y) == TOOLBAR
                for x in (3, COMPACT_WIDTH // 2, COMPACT_WIDTH - 4) for y in (2, 3, 4))
            and all(source.pixel(xid, COMPACT_WIDTH, x, y) == TOOLBAR
                    for x in (145, 146, 147) for y in (12, 13, 14)))


def rounded_plate(source, xid, y, width, height):
    # Mirror the focused native test without publishing any intermediate
    # image. Every corner shows its own containing dark chrome.
    rows = source.capture(xid, COMPACT_WIDTH, 8, y, width, height)
    for index, inset in ((0, 4), (1, 2), (2, 1), (3, 0),
                         (height - 4, 0), (height - 3, 1),
                         (height - 2, 2), (height - 1, 4)):
        row = rows[index]
        if (row[:inset] != [COMPACT_CANVAS] * inset
                or row[width - inset:] != [COMPACT_CANVAS] * inset
                or row[inset] != COMPACT_SELECTED or row[width - 1 - inset] != COMPACT_SELECTED):
            return False
    return rows[height // 2][-12:] == [COMPACT_SELECTED] * 12


def compact_search_focus(source, xid, base):
    rows = source.capture(xid, COMPACT_WIDTH, 8, base + 2, 96, 38)
    return (any(all(p == NATIVE_SEARCH_FOCUS for p in row[10:88]) for row in rows[1:4])
            and any(all(p == NATIVE_SEARCH_FOCUS for p in row[10:88]) for row in rows[34:37]))


def compact_label(source, xid, base, ordinal):
    # CEF's labels may have a verified loopback host prefix. Read only the
    # two known fixture rows and match their exact title words at the end.
    top = base + 42 + 32 * ordinal
    crop = source.capture(xid, COMPACT_WIDTH, 9, top + 2, 180, 24)

    def luma(p):
        return (2*((p >> 16) & 255) + 5*((p >> 8) & 255) + (p & 255)) // 8

    left_bg = sorted(luma(row[0]) for row in crop)[len(crop)//2]
    rows = [[luma(p) if left_bg >= 128 else 255 - luma(p) for p in row] for row in crop]
    words = re.findall("[a-z]+", gray_ocr(rows, 7).lower())
    return tuple(words[-2:])


def capture(frame, proc, xid, binary, lib, home, env, bookmarks, title, traffic,
            delivery, wait, xdo, folder, observations, compare_current):
    def phase(label, call):
        result = checked_visual(label, call)
        # Only static passed predicates. No pixels, XID, PID, environment,
        # title, fixture path, request target or traceback leaves the capture.
        print(f"VISUAL_WITNESS passed={label}", file=sys.stderr, flush=True)
        return result

    owner_file = home.parent / "wm.ready"
    owner = checked_visual("private Openbox readiness marker read",
                           lambda: owner_file.read_text(encoding="ascii").strip())
    require(owner.isdecimal() and 1 < int(owner) < 2**32, "private Openbox readiness marker format")

    def verify_wm():
        subprocess.run(
            [sys.executable, "-IB", str(HERE / "linux-offline-x11-ready.py"), "verify", owner],
            check=True, timeout=4, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )

    def exact_owner(caption="Alpha Page"):
        p = Path("/proc") / str(proc.pid)
        if proc.poll() is not None or not title(caption):
            return False
        # Validate structure and exact local process; never emit argv/env/profile.
        stat = (p / "stat").read_text().rsplit(")", 1)[1].split()
        require(p.stat().st_uid == os.geteuid() and int(stat[1]) == os.getpid(),
                "browser process uid and parent")
        require((p / "exe").resolve(strict=True) == binary, "browser exact binary")
        argv = (os.fsencode(binary), os.fsencode(bookmarks.option))
        require((p / "cmdline").read_bytes() == b"\0".join(argv) + b"\0",
                "browser exact launch arguments")
        checked_visual("unchanged disposable bookmark inventory", bookmarks.verify)
        raw = (p / "environ").read_bytes()
        require(0 < len(raw) <= 8192 and raw.endswith(b"\0"), "browser environment format")
        actual = dict(entry.split(b"=", 1) for entry in raw[:-1].split(b"\0"))
        require(actual == {os.fsencode(key): os.fsencode(value) for key, value in env.items()},
                "browser exact launch environment")
        require(env["SYMUL_CHROME_THEME"] == "dark" and Path(env["LD_PRELOAD"]) == lib,
                "browser dark theme and exact CEF library")
        for key in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                    "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
            folder = Path(env[key])
            require(folder == folder.resolve(strict=True) and folder.parent == home
                    and folder.stat().st_uid == os.geteuid() and folder.stat().st_mode & 0o077 == 0,
                    "all seven private fixture directories")
        visible = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid, "--name", r"^Symul \|")
        return visible == str(xid)

    phase("private display and Openbox owner", verify_wm)
    phase("focused unique owned synthetic browser", lambda: require(exact_owner()))
    phase("exact two-visit ledger before capture", traffic)
    # Observe extents separately from client capture, with the exact same
    # focused PID- and binary-verified XID. Never image the desktop/root.
    frame_property = phase("owned client decoration property query", lambda: subprocess.run(
        ["/usr/bin/xprop", "-id", str(xid), "_NET_FRAME_EXTENTS"], check=True,
        timeout=4, capture_output=True, text=True,
    ).stdout.strip())
    extents = re.fullmatch(r"_NET_FRAME_EXTENTS\(CARDINAL\) = (\d+), (\d+), (\d+), (\d+)",
                          frame_property)
    phase("same owned client after decoration query", lambda: require(exact_owner()))
    observations["extents"] = ("Openbox reported external frame extents"
        if extents and any(map(int, extents.groups())) else
        "No positive Openbox frame extent witness; frame presence unclaimed")
    phase("wide resize on exact owner",
          lambda: delivery(xid, proc.pid, "windowsize", xid, WIDTH, HEIGHT))
    phase("exact owned 1920x1152 24-bit client geometry",
          lambda: wait(lambda: exact_owner() and frame.bounds(xid) == (WIDTH, HEIGHT, 24)))
    phase("wide pointer clears toolbar and tab hover",
          lambda: delivery(xid, proc.pid, "mousemove", "--window", xid, 420, 338))

    last_paint = "no recent verified paint"

    def expected_pixels(source):
        # Original color/position requirements, with fixed labels only.
        for label, x, y, want in (
            ("rail-last-column", 251, 265, 0x1F1F23),
            ("deck-first-column", 252, 265, NEUTRAL),
            ("deck-far-column", WIDTH - 20, 465, NEUTRAL),
            ("toolbar-leading-inset-a", 150, 48, 0x35363A),
            ("toolbar-leading-inset-b", 155, 48, 0x35363A),
            ("toolbar-trailing-inset-a", WIDTH - 156, 48, 0x35363A),
            ("toolbar-trailing-inset-b", WIDTH - 151, 48, 0x35363A),
        ):
            if source.pixel(xid, WIDTH, x, y) != want:
                return label
        if any(source.pixel(xid, WIDTH, x, y) != TOOLBAR for x, y in WIDE_MATTE_CORNERS):
            return "wide-seven-address-exterior-samples"
        if source.pixel(xid, WIDTH, FIELD_LEFT, 59) in (0, TOOLBAR):
            return "wide-native-left-middle-outline"
        return None

    def painted():
        nonlocal last_paint
        if not exact_owner():
            last_paint = "client-owner"
            return False
        if frame.bounds(xid) != (WIDTH, HEIGHT, 24):
            last_paint = "client-geometry"
            return False
        last_paint = expected_pixels(frame)
        return last_paint is None

    def settled_wide():
        try:
            return wait(painted)
        except VisualGuard:
            raise
        except RuntimeError:
            raise VisualGuard(last_paint or "state changed after positive paint") from None

    phase("wide rail, deck, dark toolbar and seven native editor exterior samples", settled_wide)
    phase("private display before wide raster", verify_wm)
    phase("exact request ledger before wide raster", traffic)
    phase("exact owned and painted client before wide raster", lambda: require(painted(), last_paint))
    raster = phase("read the wide X11 client raster", lambda: native_raster(frame, xid, WIDTH, HEIGHT))
    phase("exact owned and painted client after wide raster", lambda: require(painted(), last_paint))
    miss = expected_pixels(raster)
    require(miss is None, f"wide raster mismatch: {miss}")
    # Every proof now inspects the same owned pixel buffer that may be written.
    # Ensure a dark editor with visible foreground, not just a dark page.
    fill = raster.pixel(xid, WIDTH, WIDTH // 2, 59)
    strict_dark = all(((fill >> shift) & 255) <= 72 for shift in (16, 8, 0))
    mixed = compare_current and not strict_dark
    ink = raster.capture(xid, WIDTH, 172, 50, 205, 20)
    if mixed:
        # The old concept screenshot's launch override is NOT used. Admit
        # only a consistent native white address paired with Symul's
        # proven dark chrome. Unknown, mismatched, or low-contrast cases fail.
        interior, join = editor_regions(raster, xid)
        phase("native white editor and seamless white bookmark cap",
              lambda: require(all(v == NATIVE_WHITE for v in interior + join)))
        phase("native address ink contrasts at least 4.5:1 against white",
              lambda: require(sum(ink_over_white(p) for row in ink for p in row) >= 20))
    else:
        # The default strict-dark verifier is unchanged. Explicit comparison
        # mode never changes the strict result for a stock mixed editor.
        phase("wide address field dark fill", lambda: require(strict_dark))
        minimum = 190 if compare_current else 170
        phase("wide address readable light ink", lambda: require(sum(1 for row in ink for pixel in row
                    if all(((pixel >> shift) & 255) >= minimum for shift in (16, 8, 0))) >= 20))
    observations["editor_palette"] = "mixed-native-light-address" if mixed else "native-dark-address"
    phase("wide native toolbar glyphs", lambda: toolbar_actions(raster, xid, mixed))
    phase("wide rounded title card and count 2", lambda: title_card(raster, xid))
    phase("wide Alpha title", lambda: exact_dark_title(raster, xid, 91, ("alpha", "page")))
    phase("wide Beta title", lambda: exact_dark_title(raster, xid, 127, ("beta", "page")))
    phase("exact owned and painted client before staging wide", lambda: require(painted(), last_paint))
    phase("private display before staging wide", verify_wm)
    phase("exact request ledger before staging wide", traffic)
    phase("stage wide client PNG privately", lambda: stage_png(raster, folder / WIDE_NAME))

    def keys(*args):
        delivery(xid, proc.pid, "key", "--clearmodifiers", *args)

    def resized(w, h):
        return exact_owner() and frame.bounds(xid) == (w, h, 24)

    # At the previously calibrated 900-pixel size, prove actual stock
    # omnibox focus paint and Escape restoration while retaining Alpha.
    def wide_focus():
        delivery(xid, proc.pid, "windowsize", xid, 900, 620)
        wait(lambda: resized(900, 620) and frame.chrome(xid, 900, "dark"))
        idle = frame.ring(xid)
        require(idle not in (0, 0x35363A))
        keys("ctrl+l")
        wait(lambda: resized(900, 620)
             and frame.ring(xid) not in (0, idle, 0x35363A))
        traffic()
        if compare_current:
            # Existing pinned omnibox witness reads the exact live edit at
            # this size; the user-facing idle raster was sealed beforehand.
            delivery(xid, proc.pid, "type", "--clearmodifiers", "Paint Draft")
            wait(lambda: resized(900, 620) and frame.draft(xid))
            traffic()
        keys("Escape")
        wait(lambda: resized(900, 620) and frame.ring(xid) == idle)
        traffic()

    phase("wide address Ctrl+L focus and Escape", wide_focus)

    def compact_capture():
        w, h = COMPACT_WIDTH, COMPACT_HEIGHT
        delivery(xid, proc.pid, "windowsize", xid, w, h)
        wait(lambda: resized(w, h) and frame.chrome(xid, w, "dark"))
        delivery(xid, proc.pid, "mousemove", "--window", xid, 160, 338)

        def edge_is(predicate):
            if not resized(w, h):
                return False
            edge = compact_edge(frame, xid, tail=True)
            return edge if edge is not None and predicate(edge) else False

        base = phase("compact owned 320x620 client and closed page boundary",
                     lambda: wait(lambda: edge_is(lambda y: 85 <= y <= 88)))
        phase("exact request ledger before compact raster", traffic)
        phase("private display before compact raster", verify_wm)
        idle = phase("read compact closed X11 client raster", lambda: native_raster(frame, xid, w, h))
        require(edge_is(lambda y: y == base) and compact_edge(idle, xid, tail=True) == base,
                "compact closed raster has exact settled page boundary")
        require(compact_toolbar(frame, xid) and compact_toolbar(idle, xid),
                "compact native toolbar and Home face dark in the same PNG")
        if mixed:
            require(idle.pixel(xid, w, 295, 21) == NATIVE_WHITE,
                    "the editable compact field still has its genuine native white fill")
        phase("stage compact closed PNG privately", lambda: stage_png(idle, folder / COMPACT_NAME))

        def compact_home_focus():
            def focused_home():
                return resized(w, h) and all(frame.pixel(xid, w, x, y) == COMPACT_FOCUS
                    for x in (145, 146, 147) for y in (12, 13, 14))

            keys("ctrl+l", "shift+Tab")
            wait(focused_home)
            traffic()
            keys("ctrl+l", "Escape")
            wait(lambda: edge_is(lambda y: y == base) and compact_toolbar(frame, xid))
            traffic()

        phase("compact toolbar keyboard Home focus and return to idle", compact_home_focus)

        def observed_rows(labels):
            return edge_is(lambda y: y == base + 44 + 32 * len(labels)) and all(
                compact_label(frame, xid, base, i) == label for i, label in enumerate(labels)
            )

        both = (("alpha", "page"), ("beta", "page"))
        keys("ctrl+shift+a")
        phase("compact Search with two exact synthetic title rows", lambda: wait(lambda: observed_rows(both)))
        phase("exact request ledger with both compact Search rows", traffic)

        # A real keyboard edit of the owning Search field must reduce the
        # painted list to Beta, without navigating or fetching. Then clear it
        # and capture both active rows, not a synthetic rendering/mock.
        delivery(xid, proc.pid, "type", "--clearmodifiers", "Beta")
        phase("compact focused Search shows only Beta after typing",
              lambda: wait(lambda: observed_rows((both[1],))))
        phase("exact request ledger after compact Search typing", traffic)
        keys("ctrl+a", "BackSpace")
        def rounded_both():
            # The native filter retains the Beta highlight after clearing;
            # both rows are verified independently before checking its mask.
            return (observed_rows(both)
                    and compact_toolbar(frame, xid)
                    and rounded_plate(frame, xid, base - 33, 204, 30)
                    and rounded_plate(frame, xid, base + 42 + 32, 304, 28)
                    and compact_search_focus(frame, xid, base))

        phase("compact Search restores visible focus and both rows with rounded actual paint",
              lambda: wait(rounded_both))
        phase("private display before compact Search raster", verify_wm)
        search = phase("read compact Search X11 client raster", lambda: native_raster(frame, xid, w, h))
        require(rounded_both() and compact_edge(search, xid, tail=True) == base + 108
                and all(compact_label(search, xid, base, i) == label
                        for i, label in enumerate(both))
                and compact_toolbar(search, xid)
                and rounded_plate(search, xid, base - 33, 204, 30)
                and rounded_plate(search, xid, base + 42 + 32, 304, 28)
                and compact_search_focus(search, xid, base),
                "compact Search raster has rounded native summary/selection, focus and both rows")
        phase("exact request ledger before staging compact Search", traffic)
        phase("stage compact Search PNG privately", lambda: stage_png(search, folder / SEARCH_NAME))
        keys("Escape")
        phase("compact Search Escape restores original closed boundary",
              lambda: wait(lambda: edge_is(lambda y: y == base)))
        phase("exact request ledger after compact Search close", traffic)
        # Preserve the original post-hook two-tab selection and Close tests.
        delivery(xid, proc.pid, "windowsize", xid, 900, 620)
        wait(lambda: resized(900, 620) and frame.chrome(xid, 900, "dark"))
        traffic()

    phase("compact 320px chrome and focused two-tab Search", compact_capture)


def extend_stock(stock):
    require(all(stock.count(marker) == 1 for marker in (BODY, HOOK, LAUNCH, CLOSED)))
    stock = stock.replace(LAUNCH, (
        '    bookmarks = BOOKMARK(home, server.server_port) if theme == "dark" else None\n'
        '    argv = [binary] if bookmarks is None else [binary, bookmarks.option]\n'
        '    proc = subprocess.Popen(argv, env=env, stdin=subprocess.DEVNULL,'
    ))
    stock = stock.replace(CLOSED, CLOSED + (
        "\n        if bookmarks is not None:\n"
        '            PHASE = "dark: disposable bookmark source unchanged after normal close"\n'
        "            bookmarks.verify()"
    ))
    stock = stock.replace(BODY, f"<style>html{{background:#{NEUTRAL:06x}}}</style>")
    stock = stock.replace(HOOK, (
        '        if theme == "dark":\n'
        '            PHASE = "dark: exact owned wide and compact visual capture"\n'
        '            CAPTURE(frame, proc, xid, binary, lib, home, env, bookmarks, title, traffic,\n'
        '                    deliver, wait, xdo)\n'
    ) + HOOK)
    return stock


def main(args):
    compare_current = len(args) == 4 and args[0] == "--compare-current"
    if compare_current:
        args = args[1:]
    require(len(args) == 3 and sys.flags.isolated and not sys.flags.optimize)
    binary, lib, output = (Path(item).resolve(strict=True) for item in args)
    require(output.is_dir() and output.stat().st_uid == os.geteuid()
            and not (output.stat().st_mode & 0o077) and not any(output.iterdir()))
    sources = {name: exact_source(name) for name in PINS}
    rail = load(sources["linux-concept-rail-fixture.py"], "linux-concept-rail-fixture.py")
    menu = load(sources["linux-concept-menu-glyph-fixture.py"], "linux-concept-menu-glyph-fixture.py")
    stock = rail["harness"](sources["linux-rail-hover-fixture.py"])
    stock = extend_stock(stock)
    observations = {}
    with tempfile.TemporaryDirectory(prefix="symul-ui-capture-", dir=output) as private:
        staged = Path(private)

        def capture_stage(*items):
            return capture(*items, staged, observations, compare_current)

        harness = load(stock, "linux-rail-hover-fixture.py", CAPTURE=capture_stage,
                       BOOKMARK=DisposableBookmarks,
                       POINTER_IS_ON=menu["pointer_is_on"])
        # Change only the expected synthetic page color in the inherited
        # witness; the actual native toolbar/rail palette checks stay exact.
        harness["NativeFrame"].chrome.__globals__["GREEN"] = NEUTRAL
        try:
            with redirect_stdout(io.StringIO()):
                harness["main"]([binary, lib])
        except (AssertionError, KeyError, OSError, ValueError, RuntimeError,
                subprocess.SubprocessError) as error:
            detail = str(error) if isinstance(error, VisualGuard) else type(error).__name__
            raise RuntimeError(f"{harness['PHASE']}: {detail}") from None
        require({file.name for file in staged.iterdir()} == set(NAMES))
        for name in NAMES:
            source = staged / name
            require(source.is_file() and not source.is_symlink())
            os.link(source, output / name, follow_symlinks=False)
    require({file.name for file in output.iterdir()} == set(NAMES))
    print("Updated native chrome: seven wide editor exterior samples, dark compact toolbar,")
    print("rounded compact summary and highlighted result, real focused Search and native Home focus.")
    if compare_current:
        print(f"CURRENT_NATIVE_EDITOR_PALETTE={observations['editor_palette']}")
        if observations["editor_palette"] == "mixed-native-light-address":
            print("STRICT_DARK_EDITOR_PARITY=failed-mixed-native-palette")
    print("Exact two-visit ledger, normal close, and unchanged synthetic bookmark source.")
    print(f"{observations['extents']}; all three PNGs are client-only.")


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main(sys.argv[1:])
    except RuntimeError as error:
        sys.exit(f"Native screenshot withheld: {error}.")
    except (AssertionError, KeyError, OSError, ValueError, subprocess.SubprocessError):
        sys.exit("Native screenshot withheld: setup or capture guard failed.")
