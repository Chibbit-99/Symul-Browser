#!/usr/bin/python3 -I
"""Launcher-only entry point for Symul's x86-64 universal Linux release."""
import argparse
from contextlib import ExitStack
import errno
import grp
import hashlib
import json
import os
from pathlib import Path
import platform
import pwd
import re
import runpy
import shutil
import stat
import subprocess
import sys
import tempfile
from urllib.error import URLError

HERE = Path(__file__).resolve().parent
BASE = runpy.run_path(str(HERE / "symul-first-use.py"))
need, api, asset, download, decode = (BASE[key] for key in ("need", "api", "asset", "download", "decode"))
FILENAME = "Symul-Launcher-x86_64.AppImage"
MANIFEST = "linux-universal.json"
DESKTOP = "org.symul.Launcher.desktop"
VERSION = r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}"
TAG = re.compile(rf"v({VERSION})-linux-universal", re.ASCII)
COMMIT = re.compile(r"[0-9a-f]{40}", re.ASCII)
DIGEST = re.compile(r"[0-9a-f]{64}", re.ASCII)
ASSET_NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,125}", re.ASCII)
TARGETS = {"debian-13", "ubuntu-24.04", "ubuntu-26.04"}
DEB_NAME = "symul-ubuntu-managed"
MAXIMUM = 3 * 1024**3
SMALL = 1024**2


def target_system():
    os_info = platform.freedesktop_os_release()
    target = os_info.get("ID", "") + "-" + os_info.get("VERSION_ID", "")
    need(platform.system() == "Linux" and platform.machine() == "x86_64" and target in TARGETS,
         "This launcher supports Debian 13 and Ubuntu 24.04/26.04 on x86-64.")
    need(os.getuid() != 0 and os.getuid() == os.geteuid() and os.getgid() == os.getegid(),
         "Open Symul as your ordinary user, not sudo.")
    return target


def choose_channel():
    need(sys.stdin.isatty(), "Open the launcher in your desktop or a terminal to choose a channel.")
    print("Install Symul Browser:\n  1. Stable (default)\n  2. Prerelease (unstable)\n  Q. Cancel")
    choice = input("Choose a channel [1]: ").strip().lower()
    if choice in ("", "1"):
        return False
    if choice == "2":
        print("Warning: prereleases can fail to launch or lose data.")
        if input("Type PRERELEASE to continue: ") == "PRERELEASE":
            return True
    print("Cancelled. Nothing was downloaded or installed.")
    return None


def release_identity(info, prerelease):
    need(isinstance(info, dict) and info.get("draft") is False and info.get("prerelease") is prerelease
         and type(info.get("id")) is int and info["id"] > 0
         and isinstance(info.get("published_at"), str) and info["published_at"],
         "Invalid/unpublished release or unexpected channel.")
    tag = info.get("tag_name")
    match = TAG.fullmatch(tag) if isinstance(tag, str) else None
    need(match, "Unexpected universal Linux release tag.")
    return tag, match[1], info["id"]


def latest(prerelease):
    by_version = {}
    for page in range(1, 11):
        releases = api(f"/releases?per_page=100&page={page}")
        need(isinstance(releases, list) and len(releases) <= 100, "Invalid GitHub release listing.")
        for info in releases:
            need(isinstance(info, dict), "Malformed release listing.")
            tag = info.get("tag_name")
            if (isinstance(tag, str) and TAG.fullmatch(tag) and info.get("draft") is False
                    and info.get("prerelease") is prerelease):
                candidate = release_identity(info, prerelease)
                key = tuple(map(int, candidate[1].split(".")))
                need(key not in by_version, "Duplicate universal release version.")
                by_version[key] = candidate
        if len(releases) < 100:
            break
    else:
        raise ValueError("Too many GitHub release pages; no download started.")
    need(by_version, "No published universal Linux release was found in this channel.")
    return by_version[max(by_version)]


def platform_contract(version):
    return {
        "debian-13": {"kind": "debian-per-user", "package": "install.sh"},
        **{
            "ubuntu-" + distro: {
                "kind": "ubuntu-managed-deb", "package": f"symul-{version}-ubuntu-{distro}-amd64.deb"}
            for distro in ("24.04", "26.04")
        },
    }


