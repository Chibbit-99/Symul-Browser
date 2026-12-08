#!/usr/bin/env python3
"""Capture eligible toolbar and two genuine tabs from one exact dark native client."""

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
    "linux-omnibox-surface-fixture.py": "f9ded4e5731043ebdbdb443223f8fd0dee8ab4f4",
    "linux-offline-x11-ready.py": "8c015722c4a8f43ece84512565bf9eeb2183bb6a",
}
WIDTH, HEIGHT = 1920, 1152
NEUTRAL = 0x181818
FINAL_NAME = "symul-linux-rounded-card-inline-star-1920x1152.png"
HOOK = '        PHASE = f"{theme}: actual tab selection and physical owned Close"'
BODY = "<style>html{background:#17ac79}</style>"
LAUNCH = '    proc = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,'
CLOSED = '            raise RuntimeError("owned browser did not close normally")\n        traffic()'
TEXT = 0xE8EAED
ACCENT = 0x8AB4F8
MAX_ARTIFACT = 2 * 1024 * 1024


def require(condition):
    if not condition:
        raise RuntimeError("capture guard failed")


class VisualGuard(RuntimeError):
    """Finite diagnostics for already owned synthetic surface checks."""


def checked_visual(stage, check):
    try:
        check()
    except (RuntimeError, OSError, ValueError, subprocess.SubprocessError):
        raise VisualGuard(stage) from None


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


def native_raster(frame, xid):
    image = frame.x.XGetImage(frame.display, xid, 0, 0, WIDTH, HEIGHT, c.c_ulong(-1).value, 2)
    require(image)
    try:
        scan = bytearray()
        word = frame.x.XGetPixel
        for y in range(HEIGHT):
            scan.append(0)
            for x in range(WIDTH):
                value = word(image, x, y)
                scan.extend(((value >> 16) & 255, (value >> 8) & 255, value & 255))
    finally:
        frame.x.XDestroyImage(image)
    return Raster(scan)


class Raster:
    def __init__(self, scan):
        require(len(scan) == HEIGHT * (1 + 3 * WIDTH))
        self.scan = scan

    def pixel(self, _xid, width, x, y):
        require(width == WIDTH and 0 <= x < WIDTH and 0 <= y < HEIGHT)
        left = y * (1 + 3 * WIDTH) + 1 + 3 * x
        return int.from_bytes(self.scan[left:left + 3], "big")

    def capture(self, xid, width, left, top, w, h):
        require(width == WIDTH and 0 <= left < left + w <= WIDTH and 0 <= top < top + h <= HEIGHT)
        return [[self.pixel(xid, width, x, y) for x in range(left, left + w)]
                for y in range(top, top + h)]


def png(raster):
    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data
                + struct.pack(">I", zlib.crc32(kind + data)))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">2I5B", WIDTH, HEIGHT, 8, 2, 0, 0, 0))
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
    left, right = 140, 222 + hi_x + 5
    frame_rows = frame.capture(xid, WIDTH, left, 4, right-left, 28)
    frame_insets = (5, 3, 2, 1, 1) + (0,) * 18 + (1, 1, 2, 3, 5)
    for y, (row, inset) in enumerate(zip(frame_rows, frame_insets)):
        ends = row[:inset] + row[len(row)-inset:]
        require(ends == [0x1F1F23] * (2*inset))
        require(row[inset] == row[len(row)-1-inset] == 0x3C4043)
        if y in (0, 27):
            require(all(p == 0x3C4043 for p in row[inset:len(row)-inset]))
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


def exact_dark_title(frame, xid, top, expected):
    rows = frame.capture(xid, WIDTH, 34, top + 5, 98, 22)
    def luma(pixel):
        return (2 * ((pixel >> 16) & 255) + 5 * ((pixel >> 8) & 255) + (pixel & 255)) // 8

    gray = [[255 - luma(pixel) for pixel in row] for row in rows]
    received = tuple(re.findall("[a-z]+", gray_ocr(gray, 7).lower()))
    require(received == expected)


