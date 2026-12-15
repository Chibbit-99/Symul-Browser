#!/usr/bin/env python3
"""Native acceptance for the distinct stock Ubuntu managed Symul .deb."""
import argparse
import configparser
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path, PurePosixPath
from queue import Queue
import re
import runpy
import secrets
import signal
import stat
import subprocess
import tarfile
import tempfile
from threading import Event, Thread
import time

SCRIPTS = Path(__file__).resolve().parent
PACKAGE = "symul-ubuntu-managed"
LAUNCHER = Path("/usr/bin/symul-managed")
DESKTOP = Path("/usr/share/applications/org.symul.ManagedBrowser.desktop")
POLICY = Path("/etc/apparmor.d/symul-ubuntu-managed")
POLICY_SOURCE = Path("/usr/share/symul-ubuntu-managed/apparmor.policy")
LIFECYCLE_ACK = Path("/var/cache/symul-managed-native-witness/removal-refused")
SUPPORTED = {"26.04", "24.04"}
SYSCTL = Path("/proc/sys/kernel")


def need(value, message):
    if not value:
        raise SystemExit(message)


def ordinary_user():
    need(os.getuid() != 0 and os.getuid() == os.geteuid() and os.getgid() == os.getegid(),
         "Run the baseline and browser as the ordinary user, not the package installer.")


def command(args, env=None, timeout=20):
    result = subprocess.run(args, env=env, text=True, capture_output=True, timeout=timeout)
    need(result.returncode == 0, f"{args[0]} failed: {result.stderr.strip()}")
    return result.stdout


