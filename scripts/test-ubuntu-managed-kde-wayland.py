#!/usr/bin/python3 -I
"""Nonpublishing KDE-Wayland witness, only for a disposable active Plasma guest.

An operator or private VM-console driver reads next-action.json, then uses the
normal desktop keyboard for exactly that active, PID-attributed window. No
desktop policies, browser switches, XWayland credentials or global rules change.
"""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
from queue import Empty, Queue
import re
import runpy
import secrets
import stat
import subprocess
import tempfile
from threading import Thread
import time
from types import SimpleNamespace

import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def command(args, *, timeout=12):
    p = subprocess.run(args, text=True, capture_output=True, timeout=timeout)
    require(p.returncode == 0, "A required managed desktop fixture command failed.")
    return p.stdout.strip()


def wait_until(fn, reason, timeout=35):
    limit = time.monotonic() + timeout
    ctx = GLib.MainContext.default()
    while time.monotonic() < limit:
        while ctx.pending():
            ctx.iteration(False)
        proof = fn()
        if proof:
            return proof
        time.sleep(.08)
    raise RuntimeError(reason)


def read_seat():
    require(os.getuid() >= 1000 and os.getuid() == os.geteuid()
            and not set(command(["id", "-Gn"]).split()).intersection({"sudo", "adm", "wheel", "root"}),
            "Run only in the guest's ordinary Plasma account.")
    require(os.environ.get("XDG_SESSION_TYPE") == "wayland"
            and "KDE" in os.environ.get("XDG_CURRENT_DESKTOP", "").split(":"),
            "Require the stock KDE Wayland environment.")
    # Plasma may start the witness from its systemd user manager without
    # XDG_SESSION_ID. A separately bound active logind seat is required either way.
    active_sid = command(["loginctl", "show-seat", "seat0", "--property=ActiveSession", "--value"])
    sid = os.environ.get("XDG_SESSION_ID") or active_sid
    require(sid == active_sid, "The witness session is not the active compositor seat.")
    require(re.fullmatch(r"[A-Za-z0-9]+", sid) is not None, "Require the installed active session ID.")
    keys = ("Active", "Remote", "Class", "Type", "Seat", "Service", "Name")
    info = dict(line.split("=", 1) for line in
                command(["loginctl", "show-session", sid, *[f"--property={key}" for key in keys]]).splitlines())
    require(all(info.get(k) == v for k, v in {
        "Active": "yes", "Remote": "no", "Class": "user", "Type": "wayland", "Seat": "seat0",
        "Service": "sddm-autologin", "Name": "symul-test"}.items()), "Require a real ordinary-user SDDM PAM login on seat0.")
    runtime = Path(f"/run/user/{os.getuid()}")
    name = os.environ.get("WAYLAND_DISPLAY", "")
    if name.startswith(str(runtime) + "/"):
        name = name.removeprefix(str(runtime) + "/")
    require(os.environ.get("XDG_RUNTIME_DIR") == str(runtime)
            and re.fullmatch(r"wayland-(?:[0-9]|[12][0-9]|3[0-2])", name) and runtime.resolve() == runtime,
            "Require a conventional local Wayland session socket.")
    socket = runtime / name
    sb = socket.lstat()
    require(stat.S_ISSOCK(sb.st_mode) and sb.st_uid == os.getuid(), "Compositor socket is not the user-owned native socket.")
    require(re.fullmatch(r":[0-9]+(?:\.[0-9]+)?", os.environ.get("DISPLAY", "")) is not None
            and bool(os.environ.get("XAUTHORITY")),
            "Keep the stock XWayland environment; this is not a Wayland-only override.")
    return info, socket


def connected_wayland_peer(text, pid, socket, compositor_pid):
    # UNIX_DIAG_PEER provides an inode, not a name. In iproute2 netlink
    # output the client peer-address column can therefore be "*". Bind
    # both ends by their reciprocal positive inode pair and owner PIDs.
    browser = set()
    compositor = set()
    for row in text.splitlines():
        fields = row.split(maxsplit=8)
        if (len(fields) != 9 or fields[:2] != ["u_str", "ESTAB"] or not fields[8].startswith("users:(")
                or not all(re.fullmatch(r"[1-9][0-9]*", fields[i]) for i in (5, 7))):
            continue
        local, peer = (int(fields[i]) for i in (5, 7))
        owners = {int(owner) for owner in re.findall(r"\bpid=([1-9][0-9]*),", fields[8])}
        if pid in owners:
            browser.add((local, peer))
        if compositor_pid in owners and fields[4] == str(socket):
            compositor.add((peer, local))
    return bool(browser & compositor)



