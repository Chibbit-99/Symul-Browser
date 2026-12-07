#!/usr/bin/env python3
"""Read-only candidate classifier for a disposable Symul Xvfb fixture. Never sends input."""
from collections import deque
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import time

ACC = "org.a11y.atspi.Accessible"
COMP = "org.a11y.atspi.Component"
ROOT = "/org/a11y/atspi/accessible/root"
REGISTRY = ("org.a11y.atspi.Registry", ROOT)
BUS = ("org.freedesktop.DBus", "/org/freedesktop/DBus")
PROPS = "org.freedesktop.DBus.Properties"

def finish(code):
    print(code, flush=True)
    raise SystemExit(0 if code.endswith("SEMANTICS_ONLY_NO_CLICK") or code in (
        "BODY_ROOT_PIXEL_AND_OWNER", "FIELD_ROOT_PIXEL_AND_OWNER", "EXACT_NATIVE_ADDRESS_FOCUSED",
        "PRIVATE_DISPLAY_PROVED") else 2)

def checked(condition):
    if not condition:
        raise ValueError("fixture boundary")

def process(pid):
    p = Path("/proc") / str(pid)
    checked(pid > 1 and p.stat().st_uid == os.geteuid())
    return p

def args(pid):
    raw = (process(pid) / "cmdline").read_bytes()
    checked(0 < len(raw) <= 8192 and raw.endswith(b"\0"))
    return raw[:-1].split(b"\0")

def parent(pid):
    return int((process(pid) / "stat").read_text().rsplit(")", 1)[1].split()[1])

def private(work, pid):
    uid = os.geteuid()
    checked(uid != 0 and uid == os.getuid() and os.getegid() == os.getgid())
    checked(work.is_dir() and work.stat().st_uid == uid and stat.S_IMODE(work.stat().st_mode) == 0o700)
    checked(work.is_relative_to(Path("/tmp")) and work != Path("/tmp"))
    auth = Path(os.environ["XAUTHORITY"]).resolve(strict=True)
    checked(auth.is_relative_to(work) and auth.is_file() and auth.stat().st_uid == uid)
    checked(not auth.stat().st_mode & 0o077)
    display = os.environ["DISPLAY"]
    checked(bool(re.fullmatch(r":[0-9]{1,6}(?:\.0)?", display)))
    display = display.split(".")[0].encode("ascii")
    session_socket = work / "session"
    connection = os.environ["DBUS_SESSION_BUS_ADDRESS"]
    checked(connection.split(",guid=", 1)[0] == f"unix:path={session_socket}" and ";" not in connection)
    checked(session_socket.stat().st_uid == uid and stat.S_ISSOCK(session_socket.stat().st_mode))
    checked(not os.environ.get("AT_SPI_BUS_ADDRESS"))
    if pid is not None:
        checked((process(pid) / "exe").resolve(strict=True).name == "symul")
    # Reuse the same authenticated xvfb-run ancestry model as the bookmark fixture.
    a = os.getppid()
    for _ in range(5):
        argv = args(a)
        if any(Path(os.fsdecode(x)).name == "xvfb-run" for x in argv[:2]):
            children = (process(a) / "task" / str(a) / "children").read_text().split()
            checked(len(children) <= 16)
            matches = []
            for child in children:
                try:
                    argv = args(int(child))
                except FileNotFoundError:
                    continue
                opts = tuple(zip(argv, argv[1:]))
                if (Path(os.fsdecode(argv[0])).name == "Xvfb" and display in argv
                    and b"-listen" not in argv and (b"-nolisten", b"tcp") in opts
                    and [Path(os.fsdecode(v)).resolve(strict=True) for f, v in opts if f == b"-auth"] == [auth]):
                    matches.append(child)
            checked(len(matches) == 1)
            return connection
        a = parent(a)
    raise ValueError("private Xvfb ancestry")

def cmd(program, *argv):
    out = subprocess.run(["/usr/bin/" + program, *argv], stdin=subprocess.DEVNULL,
                         stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=1, check=True,
                         env={**os.environ, "LC_ALL": "C"}).stdout
    checked(len(out) < 16384)
    return out.decode("utf-8", "strict")

def xprop(xid, *parts):
    return cmd("xprop", "-id", hex(xid), *parts)

def rootids(atom):
    return tuple(int(n, 16) for n in re.findall(r"0x[0-9a-fA-F]+", cmd("xprop", "-root", atom)))

