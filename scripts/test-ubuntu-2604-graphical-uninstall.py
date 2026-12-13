#!/usr/bin/python3 -I
"""Optional real uninstall continuation for the offline Ubuntu 26.04 guest.

Import from the graphical PackageKit install witness after it has closed its
owned test browser and independently verified the installed package/profile.
Never run this against a workstation or through an SSH-launched desktop.
"""

import hashlib
import os
from pathlib import Path
import re
import stat
import subprocess


PACKAGE = "symul-ubuntu-managed"
LAUNCHER = Path("/usr/bin/symul-managed")
BROWSER_SHORTCUT = Path("/usr/share/applications/org.symul.ManagedBrowser.desktop")
MANAGED_POLICY = Path("/etc/apparmor.d/symul-ubuntu-managed")
CACHE = ".local/share/symul-universal"
IMAGE = "Symul-Launcher-x86_64.AppImage"
SHORTCUT = ".local/share/applications/org.symul.Launcher.desktop"
PROFILE = ".local/share/symul-ubuntu-managed/profile"
VERSION = re.compile(r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}(?:~test)?-[1-9][0-9]*~ubuntu26\.04")
DIGEST = re.compile(r"[a-f0-9]{64}")
FINISHED = ("Symul browser and launcher removed. Browsing profiles were kept. "
            "Reboot before reinstalling so Ubuntu can clear the retained AppArmor policy.")


def need(value, message):
    if not value:
        raise RuntimeError(message)


def check_guest(root, helper):
    home = Path("/home/symul-test")
    need(root == home / "witness" and root.resolve(strict=True) == root
         and Path.home().resolve(strict=True) == home and os.getuid() >= 1000
         and os.getuid() == os.geteuid() and os.getgid() == os.getegid()
         and root.stat().st_uid == os.getuid(),
         "The optional removal witness is only for the ordinary disposable guest account.")
    session = os.environ.get("XDG_SESSION_ID", "")
    need(re.fullmatch(r"[A-Za-z0-9_-]{1,30}", session) and os.environ.get("DISPLAY")
         and os.environ.get("DBUS_SESSION_BUS_ADDRESS"), "Expected a logged-in graphical guest session.")
    properties = ("Name", "User", "Active", "Remote", "Seat", "Type", "Class", "Service")
    result = subprocess.run(["/usr/bin/loginctl", "show-session", session,
                             *["--property=" + key for key in properties]],
                            capture_output=True, text=True, timeout=5, check=True)
    session_info = dict(line.split("=", 1) for line in result.stdout.splitlines())
    need(all(session_info.get(key) == value for key, value in {
        "Name": "symul-test", "User": str(os.getuid()), "Active": "yes", "Remote": "no",
        "Seat": "seat0", "Type": "x11", "Class": "user", "Service": "lightdm",
    }.items()), "No authority to send test input outside the manually authenticated LightDM guest.")
    return home


def package_version():
    result = subprocess.run(
        ["/usr/bin/dpkg-query", "--show", "--showformat=${Status}\n${Architecture}\n${Version}\n", PACKAGE],
        env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"}, capture_output=True, text=True, timeout=8,
    )
    lines = result.stdout.splitlines()
    if result.returncode == 0 and len(lines) == 3 and lines[:2] == ["install ok installed", "amd64"]:
        need(VERSION.fullmatch(lines[2]), "Installed managed package version is not the qualified Ubuntu build.")
        return lines[2]
    absent = (result.returncode == 1 and not lines
              and result.stderr.strip() == f"dpkg-query: no packages found matching {PACKAGE}")
    residual = (result.returncode == 0 and len(lines) == 3 and lines[0] in
                ("deinstall ok config-files", "purge ok not-installed", "unknown ok not-installed"))
    need((absent or residual)
         and not any(os.path.lexists(path) for path in (LAUNCHER, BROWSER_SHORTCUT, MANAGED_POLICY)),
         "Removal left a package, desktop entry or on-disk managed policy, or dpkg could not report state.")
    return None


def exact_file(path, parent, expected_sha, maximum):
    path = Path(path)
    need(path.is_relative_to(parent) and path.resolve(strict=True) == path
         and DIGEST.fullmatch(expected_sha), "Witness file is outside its own expected directory.")
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        need(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_uid == os.getuid()
             and not info.st_mode & 0o022 and 0 < info.st_size <= maximum,
             "Witness file is not an ordinary private, bounded file.")
        need(hashlib.file_digest(stream, "sha256").hexdigest() == expected_sha, "Witness bytes changed.")


