#!/usr/bin/python3 -I
"""Ordinary-user qualification for one immutable-by-digest launcher AppImage candidate."""

import argparse
import errno
import hashlib
import json
import os
from pathlib import Path
import platform
import pty
import re
import select
import signal
import stat
import subprocess
import tempfile
import time


FILENAME = "Symul-Launcher-x86_64.AppImage"
TARGETS = {"debian-13": ("debian", "13"),
           "ubuntu-24.04": ("ubuntu", "24.04"),
           "ubuntu-26.04": ("ubuntu", "26.04")}
PROMPT = b"Choose a channel [1]:"
CANCELLED = b"Cancelled. Nothing was downloaded or installed."


def require(cond, message):
    if not cond:
        raise SystemExit(message)


def read_setting(path):
    return Path(path).read_text(encoding="ascii").strip()


def policy():
    aa = read_setting("/sys/module/apparmor/parameters/enabled")
    require(aa == "Y", "Guest stock AppArmor is not enabled.")
    prefix = Path("/proc/sys/kernel")
    values = {}
    for key in ("apparmor_restrict_unprivileged_userns", "unprivileged_userns_clone"):
        path = prefix / key
        values[key] = read_setting(path) if path.exists() else None
    return values


def device():
    path = Path("/dev/fuse")
    info = path.lstat()
    require(stat.S_ISCHR(info.st_mode) and os.access(path, os.R_OK | os.W_OK),
            "Ordinary account has no stock FUSE character device access.")
    return {"uid": info.st_uid, "gid": info.st_gid, "mode": stat.S_IMODE(info.st_mode),
            "major": os.major(info.st_rdev), "minor": os.minor(info.st_rdev)}


def environment(home):
    return {"PATH": "/usr/bin:/bin", "HOME": str(home), "LANG": "C.UTF-8", "LC_ALL": "C.UTF-8",
            "TERM": "xterm", "XDG_DATA_HOME": str(home / "data"),
            "XDG_CONFIG_HOME": str(home / "config"), "XDG_CACHE_HOME": str(home / "cache")}


def identity(image):
    info = image.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
            and not (info.st_mode & (stat.S_ISUID | stat.S_ISGID))
            and os.access(image, os.X_OK)
            and 0 < info.st_size <= 32 * 1024**2,
            "Candidate is not an ordinary executable regular launcher AppImage.")
    with image.open("rb") as source:
        head = source.read(20)
        require(head[:6] == b"\x7fELF\x02\x01" and head[8:11] == b"AI\x02"
                and head[18:20] == b"\x3e\x00", "Candidate is not x86-64 AppImage type 2.")
        source.seek(0)
        return hashlib.file_digest(source, "sha256").hexdigest(), info.st_size


def process_close(process):
    if process is None:
        return
    # On failure terminate the owned process group before closing its PTY.
    if process.poll() is None:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait(timeout=2)


def proof(image, env):
    with tempfile.TemporaryFile() as capture:
        process = subprocess.Popen([str(image), "--launcher-fuse-proof"], env=env,
                                   stdin=subprocess.DEVNULL, stdout=capture,
                                   stderr=subprocess.STDOUT, start_new_session=True)
        try:
            code = process.wait(timeout=20)
            capture.seek(0)
            output = capture.read(8193)
            require(code == 0 and output.strip() == b"SYMUL_LAUNCHER_NATIVE_FUSE_OK",
                    "Native mount proof failed: " + output[:4096].decode(errors="replace"))
        finally:
            process_close(process)


def cancel(image, env):
    master, slave = pty.openpty()
    output = bytearray()
    process = None
    try:
        process = subprocess.Popen([str(image), "--terminal-session"], env=env, start_new_session=True,
                                   stdin=slave, stdout=slave, stderr=slave)
        os.close(slave)
        slave = None
        deadline = time.monotonic() + 20
        sent = False
        while time.monotonic() < deadline:
            if not select.select([master], [], [], 0.25)[0]:
                if process.poll() is not None:
                    break
                continue
            try:
                block = os.read(master, 1024)
            except OSError as error:
                if error.errno != errno.EIO:  # the slave has closed
                    raise
                break
            if not block:
                break
            output.extend(block)
            require(len(output) <= 16384, "Launcher output exceeded the test cap.")
            if not sent and PROMPT in output:
                os.write(master, b"q\n")
                sent = True
        require(process.wait(timeout=3) == 0 and sent and CANCELLED in output,
                f"Default AppImage prompt/cancel was not witnessed: {bytes(output[:4096])!r}")
    finally:
        process_close(process)
        if slave is not None:
            os.close(slave)
        os.close(master)


