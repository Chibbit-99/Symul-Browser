#!/usr/bin/env python3
"""Capture one real dark Symul client after the pinned native rail proof."""

from contextlib import redirect_stdout
import ctypes as c
import hashlib
import io
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import zlib

HERE = Path(__file__).resolve().parent
PINS = {
    "linux-concept-rail-fixture.py": "6706b88f39231bd269fc6bb2b70a88b3fe6fedc9",
    "linux-rail-hover-fixture.py": "ef6f1be8fd98f66cce95a34e68de0d09df7ad43b",
    "linux-concept-menu-glyph-fixture.py": "bdc4d8df854c13e65be0ff645daf36bedad2d759",
    "linux-omnibox-surface-fixture.py": "f4dc4c7bd23e6a0d4a796bbb4166e29d5995a61a",
    "linux-offline-x11-ready.py": "8c015722c4a8f43ece84512565bf9eeb2183bb6a",
}
WIDTH, HEIGHT = 1920, 1152
NEUTRAL = 0x181818
FINAL_NAME = "symul-linux-dark-1920x1152.png"
HOOK = '        PHASE = f"{theme}: actual tab selection and physical owned Close"'
BODY = "<style>html{background:#17ac79}</style>"
MAX_ARTIFACT = 2 * 1024 * 1024


def require(condition):
    if not condition:
        raise RuntimeError("capture guard failed")


def exact_source(name):
    data = (HERE / name).read_bytes()
    require(hashlib.sha1(f"blob {len(data)}\0".encode("ascii") + data).hexdigest() == PINS[name])
    return data.decode("utf-8")


def load(source, name, **additions):
    path = str(HERE / name)
    scope = {"__file__": path, "__name__": "detached_native_dark_capture", **additions}
    exec(compile(source, path, "exec"), scope)
    return scope


def png(frame, xid):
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

    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data
                + struct.pack(">I", zlib.crc32(kind + data)))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">2I5B", WIDTH, HEIGHT, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(scan)) + chunk(b"IEND", b""))


def capture(frame, proc, xid, binary, lib, home, env, title, traffic, delivery, wait, xdo, staged):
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
        require((p / "cmdline").read_bytes() == os.fsencode(binary) + b"\0")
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

    def painted():
        return (exact_owner() and frame.bounds(xid) == (WIDTH, HEIGHT, 24)
                and frame.pixel(xid, WIDTH, 167, 265) == 0x1F1F23
                and frame.pixel(xid, WIDTH, 168, 265) == NEUTRAL
                and frame.pixel(xid, WIDTH, WIDTH - 20, 465) == NEUTRAL
                and all(frame.pixel(xid, WIDTH, x, 48) == 0x35363A
                        for x in (150, 155, WIDTH - 157, WIDTH - 152)))

    wait(painted)
    # Ensure a real dark editor with visible foreground, not just a dark page.
    fill = frame.pixel(xid, WIDTH, WIDTH // 2, 59)
    require(all(((fill >> shift) & 255) <= 72 for shift in (16, 8, 0)))
    ink = frame.capture(xid, WIDTH, 172, 50, 205, 20)
    require(sum(1 for row in ink for pixel in row
                if all(((pixel >> shift) & 255) >= 170 for shift in (16, 8, 0))) >= 20)
    purple = frame.capture(xid, WIDTH, 1838, 43, 42, 34)
    require(sum(1 for row in purple for pixel in row if pixel == 0x6E54EC) >= 120)
    # Both independently mounted, genuine page titles must paint in the rail.
    for rail_y in (98, 134):
        text = frame.capture(xid, WIDTH, 36, rail_y, 92, 19)
        require(sum(1 for row in text for pixel in row
                    if all(((pixel >> shift) & 255) >= 152 for shift in (16, 8, 0))) >= 22)
    verify_wm()
    traffic()
    require(painted())
    data = png(frame, xid)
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


def main(args):
    require(len(args) == 3 and sys.flags.isolated and not sys.flags.optimize)
    binary, lib, output = (Path(item).resolve(strict=True) for item in args)
    require(output.is_dir() and output.stat().st_uid == os.geteuid()
            and not (output.stat().st_mode & 0o077) and not any(output.iterdir()))
    sources = {name: exact_source(name) for name in PINS}
    rail = load(sources["linux-concept-rail-fixture.py"], "linux-concept-rail-fixture.py")
    menu = load(sources["linux-concept-menu-glyph-fixture.py"], "linux-concept-menu-glyph-fixture.py")
    stock = rail["harness"](sources["linux-rail-hover-fixture.py"])
    require(stock.count(BODY) == 1 and stock.count(HOOK) == 1)
    stock = stock.replace(BODY, f"<style>html{{background:#{NEUTRAL:06x}}}</style>")
    stock = stock.replace(HOOK, (
        '        if theme == "dark":\n'
        '            PHASE = "dark: exact owned 1920x1152 client capture"\n'
        '            CAPTURE(frame, proc, xid, binary, lib, home, env, title, traffic, deliver, wait, xdo)\n'
    ) + HOOK)
    with tempfile.TemporaryDirectory(prefix="symul-dark-capture-", dir=output) as private:
        staged = Path(private) / FINAL_NAME

        def capture_stage(*items):
            return capture(*items, staged)

        harness = load(stock, "linux-rail-hover-fixture.py", CAPTURE=capture_stage,
                       POINTER_IS_ON=menu["pointer_is_on"])
        # Change only the expected synthetic page color in the inherited
        # witness; the actual native toolbar/rail palette checks stay exact.
        harness["NativeFrame"].chrome.__globals__["GREEN"] = NEUTRAL
        try:
            with redirect_stdout(io.StringIO()):
                harness["main"]([binary, lib])
        except (AssertionError, KeyError, OSError, ValueError, RuntimeError,
                subprocess.SubprocessError) as error:
            raise RuntimeError(f"{harness['PHASE']}: {type(error).__name__}") from None
        require(staged.is_file() and not staged.is_symlink())
        os.link(staged, output / FINAL_NAME, follow_symlinks=False)
    require({file.name for file in output.iterdir()} == {FINAL_NAME})
    print("One owned dark Symul browser client captured; normal close and exact loopback ledger passed.")


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main(sys.argv[1:])
    except RuntimeError as error:
        sys.exit(f"Native screenshot withheld: {error}.")
    except (AssertionError, KeyError, OSError, ValueError, subprocess.SubprocessError):
        sys.exit("Native screenshot withheld: setup or capture guard failed.")