def sha_file(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def read_policy(distro, *, phase=lambda name: None):
    phase("policy-ordinary-seat")
    ordinary_user()
    release = {line.split("=", 1)[0]: line.split("=", 1)[1].strip('"')
               for line in Path("/etc/os-release").read_text().splitlines() if "=" in line}
    need(release.get("ID") == "ubuntu" and release.get("VERSION_ID") == distro,
         f"Wrong guest for the Ubuntu {distro} acceptance case")
    phase("policy-kernel")
    enabled = Path("/sys/module/apparmor/parameters/enabled").read_text().strip()
    restricted = (SYSCTL / "apparmor_restrict_unprivileged_userns").read_text().strip()
    clone = (SYSCTL / "unprivileged_userns_clone").read_text().strip()
    need((enabled, restricted, clone) == ("Y", "1", "1"),
         "The Ubuntu default AppArmor/user-namespace controls must be active.")
    profile = Path("/proc/self/attr/current").read_text().strip()
    # Negative control: an ordinary unrelated tool must still be restricted.
    phase("policy-negative-control")
    probe = subprocess.run(["unshare", "--user", "--map-root-user", "true"],
                           env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"},
                           text=True, capture_output=True, timeout=10)
    need(probe.returncode != 0 and re.search(r"Operation not permitted|Permission denied", probe.stderr),
         "The unrelated namespace control did not report the expected policy refusal.")
    return {
        "ubuntu": distro, "uid": os.getuid(), "kernel": os.uname().release,
        "boot_digest": sha_file(Path("/proc/sys/kernel/random/boot_id")),
        "apparmor": enabled, "restrict_unprivileged_userns": restricted,
        "unprivileged_userns_clone": clone, "ordinary_profile": profile,
        "unrelated_namespace_restricted": True,
    }


def write_new(path, result):
    with path.open("x", encoding="utf-8") as stream:
        json.dump(result, stream, indent=2, sort_keys=True)
        stream.write("\n")


def baseline(args):
    policy = read_policy(args.distro)
    installed = subprocess.run(["dpkg-query", "--show", PACKAGE], capture_output=True, timeout=10)
    need(installed.returncode == 1 and not installed.stdout and not DESKTOP.exists()
         and not LAUNCHER.exists() and not POLICY.exists() and not POLICY_SOURCE.exists(),
         "The disposable baseline already contains the managed Symul package or paths.")
    write_new(args.output, policy)


def trusted_file(path):
    for component in (path, *path.parents):
        info = component.lstat()
        expected = stat.S_ISREG if component == path else stat.S_ISDIR
        # Only this shared menu data directory may have a distro-owned group
        # and directory setgid. Neither confers write access. The desktop file,
        # executable, policy, and all code ancestors keep the strict check.
        menu_parent = path == DESKTOP and component == DESKTOP.parent
        mask = 0o4022 if menu_parent else 0o6022
        need(expected(info.st_mode) and info.st_uid == 0
             and (info.st_gid == 0 or menu_parent) and not (info.st_mode & mask),
             f"Managed package file/path is not trusted: {component}; "
             f"type={stat.filemode(info.st_mode)[0]} uid={info.st_uid} gid={info.st_gid} "
             f"mode={stat.S_IMODE(info.st_mode):04o}")


def archive_witness(deb, expected_files, cohort, *, phase=lambda name: None):
    wanted = {str(path).lstrip("/"): path for path in expected_files}
    sealed_path, sealed = str(cohort).lstrip("/"), False
    found = {}
    # Stream only the exact expected regular members; never extract the archive.
    with subprocess.Popen(["dpkg-deb", "--fsys-tarfile", str(deb)], stdout=subprocess.PIPE) as proc:
        try:
            with tarfile.open(fileobj=proc.stdout, mode="r|") as archive:
                for member in archive:
                    name = str(PurePosixPath(member.name))
                    if name == sealed_path:
                        need(not sealed and member.isdir() and member.uid == member.gid == 0
                             and member.mode == 0o700, "The staged cohort is not root-sealed.")
                        sealed = True
                    if name not in wanted:
                        continue
                    need(name not in found and member.isfile() and member.uid == member.gid == 0
                         and not (member.mode & 0o6022),
                         f"Invalid or duplicate managed package member: {name}")
                    with archive.extractfile(member) as stream:
                        found[name] = hashlib.file_digest(stream, "sha256").hexdigest()
            need(proc.wait(timeout=30) == 0, "Could not read the exact package's filesystem archive.")
        finally:
            if proc.poll() is None:
                proc.kill()
    need(set(found) == set(wanted) and sealed
         and stat.S_IMODE(cohort.lstat().st_mode) == 0o755,
         "Missing sealed archive cohort or configured root-owned cohort is not visible.")
    phase("installed-package-bytes")
    for name, digest in found.items():
        path = wanted[name]
        trusted_file(path)
        need(sha_file(path) == digest, f"Installed bytes differ from the approved package: {path}")
        claim = command(["dpkg-query", "--search", str(path)]).strip()
        need(claim == f"{PACKAGE}: {path}" or claim == f"{PACKAGE}:amd64: {path}",
             f"The package manager does not attribute {path} to {PACKAGE}.")
    return found


def check_candidate_receipt(args, app, cef, metadata, installed):
    path = args.candidate_receipt
    need(path.is_file() and not path.is_symlink() and path.stat().st_size <= 65536,
         "Missing or oversized managed producer receipt.")
    info = json.loads(path.read_text())
    mandatory = {
        "schema": 1, "status": "candidate-unverified-install", "package": PACKAGE,
        "ubuntu": args.distro, "architecture": "amd64", "dpkg_version": metadata["Version"],
        "source_commit": args.commit, "package_sha256": args.sha256,
        "package_size": args.deb.stat().st_size, "managed_launcher": str(LAUNCHER),
        "managed_launcher_sha256": installed[str(LAUNCHER).lstrip("/")],
        "browser": str(app), "browser_sha256": installed[str(app).lstrip("/")],
        "cef_library": str(cef), "cef_library_sha256": installed[str(cef).lstrip("/")],
        "deb_policy": str(POLICY_SOURCE), "active_policy": str(POLICY),
        "apparmor_label": f"symul-managed-{args.commit}",
        "apparmor_sha256": installed[str(POLICY_SOURCE).lstrip("/")],
        "desktop_id": DESKTOP.name,
    }
    declared = ("source_archive_sha256", "depends_audit_sha256")
    need(isinstance(info, dict) and set(info) == set(mandatory) | set(declared)
         and type(info["schema"]) is int and type(info["package_size"]) is int
         and all(info.get(key) == value for key, value in mandatory.items())
         and all(isinstance(info[key], str) and re.fullmatch("[a-f0-9]{64}", info[key])
                 for key in declared),
         "Managed producer receipt does not match the exact distro, package and installed hashes.")
    return sha_file(path)


def verify_package(args, *, phase=lambda name: None):
    phase("package-identity")
    need(re.fullmatch("[a-f0-9]{40}", args.commit) and re.fullmatch("[a-f0-9]{64}", args.sha256)
         and args.deb.is_file() and not args.deb.is_symlink(), "Invalid .deb candidate identity.")
    need(sha_file(args.deb) == args.sha256, "Incorrect candidate .deb SHA-256.")
    phase("package-metadata")
    metadata = {key: command(["dpkg-deb", "--field", str(args.deb), key]).strip()
                for key in ("Package", "Version", "Architecture")}
    need(metadata["Package"] == PACKAGE and metadata["Architecture"] == "amd64"
         and bool(metadata["Version"]), "Unexpected managed candidate metadata.")
    status = command(["dpkg-query", "--show", "--showformat=${Status}\n${Version}\n${Architecture}\n",
                      PACKAGE]).splitlines()
    need(status == ["install ok installed", metadata["Version"], "amd64"],
         "Exact managed package version not installed.")
    app = Path("/usr/lib/symul/versions") / args.commit / "symul"
    cef = app.parent / "cef/libcef.so"
    expect_files = (LAUNCHER, DESKTOP, POLICY_SOURCE, app, cef)
    phase("package-archive")
    installed = archive_witness(args.deb, expect_files, app.parent, phase=phase)
    phase("installed-policy-and-entry")
    # The package configure hook manages /etc; do not use dpkg's ownership
    # report for that generated file. Read it and verify its exact bytes.
    trusted_file(POLICY)
    installed[str(POLICY).lstrip("/")] = sha_file(POLICY)
    need(installed[str(POLICY).lstrip("/")] == installed[str(POLICY_SOURCE).lstrip("/")],
         "Generated installed AppArmor policy differs from reviewed packaged policy.")
    desktop = configparser.ConfigParser(interpolation=None)
    desktop.read_string(DESKTOP.read_text())
    entry = desktop["Desktop Entry"]
    need(entry.get("Type") == "Application" and entry.get("Exec") == str(LAUNCHER)
         and not entry.getboolean("Terminal", fallback=False)
         and not entry.getboolean("DBusActivatable", fallback=False),
         "The managed .desktop entry must run only the exact launcher as a normal app.")
    need(os.access(LAUNCHER, os.X_OK) and os.access(app, os.X_OK), "Missing ordinary execute access.")
    phase("producer-receipt")
    receipt_digest = check_candidate_receipt(args, app, cef, metadata, installed)
    return app, cef, metadata, installed, receipt_digest


def wait_owned_window(exe, helper, env, excluded=()):
    def find():
        matches = []
        for pid, args in helper["installed_pids"](exe):
            if pid in excluded or any(item.startswith(b"--type=") for item in args):
                continue
            proc = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(pid)],
                                  env=env, text=True, capture_output=True, timeout=4)
            if proc.returncode == 0:
                matches.extend((pid, xid) for xid in proc.stdout.splitlines() if xid.isdecimal())
        need(len(matches) <= 1, "The normal entry opened ambiguous browser windows.")
        return next(iter(matches), None)
    pid, window = helper["wait_for"](find, "owned managed Symul desktop window")
    need(int(command(["xdotool", "getwindowpid", window], env).strip()) == pid,
         "Window authority does not match the installed managed executable.")
    return pid, window


