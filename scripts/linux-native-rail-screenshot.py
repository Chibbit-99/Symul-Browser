#!/usr/bin/env python3
"""One-shot screenshot from the exact main native rail fixture, never a user profile."""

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

WIDTH, HEIGHT = 900, 620
FIXTURE = "linux-concept-native-chrome-fixture.sh"
HELPER = "linux-offline-x11-ready.py"
BLOBS = {
    FIXTURE: "0a4660ab8ec4a4fea3dfe61868b3ba7cb35faaf1",
    HELPER: "8c015722c4a8f43ece84512565bf9eeb2183bb6a",
}
ANCHOR = "phase='actual rail click and keyboard select existing views without a reload'"
KIND = "rail-900.png"
CARD = (
    '<main style="position:absolute;top:92px;left:10%;right:10%;max-width:540px;'
    'box-sizing:border-box;margin:auto;padding:34px 38px;background:#f8fbfa;'
    'border:1px solid #dbeae4;border-radius:20px;color:#123c2d;'
    'font:17px/1.5 system-ui,sans-serif">'
    '<div style="font-size:12px;color:#28634e;letter-spacing:.14em">'
    'SYMUL &nbsp; / &nbsp; INTERFACE PREVIEW</div>'
    '<h1 style="font-size:37px;margin:9px 0 8px;line-height:1.1">Cedar Page</h1>'
    '<p style="margin:0;color:#3e6054">A synthetic page served only over loopback. '
    'The three browser tabs and vertical rail are live.</p></main>'
)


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
        sys.executable, "-I", "-B", Path(__file__).resolve(), "--capture-owned"
    ))
    hook = (
        "phase='capture exactly one fixture-owned rendered client'\n"
        "owns_wm && at \"$primary\" && title \"$primary\" 'Cedar Page' && requests_exact ||\n"
        "  diagnostic_failure 'Capture ownership or exact loopback ledger not verified.'\n"
        f"timeout -k 1s 10s {command} \"$browser\" \"$primary\" \"$binary\" \"$private\" "
        f"{shlex.quote(str(output))} || fail 'Owned 900px capture failed.'\n"
        "owns_wm && at \"$primary\" && title \"$primary\" 'Cedar Page' && requests_exact ||\n"
        "  diagnostic_failure 'Capture ownership or exact loopback ledger changed.'\n\n"
    )
    source = replace_once(source, ANCHOR, hook + ANCHOR)
    # Only Cedar receives static synthetic copy. The measured edge/OCR patches
    # stay exactly as in the main fixture, and the original CSP stays in force.
    anchor = '        body = f"""<!doctype html>'
    source = replace_once(source, anchor, f"        card = {CARD!r} if title == 'Cedar Page' else ''\n" + anchor)
    return replace_once(source, '<body tabindex="0"><script>', '<body tabindex="0">{card}<script>')


def xdo(*args):
    return subprocess.run(
        ["/usr/bin/xdotool", *args], check=True, timeout=2,
        text=True, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    ).stdout.rstrip("\n")


def verify_client(pid, xid):
    require(xdo("getwindowpid", xid) == pid)
    require(xdo("getactivewindow") == xid and xdo("getwindowfocus", "-f") == xid)
    require(xdo("getwindowname", xid) == "Symul | Cedar Page")
    require(xdo("search", "--all", "--onlyvisible", "--pid", pid, "--name", r"^Symul \|") == xid)


