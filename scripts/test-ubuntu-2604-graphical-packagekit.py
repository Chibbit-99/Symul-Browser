#!/usr/bin/python3 -I
"""Optional real Ubuntu 26.04 LightDM/Xorg/PackageKit guest witness.

Only runs from the isolated ordinary user's authenticated desktop session as
the continuation of the pinned phase-one QEMU seat fixture. Uses the existing
0.0.2 prerelease as disposable install data. It does not publish anything.
"""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
from queue import Queue
import re
import runpy
import secrets
import stat
import subprocess
import tempfile
from threading import Thread
import time
from types import SimpleNamespace

TAG = "v0.0.2-linux-universal"
VERSION = "0.0.2~test-1~ubuntu26.04"
SOURCE = "bd242921136aff98cea286c950a6112916cb8f48"
DEB_SHA = "c22166560bbf3c4bce0e5ee49939fb8fec9b3fda782c661e9ff643be0ff8c49a"
DEB_SIZE = 382328062
DEB_NAME = "symul-0.0.2-ubuntu-26.04-amd64.deb"
PRODUCER_SHA = "735fee76a6db84b678e82ee3d765ab8816c026d5af4e742c902f9876c3a7b4bf"
SERVICE = "org.freedesktop.PackageKit"
TRANS = SERVICE + ".Transaction"
BUS = "org.freedesktop.DBus"
MONITOR = Path("/run/symul-graphical-witness/packagekit.jsonl")
BINARY = "Symul-Launcher-x86_64.AppImage"
SYSTEM_PACKAGE = "symul-ubuntu-managed"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def command(args, *, stdin=None, timeout=15):
    result = subprocess.run(args, input=stdin, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            check=False, timeout=timeout)
    require(result.returncode == 0, f"Isolated witness command failed: {args[0]}.")
    return result.stdout.decode().strip()


def quiet_digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def installed_version():
    result = subprocess.run(["/usr/bin/dpkg-query", "-W", "-f=${Status}\n${Architecture}\n${Version}\n",
                             SYSTEM_PACKAGE], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                            text=True, check=False, timeout=6)
    if result.returncode == 1 and not result.stdout.strip():
        return None
    lines = result.stdout.splitlines()
    require(result.returncode == 0 and len(lines) == 3 and lines[:2] == ["install ok installed", "amd64"],
            "Unexpected dpkg Symul package or intermediate state.")
    return lines[2]


def agent_pid():
    pids = [int(item) for item in command(["pgrep", "-u", str(os.getuid()), "-x", "xfce-polkit"]).split()]
    require(len(pids) == 1, "Expected a single ordinary-user XFCE Polkit agent.")
    exe = Path(f"/proc/{pids[0]}/exe").resolve(strict=True)
    require(exe.name == "xfce-polkit" and exe.stat().st_uid == 0 and not exe.stat().st_mode & 0o022
            and command(["dpkg-query", "-S", str(exe)]).split(": ", 1)[0] == "xfce-polkit",
            "Polkit prompt owner is not the distro-packaged agent.")
    return pids[0]


def wait_agent(helper, pid):
    roles = helper["Atspi"].Role

    def find():
        frames = []
        for app in helper["tree_applications"]():
            if app.get_process_id() != pid:
                continue
            frames.extend(w for w in helper["tree"](app) if w.get_name() == "Authentication required"
                          and w.get_role() in (roles.DIALOG, roles.FRAME) and helper["showing"](w))
        require(len(frames) <= 1, "Ambiguous native authentication dialogs.")
        return frames[0] if frames else None

    return helper["wait"](find, "Stock visible Polkit authentication dialog did not appear.", timeout=540)


