"""Remove only Symul's verified browser and launcher; keep every profile."""

from contextlib import ExitStack
import errno
import fcntl
import os
from pathlib import Path
import re
import stat
import subprocess

IMAGE = "Symul-Launcher-x86_64.AppImage"
SHORTCUT = "org.symul.Launcher.desktop"
LOCK = ".first-use.lock"
DEBIAN_UNINSTALLER = "symul-debian-offline-installer.sh"
UBUNTU_PACKAGE = "symul-ubuntu-managed"
UBUNTU_ENTRIES = (Path("/usr/bin/symul-managed"),
                  Path("/usr/share/applications/org.symul.ManagedBrowser.desktop"))
UBUNTUS = {"ubuntu-24.04", "ubuntu-26.04"}
VERSION = r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}"
CACHE_NAME = re.compile(rf"[a-f0-9]{{16}}-symul-{VERSION}-ubuntu-(?:24\.04|26\.04)-amd64\.deb")
DIR_FLAGS = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
FILE_FLAGS = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC


class UninstallCancelled(ValueError):
    pass


def need(condition, message):
    if not condition:
        raise ValueError(message)


def desktop_entry(exe, *, uninstall_action=False):
    raw = str(exe)
    need(not any(ord(char) < 32 or ord(char) == 127 for char in raw), "Unsafe launcher path.")
    command = raw.replace("\\", "\\\\\\\\").replace("%", "%%")
    for char in ('"', '$', chr(96)):
        command = command.replace(char, "\\\\" + char)
    base = ("[Desktop Entry]\nType=Application\nName=Symul Launcher\n"
            f'Exec="{command}"\nIcon=web-browser\nTerminal=false\nCategories=Network;WebBrowser;\n')
    if uninstall_action:
        base += ('Actions=Uninstall;\n\n[Desktop Action Uninstall]\nName=Uninstall Symul\n'
                 f'Exec="{command}" --uninstall\n')
    return base.encode()


def check_start(may_start):
    if not may_start():
        raise UninstallCancelled("Uninstall cancelled before changing anything.")


def lookup(name, directory):
    if directory is not None:
        try:
            return os.stat(name, dir_fd=directory, follow_symlinks=False)
        except FileNotFoundError:
            pass
    return None


def private(info, mode=None):
    return (info.st_uid == os.getuid() and not info.st_mode & 0o022
            and (mode is None or stat.S_IMODE(info.st_mode) == mode))


def child_folder(stack, directory, name, mode=None):
    info = lookup(name, directory)
    if info is None:
        return None
    need(stat.S_ISDIR(info.st_mode) and private(info, mode),
         f"Unexpected launcher directory: {name}. No files were removed.")
    fd = os.open(name, DIR_FLAGS, dir_fd=directory)
    stack.callback(os.close, fd)
    opened = os.fstat(fd)
    need(os.path.samestat(info, opened) and private(opened, mode),
         f"Launcher directory changed: {name}. No files were removed.")
    return fd


def regular(name, directory, mode=None):
    info = lookup(name, directory)
    if info is not None:
        need(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and private(info, mode),
             f"Unexpected file at {name}; it was not removed.")
    return info


def identity(info):
    if info is None:
        return None
    # A verification read can advance atime. Do not treat that as replacement.
    return (info.st_dev, info.st_ino, info.st_mode, info.st_uid, info.st_gid, info.st_nlink,
            info.st_size, info.st_mtime_ns, info.st_ctime_ns)


def read_checked(name, directory, info, size):
    fd = os.open(name, FILE_FLAGS, dir_fd=directory)
    with os.fdopen(fd, "rb") as stream:
        need(identity(os.fstat(stream.fileno())) == identity(info), f"File changed: {name}.")
        return stream.read(size)