def xrect(xid, pid):
    prop = xprop(xid, "_NET_WM_PID")
    checked(re.fullmatch(r"_NET_WM_PID\(CARDINAL\) = " + str(pid) + r"\n", prop))
    info = cmd("xwininfo", "-id", hex(xid))
    checked("Map State: IsViewable" in info)
    box = tuple(int(re.search(r"(?m)^\s*" + key + r":\s*(-?\d+)", info)[1])
                for key in ["Absolute upper-left X", "Absolute upper-left Y", "Width", "Height"])
    checked(0 <= box[0] <= 16384 and 0 <= box[1] <= 16384 and 0 < box[2] <= 4096 and 0 < box[3] <= 4096)
    return box

def inside(inner, outer):
    x, y, w, h = inner
    a, b, c, d = outer
    return w > 0 and h > 0 and a <= x and b <= y and x + w <= a + c and y + h <= b + d

def apart(a, b):
    x, y, w, h = a
    u, v, ww, hh = b
    return x + w <= u or u + ww <= x or y + h <= v or v + hh <= y

def observed(session_address, pid, owner, sibling, token, port, address_only=False):
    import gi
    from gi.repository import Gio, GLib

    flags = Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION
    def connect(address):
        return Gio.DBusConnection.new_for_address_sync(address, flags, None, None)

    session = connect(session_address)

    def call(connection, ref, iface, method, sig=None, data=()):
        return connection.call_sync(ref[0], ref[1], iface, method, GLib.Variant(sig, data) if sig else None,
                                    None, Gio.DBusCallFlags.NO_AUTO_START, 300, None).unpack()

    try:
        address, = call(session, ("org.a11y.Bus", "/org/a11y/bus"), "org.a11y.Bus", "GetAddress")
        checked(re.match(r"^unix:(?:path|abstract)=[^;\n]+$", address))
        ax = connect(address)
        def get(ref, method, iface=ACC, sig=None, data=()):
            return call(ax, ref, iface, method, sig, data)
        def prop(ref, name):
            return get(ref, "Get", PROPS, "(ss)", (ACC, name))[0]
        def children(ref):
            nodes = tuple(tuple(el) for el in get(ref, "GetChildren")[0])
            checked(len(nodes) <= 32)
            return nodes
        def role(ref):
            return get(ref, "GetRoleName")[0]
        def rect(ref):
            return tuple(get(ref, "GetExtents", COMP, "(u)", (0,))[0])
        def walk(root, skip_docs=True):
            q = deque(children(root))
            seen = {root}
            while q:
                node = q.popleft()
                if node in seen:
                    continue
                seen.add(node)
                checked(len(seen) <= 96 and node[0] == root[0] and node[1] != ROOT)
                kind = role(node)
                if skip_docs and ("document" in kind or kind in ("embedded", "web")):
                    continue
                yield node, kind
                q.extend(children(node))
        roots = children(REGISTRY)
        apps = [r for r in roots if r[1] == ROOT and re.fullmatch(r":[0-9.]+", r[0]) and
                get(BUS, "GetConnectionUnixProcessID", "org.freedesktop.DBus", "(s)", (r[0],))[0] == pid]
        checked(len(apps) == 1)
        app = apps[0]
    except (GLib.Error, ValueError):
        finish("NO_GO_PRIVATE_AX_BRIDGE")

    base_stack = rootids("_NET_CLIENT_LIST_STACKING")
    bounds, sibling_bounds = xrect(owner, pid), xrect(sibling, pid)
    checked(owner != sibling and owner in base_stack and sibling in base_stack and apart(bounds, sibling_bounds))
    target_title = "Symul | SYMUL-UNLOAD-" + token
    def exact(name, box):
        found = [r for r in children(app) if r[0] == app[0] and role(r) in ("frame", "window")
                 and prop(r, "Name") == name and rect(r) == box]
        checked(len(found) == 1)
        return found[0]
    checked(f'_NET_WM_NAME(UTF8_STRING) = "{target_title}"\n' == xprop(owner, "_NET_WM_NAME"))
    checked('_NET_WM_NAME(UTF8_STRING) = "Symul | Start"\n' == xprop(sibling, "_NET_WM_NAME"))
    owner_ax = exact(target_title, bounds)
    peer_ax = exact("Symul | Start", sibling_bounds)
    checked(owner_ax != peer_ax and rootids("_NET_ACTIVE_WINDOW") == (owner,))
    def includes_owner(ref):
        for _ in range(12):
            ref = tuple(prop(ref, "Parent"))
            if ref == owner_ax:
                return True
            if ref == peer_ax or ref[0] != app[0] or ref[1] in (ROOT, "/org/a11y/atspi/null"):
                return False
        return False

    route = "armed-source" if address_only else "probe-only"
    expected_text = f"http://127.0.0.1:{port}/{route}"

    def focused_address():
        # Chromium's actual native field is named Address by src/linux/navigation.rs.
        # Exclude loaded web documents and all modal candidates from authority.
        if rootids("_NET_ACTIVE_WINDOW") != (owner,) or rootids("_NET_CLIENT_LIST_STACKING") != base_stack:
            return None
        native = list(walk(owner_ax))
        if any(kind in ("dialog", "alert", "alert dialog") for _, kind in native):
            return None
        candidates = [node for node, kind in native if kind in ("text", "entry") and prop(node, "Name") == "Address"]
        if len(candidates) != 1:
            return None
        field = candidates[0]
        bits, = get(field, "GetState")
        # AT-SPI stable state indices: editable 7, enabled 8, focused 12,
        # sensitive 24, showing 25. FOCUSED is specifically the native control.
        required = sum(1 << i for i in (7, 8, 12, 24, 25))
        if not bits or bits[0] & required != required or not includes_owner(field):
            return None
        text, = get(field, "GetText", "org.a11y.atspi.Text", "(ii)", (0, -1))
        field_rect = rect(field)
        if text != expected_text or not inside(field_rect, bounds):
            return None
        if xrect(owner, pid) != bounds or xrect(sibling, pid) != sibling_bounds:
            return None
        return field, field_rect

    first = focused_address()
    time.sleep(0.10)
    if first is None or focused_address() != first:
        finish("NO_GO_EXACT_NATIVE_ADDRESS")
    if address_only:
        finish("EXACT_NATIVE_ADDRESS_FOCUSED")
    print("BASELINE_EXACT_AX_ADDRESS_NO_CLICK", flush=True)

    def read_candidate():
        active, = rootids("_NET_ACTIVE_WINDOW")
        if active == sibling or (active != owner and active in base_stack):
            return None
        seen = [(n, k) for n, k in walk(owner_ax)
                if k in ("dialog", "alert", "alert dialog") and prop(n, "Name") == "Leave site?"]
        if len(seen) != 1:
            return None
        dialog = seen[0][0]
        if not includes_owner(dialog):
            return None
        surface = xrect(active, pid)
        if active != owner:
            transients = tuple(int(n, 16) for n in re.findall(
                r"0x[0-9a-fA-F]+", xprop(active, "WM_TRANSIENT_FOR")))
            if transients not in ((), (owner,)):
                return None
        if xrect(owner, pid) != bounds or xrect(sibling, pid) != sibling_bounds:
            return None
        drect = rect(dialog)
        if not inside(drect, surface):
            return None
        named = [(n, k, prop(n, "Name")) for n, k in walk(dialog)]
        if not any(label == "Changes you made may not be saved." and kind in ("label", "static", "text")
                   for _, kind, label in named):
            return None
        stay = [n for n, k, label in named if k in ("push button", "button") and label in ("Cancel", "Stay")]
        leave = [n for n, k, label in named if k in ("push button", "button") and label == "Leave"]
        if len(stay) != 1 or len(leave) != 1:
            return None
        sr, lr = rect(stay[0]), rect(leave[0])
        if not (inside(sr, drect) and inside(lr, drect) and apart(sr, lr)):
            return None
        if rootids("_NET_ACTIVE_WINDOW") != (active,):
            return None
        return (active, dialog, drect, sr, lr)

    deadline = time.monotonic() + 10
    previous = None
    while time.monotonic() < deadline:
        try:
            current = read_candidate()
        except (GLib.Error, ValueError, TypeError, subprocess.SubprocessError):
            current = None
        if current is not None and current == previous:
            # This is not a paint check, independent hit proof or input authorization.
            finish("EXACT_AURA_PARENT_SEMANTICS_ONLY_NO_CLICK")
        previous = current
        time.sleep(0.15)
    finish("NO_GO_EXACT_NATIVE_OWNER_OR_CONTROLS")