def capture_owned(pid, xid, binary, private, output):
    # The parent fixture has verified the matching Xvfb and Xauthority already.
    # Recheck the exact launched executable, its disposable env and client.
    require(os.geteuid() != 0 and re.fullmatch(r"[1-9][0-9]{0,9}", pid))
    require(re.fullmatch(r"[1-9][0-9]{0,9}", xid) and int(xid) < 2**32)
    require(re.fullmatch(r":[0-9]{1,6}(?:\.0)?", os.environ.get("DISPLAY", "")))
    profile = Path(private)
    require(profile == profile.resolve() and profile.is_dir() and profile.stat().st_uid == os.geteuid())
    require(re.fullmatch(r"/tmp/symul-concept-chrome-[A-Za-z0-9]+/browser", str(profile)))
    proc = Path("/proc") / pid

    def parent(process):
        return int((process / "stat").read_text().rsplit(")", 1)[1].split()[1])

    # timeout is the helper's direct parent; the ordinary fixture shell owns
    # both that timeout and the exact browser child it started.
    fixture = parent(Path("/proc") / str(os.getppid()))
    require(fixture > 1 and parent(proc) == fixture)
    require(proc.stat().st_uid == os.geteuid())
    require(Path(binary).name == "symul" and (proc / "exe").resolve(strict=True) == Path(binary))
    env = (proc / "environ").read_bytes()
    require(len(env) <= 8192)
    variables = dict(entry.split(b"=", 1) for entry in env.split(b"\0") if b"=" in entry)
    for name, suffix in (("HOME", "home"), ("TMPDIR", "tmp"), ("XDG_CONFIG_HOME", "config"),
                         ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"),
                         ("XDG_STATE_HOME", "state"), ("XDG_RUNTIME_DIR", "run")):
        require(variables.get(name.encode()) == os.fsencode(profile / suffix))
    for name in ("DISPLAY", "XAUTHORITY"):
        require(variables.get(name.encode()) == os.fsencode(os.environ[name]))
    destination = Path(output)
    require(destination.name == KIND and destination.parent == destination.parent.resolve())
    require(destination.parent.stat().st_uid == os.geteuid()
            and (destination.parent.stat().st_mode & 0o077) == 0)
    verify_client(pid, xid)
    rows = owned_pixels(int(xid))
    verify_client(pid, xid)
    with destination.open("xb") as handle:
        handle.write(png(rows))


def owned_pixels(xid):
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
        require(xid != root.value and (width.value, height.value, depth.value) == (WIDTH, HEIGHT, 24))
        # Drawable is the exact client, not the root display or a desktop crop.
        image = x.XGetImage(display, xid, 0, 0, WIDTH, HEIGHT, w(-1), 2)
        require(image)
        try:
            rows = bytearray()
            for y in range(HEIGHT):
                rows.append(0)
                for x_coord in range(WIDTH):
                    pixel = x.XGetPixel(image, x_coord, y)
                    rows.extend(((pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255))
        finally:
            x.XDestroyImage(image)
        return rows
    finally:
        x.XCloseDisplay(display)


def png(rows):
    require(len(rows) == HEIGHT * (1 + 3 * WIDTH))

    def chunk(label, payload):
        return struct.pack(">I", len(payload)) + label + payload + struct.pack(">I", zlib.crc32(label + payload))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">2I5B", WIDTH, HEIGHT, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def produce(binary, lib, output):
    scripts = Path(__file__).resolve().parent
    output = Path(output)
    require(output.name == "symul-ui-900.png" and output.parent == output.parent.resolve())
    require(output.parent.is_dir() and output.parent.stat().st_uid == os.geteuid())
    require(not output.exists())
    fixture = checked_source(scripts / FIXTURE)
    helper = checked_source(scripts / HELPER)
    with tempfile.TemporaryDirectory(prefix="symul-native-shot-", dir=output.parent) as folder:
        isolated = Path(folder)
        staging = isolated / KIND
        (isolated / FIXTURE).write_text(fixture_with_capture(fixture, staging), encoding="utf-8")
        (isolated / HELPER).write_text(helper, encoding="utf-8")
        # Full stock fixture still runs its normal close and exact request
        # ledger checks. Don't publish even a captured image if those fail.
        subprocess.run(["/bin/bash", str(isolated / FIXTURE), binary, lib],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True, timeout=210)
        require(staging.is_file() and not staging.is_symlink()
                and 0 < staging.stat().st_size <= 2 * 1024 * 1024)
        with staging.open("rb") as handle:
            require(handle.read(8) == b"\x89PNG\r\n\x1a\n")
        os.link(staging, output, follow_symlinks=False)
    print("Captured native Symul rail at 900x620; three synthetic tabs and normal close verified.")


if __name__ == "__main__":
    os.umask(0o077)
    try:
        if len(sys.argv) == 7 and sys.argv[1] == "--capture-owned":
            capture_owned(*sys.argv[2:])
        else:
            require(len(sys.argv) == 4)
            produce(*sys.argv[1:])
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        raise SystemExit("Native screenshot withheld: a fixture, ownership, or capture check failed.")