def snapshot_launcher(stack, home, running_image):
    home_fd = os.open(home, DIR_FLAGS)
    stack.callback(os.close, home_fd)
    need(private(os.fstat(home_fd)), "Expected an owned, non-shared home directory.")
    local = child_folder(stack, home_fd, ".local")
    data = child_folder(stack, local, "share")
    cache = child_folder(stack, data, "symul-universal", 0o700)
    apps = child_folder(stack, data, "applications")
    planned = []
    image = home / ".local/share/symul-universal" / IMAGE
    if cache is not None:
        # The installer and setup take this same non-blocking lock. Do not
        # create it during uninstall or replace an unsafe/missing lock.
        lock = regular(LOCK, cache, 0o600)
        names = os.listdir(cache)
        managed = [name for name in names if name == IMAGE or CACHE_NAME.fullmatch(name)]
        if lock is not None:
            fd = os.open(LOCK, FILE_FLAGS, dir_fd=cache)
            stack.callback(os.close, fd)
            need(identity(os.fstat(fd)) == identity(lock), "The launcher lock changed.")
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise ValueError("Close any other Symul setup or installer window first.") from None
        else:
            need(not managed, "The launcher is missing its setup lock; no files were removed.")
        appimage = regular(IMAGE, cache, 0o700)
        if appimage is not None:
            need(Path(running_image) == image, "Use the installed Symul Launcher to remove it.")
            head = read_checked(IMAGE, cache, appimage, 20)
            need(head[:6] == b"\x7fELF\x02\x01" and head[8:11] == b"AI\x02"
                 and head[18:20] == b"\x3e\x00", "The installed launcher is not an x86-64 AppImage.")
        for name in sorted(managed):
            info = regular(name, cache)
            need(info is not None, f"Launcher file changed: {name}.")
            planned.append((cache, name, info))
        if lock is not None:
            planned.append((cache, LOCK, lock))

    shortcut = regular(SHORTCUT, apps)
    if shortcut is not None:
        entry = read_checked(SHORTCUT, apps, shortcut, 16385)
        need(entry in (desktop_entry(image), desktop_entry(image, uninstall_action=True)),
             "The Applications shortcut is not one created by Symul; it was not removed.")
        planned.insert(0, (apps, SHORTCUT, shortcut))
    return data, cache, planned


def clean_launcher(data, cache, planned):
    # Recheck the complete plan after any package-manager work before
    # unlinking, and leave unrecognized files or directories in place.
    for directory, name, info in planned:
        need(identity(regular(name, directory)) == identity(info), f"File changed since review: {name}.")
    if cache is not None:
        live = lookup("symul-universal", data)
        need(live is not None and os.path.samestat(live, os.fstat(cache)),
             "The launcher folder changed since review.")
    for directory, name, info in planned:
        need(identity(regular(name, directory)) == identity(info), f"File changed during removal: {name}.")
        os.unlink(name, dir_fd=directory)
    if cache is not None:
        try:
            os.rmdir("symul-universal", dir_fd=data)
        except OSError as error:
            if error.errno not in (errno.ENOTEMPTY, errno.EEXIST):
                raise
            return True
    return False


def installed_ubuntu_version(target):
    result = subprocess.run(
        ["/usr/bin/dpkg-query", "--show", "--showformat=${Status}\n${Architecture}\n${Version}\n", UBUNTU_PACKAGE],
        env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"}, capture_output=True, text=True, timeout=15,
    )
    lines = result.stdout.splitlines()
    missing = (result.returncode == 1 and not lines and
               result.stderr.strip() == f"dpkg-query: no packages found matching {UBUNTU_PACKAGE}")
    residual = (result.returncode == 0 and len(lines) == 3 and
                lines[0] in ("deinstall ok config-files", "purge ok not-installed", "unknown ok not-installed"))
    if (missing or residual) and not any(os.path.lexists(path) for path in UBUNTU_ENTRIES):
        return None
    ubuntu = re.escape(target.removeprefix("ubuntu-"))
    need(result.returncode == 0 and len(lines) == 3 and lines[:2] == ["install ok installed", "amd64"]
         and re.fullmatch(rf"{VERSION}(?:~test)?-[1-9][0-9]*~ubuntu{ubuntu}", lines[2]),
         "The Ubuntu package state is not recognized; the launcher was kept.")
    return lines[2]


