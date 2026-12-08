#!/usr/bin/env python3
"""Capture two actual draft Start client rasters; no user profile or desktop pixels."""

import ctypes as c
import hashlib
import os
from pathlib import Path
import re
import shlex
import struct
import subprocess
import sys
import tempfile
import zlib

HEIGHT = 620
NAMES = {900: "symul-linux-wide-900.png", 320: "symul-linux-compact-320.png"}
FIXTURE = "linux-concept-native-chrome-fixture.sh"
HELPER = "linux-offline-x11-ready.py"
START_GUIDE = "linux-start-guide-fixture.sh"
BLOBS = {
    FIXTURE: "9be6cf0b7be861f7bb892a7b12aa875fc77d42b5",
    HELPER: "8c015722c4a8f43ece84512565bf9eeb2183bb6a",
    START_GUIDE: "ee969b1db7699ea79db6d0d9f0147969c37dcb4d",
}
ANCHOR = "phase='third loopback page and real paint'"


def require(ok):
    if not ok:
        raise ValueError("capture guard failed")


def checked_source(path):
    raw = path.read_bytes()
    digest = hashlib.sha1(b"blob " + str(len(raw)).encode("ascii") + b"\0" + raw)
    require(digest.hexdigest() == BLOBS[path.name])
    return raw.decode("utf-8")


def replace_once(text, old, new):
    require(text.count(old) == 1)
    return text.replace(old, new, 1)


def fixture_with_capture(source, output):
    command = " ".join(shlex.quote(str(p)) for p in (
        sys.executable, "-I", "-B", Path(__file__).resolve(), "--capture-owned",
    ))
    output = shlex.quote(str(output))
    hook = (
        "phase='capture one owned offline Start client at two exact widths'\n"
        "start_snapshot_ready() (\n"
        "  local window=$1 width=$2\n"
        "  source \"$(dirname -- \"${BASH_SOURCE[0]}\")/linux-start-guide-fixture.sh\"\n"
        "  owns_wm && at \"$window\" && title \"$window\" Start && requests_exact &&\n"
        "    start_guide_paint blank \"$width\" >/dev/null &&\n"
        "    at \"$window\" && title \"$window\" Start && requests_exact\n"
        ")\n"
        "for capture_width in 900 320; do\n"
        "  at \"$primary\" && xdo windowsize \"$primary\" \"$capture_width\" 620 &&\n"
        "    xdo mousemove --window \"$primary\" 256 420 &&\n"
        "    wait_for 12 start_snapshot_ready \"$primary\" \"$capture_width\" ||\n"
        "    fail 'Offline Start or its exact owned geometry is unverified.'\n"
        f"  timeout -k 1s 10s {command} \"$browser\" \"$primary\" \"$binary\" \"$lib\" "
        f"\"$private\" \"$capture_width\" {output} || fail 'Owned native capture failed.'\n"
        "  start_snapshot_ready \"$primary\" \"$capture_width\" ||\n"
        "    fail 'Offline Start, ownership or ledger changed during capture.'\n"
        "done\n"
        "at \"$primary\" && xdo windowsize \"$primary\" 900 620 &&\n"
        "  wait_for 12 start_snapshot_ready \"$primary\" 900 ||\n"
        "  fail 'Could not restore the original owned wide client.'\n\n"
    )
    # Only the temporary fixture receives this hook. Its remaining native
    # tests, exact request ledger and normal close still determine eligibility.
    return replace_once(source, ANCHOR, hook + ANCHOR)


def xdo(*args):
    return subprocess.run(
        ["/usr/bin/xdotool", *args], check=True, timeout=2,
        text=True, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    ).stdout.rstrip("\n")


def verify_client(pid, xid):
    require(xdo("getwindowpid", xid) == pid)
    require(xdo("getactivewindow") == xid and xdo("getwindowfocus", "-f") == xid)
    require(xdo("getwindowname", xid) == "Symul | Start")
    require(xdo("search", "--all", "--onlyvisible", "--pid", pid, "--name", r"^Symul \|") == xid)