def validate_manifest(raw, tag, version, prerelease):
    m = decode(raw)
    need(isinstance(m, dict) and set(m) == {
        "schema", "tag", "version", "commit", "architecture", "prerelease", "assets", "platforms",
    }, "Invalid universal release manifest fields.")
    need(type(m["schema"]) is int and m["schema"] == 1 and m["tag"] == tag and m["version"] == version
         and m["prerelease"] is prerelease and m["architecture"] == "x86_64"
         and isinstance(m["commit"], str) and COMMIT.fullmatch(m["commit"])
         and m["platforms"] == platform_contract(version), "Universal release identity/target mismatch.")
    records = m["assets"]
    required = {FILENAME, "build.json", "install.sh", "symul-launcher",
                f"symul-{version}-linux-x86_64-{m['commit'][:12]}.tar.gz"}
    for distro in ("24.04", "26.04"):
        required.update({m["platforms"]["ubuntu-" + distro]["package"],
                         f"ubuntu-{distro}-producer.json", f"ubuntu-{distro}-acceptance.json"})
    need(isinstance(records, dict) and required <= records.keys() and len(records) <= 40
         and MANIFEST not in records, "Missing or invalid universal release inventory.")
    for name, item in records.items():
        need(ASSET_NAME.fullmatch(name) and isinstance(item, dict) and set(item) == {"sha256", "size"}
             and type(item["size"]) is int and 0 < item["size"] <= MAXIMUM
             and isinstance(item["sha256"], str) and DIGEST.fullmatch(item["sha256"]),
             "Malformed universal asset inventory.")
    return m


def published_release(prerelease, directory):
    identity = latest(prerelease)
    tag, version, _ = identity
    release = api(f"/releases/tags/{tag}")
    need(release_identity(release, prerelease) == identity, "GitHub release changed during verification.")
    raw = directory / MANIFEST
    download(asset(release, tag, MANIFEST, SMALL), raw)
    manifest = validate_manifest(raw.read_bytes(), tag, version, prerelease)
    actual_ref = api(f"/git/ref/tags/{tag}")
    commit = manifest["commit"]
    target = actual_ref.get("object") if isinstance(actual_ref, dict) else None
    need(isinstance(target, dict) and actual_ref.get("ref") == f"refs/tags/{tag}"
         and target.get("sha") == commit and target.get("type") == "commit",
         "The exact lightweight GitHub release tag does not bind the selected commit.")
    # Check all declared identities at once; only selected-platform payloads are downloaded.
    for name in manifest["assets"]:
        asset_in_release(release, manifest, name)
    return release, manifest


def asset_in_release(release, m, name):
    uploaded = asset(release, m["tag"], name, MAXIMUM)
    expected = m["assets"][name]
    need(uploaded[1:] == (expected["size"], "sha256:" + expected["sha256"]),
         f"GitHub and the manifest disagree on {name}.")
    return uploaded


def fetch(release, m, name, directory, *, on_bytes=None, cancelled=None):
    info = asset_in_release(release, m, name)
    if name.endswith(".json"):
        need(info[1] <= SMALL, "Release descriptor exceeds its size cap.")
    path = directory / name
    download(info, path, on_bytes=on_bytes, cancelled=cancelled)
    return path