def toolbar_actions(frame, xid):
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

    # Check the shared outline on both sides of the native star join.
    # The previous detached star cannot satisfy the strip or corner probes.
    field = frame.pixel(xid, WIDTH, 1690, 53)
    for y in (42, 75):
        straight = frame.pixel(xid, WIDTH, 1690, y)
        span = frame.capture(xid, WIDTH, 1729, y, 10, 1)[0]
        # Exactly one subpixel-coverage edge from the native field can
        # blend into the common fill at x1733; no missing stroke is allowed.
        require(span[:4] + span[5:] == [straight] * 9)
        join = span[4]
        require(all(
            ((straight >> n) & 255) - 27 <= ((join >> n) & 255) <= ((straight >> n) & 255)
            and ((join >> n) & 255) > ((field >> n) & 255)
            for n in (16, 8, 0)
        ))
    require(all(px == field for px in frame.capture(xid, WIDTH, 1729, 53, 10, 1)[0]))
    toolbar = frame.pixel(xid, WIDTH, 1761, 40)
    require(toolbar == 0x35363A)
    require(frame.pixel(xid, WIDTH, 1761, 42) == toolbar
            and frame.pixel(xid, WIDTH, 1761, 75) == toolbar)
    strong_ink(1748, "Bookmarks", 7, 7)
    strong_ink(1788, "Extensions", 7, 7)
    strong_ink(1824, "Downloads", 7, 7)
    about = frame.capture(xid, WIDTH, 1844, 43, 32, 32)
    require(sum(pixel == 0x6E54EC for row in about for pixel in row) >= 250
            and sum(pixel == 0xFFFFFF for row in about for pixel in row) >= 12
            and all(about[y][x] != 0x6E54EC for y, x in ((0, 0), (0, 31), (31, 0), (31, 31))))
    menu = frame.capture(xid, WIDTH, 1888, 49, 16, 20)
    rows_with_dots = [y for y, row in enumerate(menu) if TEXT in row]
    groups = sum(i == 0 or y > rows_with_dots[i - 1] + 1 for i, y in enumerate(rows_with_dots))
    require(groups == 3)