def capture_owned(pid, xid, binary, lib, private, requested_width, output):
    # The stock parent has verified the authenticated private Xvfb and Xauthority.
    require(os.geteuid() != 0 and os.geteuid() == os.getuid())
    require(re.fullmatch(r"[1-9][0-9]{0,9}", pid))
    require(re.fullmatch(r"[1-9][0-9]{0,9}", xid) and int(xid) < 2**32)
    require(requested_width in ("900", "320"))
    width = int(requested_width)
    require(re.fullmatch(r":[0-9]{1,6}(?:\.0)?", os.environ.get("DISPLAY", "")))
    profile = Path(private)
    require(profile == profile.resolve(strict=True) and profile.is_dir())
    require(profile.stat().st_uid == os.geteuid() and (profile.stat().st_mode & 0o077) == 0)
    require(re.fullmatch(r"/tmp/symul-concept-chrome-[A-Za-z0-9]+/browser", str(profile)))
    proc = Path("/proc") / pid

    def parent(process):
        return int((process / "stat").read_text().rsplit(")", 1)[1].split()[1])

    # timeout is this helper's parent. The same stock fixture shell owns
    # the timeout and the actual browser child with the verified executable.
    fixture = parent(Path("/proc") / str(os.getppid()))
    require(fixture > 1 and parent(proc) == fixture)
    require(proc.stat().st_uid == os.geteuid())
    exe, runtime = Path(binary), Path(lib).parent
    require(exe.name == "symul" and (proc / "exe").resolve(strict=True) == exe)
    require(Path(lib).name == "libcef.so" and Path(lib).resolve(strict=True) == Path(lib))
    env = (proc / "environ").read_bytes()
    require(0 < len(env) <= 8192 and env.endswith(b"\0"))
    variables = dict(entry.split(b"=", 1) for entry in env[:-1].split(b"\0"))
    expected = {
        b"PATH": b"/usr/bin:/bin",
        b"LC_ALL": b"C.UTF-8",
        b"SYMUL_CHROME_THEME": b"light",
        b"SYMUL_CEF_RESOURCES": os.fsencode(runtime),
        b"LD_LIBRARY_PATH": os.fsencode(runtime),
        b"LD_PRELOAD": os.fsencode(lib),
        b"DISPLAY": os.fsencode(os.environ["DISPLAY"]),
        b"XAUTHORITY": os.fsencode(os.environ["XAUTHORITY"]),
    }
    for name, suffix in (("HOME", "home"), ("TMPDIR", "tmp"), ("XDG_CONFIG_HOME", "config"),
                         ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"),
                         ("XDG_STATE_HOME", "state"), ("XDG_RUNTIME_DIR", "run")):
        expected[name.encode("ascii")] = os.fsencode(profile / suffix)
    require(variables == expected)

    destination = Path(output)
    require(destination == destination.resolve(strict=True) and destination.is_dir())
    require(destination.stat().st_uid == os.geteuid() and (destination.stat().st_mode & 0o077) == 0)
    verify_client(pid, xid)
    rows = owned_pixels(int(xid), width)
    require_start_pixels(rows, width)
    verify_client(pid, xid)
    with (destination / NAMES[width]).open("xb") as handle:
        handle.write(png(rows, width))


