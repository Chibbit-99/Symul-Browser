#!/usr/bin/python3 -I
"""Optional noninstalling GTK AppImage acceptance in an isolated Linux guest.

Provision these test-only dependencies before disconnecting the guest's NIC:
libgtk-3-0t64, fuse3, at-spi2-core, python3-gi, gir1.2-atspi-2.0, xdotool,
xvfb, xauth, openbox, dbus-daemon. The launcher itself does not use the test
tools. Run as an ordinary user on a clean supported x86-64 guest, from the repo:

  xvfb-run -a -s "-screen 0 1050x750x24 -nolisten tcp" dbus-run-session -- sh -c \
    'openbox >/dev/null 2>&1 & exec /usr/bin/python3 -BI scripts/test-native-launcher-gtk.py "$@"' \
    symul-gtk-test --disposable-guest /absolute/path/Symul-Launcher-x86_64.AppImage SHA256

Never run on an active user's display or connected guest. A disconnected guest
and unchanged disposable home prove no download landed, not absence of all
network syscall attempts. This does not launch, install or remove the browser,
exercise PackageKit, or qualify Wayland or a real desktop shell's app menu.
"""

import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import signal
import socket
import stat
import subprocess
import tempfile
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib


def require(check, message):
    if not check:
        raise RuntimeError(message)


def wait(check, message, timeout=12):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        try:
            value = check()
            if value:
                return value
        except (GLib.Error, ProcessLookupError, subprocess.CalledProcessError):
            pass
        time.sleep(0.05)
    raise RuntimeError(message)


def offline():
    # Refuse a connected host even if a proxy or DNS lookup would fail.
    for _, interface in socket.if_nameindex():
        flags = Path("/sys/class/net", interface, "flags")
        require(interface == "lo" or not (int(flags.read_text(), 16) & 1),
                f"Guest network interface {interface} is up; disconnect the disposable guest first.")


def sha256(path):
    with path.open("rb") as data:
        require(data.read(11)[0:6] == b"\x7fELF\x02\x01", "Expected a Linux x64 ELF AppImage.")
        data.seek(8)
        require(data.read(3) == b"AI\x02", "Expected a type-2 AppImage.")
        data.seek(0)
        return hashlib.file_digest(data, "sha256").hexdigest()


def x(*args):
    return subprocess.check_output(["/usr/bin/xdotool", *args], text=True, timeout=3).strip()


def tree(node):
    for index in range(min(node.get_child_count(), 80)):
        child = node.get_child_at_index(index)
        if child is not None:
            yield child
            yield from tree(child)


def has(node, state):
    node.clear_cache()
    return node.get_state_set().contains(state)


def showing(node):
    return has(node, Atspi.StateType.SHOWING)


def eligible(node):
    return showing(node) and has(node, Atspi.StateType.SENSITIVE)


def identify(window, name, role=None, visible=True):
    return [child for child in tree(window)
            if (role is None or child.get_role() == role) and child.get_name() == name
            and (not visible or showing(child))]


def owned_window(process, observation=None):
    if process.poll() is not None:
        return None
    if observation is not None:
        observation.update(atspi_owned_apps=0, atspi_owned_title_frames=0)
    for app in tree_applications():
        try:
            same_session = os.getsid(app.get_process_id()) == process.pid
        except (ProcessLookupError, GLib.Error):
            # A transient, unrelated app must not abort this entire scan.
            if observation is not None:
                observation["atspi_unavailable_ids"] += 1
            continue
        if not same_session:
            continue
        frames = [node for node in tree(app)
                  if node.get_role() == Atspi.Role.FRAME and node.get_name() == "Symul Launcher"]
        if observation is not None:
            observation["atspi_owned_apps"] += 1
            observation["atspi_owned_title_frames"] += len(frames)
        windows = [node for node in frames if showing(node)]
        require(len(windows) <= 1, "More than one owned launcher window is visible.")
        if windows:
            return windows[0]
    return None


def x11_startup_evidence(process):
    # Diagnostic only: an owned X11 window alone never satisfies the GTK check.
    try:
        matches = x("search", "--all", "--onlyvisible", "--name", "^Symul Launcher$").splitlines()
    except subprocess.CalledProcessError as error:
        return {"x11_query_exit": error.returncode, "x11_owned_visible": 0}
    except (OSError, subprocess.TimeoutExpired):
        return {"x11_query_unavailable": True}
    owned = unknown = 0
    for window in matches[:4]:
        try:
            pid = int(x("getwindowpid", window))
            if pid > 0 and os.getsid(pid) == process.pid:
                owned += 1
        except (OSError, ValueError, subprocess.CalledProcessError, subprocess.TimeoutExpired):
            unknown += 1
    return {"x11_named_visible": len(matches), "x11_owned_visible": owned, "x11_unknown_pid": unknown,
            "x11_partial_sample": len(matches) > 4}