def owned_profile(path):
    info = path.lstat()
    need(info.st_uid == os.getuid() and stat.S_ISDIR(info.st_mode)
         and stat.S_IMODE(info.st_mode) == 0o700, "Managed CEF profile is not owner-only.")
    need((path / "Default").is_dir() and not (path / "Default").is_symlink(),
         "CEF did not create a real Default profile in the managed directory.")
    return (info.st_dev, info.st_ino)


def await_refused_live_removal(commit, pid, start_tick):
    # Root orchestrates apt separately; this ordinary process only hands off
    # the owned browser identity, then reads one root-owned bounded receipt.
    expected = f"{commit} {pid} {start_tick}\n"
    target = Path.cwd() / "live-removal-request"
    temporary = target.with_name(".live-removal-request.tmp")
    with temporary.open("x", encoding="ascii") as stream:
        stream.write(expected)
    try:
        # Publish the exact completed receipt, never a partially written file.
        os.link(temporary, target)
    finally:
        temporary.unlink()
    deadline = time.monotonic() + 150
    while time.monotonic() < deadline:
        try:
            meta = LIFECYCLE_ACK.lstat()
        except FileNotFoundError:
            time.sleep(0.2)
            continue
        need(stat.S_ISREG(meta.st_mode) and (meta.st_uid, meta.st_gid) == (0, 0)
             and stat.S_IMODE(meta.st_mode) == 0o644 and meta.st_size == len(expected),
             "Unexpected admin live-removal receipt.")
        need(LIFECYCLE_ACK.read_text(encoding="ascii") == expected,
             "Admin live-removal receipt did not match the owned browser identity.")
        return
    need(False, "Timed out waiting for the admin's verified removal refusal.")