def run_uninstall(root, helper, state, *, authorize, read_policy, network_fence=None):
    """Return a receipt only after genuine screen authorization and verified removal.

    authorize(process, pre_authorization_check) must witness the owning
    RemovePackages transaction and real Polkit dialog, call the check
    before approval, and return the exact successful transaction receipt.
    read_policy is the same stock-policy witness used before the install.
    By default all guest links are down. The continuation may instead verify
    a fixture-owned root receipt for the egress fence and its SSH-only exception.
    """
    home = check_guest(root, helper)
    before = read_policy()
    verify_network = network_fence or helper["offline"]
    verify_network()
    need(before["ubuntu"] == "26.04" and before["uid"] == os.getuid()
         and before["apparmor"] == "Y" and before["restrict_unprivileged_userns"] == "1"
         and before["unprivileged_userns_clone"] == "1" and before["unrelated_namespace_restricted"] is True,
         "The installation did not supply the stock Ubuntu policy witness.")
    version = state["package_version"]
    image = home / CACHE / IMAGE
    profile = Path(state["profile_file"])
    need(Path(state["installed_image"]) == image
         and type(version) is str and VERSION.fullmatch(version),
         "No exact installed launcher and package identity from the install witness.")
    need(package_version() == version, "The install witness no longer names the installed package.")
    need(all(path.is_file() and not path.is_symlink()
             for path in (LAUNCHER, BROWSER_SHORTCUT, MANAGED_POLICY)),
         "The qualified managed package entrypoints were not present before the test.")
    exact_file(image, home / CACHE, state["image_sha256"], 20 * 1024**2)
    exact_file(profile, home / PROFILE, state["profile_sha256"], 32 * 1024**2)
    shortcut = home / SHORTCUT
    need(shortcut.is_file() and not shortcut.is_symlink(), "The per-user launcher was not registered.")
    cache = image.parent
    before_names = set(os.listdir(cache))
    cache_pattern = re.compile(r"[a-f0-9]{16}-symul-[0-9]+\.[0-9]+\.[0-9]+-ubuntu-26\.04-amd64\.deb")
    need({IMAGE, ".first-use.lock"}.issubset(before_names)
         and len(before_names) == 3
         and len([name for name in before_names if cache_pattern.fullmatch(name)]) == 1,
         "Expected only the verified package, installed launcher and lock in the private cache.")

    checked = False

    def pre_authorization_check():
        nonlocal checked
        need(not checked, "The removal witness attempted to authorize twice.")
        need(package_version() == version and shortcut.is_file() and set(os.listdir(cache)) == before_names,
             "The browser or launcher changed before approval.")
        exact_file(image, cache, state["image_sha256"], 20 * 1024**2)
        exact_file(profile, home / PROFILE, state["profile_sha256"], 32 * 1024**2)
        checked = True

    with helper["opened"](image, home, "--uninstall") as (process, frame):
        need(helper["identify"](frame, "Choose what to remove. Your browsing profile will be kept."),
             "The shortcut action did not enter the no-side-effect uninstall review.")
        back = helper["button"](frame, "Back")
        helper["wait"](lambda: helper["has"](back, helper["Atspi"].StateType.FOCUSED),
                       "The uninstall review must initially focus Back, not Confirm.")
        need(package_version() == version, "Opening the review removed the package.")
        helper["click"](process, helper["button"](frame, "Remove browser and launcher"))
        remove = authorize(process, pre_authorization_check)
        need(checked and isinstance(remove, dict) and remove.get("finished") == [1, []]
             and re.fullmatch(r"/[a-zA-Z0-9_/]+", remove.get("transaction", "")),
             "No exact approved removal transaction was independently witnessed.")
        helper["wait"](lambda: helper["identify"](frame, FINISHED),
                       "The launcher did not report successful removal and the reboot requirement.", timeout=150)
        need(package_version() is None, "The package is still present after the launcher reported removal.")
        need(not os.path.lexists(shortcut) and not os.path.lexists(cache),
             "The per-user launcher shortcut or controlled cache survived removal.")
        exact_file(profile, home / PROFILE, state["profile_sha256"], 32 * 1024**2)
        need(read_policy() == before, "Stock Ubuntu AppArmor, namespace or boot settings changed.")
        verify_network()
        helper["click"](process, helper["button"](frame, "Close"))

    return {
        "schema": "symul-ubuntu-2604-graphical-uninstall/1",
        "launcher_sha256": state["image_sha256"],
        "removed_package_version": version,
        "retained_synthetic_profile_sha256": state["profile_sha256"],
        "real_window_review_and_confirmation": True,
        "real_polkit_authorization": True,
        "package_present_until_authorization": True,
        "dpkg_and_managed_entrypoints_removed": True,
        "launcher_shortcut_and_cache_removed": True,
        "profile_bytes_preserved": True,
        "stock_policy_unchanged": True,
        "reboot_notice_observed": True,
        "normal_launcher_exit": True,
        "transaction": remove["transaction"],
        "terminal_result": remove["finished"],
        "fixture_egress_witness": "ssh-replies-only" if network_fence is not None else "no-network-link",
    }