# The launcher's output is private and may contain host paths. Only emit
# these fixed categories; never pass through text or the environment.
LAUNCH_CLASSES = (
    ("launcher-arguments-or-session", b"Open the packaged browser from your normal user session without arguments."),
    ("launcher-integrity", b"The managed browser files could not be verified."),
    ("launcher-private-profile", b"Could not open a private Symul profile owned by this user."),
    ("launcher-prepare-session", b"Could not prepare the browser session."),
    ("launcher-exec", b"Could not open the installed Symul browser."),
    ("cef-wayland-denied", b"Failed to connect to Wayland display: Permission denied"),
    ("cef-wayland-connection", b"Failed to connect to Wayland display"),
    ("cef-wayland-init", b"Failed to initialize Wayland platform"),
    ("cef-sandbox", b"No usable sandbox"),
    ("cef-init", b"Could not initialize CEF with the sandbox enabled"),
    ("dynamic-loader", b"error while loading shared libraries"),
)


def classify_launch(stream):
    fd = stream.fileno()
    size = os.fstat(fd).st_size
    limit = 16384
    # pread leaves the shared offset alone while the child is still writing.
    chunks = [os.pread(fd, min(size, limit), 0)]
    if size > limit:
        chunks.append(os.pread(fd, 2 * limit, max(0, size - 2 * limit)))
    classes = [kind for kind, token in LAUNCH_CLASSES if any(token in chunk for chunk in chunks)]
    return classes or (["unclassified"] if size else ["empty"])


def profile_diagnostics(env, uid):
    """Describe the launcher's logical profile inputs without exposing paths."""
    home = env.get("HOME", "")
    data = env.get("XDG_DATA_HOME", "")
    if data.startswith("/"):
        default = home.startswith("/") and Path(data) == Path(home) / ".local/share"
        yield "source", "explicit-default-data" if default else "explicit-custom-data", None
        data_dir = Path(data)
        inputs = [("data", data_dir, False)]
    elif home.startswith("/"):
        yield "source", "relative-data-ignored" if data else "home-fallback", None
        home_dir = Path(home)
        local = home_dir / ".local"
        data_dir = local / "share"
        inputs = [("home", home_dir, False), ("local", local, False), ("data", data_dir, False)]
    else:
        yield "home", "missing-or-relative", None
        return
    root = data_dir / "symul-ubuntu-managed"
    inputs += [("managed-root", root, True), ("profile", root / "profile", True)]
    for label, path, private in inputs:
        try:
            info = path.lstat()
        except FileNotFoundError:
            yield label, "missing-after-launch", None
            return
        except PermissionError:
            yield label, "unreadable", None
            return
        except OSError:
            yield label, "stat-failed", None
            return
        mode = stat.S_IMODE(info.st_mode)
        if stat.S_ISLNK(info.st_mode):
            result = "symlink"
        elif not stat.S_ISDIR(info.st_mode):
            result = "not-directory"
        elif info.st_uid != uid:
            result = "wrong-owner"
        elif mode & stat.S_IWOTH:
            result = "other-writable"
        elif mode & stat.S_IWGRP:
            result = "group-writable"
        elif private and mode != 0o700:
            result = "not-private"
        else:
            result = "accepted"
        yield label, result, mode
        if result != "accepted":
            return


