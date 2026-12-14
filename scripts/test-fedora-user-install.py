#!/usr/bin/python3 -I
"""Nonpublishing qualification for a generic Symul bundle on Fedora Xfce/X11."""

import argparse
from hashlib import file_digest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import json
import os
from pathlib import Path
import platform
from queue import Queue
import re
import stat
import subprocess
import tempfile
import threading


DESKTOP = "org.symul.BrowserUser.desktop"
HEX = re.compile(r"[a-f0-9]{64}")
COMMIT = re.compile(r"[a-f0-9]{40}")


def need(condition, explanation):
    if not condition:
        raise RuntimeError(explanation)


def command(*args, env=None, timeout=30):
    return subprocess.check_output(args, env=env, text=True, timeout=timeout).strip()


def sha(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def guest(expected_release):
    os_info = platform.freedesktop_os_release()
    need((os_info.get("ID"), os_info.get("VERSION_ID"), platform.machine())
         == ("fedora", expected_release, "x86_64"), "Unexpected Fedora release or machine.")
    need(command("systemd-detect-virt", "--vm") != "none", "Use a disposable VM, not a container.")
    uid, gid = os.getuid(), os.getgid()
    need(uid and gid and uid == os.geteuid() and gid == os.getegid(), "Run as an ordinary user.")
    need("wheel" not in command("id", "-Gn").split(), "Use a standard non-administrator account.")
    need(re.search(r"^CapEff:\s+0+$", Path("/proc/self/status").read_text(), re.M),
         "The witness must have no effective capabilities.")
    session = os.environ.get("XDG_SESSION_ID", "")
    need(bool(re.fullmatch(r"[A-Za-z0-9_-]+", session)), "Open a terminal in the actual test session.")
    state = dict(line.split("=", 1) for line in command(
        "loginctl", "show-session", session, "-p", "Type", "-p", "Active", "-p", "Remote",
        "-p", "User", "-p", "Seat", "-p", "Class").splitlines())
    need(state == {"Type": "x11", "Active": "yes", "Remote": "no", "User": str(uid),
                   "Seat": "seat0", "Class": "user"}, "Need the active local X11 user session.")
    need("xfce" in os.environ.get("XDG_CURRENT_DESKTOP", "").lower()
         and os.environ.get("DISPLAY") and not os.environ.get("WAYLAND_DISPLAY"),
         "Use Fedora's real Xfce X11 session, not a synthetic or nested server.")
    return uid, gid


def snapshot():
    enforcing = Path("/sys/fs/selinux/enforce").read_text().strip()
    need(enforcing == "1", "SELinux must remain enforcing.")
    for interface in Path("/sys/class/net").glob("*/flags"):
        if interface.parent.name != "lo":
            need(not int(interface.read_text().strip(), 16) & 1,
                 "Disconnect the guest network after staging; retain loopback only.")
    sysctls = {}
    for path in ("/proc/sys/user/max_user_namespaces", "/proc/sys/kernel/unprivileged_userns_clone"):
        file = Path(path)
        sysctls[path] = file.read_text().strip() if file.exists() else None
    packages = command("rpm", "-qa", "--qf", "%{NEVRA}\n", timeout=90).splitlines()
    need(bool(packages), "Cannot verify the Fedora RPM database.")
    return enforcing, sysctls, sorted(packages)


def assets_checked(assets, expected_digest):
    sums = assets / "SHA256SUMS"
    need(HEX.fullmatch(expected_digest) and sha(sums) == expected_digest,
         "SHA256SUMS does not match the independently recorded build digest.")
    records = {}
    for line in sums.read_text(encoding="ascii").splitlines():
        digest, sep, name = line.partition("  ")
        need(sep and HEX.fullmatch(digest)
             and re.fullmatch(r"(?:notices/)?[A-Za-z0-9][A-Za-z0-9_.-]+", name)
             and name not in records, "Unexpected SHA256SUMS inventory.")
        file = assets / name
        need(file.resolve() == file and file.is_file() and sha(file) == digest,
             f"Missing or changed staged asset: {name}")
        records[name] = digest
    archives = [name for name in records if re.fullmatch(r"symul-.*-linux-x86_64-.*\.tar\.gz", name)]
    need(len(archives) == 1 and {"install.sh", "symul-launcher"} <= records.keys(),
         "Stage a complete generic Linux install candidate.")
    return records, archives[0]


def profile_owner(path, uid, gid):
    info = path.lstat()
    need(info.st_uid == uid and info.st_gid == gid
         and not info.st_mode & (stat.S_ISUID | stat.S_ISGID) and not path.is_symlink(),
         "Symul-owned path escaped ordinary ownership: " + path.name)


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path in ("/initial", "/reopen"):
            self.server.events.put((self.path, self.headers.get("Cookie")))
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Cache-Control", "no-store")
            if self.path == "/initial":
                self.send_header("Set-Cookie", "symul_fedora=retained; Max-Age=3600; Path=/")
            self.end_headers()
            self.wfile.write(b"<title>Symul Fedora loopback</title>"
                             b"<script>fetch('/rendered'+location.pathname)</script>")
        elif self.path in ("/rendered/initial", "/rendered/reopen"):
            self.server.events.put((self.path, None))
            self.send_response(204)
            self.end_headers()
        else:
            self.send_error(404)

    def log_message(self, *_):
        pass


def qualify(args):
    uid, gid = guest(args.fedora_release)
    before = snapshot()
    home = Path.home().resolve(strict=True)
    data = home / ".local/share"
    need(data.resolve() == data, "Use stock, non-symlinked XDG directories.")
    for key, default in (("XDG_DATA_HOME", data), ("XDG_CONFIG_HOME", home / ".config"),
                         ("XDG_CACHE_HOME", home / ".cache"), ("XDG_STATE_HOME", home / ".local/state")):
        need(Path(os.environ.get(key) or default) == default, f"Use a clean account with default {key}.")
    root = data / "symul"
    desktop = data / "applications" / DESKTOP
    need(not os.path.lexists(root) and not os.path.lexists(desktop),
         "The disposable account already contains Symul state.")
    browser = root / "versions" / args.commit / "symul"
    launcher = root / "symul-launcher"
    assets = args.assets.resolve(strict=True)
    hashes, archive = assets_checked(assets, args.sums_sha256)
    need(COMMIT.fullmatch(args.commit) and archive.endswith(f"-{args.commit[:12]}.tar.gz"),
         "The staged archive does not identify the expected source commit.")
    companion = Path(__file__).with_name("test-linux-user-install.py")
    spec = importlib.util.spec_from_file_location("stock_installed_witness", companion)
    stock = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(stock)
    with tempfile.TemporaryDirectory(prefix="symul-fedora-proof-", dir=home) as scratch, \
            ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        env = os.environ | {"TMPDIR": scratch}
        server.events = Queue()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            print(command(str(assets / "install.sh"), "install", "--archive", str(assets / archive),
                          "--sha256", hashes[archive], "--source-commit", args.commit,
                          "--launcher", str(assets / "symul-launcher"),
                          "--launcher-sha256", hashes["symul-launcher"],
                          "--scratch-parent", scratch, env=env, timeout=300), flush=True)
            for path in (root, desktop, launcher, browser):
                profile_owner(path, uid, gid)
            need(sha(launcher) == hashes["symul-launcher"], "Unexpected installed launcher bytes.")
            # Resolve the registered Applications entry by desktop ID in the real user session.
            # A direct call to the browser executable cannot satisfy this witness.
            lookup = ("import gi,sys; from gi.repository import Gio; "
                      "entry=Gio.DesktopAppInfo.new(sys.argv[1]); "
                      "assert entry is not None and entry.get_filename()==sys.argv[2] "
                      "and entry.should_show(); assert entry.launch([],None)")
            children = []
            for route in ("/initial", "/reopen"):
                command("/usr/bin/python3", "-BI", "-c", lookup, DESKTOP, str(desktop), env=env)
                pid, window = stock.wait_for(lambda: stock.browser_window(browser, env),
                                             "installed Applications browser", timeout=60)
                need(int(stock.process_field(pid, "Uid").split()[0]) == uid
                     and stock.BROWSER_CLASS in command("xprop", "-id", window, "WM_CLASS", env=env),
                     "Unexpected browser owner or window.")
                command("xdotool", "windowfocus", "--sync", window, "key", "ctrl+l", env=env)
                command("xdotool", "type", f"http://127.0.0.1:{server.server_port}{route}", env=env)
                command("xdotool", "key", "Return", env=env)
                wanted_cookie = None if route == "/initial" else "symul_fedora=retained"
                need(server.events.get(timeout=25) == (route, wanted_cookie)
                     and server.events.get(timeout=20) == ("/rendered" + route, None),
                     "Missing loopback JavaScript or retained cookie evidence.")
                children.append(stock.expect_restricted_cef_descendant(pid, expected_uid=uid))
                stock.close_window(window, env | {"SYMUL_X11_NATIVE_CLOSE": "1"})
                stock.wait_for(lambda: not stock.installed_pids(browser), "normal browser exit")
            cookies = list((root / "profiles").glob("profile-*/Default/Cookies"))
            need(len(cookies) == 1, "Expected the exact persistent Chromium cookie database.")
            saved_cookie_bytes = sha(cookies[0])
            for path in root.rglob("*"):
                profile_owner(path, uid, gid)
            print(command(str(assets / "install.sh"), "uninstall", env=env, timeout=300), flush=True)
            need(not any(os.path.lexists(p) for p in (desktop, launcher, root / "versions"))
                 and sha(cookies[0]) == saved_cookie_bytes, "Uninstall failed or changed the profile.")
            need(snapshot() == before, "The RPM database, host sandbox policy, or network changed.")
            print(json.dumps({"schema": "symul-fedora-xfce-pilot/1", "release": args.fedora_release,
                              "commit": args.commit, "sums_sha256": args.sums_sha256,
                              "session": "Xfce/X11", "ordinary_uid": uid, "selinux": "enforcing",
                              "restricted_cef_child_observations": len(children),
                              "applications_loopback_reopen": True, "profile_preserved": True,
                              "rpm_and_security_snapshot_unchanged": True}, sort_keys=True), flush=True)
        finally:
            server.shutdown()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--disposable-guest", required=True, action="store_true")
    parser.add_argument("--fedora-release", required=True)
    parser.add_argument("--assets", required=True, type=Path)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--sums-sha256", required=True)
    args = parser.parse_args()
    need(re.fullmatch(r"[0-9]{2,3}", args.fedora_release), "Specify the exact Fedora release number.")
    qualify(args)


if __name__ == "__main__":
    main()