def _debian_entries(home):
    data = Path(os.environ.get("XDG_DATA_HOME") or home / ".local/share")
    need(data.is_absolute() and data.is_relative_to(home) and data.resolve() == data,
         "Use the reviewed Debian installer for external or linked XDG data paths.")
    home_fd = os.open(home, DIR_FLAGS)
    with ExitStack() as stack:
        stack.callback(os.close, home_fd)
        parent = home_fd
        for part in data.relative_to(home).parts:
            parent = child_folder(stack, parent, part)
        root = child_folder(stack, parent, "symul", 0o700)
        native = regular("symul-launcher", root)
        versions = child_folder(stack, root, "versions", 0o700)
        apps = child_folder(stack, parent, "applications")
        shortcut_name = "org.symul.BrowserUser.desktop"
        shortcut = regular(shortcut_name, apps)
        if native is None and versions is None:
            # A legacy Python first-use shortcut may predate this AppImage.
            return data, False
        if shortcut is not None:
            raw = str(data / "symul/symul-launcher")
            expected_exec = desktop_entry(raw).splitlines()[3] + b" --installed\n"
            expected_entry = (b"[Desktop Entry]\nType=Application\nName=Symul Browser\n" + expected_exec
                              + b"Icon=web-browser\nTerminal=false\nCategories=Network;WebBrowser;\n"
                                b"StartupWMClass=org.symul.BrowserUser\n")
            need(read_checked(shortcut_name, apps, shortcut, 16385) == expected_entry,
                 "The Debian browser shortcut points elsewhere; it was not removed.")
        return data, True


def remove_debian_browser(home, may_start):
    data, installed = _debian_entries(home)
    if not installed:
        return False
    helper = Path(__file__).resolve().with_name(DEBIAN_UNINSTALLER)
    try:
        info = helper.lstat()
    except FileNotFoundError:
        raise ValueError("This build lacks the bundled Debian uninstaller; the launcher and browser were kept.") from None
    need(stat.S_ISREG(info.st_mode) and info.st_uid in (0, os.getuid()) and not info.st_mode & 0o022,
         "The bundled Debian uninstaller is not verified.")
    check_start(may_start)
    subprocess.run(["/bin/sh", str(helper), "uninstall"],
                   env={"HOME": str(home), "XDG_DATA_HOME": str(data), "PATH": "/usr/bin:/bin"},
                   stdin=subprocess.DEVNULL, capture_output=True, check=True)
    _, installed = _debian_entries(home)
    need(not installed and not os.path.lexists(data / "applications/org.symul.BrowserUser.desktop"),
         "Debian browser removal did not finish; the launcher was kept.")
    return True


def uninstall(target, *, remove_browser, running_image, remove_ubuntu=None, report=lambda message: None,
              may_start=lambda: True):
    """Call from a verified installed Launcher only after explicit confirmation."""
    need(type(remove_browser) is bool and target in UBUNTUS | {"debian-13"}, "Unexpected uninstall scope.")
    need(os.getuid() != 0 and os.getuid() == os.geteuid() and os.getgid() == os.getegid(),
         "Open the launcher as your ordinary user, not sudo.")
    check_start(may_start)
    home = Path.home().resolve(strict=True)
    browser_removed = False
    with ExitStack() as stack:
        data, cache, planned = snapshot_launcher(stack, home, running_image)
        if remove_browser:
            report("Checking the browser installation…")
            if target in UBUNTUS:
                version = installed_ubuntu_version(target)
                if version is not None:
                    need(remove_ubuntu is not None,
                         "The graphical package service is unavailable; the browser and launcher were kept.")
                    check_start(may_start)
                    remove_ubuntu(version, on_status=report, may_start=may_start)
                    need(installed_ubuntu_version(target) is None,
                         "The Ubuntu package manager has not confirmed removal; the launcher was kept.")
                    browser_removed = True
            else:
                browser_removed = remove_debian_browser(home, may_start)

        # A late Cancel cannot undo the browser package manager's completed transaction.
        if not browser_removed:
            check_start(may_start)
        report("Removing the launcher and its saved installer…")
        try:
            leftovers = clean_launcher(data, cache, planned)
        except (ValueError, OSError) as error:
            if browser_removed:
                raise ValueError(f"The browser was removed, but launcher cleanup could not finish: {error}") from None
            raise
    result = "Symul browser and launcher removed." if browser_removed else "Symul launcher removed."
    result += " Browsing profiles were kept."
    if browser_removed and target in UBUNTUS:
        result += " Reboot before reinstalling so Ubuntu can clear the retained AppArmor policy."
    if leftovers:
        result += " Unrecognized files in the launcher folder were left alone."
    return result