def prepare_and_register(image, home, want):
    home.mkdir(mode=0o700)
    local = home / ".local"
    data = local / "share"
    apps = data / "applications"
    apps.mkdir(parents=True)
    for folder in (local, data, apps):
        folder.chmod(0o775)
    for _ in range(2):
        result = subprocess.run([str(image), "--install-launcher"], env=environment(home),
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=12, check=False)
        require(result.returncode == 0 and b"Launcher installed." in result.stdout,
                f"Native launcher setup failed: {result.stderr[:2000]!r}")
    require(all(stat.S_IMODE(path.stat().st_mode) == 0o755 for path in (local, data, apps)),
            "Setup didn't tighten the standard user folders.")
    folder = data / "symul-universal"
    installed = folder / FILENAME
    entry = apps / "org.symul.Launcher.desktop"
    require(stat.S_IMODE(folder.stat().st_mode) == 0o700 and identity(installed) == want
            and stat.S_IMODE(installed.stat().st_mode) == 0o700
            and f'Exec="{installed}"' in entry.read_text(encoding="utf-8")
            and f'Exec="{installed}" --uninstall' in entry.read_text(encoding="utf-8"),
            "Setup did not register the exact launcher and its Applications shortcut.")
    require(not (data / "symul").exists() and not (folder / "profiles").exists(),
            "Launcher setup unexpectedly created browser state.")


def package():
    result = subprocess.run(["/usr/bin/dpkg-query", "-W", r"-f=${Status}\t${Version}\t${Architecture}", "fuse3"],
                            text=True, check=False, capture_output=True, timeout=5)
    values = result.stdout.strip().split("\t")
    if result.returncode == 0 and len(values) == 3 and values[0] == "install ok installed":
        require(re.fullmatch(r"[0-9A-Za-z.+:~\-]{1,100}", values[1]) and values[2] == "amd64",
                "Unexpected native fuse3 package identity.")
        return {"name": "fuse3", "version": values[1], "architecture": values[2]}
    return None


def host_state(target):
    os_id = platform.freedesktop_os_release()
    require((os_id["ID"], os_id["VERSION_ID"]) == TARGETS[target] and platform.machine() == "x86_64",
            "Wrong pinned guest distro or architecture.")
    uid = os.getuid()
    groups = subprocess.check_output(["/usr/bin/id", "-Gn"], text=True, timeout=5).split()
    require(uid >= 1000 and uid == os.geteuid() and not set(groups).intersection(
            {"adm", "admin", "root", "sudo", "wheel", "fuse"}),
            "Native AppImage checks require a normal guest account.")
    settings = policy()
    if target.startswith("ubuntu-"):
        require(settings["apparmor_restrict_unprivileged_userns"] == "1"
                and settings["unprivileged_userns_clone"] == "1",
                "Unexpected stock Ubuntu user namespace restrictions.")
    return {"ordinary_uid": uid, "apparmor": True, "namespace_sysctls": settings,
            "fuse_device": device()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=TARGETS)
    parser.add_argument("--snapshot", action="store_true")
    parser.add_argument("--image", type=Path)
    parser.add_argument("--sha256")
    parser.add_argument("--size", type=int)
    parser.add_argument("--prerequisites", choices=("stock", "apt-fuse3"), default="stock")
    parser.add_argument("--baseline", type=Path)
    args = parser.parse_args()
    state = host_state(args.target)
    if args.snapshot:
        state["fuse3"] = package()
        print(json.dumps(state, sort_keys=True))
        return
    image = args.image
    require(image and image.is_absolute() and image.name == FILENAME and args.baseline
            and args.sha256 and re.fullmatch(r"[0-9a-f]{64}", args.sha256) and args.size,
            "Require an exact candidate path, before-state and SHA-256/size.")
    expected = json.loads(args.baseline.read_text(encoding="utf-8"))
    initial_fuse3 = expected.pop("fuse3")
    require(state == expected, "Stock AppArmor, namespace or FUSE device changed during provisioning.")
    fuse3 = package()
    if args.prerequisites == "apt-fuse3":
        require(initial_fuse3 is None and fuse3 is not None and os.access("/usr/bin/fusermount3", os.X_OK),
                "The declared stock distro pre-requisite was not independently observed.")
    else:
        require(initial_fuse3 == fuse3, "Stock qualification cannot change distro FUSE packages.")
    want = (args.sha256, args.size)
    require(identity(image) == want, "Candidate SHA-256 or size changed before launch.")
    with tempfile.TemporaryDirectory(prefix="symul-appimage-guest-") as work:
        base = Path(work)
        env = environment(base)
        proof(image, env)
        require(identity(image) == want, "Exact bytes changed between the two ordinary launches.")
        cancel(image, env)
        existing = ("symul-launcher", "installed-selection", "first-build", "versions", "profiles")
        require(not (base / ".local/share/symul-universal").exists()
                and not (base / "data/symul-universal").exists()
                and all(not (root / name).exists()
                        for root in (base / "data/symul", base / ".local/share/symul") for name in existing),
                "First-use cancellation left behind installation or profile state.")
        prepare_and_register(image, base / "setup", want)
    require(identity(image) == want and host_state(args.target) == state and package() == fuse3,
            "Candidate bytes or stock FUSE/security state changed after launch.")
    print(json.dumps({**state, "target": args.target, "architecture": "x86_64", "filename": FILENAME,
                      "sha256": args.sha256, "size": args.size, "prerequisites": args.prerequisites,
                      "fuse3": fuse3, "fuse_device_unchanged": True, "native_fuse_launch": True,
                      "pty_cancel": True, "graphical_no_stdin": False}, sort_keys=True))


if __name__ == "__main__":
    main()