def tree_applications():
    desktop = Atspi.get_desktop(0)
    for index in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(index)
        if app is not None:
            try:
                if app.get_process_id() > 0:
                    yield app
            except GLib.Error:
                continue


def active_owned(process):
    window = x("getactivewindow")
    pid = int(x("getwindowpid", window))
    return bool(window and pid > 0 and os.getsid(pid) == process.pid)


def button(window, name, role=Atspi.Role.PUSH_BUTTON):
    def select():
        matches = identify(window, name, role)
        require(len(matches) <= 1, f"Duplicate visible control: {name}.")
        return matches[0] if matches else None
    return wait(select, f"Cannot observe {name} in the owned GTK launcher.")


def click(process, node):
    require(eligible(node), f"Control is not enabled and visible: {node.get_name()}.")
    wait(lambda: active_owned(process), "The owned Symul Launcher is not the active window.")
    box = node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
    require(box.width > 2 and box.height > 2 and box.x >= 0 and box.y >= 0,
            "Cannot locate native launcher click target on screen.")
    x("mousemove", "--sync", str(box.x + box.width // 2), str(box.y + box.height // 2), "click", "1")


def key(process, *keys):
    wait(lambda: active_owned(process), "Refusing to send keys to an unrelated window.")
    x("key", "--clearmodifiers", *keys)


@contextlib.contextmanager
def opened(image, home, *args):
    env = {**os.environ, "HOME": str(home), "XDG_DATA_HOME": str(home / "data"),
           "XDG_CONFIG_HOME": str(home / "config"), "XDG_CACHE_HOME": str(home / "cache"),
           "DISPLAY": os.environ["DISPLAY"], "GDK_BACKEND": "x11", "LC_ALL": "C.UTF-8"}
    for name in ("APPIMAGE", "APPDIR", "APPIMAGE_EXTRACT_AND_RUN", "NO_AT_BRIDGE",
                 "GTK_MODULES", "WAYLAND_DISPLAY", "SSH_AUTH_SOCK"):
        env.pop(name, None)
    # Explicitly no terminal, no stdin, and a new session. Only that session is
    # allowed to receive XTEST input. Capture diagnostics separately from the home under test.
    with tempfile.TemporaryFile() as trace:
        process = subprocess.Popen([str(image), *args], env=env, stdin=subprocess.DEVNULL,
                                   stdout=trace, stderr=subprocess.STDOUT, start_new_session=True)
        observation = {"atspi_unavailable_ids": 0}

        def ready():
            code = process.poll()
            if code is not None:
                raise RuntimeError(f"Launcher exited before its first native frame (status {code}).")
            return owned_window(process, observation)

        try:
            try:
                frame = wait(ready, "No native Symul Launcher frame with stdin closed.", timeout=35)
            except RuntimeError as error:
                observation.update(process_exit=process.poll(), **x11_startup_evidence(process))
                raise RuntimeError(f"{error} Startup evidence: {json.dumps(observation, sort_keys=True)}.") from error
            yield process, frame
            require(process.wait(timeout=8) == 0, "Dismissed launcher did not exit normally.")
        except Exception as error:
            trace.seek(0)
            detail = trace.read(3000).decode("utf-8", "replace").strip()
            raise RuntimeError(f"{error} Launcher output: {detail or '(none)'}") from error
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=2)


def watched_files(home):
    # Captures browser or installer state, independent of harmless GTK cache files.
    found = []
    for child in home.rglob("*"):
        path = child.relative_to(home)
        if child.name == ".first-use.lock" and "symul" in child.parent.name:
            continue
        if child.is_file() and (any("symul" in part for part in path.parts)
                                or child.name.endswith((".deb", ".AppImage", ".tar.gz"))):
            found.append(str(path))
    return sorted(found)


def verify_install_choices(image, home):
    with opened(image, home) as (process, frame):
        stable = button(frame, "Stable (recommended)", Atspi.Role.RADIO_BUTTON)
        preview = button(frame, "Prerelease", Atspi.Role.RADIO_BUTTON)
        install = button(frame, "Install Symul")
        require(has(stable, Atspi.StateType.CHECKED) and not has(preview, Atspi.StateType.CHECKED)
                and eligible(install), "Fresh ordinary launch does not default to Stable.")
        require(not identify(frame, "Type PRERELEASE to continue:"),
                "Prerelease acknowledgement was exposed before opting in.")
        click(process, preview)
        wait(lambda: has(preview, Atspi.StateType.CHECKED) and not eligible(install),
             "Prerelease option did not disable installation before acknowledgement.")
        wait(lambda: identify(frame, "Type PRERELEASE to continue:"),
             "Missing accessible prerelease acknowledgement prompt.")
        warning = "Prereleases can fail to launch or lose data. Use a disposable profile."
        require(identify(frame, warning), "Prerelease risk warning was not exposed.")
        entries = [node for node in tree(frame) if node.get_role() in (Atspi.Role.TEXT, Atspi.Role.ENTRY)
                   and showing(node) and has(node, Atspi.StateType.EDITABLE)]
        require(len(entries) == 1, "Expected one visible editable prerelease acknowledgement.")
        click(process, entries[0])
        wait(lambda: active_owned(process), "Refusing to type into an unrelated window.")
        x("type", "--clearmodifiers", "NOT A CONFIRMATION")
        # PyGI's Accessible.get_text() shadows the Text interface's range reader.
        entry = entries[0]
        wait(lambda: Atspi.Text.get_text(entry, 0, Atspi.Text.get_character_count(entry)) == "NOT A CONFIRMATION",
             "Typed text did not reach the intended entry.")
        require(not eligible(install), "Incorrect phrase allowed a prerelease install.")
        # Never enter the valid phrase or activate the install action.
        key(process, "Escape")


def verify_management(image, home):
    with opened(image, home, "--manage") as (process, frame):
        require(identify(frame, "Choose what to remove. Your browsing profile will be kept."),
                "Management did not open its explicit removal review.")
        require(eligible(button(frame, "Remove launcher only"))
                and not identify(frame, "Remove browser and launcher", Atspi.Role.PUSH_BUTTON)
                and not identify(frame, "Install Symul", Atspi.Role.PUSH_BUTTON),
                "Fresh guest should offer launcher-only removal, with installation hidden.")
        back = button(frame, "Back")
        wait(lambda: has(back, Atspi.StateType.FOCUSED), "Removal review did not initially focus Back.")
        # Do not click either removal action. Back and Escape are nondestructive.
        key(process, "Return")
        wait(lambda: identify(frame, "Stable (recommended)", Atspi.Role.RADIO_BUTTON),
             "Back did not leave the removal review.")
        key(process, "Escape")


def clean_guest():
    info = platform.freedesktop_os_release()
    require(platform.machine() == "x86_64" and (info.get("ID"), info.get("VERSION_ID"))
            in {("debian", "13"), ("ubuntu", "24.04"), ("ubuntu", "26.04")},
            "Use a clean Debian 13, Ubuntu 24.04 or Ubuntu 26.04 x86-64 guest.")
    package = subprocess.run(
        ["/usr/bin/dpkg-query", "-W", "-f=${Status}", "symul-ubuntu-managed"], text=True,
        stdin=subprocess.DEVNULL, capture_output=True, timeout=3, check=False)
    system_paths = ("/usr/bin/symul-managed", "/usr/share/applications/org.symul.ManagedBrowser.desktop")
    require(package.returncode == 1 and not any(os.path.lexists(path) for path in system_paths),
            "The guest must not have an installed or residual managed Symul browser.")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--disposable-guest", action="store_true")
    p.add_argument("image", type=Path)
    p.add_argument("digest")
    args = p.parse_args()
    require(args.disposable_guest and os.getuid() >= 1000 and os.getuid() == os.geteuid(),
            "Use --disposable-guest as an ordinary user in an isolated test guest.")
    require(re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            and os.environ.get("DBUS_SESSION_BUS_ADDRESS"),
            "Use a private X11 display, window manager and D-Bus session.")
    offline()
    clean_guest()
    target = args.image
    meta = target.lstat()
    require(target.is_absolute() and target.name == "Symul-Launcher-x86_64.AppImage"
            and target.resolve() == target and stat.S_ISREG(meta.st_mode)
            and meta.st_uid == os.getuid() and meta.st_nlink == 1 and not (meta.st_mode & 0o6022)
            and os.access(target, os.X_OK) and 0 < meta.st_size <= 32 * 1024**2,
            "Use an ordinary-user-owned, verified executable AppImage in your scratch area.")
    require(re.fullmatch(r"[0-9a-f]{64}", args.digest) and sha256(target) == args.digest,
            "AppImage SHA-256 does not match the requested exact bytes.")
    require(Atspi.init() in (0, 1), "Could not initialize native AT-SPI.")
    old_umask = os.umask(0o077)
    try:
        with tempfile.TemporaryDirectory(prefix="symul-gtk-witness-") as scratch:
            home = Path(scratch)
            before = watched_files(home)
            verify_install_choices(target, home)
            require(watched_files(home) == before, "Channel selection/cancel left browser or download state.")
            verify_management(target, home)
            require(watched_files(home) == before, "Uninstall review/back left browser or download state.")
    finally:
        os.umask(old_umask)
    offline()
    clean_guest()
    require(sha256(target) == args.digest, "AppImage contents changed.")
    print(json.dumps({"sha256": args.digest, "native_no_stdin": True, "stable_default": True,
                      "prerelease_acknowledgement": True, "cancel_no_download": True,
                      "uninstall_review_back": True, "installed_or_removed": False}, sort_keys=True))


if __name__ == "__main__":
    main()