def reply_agent(helper, dialog, pid, *, allow, password=None):
    roles = helper["Atspi"].Role
    x = helper["x"]
    states = helper["Atspi"].StateType

    def active():
        return int(x("getwindowpid", x("getactivewindow"))) == pid and helper["showing"](dialog)

    helper["wait"](active, "Native Polkit dialog is not active.", timeout=10)
    label = "Allow" if allow else "Deny"
    control = helper["button"](dialog, label)
    if allow:
        selectors = [node for node in helper["tree"](dialog)
                     if node.get_role() == roles.COMBO_BOX and helper["showing"](node)]
        require(len(selectors) == 1, "Not one stock Polkit identity selector.")
        identity = selectors[0].get_selection_iface().get_selected_child(0)
        require(identity is not None and any(node.get_name() == "ubuntu" for node in [identity, *helper["tree"](identity)]),
                "Refusing to send the synthetic administrator password to a different identity.")
        fields = [node for node in helper["tree"](dialog) if node.get_role() == roles.PASSWORD_TEXT
                  and helper["showing"](node) and helper["has"](node, states.FOCUSED)]
        require(len(fields) == 1 and isinstance(password, bytes) and re.fullmatch(b"[a-f0-9]{24}", password),
                "No verified focused native Polkit password field.")
        require(active(), "Authentication dialog lost focus before synthetic input.")
        command(["/usr/bin/xdotool", "type", "--clearmodifiers", "--file", "-"], stdin=password)
    require(active() and helper["eligible"](control), "Authentication control is not active.")
    box = control.get_component_iface().get_extents(helper["Atspi"].CoordType.SCREEN)
    require(box.x >= 0 and box.y >= 0 and box.width > 2 and box.height > 2, "Invalid stock auth click target.")
    x("mousemove", "--sync", str(box.x + box.width // 2), str(box.y + box.height // 2), "click", "1")


def cache_stat(path):
    info = path.lstat()
    parent = path.parent.lstat()
    require(path.resolve() == path and parent.st_uid == os.getuid() and stat.S_ISDIR(parent.st_mode)
            and stat.S_IMODE(parent.st_mode) == 0o700 and stat.S_ISREG(info.st_mode)
            and info.st_uid == os.getuid() and info.st_nlink == 1 and stat.S_IMODE(info.st_mode) == 0o600
            and info.st_size == DEB_SIZE and quiet_digest(path) == DEB_SHA,
            "Unexpected private, exact retained package after authorization prompt.")
    return (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns)


def rx_bytes():
    # The pinned fixture has one VirtIO Ethernet link and no other nonloopback network.
    adapters = [entry for entry in Path("/sys/class/net").iterdir() if entry.name != "lo"]
    require(len(adapters) == 1, "Cannot witness a single guest data link.")
    return int((adapters[0] / "statistics/rx_bytes").read_text())


class BusWitness:
    def __init__(self):
        from gi.repository import Gio, GLib
        self.gio, self.glib = Gio, GLib
        info = MONITOR.lstat()
        require(stat.S_ISREG(info.st_mode) and info.st_uid == 0 and not info.st_mode & 0o022,
                "Missing root-owned scoped PackageKit observation file.")
        self.bus = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)
        self.owner = self.lookup("GetNameOwner", SERVICE, "(s)")
        require(self.lookup("GetConnectionUnixUser", self.owner, "(u)") == 0, "Wrong PackageKit system owner.")

    def lookup(self, method, argument, output):
        return self.bus.call_sync(BUS, "/org/freedesktop/DBus", BUS, method, self.glib.Variant("(s)", (argument,)),
                                  self.glib.VariantType.new(output), self.gio.DBusCallFlags.NONE, 6000, None).unpack()[0]

    def events(self):
        raw = MONITOR.read_bytes()
        require(len(raw) < 4 * 1024**2, "Oversized package observation log.")
        # Ignore only a partial live final line, never an invalid complete object.
        return [json.loads(line) for line in raw.split(b"\n")[:-1] if line.strip()]

    def requests(self, retained):
        return [e for e in self.events() if e.get("interface") == TRANS and e.get("member") == "InstallFiles"
                and e.get("type") == "method_call" and e.get("destination") in (SERVICE, self.owner)
                and e.get("payload") == {"type": "tas", "data": [0, [str(retained)]]}]

    def request(self, helper, launched, retained, ordinal):
        def select():
            requests = self.requests(retained)
            require(len(requests) <= ordinal, "More candidate package requests than explicit clicks.")
            if len(requests) != ordinal:
                return None
            current = requests[-1]
            pid = self.lookup("GetConnectionUnixProcessID", current["sender"], "(u)")
            require(os.getsid(pid) == launched.pid and Path(f"/proc/{pid}").stat().st_uid == os.getuid(),
                    "PackageKit request does not belong to the real ordinary launcher.")
            require(re.fullmatch(r"/[a-zA-Z0-9_/]+", current["path"]), "Invalid PackageKit transaction path.")
            return current["path"]

        return helper["wait"](select, f"No exact request for user click {ordinal}.", timeout=15)

    def removal_request(self, helper, launched, version):
        def select():
            events = [e for e in self.events() if e.get("type") == "method_call"
                      and e.get("interface") == TRANS and e.get("member") == "RemovePackages"
                      and e.get("destination") in (SERVICE, self.owner)]
            require(len(events) <= 1, "More than one removal request was issued.")
            if not events:
                return None
            event = events[0]
            payload = event.get("payload", {})
            body = payload.get("data")
            require(payload.get("type") == "tasbb" and isinstance(body, list) and len(body) == 4
                    and body[0] == 0 and body[2] is False and body[3] is False
                    and isinstance(body[1], list) and len(body[1]) == 1
                    and isinstance(body[1][0], str),
                    "The submitted removal request could remove more than the reviewed package.")
            package_id = body[1][0].split(";")
            require(len(package_id) == 4 and package_id[:3] == [SYSTEM_PACKAGE, version, "amd64"]
                    and re.fullmatch(r"[A-Za-z0-9_.:+~-]{1,120}", package_id[-1]),
                    "The removal request differs from the exact installed package.")
            resolve = [e for e in self.events() if e.get("type") == "method_call"
                       and e.get("interface") == TRANS and e.get("member") == "Resolve"
                       and e.get("destination") in (SERVICE, self.owner)
                       and e.get("payload") == {"type": "tas", "data": [1 << 2, [SYSTEM_PACKAGE]]}]
            # Lookup and removal use separate private bus connections. Resolve
            # finishes before RemovePackages; only the latter sender can be
            # identified live. The observed installed ID still must match.
            require(len(resolve) == 1, "No unique installed-only Symul package resolution.")
            package_rows = [e for e in self.events() if e.get("type") == "signal" and e.get("interface") == TRANS
                            and e.get("sender") == self.owner and e.get("path") == resolve[0]["path"]
                            and e.get("member") == "Package" and e.get("payload", {}).get("type") == "uss"]
            require(any(row["payload"]["data"][:2] == [2, body[1][0]] for row in package_rows),
                    "That package ID was not witnessed as installed by the stock package service.")
            pid = self.lookup("GetConnectionUnixProcessID", event["sender"], "(u)")
            require(os.getsid(pid) == launched.pid and Path(f"/proc/{pid}").stat().st_uid == os.getuid(),
                    "RemovePackages was not requested by the ordinary launcher.")
            require(re.fullmatch(r"/[a-zA-Z0-9_/]+", event.get("path", "")), "Wrong removal transaction path.")
            return event["path"]

        return helper["wait"](select, "No exact owned native RemovePackages request.", timeout=15)

    def result(self, helper, path, *, allowed):
        def select():
            signals = [item for item in self.events() if item.get("type") == "signal"
                       and item.get("interface") == TRANS and item.get("sender") == self.owner
                       and item.get("path") == path]
            finished = [item["payload"]["data"] for item in signals if item["member"] == "Finished"]
            require(len(finished) <= 1, "More than one terminal PackageKit state.")
            if not finished:
                return None
            code, _ = finished[0]
            errors = [item["payload"]["data"][0] for item in signals if item["member"] == "ErrorCode"]
            require((code == 1 and not errors) if allowed else (code in (2, 3, 8) and (46 in errors or code in (3, 8))),
                    f"Unexpected real PackageKit terminal state: exit={code}, errors={errors}.")
            return (code, errors)

        return helper["wait"](select, "Exact PackageKit terminal signal was not observed.",
                              timeout=480 if allowed else 20)


def witness_local_window(managed, root, retained, path):
    """Witness the already-open browser, never start a substitute browser."""
    helper = runpy.run_path(str(root / "test-linux-user-install.py"))
    sandbox = runpy.run_path(str(root / "symul_managed_ubuntu_witness.py"))
    producer = root / "ubuntu-26.04-producer.json"
    require(quiet_digest(producer) == PRODUCER_SHA, "Public producer receipt digest mismatch.")
    app, cef, metadata, _, receipt = managed["verify_package"](
        SimpleNamespace(distro="26.04", commit=SOURCE, sha256=DEB_SHA, deb=retained, candidate_receipt=producer))
    require(metadata["Version"] == VERSION and receipt == PRODUCER_SHA, "Not the exact published Ubuntu package.")
    env = {**os.environ, "PATH": "/usr/bin:/bin"}
    pid, window = managed["wait_owned_window"](app, helper, env)
    token = secrets.token_hex(12)
    url_path = f"/{token}/first"
    cookie = "symul_gui_acceptance=" + token
    challenge = sandbox["LoopbackWorkerChallenge"](token, cookie)
    receipts = Queue()

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if challenge.handle(self, "GET"):
                return
            if self.path not in (url_path, "/js" + url_path):
                self.send_error(404)
                return
            receipts.put((self.path, self.headers.get("Cookie")))
            initial = self.path == url_path
            self.send_response(200 if initial else 204)
            self.send_header("Cache-Control", "no-store")
            if initial:
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Set-Cookie", f"{cookie}; Max-Age=3600; HttpOnly; Path=/")
            self.end_headers()
            if initial:
                self.wfile.write(b"<title>Symul approved GTK window</title>" + challenge.page_script())

        def do_POST(self):
            if not challenge.handle(self, "POST"):
                self.send_error(404)

        def log_message(self, *_args):
            pass

    x = ["/usr/bin/xdotool"]
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            command(x + ["windowactivate", "--sync", window])
            require(int(command(x + ["getwindowpid", window])) == pid
                    and command(x + ["getactivewindow"]) == window, "Refusing input to any other browser window.")
            command(x + ["key", "--clearmodifiers", "ctrl+l"])
            command(x + ["type", f"http://127.0.0.1:{server.server_port}{url_path}"])
            command(x + ["key", "Return"])
            require(receipts.get(timeout=22) == (url_path, None)
                    and receipts.get(timeout=22) == ("/js" + url_path, cookie),
                    "The owned browser did not run the synthetic loopback JavaScript.")
            witness = sandbox["capture_process_witness"](
                pid, app, cef, f"symul-managed-{SOURCE}", lambda stage, count: challenge.drive("first", stage, count))
            challenge.complete("first")
            managed["owned_profile"](path)
            children = {child for child, _ in helper["descendants"](pid)}
            helper["close_window"](window, env | {"SYMUL_X11_NATIVE_CLOSE": "1"})
            helper["wait_for"](lambda: all(not Path(f"/proc/{p}").exists() for p in children | {pid}),
                               "normal close of the exact GUI-launched browser")
        finally:
            server.shutdown()
    cookie_paths = [path / "Default/Cookies", path / "Default/Network/Cookies"]
    choices = [candidate for candidate in cookie_paths if candidate.is_file() and not candidate.is_symlink()]
    require(len(choices) == 1 and choices[0].stat().st_uid == os.getuid(), "Expected exact retained fixture cookie data.")
    return witness, choices[0], quiet_digest(choices[0])


def run(root, launcher_sha, *, removal=False):
    helper = runpy.run_path(str(root / "test-native-launcher-gtk.py"))
    managed = runpy.run_path(str(root / "test-ubuntu-managed-install.py"))
    home = Path.home().resolve(strict=True)
    phase_one = json.loads((root / "seat.json").read_text())
    require(phase_one["native_gtk_no_stdin"] is True and phase_one["package_authorization_tested"] is False
            and phase_one["launcher_sha256"] == launcher_sha and phase_one["uid"] == os.getuid()
            and phase_one["seat"]["Leader"].isdigit() and phase_one["seat"]["Name"] == "symul-test",
            "Same verified ordinary phase-one session/launcher receipt is required.")
    local_session = command(["loginctl", "show-session", os.environ["XDG_SESSION_ID"],
                             "-p", "Leader", "-p", "Active", "-p", "Remote", "-p", "Seat", "-p", "Type", "-p", "Service"])
    session = dict(line.split("=", 1) for line in local_session.splitlines())
    require(all(session.get(k) == phase_one["seat"].get(k)
                for k in ("Leader", "Active", "Remote", "Seat", "Type", "Service")),
            "The authorized phases were not in the same active local Xorg seat.")
    require(helper["Atspi"].init() in (0, 1), "Native AT-SPI was unavailable.")
    read_policy = lambda: managed["read_policy"]("26.04")
    baseline = read_policy()
    helper["clean_guest"]()
    require(installed_version() is None, "Not a fresh Ubuntu package state.")
    agent = agent_pid()
    secret_path = root / "guest-admin"
    secret_info = secret_path.lstat()
    require(stat.S_ISREG(secret_info.st_mode) and stat.S_IMODE(secret_info.st_mode) == 0o600
            and secret_info.st_uid == os.getuid() and secret_info.st_size == 24,
            "Require the isolated guest administrator credential file.")
    password = secret_path.read_bytes()
    secret_path.unlink()  # Never include this in guest or host artifacts.
    require(re.fullmatch(b"[a-f0-9]{24}", password), "Invalid disposable administrator credential.")
    archive = root / BINARY
    require(helper["sha256"](archive) == launcher_sha, "Candidate image changed after desktop preflight.")
    command([str(archive), "--install-launcher"], timeout=20)
    cache = home / ".local/share/symul-universal"
    image = cache / BINARY
    retained = cache / (DEB_SHA[:16] + "-" + DEB_NAME)
    profile = home / ".local/share/symul-ubuntu-managed/profile"
    require(helper["sha256"](image) == launcher_sha and not retained.exists() and not profile.exists(),
            "Initial setup did not create only the exact launcher in the fresh home.")
    bus = BusWitness()
    require(not bus.requests(retained), "Candidate package was already requested before test consent.")

    # Do not kill a potentially authorized package transaction on an uncertain
    # error. Only close the launcher normally after both exact receipts.
    with tempfile.TemporaryFile() as trace:
        process = subprocess.Popen([str(image)], stdin=subprocess.DEVNULL, stdout=trace, stderr=subprocess.STDOUT,
                                   start_new_session=True)
        try:
            frame = helper["wait"](lambda: helper["owned_window"](process), "No owned GUI launcher with closed stdin.")
            roles, states = helper["Atspi"].Role, helper["Atspi"].StateType
            stable = helper["button"](frame, "Stable (recommended)", roles.RADIO_BUTTON)
            require(helper["has"](stable, states.CHECKED), "Unexpected default release channel.")
            helper["click"](process, helper["button"](frame, "Prerelease", roles.RADIO_BUTTON))
            entries = [node for node in helper["tree"](frame) if node.get_role() in (roles.TEXT, roles.ENTRY)
                       and helper["showing"](node) and helper["has"](node, states.EDITABLE)]
            require(len(entries) == 1, "Missing explicit prerelease acknowledgement.")
            helper["click"](process, entries[0])
            require(helper["active_owned"](process), "Launcher lost focus before prerelease acknowledgement.")
            helper["x"]("type", "--clearmodifiers", "PRERELEASE")
            helper["click"](process, helper["button"](frame, "Install Symul"))
            first = wait_agent(helper, agent)
            first_path = bus.request(helper, process, retained, 1)
            first_file = cache_stat(retained)
            reply_agent(helper, first, agent, allow=False)
            first_result = bus.result(helper, first_path, allowed=False)
            require(installed_version() is None and not profile.exists(),
                    "Declining graphical authorization installed or launched Symul.")
            before_rx = rx_bytes()
            helper["click"](process, helper["button"](frame, "Try again"))
            second = wait_agent(helper, agent)
            second_path = bus.request(helper, process, retained, 2)
            received = rx_bytes() - before_rx
            require(second_path != first_path and 0 <= received < 64 * 1024**2
                    and cache_stat(retained) == first_file and installed_version() is None,
                    "The retry did not reuse the same verified package before new approval.")
            reply_agent(helper, second, agent, allow=True, password=password)
            second_result = bus.result(helper, second_path, allowed=True)
            require(installed_version() == VERSION and len(bus.requests(retained)) == 2,
                    "Approved PackageKit transaction did not install the exact browser.")
            sandbox, cookie_file, cookie_sha = witness_local_window(managed, root, retained, profile)
            app_pid = frame.get_application().get_process_id()
            matches = helper["x"]("search", "--all", "--onlyvisible", "--pid", str(app_pid),
                                  "--name", "^Symul Launcher$").splitlines()
            require(len(matches) == 1 and os.getsid(app_pid) == process.pid
                    and int(helper["x"]("getwindowpid", matches[0])) == app_pid,
                    "The original launcher window could not be identified for normal close.")
            helper["x"]("windowactivate", "--sync", matches[0])
            helper["key"](process, "Escape")
            require(process.wait(timeout=12) == 0, "The original launcher did not close normally.")
        except Exception as e:
            trace.seek(0)
            raise RuntimeError(f"{e} Launcher status: {trace.read(1500).decode('utf-8','replace').strip()}") from e

    require(read_policy() == baseline and quiet_digest(retained) == DEB_SHA,
            "Ubuntu stock policy or exact cached package changed.")
    result = {"schema": 1, "launcher_sha256": launcher_sha, "previous_phase": phase_one["tested_commit"],
              "published_tag": TAG, "package_source_commit": SOURCE, "package_version": VERSION,
              "deb_sha256": DEB_SHA, "native_stock_polkit_decline_then_approve": True,
              "transactions": [first_path, second_path], "terminal_results": [first_result, second_result],
              "retry_same_inode_receipt": True, "retry_guest_rx_bytes": received, "native_browser_window": True,
              "sandbox": sandbox, "profile_cookie_sha256": cookie_sha, "removal_tested": False}
    if removal:
        after = runpy.run_path(str(root / "test-ubuntu-2604-graphical-uninstall.py"))
        fence = MONITOR.parent / "uninstall-fence.json"

        def read_fence():
            try:
                fd = os.open(fence, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
            except FileNotFoundError:
                return False
            with os.fdopen(fd, "rb") as stream:
                info = os.fstat(stream.fileno())
                require(stat.S_ISREG(info.st_mode) and info.st_uid == 0 and info.st_nlink == 1
                        and not info.st_mode & 0o022 and 0 < info.st_size < 2048, "Unsafe guest egress fence receipt.")
                data = json.load(stream)
            require(data == {"schema": 1, "boot_digest": baseline["boot_digest"], "probe_blocked": True,
                          "transport": "loopback-and-host-forwarded-ssh-replies-only"},
                 "Guest egress fence is not bound to this boot and probe.")
            return True

        (root / "uninstall-ready").touch(mode=0o600, exist_ok=False)
        helper["wait"](read_fence, "No root-owned egress fence was positively qualified.", timeout=90)

        def authorize(launched, pre_authorization_check):
            dialog = wait_agent(helper, agent)
            path = bus.removal_request(helper, launched, VERSION)
            pre_authorization_check()
            reply_agent(helper, dialog, agent, allow=True, password=password)
            code, errors = bus.result(helper, path, allowed=True)
            return {"transaction": path, "finished": [code, errors]}

        def network_fence():
            require(read_fence(), "Guest egress fence receipt is absent.")

        state = {"installed_image":image, "image_sha256":launcher_sha, "package_version":VERSION,
                 "profile_file":cookie_file, "profile_sha256":cookie_sha}
        result["removal"] = after["run_uninstall"](root, helper, state, authorize=authorize,
                                                  read_policy=read_policy, network_fence=network_fence)
        result["removal_tested"] = True
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("witness", type=Path)
    parser.add_argument("image_sha256")
    parser.add_argument("--with-uninstall", action="store_true")
    args = parser.parse_args()
    require(args.witness.resolve(strict=True) == Path.home().resolve(strict=True) / "witness"
            and re.fullmatch(r"[a-f0-9]{64}", args.image_sha256), "Invalid fixture witness/digest.")
    result = run(args.witness, args.image_sha256, removal=args.with_uninstall)
    with tempfile.NamedTemporaryFile("w", dir=args.witness, encoding="utf-8") as out:
        json.dump(result, out, sort_keys=True)
        out.write("\n")
        out.flush()
        os.link(out.name, args.witness / "package.json", follow_symlinks=False)


if __name__ == "__main__":
    main()