def browser_sessions(args, app, cef):
    helper = runpy.run_path(str(SCRIPTS / "test-linux-user-install.py"))
    witness_module = runpy.run_path(str(SCRIPTS / "symul_managed_ubuntu_witness.py"))
    witness = witness_module["capture_process_witness"]
    need(not helper["installed_pids"](app), "An unrelated copy of the managed browser is already running.")
    need(bool(os.environ.get("DISPLAY")), "An isolated normal-user X11 fixture display is required.")
    receipts = Queue()
    token = secrets.token_hex(12)
    cookie = f"symul_ubuntu_managed={token}"
    challenge = witness_module["LoopbackWorkerChallenge"](token, cookie)
    post_token = secrets.token_hex(12)
    need(post_token != token, "The separate post-refusal fixture token collided.")
    post_challenge = witness_module["LoopbackWorkerChallenge"](post_token, cookie)
    post_path = f"/{post_token}/reopen"
    post_enabled = Event()
    host_env = {name: os.environ[name] for name in
                ("DISPLAY", "XAUTHORITY", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS", "LANG",
                 "LANGUAGE", "LC_ALL", "LC_CTYPE", "USER", "LOGNAME") if name in os.environ}

    class Fixture(BaseHTTPRequestHandler):
        def worker_request(self, method):
            if self.path.startswith(f"/worker-proof/{post_token}/"):
                if not post_enabled.is_set():
                    self.send_error(404)
                    return True
                return post_challenge.handle(self, method)
            return challenge.handle(self, method)

        def do_GET(self):
            if self.worker_request("GET"):
                return
            is_initial = self.path == f"/{token}/first"
            is_post = post_enabled.is_set() and self.path == post_path
            if is_initial or self.path == f"/{token}/reopen" or is_post:
                receipts.put((self.path, self.headers.get("Cookie")))
                self.send_response(200)
                self.send_header("Cache-Control", "no-store")
                self.send_header("Content-Type", "text/html; charset=utf-8")
                if is_initial:
                    self.send_header("Set-Cookie", f"{cookie}; Max-Age=3600; HttpOnly; Path=/")
                self.end_headers()
                page_challenge = post_challenge if is_post else challenge
                self.wfile.write(b"<title>Managed Symul local proof</title>"
                                 + page_challenge.page_script()
                                 + b"<p>Local managed browser proof</p>")
            elif (self.path in (f"/js/{token}/first", f"/js/{token}/reopen")
                  or post_enabled.is_set() and self.path == "/js" + post_path):
                receipts.put((self.path, self.headers.get("Cookie")))
                self.send_response(204)
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
            else:
                self.send_error(404)

        def do_POST(self):
            if not self.worker_request("POST"):
                self.send_error(404)

        def log_message(self, *_args):
            pass

    home = Path.home().resolve(strict=True)
    authority = home / ".Xauthority"
    need(host_env.get("XAUTHORITY") == str(authority) and not authority.is_symlink(),
         "Use the fresh user's explicit Xauthority; no temporary or unauthenticated display.")
    auth_info = authority.lstat()
    need(stat.S_ISREG(auth_info.st_mode) and auth_info.st_uid == os.getuid()
         and stat.S_IMODE(auth_info.st_mode) == 0o600,
         "The isolated user's Xauthority must be a private ordinary-user file.")
    env = host_env | {"PATH": "/usr/bin:/bin", "HOME": str(home)}
    # Use the runner account's real home and the installed default, so the
    # AppArmor test does not silently depend on a synthetic broader XDG path.
    profile = home / ".local/share/symul-ubuntu-managed/profile"
    need(not profile.exists() and not profile.is_symlink(),
         "A disposable ordinary-user home without an existing managed profile is required.")
    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        seen_pids = set()
        facts = []
        try:
            for phase in ("first", "reopen"):
                # GIO spawns and returns. A live browser can retain inherited
                # stdout/stderr, so do not wait on captured subprocess pipes.
                with tempfile.TemporaryFile(mode="w+t", dir=home) as desktop_log:
                    subprocess.run(["gio", "launch", str(DESKTOP)], env=env, timeout=12,
                                   stdout=desktop_log, stderr=desktop_log, check=True)
                    try:
                        pid, window = wait_owned_window(app, helper, env, seen_pids)
                    except (AssertionError, SystemExit):
                        desktop_log.seek(0)
                        print(desktop_log.read(8192), flush=True)
                        raise
                seen_pids.add(pid)
                command(["xdotool", "windowfocus", "--sync", window, "key", "--clearmodifiers",
                         "ctrl+l"], env)
                path = f"/{token}/{phase}"
                command(["xdotool", "type", f"http://127.0.0.1:{server.server_port}{path}"], env)
                command(["xdotool", "key", "Return"], env)
                need(receipts.get(timeout=25) == (path, None if phase == "first" else cookie)
                     and receipts.get(timeout=25) == ("/js" + path, cookie),
                     "Wrong browser request, no JS receipt, or cookie did not survive reopening.")
                profile_id = owned_profile(profile)
                if phase == "first":
                    first_profile = profile_id
                else:
                    need(profile_id == first_profile, "Relaunch switched away from the ordinary profile.")
                protection = witness(pid, app, cef, f"symul-managed-{args.commit}",
                                     lambda index, count: challenge.drive(phase, index, count))
                need(isinstance(protection, dict) and protection, "No protected process witness.")
                refused = False
                if phase == "reopen":
                    start_tick = protection["browser"]["start_tick"]
                    await_refused_live_removal(args.commit, pid, start_tick)
                    need(int(command(["xdotool", "getwindowpid", window], env).strip()) == pid,
                         "The original owned window was lost during rejected removal.")
                    post_enabled.set()
                    path = post_path
                    command(["xdotool", "windowfocus", "--sync", window, "key", "--clearmodifiers",
                             "ctrl+l"], env)
                    command(["xdotool", "type", f"http://127.0.0.1:{server.server_port}{path}"], env)
                    command(["xdotool", "key", "Return"], env)
                    need(receipts.get(timeout=25) == (path, cookie)
                         and receipts.get(timeout=25) == ("/js" + path, cookie),
                         "Browser did not remain responsive after live removal refusal.")
                    after = witness(pid, app, cef, f"symul-managed-{args.commit}",
                                    lambda index, count: post_challenge.drive("reopen", index, count))
                    post_challenge.complete("reopen")
                    need(after["browser"]["start_tick"] == start_tick
                         and after["kernel_policy"] == protection["kernel_policy"]
                         and owned_profile(profile) == first_profile,
                         "Browser or confinement changed during rejected removal.")
                    refused = True
                children = {child for child, _ in helper["descendants"](pid)}
                need(bool(children), "No owned CEF child available at normal close.")
                helper["close_window"](window, env | {"SYMUL_X11_NATIVE_CLOSE": "1"})
                helper["wait_for"](lambda: all(not Path(f"/proc/{child}").exists()
                                               for child in children | {pid}),
                                   "normal managed browser and CEF child shutdown")
                facts.append({"launch": phase, "witness": protection, "real_js": True,
                              "shutdown": True, "actual_desktop_entry": DESKTOP.name,
                              "live_removal_refused_same_browser_responsive": refused})
            for phase in ("first", "reopen"):
                challenge.complete(phase)
            need(not helper["installed_pids"](app) and receipts.empty(),
                 "Unexpected managed browser process or extra fixture navigation.")
            need(any(path.is_file() and not path.is_symlink()
                     for path in (profile / "Default/Cookies", profile / "Default/Network/Cookies")),
                 "No persisted CEF cookie database in the tested owner-only profile.")
            return facts
        finally:
            # Only clean up the exact managed browser in this fresh isolated VM.
            for pid, _args in helper["installed_pids"](app):
                if pid in seen_pids:
                    try:
                        os.kill(pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                    except PermissionError:
                        print("Cleanup signal denied by the managed policy; "
                              "the disposable runner will be torn down.", flush=True)
            server.shutdown()


def verify(args):
    before = json.loads(args.baseline.read_text())
    need(read_policy(args.distro) == before, "Stock policy changed since the pre-package observation.")
    app, cef, metadata, installed, receipt_digest = verify_package(args)
    launches = browser_sessions(args, app, cef)
    need(read_policy(args.distro) == before, "Stock policy changed during managed browser launch.")
    need(sha_file(args.deb) == args.sha256, "The .deb changed during acceptance.")
    write_new(args.output, {
        "schema": "symul-ubuntu-managed/1", "commit": args.commit,
        "candidate_sha256": args.sha256, "candidate_receipt_sha256": receipt_digest,
        "candidate_package": metadata,
        "installed_files": installed, "stock_policy": before, "launches": launches,
        "shared_ordinary_profile": True, "cookie_reopen": True,
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="phase", required=True)
    for phase in ("baseline", "verify"):
        p = sub.add_parser(phase)
        p.add_argument("--distro", choices=sorted(SUPPORTED), required=True)
        p.add_argument("--output", type=Path, required=True)
        p.add_argument("--disposable-user-home", action="store_true", required=True,
                       help="Acknowledge this is a fresh test user's disposable profile.")
        if phase == "verify":
            p.add_argument("--baseline", type=Path, required=True)
            p.add_argument("--deb", type=Path, required=True)
            p.add_argument("--candidate-receipt", type=Path, required=True)
            p.add_argument("--sha256", required=True)
            p.add_argument("--commit", required=True)
    args = parser.parse_args()
    (baseline if args.phase == "baseline" else verify)(args)


if __name__ == "__main__":
    main()