class OwnedBrowserProbe:
    """Only an exact owned executable with readable argv can satisfy the gate."""

    def __init__(self, app, launcher, excluded, proc=Path("/proc")):
        self.app = app
        self.launcher = launcher
        self.excluded = excluded
        self.proc = proc
        self.observed = set()

    def find(self):
        matches = []
        for entry in self.proc.iterdir():
            if not entry.name.isdecimal() or int(entry.name) in self.excluded:
                continue
            try:
                if entry.stat().st_uid != os.getuid():
                    continue
                executable = (entry / "exe").readlink()
            except (FileNotFoundError, ProcessLookupError):
                continue
            except PermissionError:
                try:
                    with (entry / "cmdline").open("rb") as handle:
                        argv0 = handle.read(4096).split(b"\0", 1)[0]
                    if argv0 in (os.fsencode(self.app), os.fsencode(self.launcher)):
                        self.observed.add("expected-argv-exe-unreadable")
                except (FileNotFoundError, ProcessLookupError, PermissionError):
                    pass
                continue
            if executable == self.launcher:
                self.observed.add("launcher-image-seen")
            if executable != self.app:
                continue
            try:
                argv = (entry / "cmdline").read_bytes().split(b"\0")
            except (FileNotFoundError, ProcessLookupError):
                self.observed.add("browser-image-disappeared")
                continue
            except PermissionError:
                self.observed.add("browser-argv-unreadable")
                continue
            if not argv[0]:
                self.observed.add("browser-image-exiting")
                continue
            if any(arg.startswith(b"--type=") for arg in argv):
                self.observed.add("browser-child-only")
            else:
                matches.append(int(entry.name))
        require(len(matches) <= 1, "Ambiguous packaged browser main processes.")
        return matches[0] if matches else None

    def report(self, stream):
        categories = classify_launch(stream)
        for label in categories:
            print(f"KDE launch output: {label}", flush=True)
        if "launcher-private-profile" in categories:
            # GIO launches the verified entry without HOME or XDG overrides.
            for stage, result, mode in profile_diagnostics(os.environ, os.getuid()):
                bits = "unknown" if mode is None else f"{mode:04o}"
                print(f"KDE profile input: {stage} {result} mode={bits}", flush=True)
        for label in sorted(self.observed or {"no-matching-image-observed"}):
            print(f"KDE launch process: {label}", flush=True)


class CompositorWindow:
    """Positive KWin-owned surface witness; install nothing on the user's PC."""

    def __init__(self, scratch, pid):
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        owners = (
            "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus")
        self.kwin, = self.call(*owners, "GetNameOwner", "(s)", ("org.kde.KWin",), "(s)")
        actual, = self.call(*owners, "GetConnectionUnixProcessID", "(s)", (self.kwin,), "(u)")
        self.compositor_pid = actual
        program = Path(f"/proc/{actual}/exe").resolve(strict=True)
        require(program == Path("/usr/bin/kwin_wayland") and program.stat().st_uid == 0
                and Path(f"/proc/{actual}").stat().st_uid == os.getuid(),
                "The session bus compositor is not the packaged KWin Wayland binary.")
        self.plugin = "symul-wayland-witness-" + secrets.token_hex(7)
        self.xml = Gio.DBusNodeInfo.new_for_xml(
            '<node><interface name="org.symul.WaylandWitness"><method name="Window">'
            '<arg direction="in" type="s"/></method></interface></node>')
        self.registration = self.bus.register_object(
            "/org/symul/WaylandWitness", self.xml.interfaces[0], self.dispatch, None, None)
        self.state = None
        js = scratch / (self.plugin + ".js")
        with js.open("x", encoding="utf-8") as out:
            out.write(
                "const ownedPid = " + str(pid) + ";\n"
                + "const receiver = " + json.dumps(self.bus.get_unique_name()) + ";\n"
                + """function publish() {
 const selected = workspace.windowList().filter(w => w.pid === ownedPid && w.normalWindow);
 // Qt exposes the QObject class here, not a client-controlled window title.
 const info = selected.length === 1 ? { id: String(selected[0].internalId),
  caption: selected[0].caption, active: selected[0].active,
  native: selected[0].toString().startsWith("KWin::XdgToplevelWindow(") } : { count: selected.length };
 callDBus(receiver, "/org/symul/WaylandWitness", "org.symul.WaylandWitness", "Window", JSON.stringify(info));
}
function connectOwned(w) {
 if (w.pid === ownedPid && w.normalWindow) {
  w.captionChanged.connect(publish);
  w.activeChanged.connect(publish);
 }
}
workspace.windowList().forEach(connectOwned);
workspace.windowAdded.connect(w => {connectOwned(w); publish();});
workspace.windowRemoved.connect(publish);
publish();
""")
        try:
            sid, = self.control("loadScript", "(ss)", (str(js), self.plugin), "(i)")
            require(sid >= 0, "The reviewed read-only compositor probe did not load.")
            self.call(self.kwin, f"/Scripting/Script{sid}", "org.kde.kwin.Script", "run", "()", (), "()")
        except Exception:
            self.bus.unregister_object(self.registration)
            raise

    def call(self, destination, path, interface, name, types, values, output):
        return self.bus.call_sync(destination, path, interface, name, GLib.Variant(types, values),
                                  GLib.VariantType.new(output), Gio.DBusCallFlags.NONE, 8000, None).unpack()

    def control(self, name, types, values, output):
        return self.call(self.kwin, "/Scripting", "org.kde.kwin.Scripting", name, types, values, output)

    def dispatch(self, conn, sender, path, interface, method, params, invocation):
        raw, = params.unpack()
        if sender == self.kwin and method == "Window" and len(raw) <= 512:
            try:
                candidate = json.loads(raw)
            except json.JSONDecodeError:
                candidate = None
            if isinstance(candidate, dict):
                self.state = candidate
        invocation.return_value(GLib.Variant("()", ()))

    def stop(self):
        try:
            unloaded, = self.control("unloadScript", "(s)", (self.plugin,), "(b)")
            require(unloaded, "The disposable compositor fixture could not be unloaded.")
        finally:
            self.bus.unregister_object(self.registration)