def transfer_status(report, checkpoint):
    if report is None:
        return None

    def progress(received, total):
        checkpoint()
        report("Downloading the browser package…", received=received, total=total)

    return progress


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def installed_ubuntu(target):
    dpkg = subprocess.run(["/usr/bin/dpkg-query", "--show",
                           "--showformat=${Status}\\n${Architecture}\\n${Version}\\n", DEB_NAME],
                          capture_output=True, text=True, timeout=15)
    paths = (Path("/usr/bin/symul-managed"),
             Path("/usr/share/applications/org.symul.ManagedBrowser.desktop"))
    uploaded = dpkg.stdout.splitlines()
    distro = re.escape(target.removeprefix("ubuntu-"))
    config_only = (dpkg.returncode == 0 and len(uploaded) == 3
                   and uploaded[:2] == ["deinstall ok config-files", "amd64"]
                   and re.fullmatch(rf"{VERSION}(?:~test)?-[1-9][0-9]*~ubuntu{distro}", uploaded[2]))
    if (dpkg.returncode == 1 or config_only) and not any(os.path.lexists(path) for path in paths):
        return None
    need(dpkg.returncode == 0 and len(uploaded) == 3 and
         uploaded[:2] == ["install ok installed", "amd64"]
         and re.fullmatch(rf"{VERSION}(?:~test)?-[1-9][0-9]*~ubuntu{distro}", uploaded[2]),
         "The matching Ubuntu package is not installed. Use the package manager for this Ubuntu release.")
    launcher = paths[0]
    for path in (launcher, *launcher.parents):
        result = path.lstat()
        kind_ok = stat.S_ISREG(result.st_mode) if path == launcher else stat.S_ISDIR(result.st_mode)
        need(kind_ok and result.st_uid == result.st_gid == 0 and not result.st_mode & 0o6022,
             "Unexpected system launcher ownership or permissions.")
    need(os.access(launcher, os.X_OK), "The Ubuntu package launcher is not executable.")
    return launcher


def protected_home():
    home = Path.home().resolve(strict=True)
    info = home.stat()
    need(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid() and not (info.st_mode & 0o022),
         "Expected an owned, non-shared home directory.")
    return home


def owned_dir(path, private=False):
    path.mkdir(exist_ok=True, mode=0o700)
    info = path.lstat()
    need(path.resolve() == path and stat.S_ISDIR(info.st_mode),
         f"Launcher folder {path} must be a directory, not a symlink.")
    need(info.st_uid == os.getuid(), f"Launcher folder {path} must be owned by your user.")
    mode = stat.S_IMODE(info.st_mode)
    need(not (mode & 0o022), f"Launcher folder {path} is group- or world-writable (mode {mode:04o}). "
         "Use a private location; the launcher did not change permissions.")
    need(not private or mode == 0o700, f"Launcher folder {path} needs mode 0700; found {mode:04o}.")
    return path


def ubuntu_payload(release, manifest, target, directory, retained, *,
                   report=None, checkpoint=lambda: None, cancelled=None):
    distro = target.removeprefix("ubuntu-")
    path = manifest["platforms"][target]["package"]
    producer_file = fetch(release, manifest, f"ubuntu-{distro}-producer.json", directory)
    accepted_file = fetch(release, manifest, f"ubuntu-{distro}-acceptance.json", directory)
    p, a = (decode(file.read_bytes()) for file in (producer_file, accepted_file))
    package_hash = manifest["assets"][path]["sha256"]
    need(isinstance(p, dict) and isinstance(a, dict) and p.get("schema") == 1
         and p.get("architecture") == "amd64" and p.get("package") == DEB_NAME
         and p.get("ubuntu") == distro and p.get("source_commit") == manifest["commit"]
         and p.get("package_sha256") == package_hash
         and p.get("package_size") == manifest["assets"][path]["size"]
         and a.get("schema") == "symul-ubuntu-managed/1" and a.get("commit") == manifest["commit"]
         and a.get("candidate_sha256") == package_hash
         and a.get("candidate_receipt_sha256") == manifest["assets"][producer_file.name]["sha256"]
         and isinstance(a.get("stock_policy"), dict) and a["stock_policy"].get("ubuntu") == distro,
         "The Ubuntu native acceptance descriptor does not bind this package.")
    meta = a.get("candidate_package")
    channel = "~test" if manifest["prerelease"] else ""
    upstream = re.escape(manifest["version"] + channel)
    expected_version = rf"{upstream}-[1-9][0-9]*~ubuntu{re.escape(distro)}"
    need(isinstance(meta, dict) and set(meta) == {"Package", "Version", "Architecture"}
         and meta == {"Package": DEB_NAME, "Version": p.get("dpkg_version"), "Architecture": "amd64"}
         and isinstance(meta["Version"], str) and len(meta["Version"]) <= 90
         and re.fullmatch(expected_version, meta["Version"])
         and a.get("shared_ordinary_profile") is True and a.get("cookie_reopen") is True,
         "Unexpected Ubuntu candidate metadata or native profile witness.")
    checkpoint()
    if os.path.lexists(retained):
        if report is not None:
            report("Checking the saved browser package…")
        info = BASE["regular"](retained)
        need(info is not None and info.st_size == manifest["assets"][path]["size"] and digest(retained) == package_hash,
             "The saved Ubuntu installer does not match the published package; it was not opened or replaced.")
        asset_in_release(release, manifest, path)
        package = retained
    else:
        package = fetch(release, manifest, path, directory, on_bytes=transfer_status(report, checkpoint),
                        cancelled=cancelled)
    checkpoint()
    if report is not None:
        report("Verifying the browser package…")
    actual = {field: subprocess.check_output(
        ["/usr/bin/dpkg-deb", "--field", str(package), field], text=True, timeout=20).strip()
        for field in meta}
    need(actual == meta, "The downloaded .deb identity does not match its acceptance receipt.")
    return package, meta["Version"]