def paint_guard(pid, owner, sibling=None):
    # The lower synthetic body patch is inert; field input needs the exact sibling too.
    body = sibling is None
    import ctypes as c
    xlib = c.CDLL("libX11.so.6")
    p, w, i, u = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
    ip, wp, up = c.POINTER(i), c.POINTER(w), c.POINTER(u)
    sigs = {
        "XOpenDisplay": ([c.c_char_p], p), "XCloseDisplay": ([p], i),
        "XDefaultRootWindow": ([p], w),
        "XQueryPointer": ([p, w, wp, wp, ip, ip, ip, ip, up], i),
        "XGetImage": ([p, w, i, i, u, u, w, i], p),
        "XGetPixel": ([p, i, i], w), "XDestroyImage": ([p], i),
    }
    for name, (t, r) in sigs.items():
        fn = getattr(xlib, name)
        fn.argtypes, fn.restype = t, r
    a = xrect(owner, pid)
    if body:
        checked(a[2:] == (720, 620) and rootids("_NET_CLIENT_LIST_STACKING") == (owner,))
    else:
        b = xrect(sibling, pid)
        checked(owner != sibling and apart(a, b))
    checked(rootids("_NET_ACTIVE_WINDOW") == (owner,))
    display = xlib.XOpenDisplay(None)
    checked(display)
    try:
        root = xlib.XDefaultRootWindow(display)
        xid = root
        want = (a[0] + a[2] // 2, a[1] + (530 if body else 350))
        found = False
        for _ in range(12):
            reply, child, rx, ry, wx, wy, mask = w(), w(), i(), i(), i(), i(), u()
            checked(xlib.XQueryPointer(display, xid, c.byref(reply), c.byref(child),
                                     c.byref(rx), c.byref(ry), c.byref(wx), c.byref(wy), c.byref(mask)))
            checked(reply.value == root and (rx.value, ry.value) == want)
            if xid == owner:
                found = True
                break
            if not child.value:
                break
            xid = child.value
        checked(found and inside((want[0] - 2, want[1] - 2, 5, 5), a))
        image = xlib.XGetImage(display, root, want[0] - 2, want[1] - 2, 5, 5, ~0, 2)
        checked(image)
        try:
            color = 0x215A86 if body else 0x2B806B
            checked(all(xlib.XGetPixel(image, col, row) == color for col in range(5) for row in range(5)))
        finally:
            xlib.XDestroyImage(image)
    finally:
        xlib.XCloseDisplay(display)
    checked(rootids("_NET_ACTIVE_WINDOW") == (owner,) and xrect(owner, pid) == a)
    if body:
        checked(rootids("_NET_CLIENT_LIST_STACKING") == (owner,))
        finish("BODY_ROOT_PIXEL_AND_OWNER")
    checked(xrect(sibling, pid) == b)
    finish("FIELD_ROOT_PIXEL_AND_OWNER")


if __name__ == "__main__":
    try:
        if len(sys.argv) == 3 and sys.argv[1] == "display-only":
            private(Path(sys.argv[2]).resolve(strict=True), None)
            finish("PRIVATE_DISPLAY_PROVED")
        checked(len(sys.argv) in (6, 7, 8))
        work = Path(sys.argv[1]).resolve(strict=True)
        checked(sys.argv[2].isascii() and sys.argv[2].isdigit())
        pid = int(sys.argv[2])
        owner = int(sys.argv[3], 0)
        checked(0 < owner <= 0xffffffff)
        address = private(work, pid)
        if len(sys.argv) == 6:
            checked(sys.argv[5] == "body" and re.fullmatch(r"[a-f0-9]{12}", sys.argv[4]))
            mode = "body"
        else:
            sibling = int(sys.argv[4], 0)
            token = sys.argv[5]
            checked(0 < sibling <= 0xffffffff and re.fullmatch(r"[a-f0-9]{12}", token))
            mode = sys.argv[6]
            if len(sys.argv) == 8:
                checked(mode == "address")
                port = sys.argv[7]
            else:
                checked(mode not in ("body", "address"))
                port = mode
            if mode != "field":
                checked(port.isascii() and port.isdigit() and 0 < int(port) <= 65535)
    except Exception:
        finish("NO_GO_PRIVATE_FIXTURE")
    try:
        if mode == "body":
            paint_guard(pid, owner)
        elif mode == "field":
            paint_guard(pid, owner, sibling)
        else:
            observed(address, pid, owner, sibling, token, int(port), address_only=mode == "address")
    except Exception:
        finish("NO_GO_BASELINE_OR_PROTOCOL")