def write_action(out, action):
    temp = out / ".pending-action"
    with temp.open("x", encoding="utf-8") as stream:
        json.dump(action, stream, sort_keys=True)
    os.replace(temp, out / "next-action.json")


def phase(name):
    print(f"KDE witness phase: {name}", flush=True)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--disposable-kde-guest", action="store_true")
    cli.add_argument("deb", type=Path)
    cli.add_argument("sha256")
    cli.add_argument("commit")
    cli.add_argument("producer", type=Path)
    cli.add_argument("output", type=Path)
    args = cli.parse_args()
    require(args.disposable_kde_guest and args.output.resolve(strict=True) == args.output
            and args.output.parent == Path.home().resolve() and args.output.name == "wayland-witness"
            and stat.S_IMODE(args.output.stat().st_mode) == 0o700, "Require a private disposable desktop witness directory.")
    require(not any(args.output.iterdir()), "Use a fresh receipt directory.")
    print("KDE witness phase: seat", flush=True)
    seat, socket = read_seat()
    locator = Path(__file__).resolve().parent
    managed = runpy.run_path(str(locator / "test-ubuntu-managed-install.py"))
    native = runpy.run_path(str(locator / "test-linux-user-install.py"))
    sandbox = runpy.run_path(str(locator / "symul_managed_ubuntu_witness.py"))
    phase("policy-baseline")
    policy = managed["read_policy"]("26.04", phase=phase)
    app, cef, metadata, installed, producer = managed["verify_package"](
        SimpleNamespace(distro="26.04", commit=args.commit, sha256=args.sha256, deb=args.deb,
                        candidate_receipt=args.producer), phase=phase)
    desktop = managed["DESKTOP"]
    phase("profile")
    profile = Path.home() / ".local/share/symul-ubuntu-managed/profile"
    require(not profile.exists(), "An installed browser profile already exists in this disposable account.")
    token = secrets.token_hex(12)
    page = f"/{token}/first"
    revisit = f"/{token}/reopen"
    title = "Symul KDE Wayland " + token
    cookie = "symul_kde_witness=" + token
    challenge = sandbox["LoopbackWorkerChallenge"](token, cookie)
    receipts = Queue()

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if challenge.handle(self, "GET"):
                return
            if self.path not in (page, "/js" + page, revisit, "/js" + revisit):
                self.send_error(404)
                return
            receipts.put((self.path, self.headers.get("Cookie")))
            self.send_response(204 if self.path.startswith("/js/") else 200)
            self.send_header("Cache-Control", "no-store")
            if not self.path.startswith("/js/"):
                self.send_header("Content-Type", "text/html; charset=utf-8")
            if self.path == page:
                self.send_header("Set-Cookie", f"{cookie}; Max-Age=3600; HttpOnly; Path=/")
            self.end_headers()
            if not self.path.startswith("/js/"):
                self.wfile.write(("<title>" + title + "</title>").encode()
                                 + challenge.page_script())

        def do_POST(self):
            if not challenge.handle(self, "POST"):
                self.send_error(404)

        def log_message(self, *args):
            pass

    witnesses = []
    profile_id = None

    def receipt(timeout):
        try:
            return receipts.get(timeout=timeout)
        except Empty as error:
            raise TimeoutError("No exact browser or JavaScript loopback receipt.") from error

    seen = set()
    phase("loopback")
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        # Never signal ready before every independent package check and binding.
        (args.output / "preflight-ready").touch(exist_ok=False)
        for session, path in enumerate((page, revisit), 1):
            # The same desktop entry launched by the normal KDE menu, not an
            # unconfined path or a backend command-line override.
            # GIO returns after spawn, but its browser child can inherit both
            # fds. A captured PIPE would block communicate() until it exits.
            print(f"KDE witness phase: launch-{session}", flush=True)
            probe = OwnedBrowserProbe(app, managed["LAUNCHER"], seen)
            with tempfile.TemporaryFile(dir=args.output) as launch_output:
                try:
                    started = subprocess.run(["/usr/bin/gio", "launch", str(desktop)], timeout=12,
                                             stdout=launch_output, stderr=launch_output)
                    require(started.returncode == 0, "The exact installed Applications entry failed to launch.")
                    print(f"KDE witness phase: browser-pid-{session}", flush=True)
                    pid = wait_until(probe.find, "The managed desktop entry did not open a browser process.")
                except (RuntimeError, subprocess.TimeoutExpired):
                    probe.report(launch_output)
                    raise
            seen.add(pid)
            view = CompositorWindow(args.output, pid)
            try:
                def active_window():
                    data = view.state or {}
                    return data.get("id") if data.get("active") is True and data.get("native") is True else None

                print(f"KDE witness phase: active-window-{session}", flush=True)
                window = wait_until(active_window, "No exact active KWin top-level for the managed browser.")
                print(f"KDE witness phase: socket-{session}", flush=True)
                wait_until(lambda: connected_wayland_peer(command(["ss", "-xHnp"]), pid, socket, view.compositor_pid),
                           "No direct established native Wayland socket for the owned browser.")
                write_action(args.output, {"sequence": 2 * session - 1, "action": "navigate-active-browser",
                                          "url": f"http://127.0.0.1:{server.server_port}{path}"})
                expected = (path, None if path == page else cookie)
                require(receipt(55) == expected, "The owned browser did not witness the expected cookie.")
                wait_until(lambda: (view.state or {}).get("id") == window
                           and title in (view.state or {}).get("caption", ""),
                           "KWin did not show the exact synthetic browser title.")
                require(receipt(15) == ("/js" + path, cookie), "Loopback JavaScript did not execute.")
                actual_profile_id = managed["owned_profile"](profile)
                if profile_id is None:
                    profile_id = actual_profile_id
                else:
                    require(profile_id == actual_profile_id, "The ordinary profile identity changed on reopen.")
                challenge_phase = "first" if path == page else "reopen"
                witnesses.append(sandbox["capture_process_witness"](
                    pid, app, cef, f"symul-managed-{args.commit}",
                    lambda step, count: challenge.drive(challenge_phase, step, count)))
                challenge.complete(challenge_phase)
                require(active_window() == window, "The active browser changed before normal close.")
                targets = {child for child, _ in native["descendants"](pid)} | {pid}
                write_action(args.output, {"sequence": 2 * session, "action": "close-active-browser-normally"})
                wait_until(lambda: (view.state or {}).get("count") == 0
                           and all(not Path(f"/proc/{p}").exists() for p in targets),
                           "The exact owned window or browser tree did not close naturally.", timeout=55)
            finally:
                view.stop()
    (args.output / "next-action.json").unlink()
    require(len(witnesses) == 2 and managed["read_policy"]("26.04") == policy,
            "Global policy changed or the positive native CEF witness is missing.")
    with (args.output / "kde-wayland.json").open("x", encoding="utf-8") as out:
        json.dump({"schema": 1, "tested_commit": args.commit, "deb_sha256": args.sha256,
                   "producer_sha256": producer, "version": metadata["Version"], "seat": seat,
                   "desktop_entry": True, "kwin_wayland_socket_and_owned_window": True,
                   "loopback_javascript": True, "exact_profile_reopen_cookie": True, "normal_close": True,
                   "sandbox": witnesses, "stock_policy_unchanged": True}, out, sort_keys=True)
        out.write("\n")


if __name__ == "__main__":
    try:
        main()
    except (Exception, SystemExit) as error:
        print(f"KDE witness failure: {type(error).__name__}", flush=True)
        raise