def owned_pixels(xid, screen_width):
    x = c.CDLL("libX11.so.6")
    p, w, i, u = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
    x.XOpenDisplay.argtypes, x.XOpenDisplay.restype = [c.c_char_p], p
    x.XCloseDisplay.argtypes = [p]
    x.XGetGeometry.argtypes = [p, w, c.POINTER(w), c.POINTER(i), c.POINTER(i),
                               c.POINTER(u), c.POINTER(u), c.POINTER(u), c.POINTER(u)]
    x.XGetInputFocus.argtypes = [p, c.POINTER(w), c.POINTER(i)]
    x.XGetImage.argtypes, x.XGetImage.restype = [p, w, i, i, u, u, w, i], p
    x.XGetPixel.argtypes, x.XGetPixel.restype = [p, i, i], w
    x.XDestroyImage.argtypes = [p]
    display = x.XOpenDisplay(None)
    require(display)
    try:
        focus, revert = w(), i()
        require(x.XGetInputFocus(display, c.byref(focus), c.byref(revert)) and focus.value == xid)
        root, dx, dy = w(), i(), i()
        width, height, border, depth = u(), u(), u(), u()
        require(x.XGetGeometry(display, xid, *(c.byref(v) for v in (
            root, dx, dy, width, height, border, depth))))
        require(xid != root.value and (width.value, height.value, depth.value) == (screen_width, HEIGHT, 24))
        # Drawable is the exact client, not the root display or a desktop crop.
        image = x.XGetImage(display, xid, 0, 0, screen_width, HEIGHT, w(-1), 2)
        require(image)
        try:
            rows = bytearray()
            for y in range(HEIGHT):
                rows.append(0)
                for x_coord in range(screen_width):
                    pixel = x.XGetPixel(image, x_coord, y)
                    rows.extend(((pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255))
        finally:
            x.XDestroyImage(image)
        return rows
    finally:
        x.XCloseDisplay(display)


def require_start_pixels(rows, width):
    # Independent raster samples supplement the bracketed exact Start OCR.
    row_bytes = 1 + 3 * width
    require(len(rows) == HEIGHT * row_bytes)

    def pixel(x, y):
        i = y * row_bytes + 1 + 3 * x
        return bytes(rows[i:i + 3])

    if width == 900:
        # The third, selected Start row (x8..159, y163..194) must show the
        # candidate's actual rounded face, not the previously flat paint.
        canvas, face = b"\xde\xe1\xe6", b"\xff\xff\xff"
        for y in (163, 194):
            require(all(pixel(x, y) == canvas for x in (*range(8, 13), *range(155, 160))))
            require(all(pixel(x, y) == face for x in range(15, 153)))
        for y in (172, 185):
            require(pixel(8, y) == face and pixel(159, y) == face)
        for top in (83, HEIGHT - 16):
            for y in range(top, top + 8):
                require(all(pixel(x, y) == b"\xde\xe1\xe6" for x in range(160, 168)))
                require(all(pixel(x, y) == b"\xff\xff\xff" for x in range(168, 176)))
    else:
        require(width == 320)
        for y in range(HEIGHT - 16, HEIGHT - 8):
            require(all(pixel(x, y) == b"\xff\xff\xff"
                        for x in (*range(6, 14), *range(294, 302))))


def png(rows, width):
    require(width in NAMES and len(rows) == HEIGHT * (1 + 3 * width))

    def chunk(label, payload):
        return struct.pack(">I", len(payload)) + label + payload + struct.pack(">I", zlib.crc32(label + payload))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">2I5B", width, HEIGHT, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def produce(binary, lib, output):
    scripts = Path(__file__).resolve().parent
    output = Path(output)
    require(output == output.resolve(strict=True) and output.is_dir())
    require(output.stat().st_uid == os.geteuid() and (output.stat().st_mode & 0o077) == 0)
    require(not any(output.iterdir()))
    require(Path(binary).resolve(strict=True) == Path(binary))
    require(Path(lib).resolve(strict=True) == Path(lib))
    fixture = checked_source(scripts / FIXTURE)
    helper = checked_source(scripts / HELPER)
    start_guide = checked_source(scripts / START_GUIDE)
    with tempfile.TemporaryDirectory(prefix="symul-native-shot-", dir=output) as folder:
        isolated = Path(folder)
        staging = isolated / "pair"
        staging.mkdir(mode=0o700)
        (isolated / FIXTURE).write_text(fixture_with_capture(fixture, staging), encoding="utf-8")
        (isolated / HELPER).write_text(helper, encoding="utf-8")
        (isolated / START_GUIDE).write_text(start_guide, encoding="utf-8")
        # Withhold both images unless the ordinary pinned browser finishes its
        # unchanged stock proof and cleans up normally on this private display.
        subprocess.run(["/bin/bash", str(isolated / FIXTURE), binary, lib],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True, timeout=210)
        require({p.name for p in staging.iterdir()} == set(NAMES.values()))
        for width, name in NAMES.items():
            file = staging / name
            require(file.is_file() and not file.is_symlink()
                    and 0 < file.stat().st_size <= 2 * 1024 * 1024)
            with file.open("rb") as handle:
                require(handle.read(24) == b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" + struct.pack(">2I", width, HEIGHT))
        for name in NAMES.values():
            os.link(staging / name, output / name, follow_symlinks=False)
    require({p.name for p in output.iterdir()} == set(NAMES.values()))
    print("Captured the exact native draft Start client at 900x620 and 320x620.")


if __name__ == "__main__":
    os.umask(0o077)
    try:
        if len(sys.argv) == 9 and sys.argv[1] == "--capture-owned":
            capture_owned(*sys.argv[2:])
        else:
            require(len(sys.argv) == 4)
            produce(*sys.argv[1:])
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        raise SystemExit("Native screenshot withheld: a fixture, ownership, or capture check failed.")