def retain_ubuntu(release, m, target, work, *, report=None, checkpoint=lambda: None, cancelled=None):
    # Retain the verified package for the system installer, and reuse it only
    # after independently verifying the current release, receipts and local bytes.
    _, data = PrivatePaths(protected_home()).directories()
    name = m["platforms"][target]["package"]
    dest = data / (m["assets"][name]["sha256"][:16] + "-" + name)
    package, version = ubuntu_payload(release, m, target, work, dest, report=report, checkpoint=checkpoint,
                                      cancelled=cancelled)
    if package != dest:
        os.link(package, dest, follow_symlinks=False)
        package.unlink()
    info = BASE["regular"](dest)
    need(info is not None and digest(dest) == m["assets"][name]["sha256"],
         "A different or unsafe package is already present.")
    return dest, version


def offer_ubuntu(release, m, target, work):
    # Explicit diagnostic terminal path only, not a desktop install success.
    dest, _ = retain_ubuntu(release, m, target, work)
    print(f"Verified package file: {dest}")
    print("Open this file in Ubuntu's package installer and follow its approval prompt. "
          "If an archive viewer appears, close it and choose Open With → your system package installer. "
          "Open Symul Launcher again when installation is complete.", flush=True)
    try:
        subprocess.run(["/usr/bin/gio", "open", str(dest)], check=True, timeout=20)
    except (OSError, subprocess.SubprocessError) as error:
        raise ValueError(f"No graphical package handler opened the verified file: {dest}") from error


def install_debian(release, m, root, work, *, report=None, checkpoint=lambda: None, cancelled=None):
    old_pending = root / BASE["PENDING"]
    need(not os.path.lexists(old_pending), "Finish the existing Debian launcher setup before replacing it.")
    need(not any(os.path.lexists(root / name) for name in ("symul-launcher", "versions", "profiles")),
         "An incomplete or retained Debian browser profile exists. Use its supported same-build recovery.")
    build = decode(fetch(release, m, "build.json", work).read_bytes())
    need(isinstance(build, dict) and type(build.get("schema")) is int and build["schema"] == 1
         and (build.get("version"), build.get("platform"), build.get("architecture"), build.get("mode"),
              build.get("commit")) == (m["version"], "debian-13", "x86_64", "manual", m["commit"]),
         "Wrong Debian build metadata for the selected release.")
    archive_name = f"symul-{m['version']}-linux-x86_64-{m['commit'][:12]}.tar.gz"
    bootstrap, launcher = (fetch(release, m, name, work) for name in ("install.sh", "symul-launcher"))
    archive = fetch(release, m, archive_name, work, on_bytes=transfer_status(report, checkpoint),
                    cancelled=cancelled)
    checkpoint()
    if report is not None:
        report("Installing the verified browser…")
    ready = BASE["existing"](root)
    if ready:
        return ready
    subprocess.run(
        ["/bin/sh", str(bootstrap), "install", "--archive", str(archive), "--sha256",
         m["assets"][archive_name]["sha256"], "--source-commit", m["commit"], "--launcher",
         str(launcher), "--launcher-sha256", m["assets"]["symul-launcher"]["sha256"]],
        check=True, stdin=subprocess.DEVNULL,
    )
    ready = BASE["existing"](root)
    need(ready, "The Debian package did not record a first install.")
    return ready