def capture(frame, proc, xid, binary, lib, home, env, bookmarks, title, traffic,
            delivery, wait, xdo, staged):
    require(not staged.exists())
    owner_file = home.parent / "wm.ready"
    owner = owner_file.read_text(encoding="ascii").strip()
    require(owner.isdecimal() and 1 < int(owner) < 2**32)

    def verify_wm():
        subprocess.run(
            [sys.executable, "-IB", str(HERE / "linux-offline-x11-ready.py"), "verify", owner],
            check=True, timeout=4, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )

    def exact_owner():
        p = Path("/proc") / str(proc.pid)
        if proc.poll() is not None or not title("Alpha Page"):
            return False
        # Validate structure and exact local process; never emit argv/env/profile.
        stat = (p / "stat").read_text().rsplit(")", 1)[1].split()
        require(p.stat().st_uid == os.geteuid() and int(stat[1]) == os.getpid())
        require((p / "exe").resolve(strict=True) == binary)
        argv = (os.fsencode(binary), os.fsencode(bookmarks.option))
        require((p / "cmdline").read_bytes() == b"\0".join(argv) + b"\0")
        bookmarks.verify()
        raw = (p / "environ").read_bytes()
        require(0 < len(raw) <= 8192 and raw.endswith(b"\0"))
        actual = dict(entry.split(b"=", 1) for entry in raw[:-1].split(b"\0"))
        require(actual == {os.fsencode(key): os.fsencode(value) for key, value in env.items()})
        require(env["SYMUL_CHROME_THEME"] == "dark" and Path(env["LD_PRELOAD"]) == lib)
        for key in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                    "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
            folder = Path(env[key])
            require(folder == folder.resolve(strict=True) and folder.parent == home
                    and folder.stat().st_uid == os.geteuid() and folder.stat().st_mode & 0o077 == 0)
        visible = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid, "--name", r"^Symul \|")
        return visible == str(xid)

    verify_wm()
    require(exact_owner())
    traffic()
    delivery(xid, proc.pid, "windowsize", xid, WIDTH, HEIGHT)
    wait(lambda: exact_owner() and frame.bounds(xid) == (WIDTH, HEIGHT, 24))
    delivery(xid, proc.pid, "mousemove", "--window", xid, 420, 338)

    def expected_pixels(source):
        return (source.pixel(xid, WIDTH, 251, 265) == 0x1F1F23
                and source.pixel(xid, WIDTH, 252, 265) == NEUTRAL
                and source.pixel(xid, WIDTH, WIDTH - 20, 465) == NEUTRAL
                and all(source.pixel(xid, WIDTH, x, 48) == 0x35363A
                        for x in (150, 155, WIDTH - 156, WIDTH - 151)))

    def painted():
        return (exact_owner() and frame.bounds(xid) == (WIDTH, HEIGHT, 24)
                and expected_pixels(frame))

    wait(painted)
    verify_wm()
    traffic()
    require(painted())
    raster = native_raster(frame, xid)
    require(painted() and expected_pixels(raster))
    # Every proof now inspects the same owned pixel buffer that may be written.
    # Ensure a dark editor with visible foreground, not just a dark page.
    fill = raster.pixel(xid, WIDTH, WIDTH // 2, 59)
    require(all(((fill >> shift) & 255) <= 72 for shift in (16, 8, 0)))
    ink = raster.capture(xid, WIDTH, 172, 50, 205, 20)
    require(sum(1 for row in ink for pixel in row
                if all(((pixel >> shift) & 255) >= 170 for shift in (16, 8, 0))) >= 20)
    try:
        checked_visual("tab count 2 and title outline", lambda: badge_two(raster, xid))
        checked_visual("toolbar glyphs and bookmark join", lambda: toolbar_actions(raster, xid))
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError):
        # Owned, controlled pixels only. No page text, raw image, or profile.
        if painted():
            rows = [(y, [f"{raster.pixel(xid, WIDTH, x, y):06x}"
                         for x in (1690, 1728, 1729, 1730, 1731, 1732,
                                   1733, 1734, 1735, 1738, 1760, 1761)])
                    for y in (40, 42, 43, 53, 59, 74, 75)]
            ink = [(x, y) for y, row in enumerate(raster.capture(xid, WIDTH, 1734, 45, 28, 28))
                   for x, p in enumerate(row) if min((p >> n) & 255 for n in (16, 8, 0)) >= 164]
            bounds = (len(ink), min(x for x, _ in ink), max(x for x, _ in ink),
                      min(y for _, y in ink), max(y for _, y in ink)) if ink else (0,)
            narrow = [(x, y, f"{raster.pixel(xid, WIDTH, x, y):06x}")
                      for x, y in ((140, 4), (145, 4), (140, 18), (262, 18), (262, 31), (257, 31))]
            print(f"Owned synthetic bookmark strip {rows}; bright ink={bounds}; card={narrow}",
                  file=sys.stderr)
        raise
    checked_visual("Alpha title", lambda: exact_dark_title(raster, xid, 91, ("alpha", "page")))
    checked_visual("Beta title", lambda: exact_dark_title(raster, xid, 127, ("beta", "page")))
    data = png(raster)
    require(painted())
    verify_wm()
    traffic()
    require(data[:24] == b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" + struct.pack(">2I", WIDTH, HEIGHT))
    require(0 < len(data) <= MAX_ARTIFACT)
    with staged.open("xb") as output:
        output.write(data)
    # Stock normal-close test runs on the restored, same owned client.
    delivery(xid, proc.pid, "windowsize", xid, 900, 620)
    wait(lambda: exact_owner() and frame.chrome(xid, 900, "dark"))
    traffic()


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
        '            PHASE = "dark: exact owned 1920x1152 client capture"\n'
        '            CAPTURE(frame, proc, xid, binary, lib, home, env, bookmarks, title, traffic,\n'
        '                    deliver, wait, xdo)\n'
    ) + HOOK)
    return stock


def main(args):
    require(len(args) == 3 and sys.flags.isolated and not sys.flags.optimize)
    binary, lib, output = (Path(item).resolve(strict=True) for item in args)
    require(output.is_dir() and output.stat().st_uid == os.geteuid()
            and not (output.stat().st_mode & 0o077) and not any(output.iterdir()))
    sources = {name: exact_source(name) for name in PINS}
    rail = load(sources["linux-concept-rail-fixture.py"], "linux-concept-rail-fixture.py")
    menu = load(sources["linux-concept-menu-glyph-fixture.py"], "linux-concept-menu-glyph-fixture.py")
    stock = rail["harness"](sources["linux-rail-hover-fixture.py"])
    stock = extend_stock(stock)
    with tempfile.TemporaryDirectory(prefix="symul-dark-capture-", dir=output) as private:
        staged = Path(private) / FINAL_NAME

        def capture_stage(*items):
            return capture(*items, staged)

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
        require(staged.is_file() and not staged.is_symlink())
        os.link(staged, output / FINAL_NAME, follow_symlinks=False)
    require({file.name for file in output.iterdir()} == {FINAL_NAME})
    print("One owned dark native client: two real tabs, actual toolbar, unchanged fixture store.")


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main(sys.argv[1:])
    except RuntimeError as error:
        sys.exit(f"Native screenshot withheld: {error}.")
    except (AssertionError, KeyError, OSError, ValueError, subprocess.SubprocessError):
        sys.exit("Native screenshot withheld: setup or capture guard failed.")