def open_browser(target):
    home = protected_home()
    if target == "debian-13":
        _, root, _ = BASE["paths"]()
        with BASE["first_use_lock"](root):
            launcher = BASE["existing"](root)
            if launcher is None:
                selected = choose_channel()
                if selected is None:
                    return
                with tempfile.TemporaryDirectory(prefix=".symul-universal-", dir=home) as path:
                    release, m = published_release(selected, Path(path))
                    launcher = install_debian(release, m, root, Path(path))
        subprocess.run([str(launcher), "--installed"], check=True)
        return
    launcher = installed_ubuntu(target)
    if launcher is not None:
        subprocess.run([str(launcher)], check=True)
        return
    selected = choose_channel()
    if selected is None:
        return
    _, cache = PrivatePaths(home).directories()
    with BASE["first_use_lock"](cache):
        # The target may be mounted separately from HOME; verified .deb
        # staging and the retained final link must share a filesystem.
        with tempfile.TemporaryDirectory(prefix=".symul-universal-", dir=cache) as path:
            release, m = published_release(selected, Path(path))
            offer_ubuntu(release, m, target, Path(path))


class PrivatePaths:
    def __init__(self, home):
        # Keep same predictable profile-independent path for the setup command.
        # The distro's own browser profile remains under that distro's installer.
        self.home = home

    def directories(self):
        local = owned_dir(self.home / ".local")
        data = owned_dir(local / "share")
        return data, owned_dir(data / "symul-universal", private=True)


def ordinary_private_group():
    uid, gid = os.getuid(), os.getgid()
    if uid == 0 or uid != os.geteuid() or gid != os.getegid():
        return None
    account = pwd.getpwuid(uid)
    group = grp.getgrgid(gid)
    if (account.pw_gid != gid or account.pw_name != group.gr_name
            or any(name != account.pw_name for name in group.gr_mem)
            or any(other.pw_gid == gid and other.pw_uid != uid for other in pwd.getpwall())):
        return None
    return gid


def prepare_launcher_folders(home):
    # A common Ubuntu user-private umask leaves these directories at 0775.
    # Preflight all existing components before tightening any of them. Work
    # with directory descriptors so symlinks cannot redirect a permission change.
    uid = os.getuid()
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
    with ExitStack() as cleanup:
        def opened(path, parent=None):
            fd = os.open(path, flags, dir_fd=parent)
            cleanup.callback(os.close, fd)
            return fd

        parent = opened(home)
        info = os.fstat(parent)
        need(info.st_uid == uid and not (info.st_mode & 0o022),
             "Expected an owned, non-shared home directory.")
        pending = []
        path = home
        for name in (".local", "share", "applications"):
            path /= name
            try:
                parent = opened(name, parent)
            except FileNotFoundError:
                break  # The normal setup creates missing folders with mode 0700.
            except OSError as error:
                if error.errno not in (errno.ELOOP, errno.ENOTDIR):
                    raise
                raise ValueError(f"Launcher folder {path} must be a directory, not a symlink.") from None
            info = os.fstat(parent)
            need(info.st_uid == uid, f"Launcher folder {path} must be owned by your user.")
            mode = stat.S_IMODE(info.st_mode)
            if not mode & 0o022:
                continue
            need(mode == 0o775 and info.st_gid == ordinary_private_group(),
                 f"Launcher folder {path} has mode {mode:04o} and is not an ordinary private-group folder. "
                 "The launcher did not change permissions.")
            for attribute in ("system.posix_acl_access", "system.posix_acl_default"):
                try:
                    os.getxattr(parent, attribute)
                except OSError as error:
                    if error.errno not in (errno.ENODATA, errno.ENOTSUP):
                        raise
                else:
                    raise ValueError(f"Launcher folder {path} has custom access rules; "
                                     "the launcher did not change permissions.") from None
            pending.append((parent, path, mode))
        for fd, path, mode in pending:
            os.fchmod(fd, mode & ~0o020)
            print(f"Removed group write permission from {path} for launcher setup.")


def install_launcher():
    home = protected_home()
    src = Path(os.environ["APPIMAGE"]).resolve(strict=True)
    need(BASE["regular"](src) is not None and os.access(src, os.X_OK)
         and src.stat().st_size <= 20 * 1024**2, "Expected the launcher AppImage you just opened.")
    need(first_mount(), "Run the normal launcher AppImage; this is not an extraction command.")
    raw = str(home / ".local/share/symul-universal" / FILENAME)
    need(not any(ord(char) < 32 or ord(char) == 127 for char in raw), "Unsafe launcher path.")
    prepare_launcher_folders(home)
    data, folder = PrivatePaths(home).directories()
    apps = owned_dir(data / "applications")
    exe, desktop = folder / FILENAME, apps / DESKTOP
    uninstall = runpy.run_path(str(HERE / "symul-launcher-uninstall.py"))
    entry = uninstall["desktop_entry"](exe, uninstall_action=True)
    with BASE["first_use_lock"](folder):
        present, existing_entry = BASE["regular"](exe), BASE["read_small"](desktop)
        need((present is None or digest(exe) == digest(src)) and existing_entry in (None, entry),
             "A different launcher/shortcut already exists; nothing was replaced.")
        if present is None:
            with tempfile.NamedTemporaryFile(dir=folder) as copy:
                with src.open("rb") as content:
                    shutil.copyfileobj(content, copy)
                copy.flush()
                os.fsync(copy.fileno())
                os.chmod(copy.name, 0o700)
                os.link(copy.name, exe, follow_symlinks=False)
        if existing_entry is None:
            BASE["write_new"](desktop, entry)
    print("Launcher installed. Open Symul Launcher from Applications. No browser was downloaded.")


def first_mount():
    appdir = os.environ.get("APPDIR")
    if not appdir or not os.environ.get("APPIMAGE"):
        return False
    expected = str(Path(appdir).resolve(strict=True))
    if expected != str(HERE.parents[2]):
        return False
    for line in Path("/proc/self/mountinfo").read_text(encoding="utf-8", errors="surrogateescape").splitlines():
        before, sep, after = line.partition(" - ")
        fields = before.split()
        if sep and len(fields) >= 6 and after.split() and after.split()[0].startswith("fuse"):
            path = re.sub(r"\\([0-7]{3})", lambda m: chr(int(m[1], 8)), fields[4])
            if path == expected:
                return True
    return False


def gui_browser(target, *, manage=False):
    ui = runpy.run_path(str(HERE / "symul-launcher-ui.py"))
    packagekit = runpy.run_path(str(HERE / "symul-ubuntu-packagekit.py"))
    removal = runpy.run_path(str(HERE / "symul-launcher-uninstall.py"))

    def locate():
        if target == "debian-13":
            _, root, _ = BASE["paths"]()
            return BASE["existing"](root)
        return installed_ubuntu(target)

    def start(prerelease, report, cancelled):
        def checkpoint():
            if cancelled.is_set():
                raise ui["Cancelled"]()

        checkpoint()
        launcher = locate()
        installed_now = launcher is None
        if launcher is None:
            if target != "debian-13":
                report("Checking Ubuntu’s desktop installer…")
                packagekit["check_available"]()
            checkpoint()
            home = protected_home()
            if target == "debian-13":
                _, root, _ = BASE["paths"]()
            else:
                _, root = PrivatePaths(home).directories()
            with BASE["first_use_lock"](root):
                # Another launcher may have completed before this lock was acquired.
                launcher = locate()
                if launcher is None:
                    with tempfile.TemporaryDirectory(prefix=".symul-universal-", dir=home if target == "debian-13" else root) as tmp:
                        work = Path(tmp)
                        report("Checking the selected Symul release…")
                        release, manifest = published_release(prerelease, work)
                        checkpoint()
                        report("Checking the browser package information…")
                        try:
                            if target == "debian-13":
                                launcher = install_debian(release, manifest, root, work, report=report,
                                                          checkpoint=checkpoint, cancelled=cancelled)
                            else:
                                path, version = retain_ubuntu(release, manifest, target, work, report=report,
                                                              checkpoint=checkpoint, cancelled=cancelled)
                        except BASE["DownloadCancelled"] as error:
                            raise ui["Cancelled"]() from error
                        if target != "debian-13":
                            checkpoint()
                            info = manifest["assets"][manifest["platforms"][target]["package"]]
                            try:
                                launcher = packagekit["install_ubuntu"](
                                    path, version, expected_sha256=info["sha256"], expected_size=info["size"],
                                    installed_launcher=locate, on_status=report,
                                    may_start=lambda: not cancelled.is_set())
                            except packagekit["PackageInstallCancelled"] as error:
                                if cancelled.is_set():
                                    raise ui["Cancelled"]() from error
                                raise
        if cancelled.is_set():
            if installed_now:
                return "Symul is installed. Browser launch was cancelled; you can open it from Applications."
            raise ui["Cancelled"]()
        report("Starting Symul…")
        args = [str(launcher)] + (["--installed"] if target == "debian-13" else [])
        env = {name: value for name, value in os.environ.items()
               if not name.startswith("APPIMAGE") and name not in {"APPDIR", "NO_CLEANUP"}}
        with open(os.devnull, "rb") as unused_input:
            process = subprocess.Popen(args, env=env, stdin=unused_input, stdout=subprocess.DEVNULL,
                                       stderr=subprocess.DEVNULL, start_new_session=True)
        try:
            code = process.wait(timeout=0.75)
        except subprocess.TimeoutExpired:
            pass
        else:
            need(code == 0, "Symul could not start. The launcher did not change your profile.")
        return "Browser start requested. Close this window when Symul opens."

    def uninstall(remove_browser, report, cancelled):
        try:
            return removal["uninstall"](
                target, remove_browser=remove_browser, running_image=image,
                remove_ubuntu=packagekit["remove_ubuntu"], report=report,
                may_start=lambda: not cancelled.is_set())
        except (removal["UninstallCancelled"], packagekit["PackageInstallCancelled"]) as error:
            if cancelled.is_set():
                raise ui["Cancelled"]() from error
            raise

    try:
        need(first_mount(), "Open this launcher as an ordinary AppImage.")
        image = Path(os.environ["APPIMAGE"]).resolve(strict=True)
        installed_image = protected_home() / ".local/share/symul-universal" / FILENAME
        can_remove = image == installed_image and BASE["regular"](image) is not None
        need(not manage or can_remove, "Open the installed Symul Launcher from Applications to manage it.")
        ui["run"](start, installed=locate() is not None, uninstall=uninstall if can_remove else None,
                  manage=manage, managed=target.startswith("ubuntu-"))
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        ui["show_error"](str(error))
        raise SystemExit(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--install-launcher", action="store_true")
    mode.add_argument("--gui", action="store_true", help=argparse.SUPPRESS)
    mode.add_argument("--manage", "--uninstall", dest="manage", action="store_true")
    mode.add_argument("--launcher-fuse-proof", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    os.umask(0o077)
    if args.launcher_fuse_proof:
        need(first_mount(), "The AppImage was not invoked through a live ordinary FUSE mount.")
        print("SYMUL_LAUNCHER_NATIVE_FUSE_OK")
    else:
        target = target_system()
        if args.install_launcher:
            install_launcher()
        elif args.gui or args.manage:
            gui_browser(target, manage=args.manage)
        else:
            open_browser(target)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, URLError, EOFError, KeyError, subprocess.SubprocessError) as error:
        print(f"Symul launcher stopped: {error}", file=sys.stderr)
        if not sys.argv[1:] and sys.stdin.isatty():
            try:
                input("Press Enter to close.")
            except (OSError, EOFError, KeyboardInterrupt):
                pass
        sys.exit(1)
