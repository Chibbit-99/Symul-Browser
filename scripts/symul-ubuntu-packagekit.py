#!/usr/bin/python3 -I
"""Install one already-approved Ubuntu Symul package through desktop Polkit.

Run on a worker thread, after the user's Install click. The caller retains its
private package and first-use lock through completion and launches the returned
normal-user path, not a path supplied by PackageKit.
"""
import hashlib
import os
from pathlib import Path
import re
import stat
import subprocess

_SERVICE = "org.freedesktop.PackageKit"
_ROOT = "/org/freedesktop/PackageKit"
_TRANSACTION = _SERVICE + ".Transaction"
_BUS = "org.freedesktop.DBus"
_BUS_PATH = "/org/freedesktop/DBus"
_SYSTEM_SOCKET = "/run/dbus/system_bus_socket"
_PACKAGE = "symul-ubuntu-managed"
_LAUNCHER = Path("/usr/bin/symul-managed")
_MAX_SIZE = 3 * 1024**3
_WAIT_SECONDS = 20 * 60
_VERSION = re.compile(
    r"((?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2})(?:~test)?"
    r"-[1-9][0-9]{0,8}~ubuntu(24\.04|26\.04)", re.ASCII)
_SHA256 = re.compile(r"[0-9a-f]{64}", re.ASCII)


# Ubuntu PackageKit 1.2.7–1.3.4 wire enums (packagekit-glib2/pk-enum.h).
_PK_EXIT_SUCCESS = 1
_PK_EXIT_FAILED = 2
_PK_EXIT_CANCELLED = 3
_PK_EXIT_CANCELLED_PRIORITY = 9
_PK_ERROR_NO_SPACE_ON_DEVICE = 46
_PK_ERROR_NOT_AUTHORIZED = 48
_PK_INFO_INSTALLED = 1


class PackageInstallError(ValueError):
    """No confirmed successful browser install."""


class PackageInstallCancelled(PackageInstallError):
    """Installation was cancelled or graphical approval was not granted."""


class PackageInstallUnconfirmed(PackageInstallError):
    """PackageKit may still be working; recheck status rather than resubmitting."""


class _Receipt:
    # https://www.freedesktop.org/software/PackageKit/doc/dbus-org.freedesktop.packagekit1.Transaction.html
    def __init__(self, owner, path, operation):
        self.owner = owner
        self.path = path
        self.operation = operation
        self.packages = []
        self.exit_code = None
        self.error_code = None
        self.invalid = False

    def signal(self, sender, path, name, values):
        if sender != self.owner or path != self.path or self.exit_code is not None:
            return
        if name == "ErrorCode":
            if len(values) == 2 and type(values[0]) is int and isinstance(values[1], str):
                self.error_code = values[0]
            else:
                self.invalid = True
        if name == "Package" and self.operation == "lookup":
            if len(values) == 3 and type(values[0]) is int and all(isinstance(value, str) for value in values[1:]):
                self.packages.append((values[0], values[1]))
            else:
                self.invalid = True
        if name == "Finished":
            if len(values) == 2 and all(type(value) is int for value in values):
                self.exit_code = values[0]
            else:
                self.invalid = True

    def require_success(self):
        if self.invalid or self.exit_code is None:
            raise PackageInstallUnconfirmed(
                "Couldn’t confirm the Ubuntu package operation. Check whether it finished before retrying.")
        if self.error_code == _PK_ERROR_NO_SPACE_ON_DEVICE:
            raise PackageInstallError("Ubuntu ran out of disk space during the package operation.")
        if self.exit_code == _PK_EXIT_FAILED and self.error_code == _PK_ERROR_NOT_AUTHORIZED:
            raise PackageInstallCancelled(
                "Ubuntu didn’t approve the package operation. Approve its desktop prompt to continue.")
        if self.exit_code in (_PK_EXIT_CANCELLED, _PK_EXIT_CANCELLED_PRIORITY):
            raise PackageInstallCancelled("Ubuntu cancelled the package operation.")
        if self.exit_code != _PK_EXIT_SUCCESS or self.error_code is not None:
            suffix = f", error {self.error_code}" if self.error_code is not None else ""
            raise PackageInstallError(
                f"Ubuntu’s package service reported a package operation failure (exit {self.exit_code}{suffix}).")


def _normal_user():
    uid = os.getuid()
    if uid == 0 or uid != os.geteuid() or os.getgid() != os.getegid():
        raise PackageInstallError("Open Symul as your ordinary desktop user, not root or sudo.")
    return uid


def _check_file(package, expected_version, expected_sha256, expected_size):
    uid = _normal_user()
    version = _VERSION.fullmatch(expected_version)
    if not version or not _SHA256.fullmatch(expected_sha256) or not 0 < expected_size <= _MAX_SIZE:
        raise PackageInstallError("Invalid verified Ubuntu package identity.")
    release, distro = version.groups()
    name = f"{expected_sha256[:16]}-symul-{release}-ubuntu-{distro}-amd64.deb"
    package = Path(package)
    folder = Path.home().resolve(strict=True) / ".local/share/symul-universal"
    if package != folder / name or package.parent.resolve(strict=True) != folder:
        raise PackageInstallError("Expected the exact package in Symul’s private installer cache.")
    directory = folder.lstat()
    if not stat.S_ISDIR(directory.st_mode) or directory.st_uid != uid or stat.S_IMODE(directory.st_mode) != 0o700:
        raise PackageInstallError("Symul’s installer cache is not a private, owned directory.")

    def snapshot(info):
        return (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns)

    with os.fdopen(os.open(package, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC), "rb") as stream:
        before = os.fstat(stream.fileno())
        if (not stat.S_ISREG(before.st_mode) or before.st_uid != uid or before.st_nlink != 1
                or stat.S_IMODE(before.st_mode) != 0o600 or before.st_size != expected_size):
            raise PackageInstallError("The retained Ubuntu package has unexpected ownership, mode, or size.")
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if (digest != expected_sha256 or snapshot(before) != snapshot(os.fstat(stream.fileno()))
                or snapshot(before) != snapshot(package.lstat())):
            raise PackageInstallError("The retained Ubuntu package did not match its verified SHA-256.")
    return package


def _system_connection(Gio):
    info = Path(_SYSTEM_SOCKET).lstat()
    if not stat.S_ISSOCK(info.st_mode) or info.st_uid != 0:
        raise PackageInstallError("Ubuntu’s local system package bus is unavailable.")
    flags = (Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT |
             Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION)
    # The desktop environment can override DBUS_SYSTEM_BUS_ADDRESS. This
    # action intentionally connects only to Ubuntu's root-owned local bus.
    return Gio.DBusConnection.new_for_address_sync("unix:path=" + _SYSTEM_SOCKET, flags, None, None)


def _gio():
    try:
        from gi.repository import Gio, GLib
    except (ImportError, ValueError) as error:
        raise PackageInstallError("Ubuntu’s desktop package interface (Python Gio) is unavailable.") from error
    return Gio, GLib


def _bus_calls(connection, Gio, GLib):
    def call(name, path, interface, method, inputs, values, output, *, interactive=False):
        flags = (Gio.DBusCallFlags.ALLOW_INTERACTIVE_AUTHORIZATION if interactive else Gio.DBusCallFlags.NONE)
        return connection.call_sync(
            name, path, interface, method, GLib.Variant(inputs, values), GLib.VariantType.new(output),
            flags, 20_000, None).unpack()
    return call


def _role_owner(call, Gio, ordinal):
    call(_BUS, _BUS_PATH, _BUS, "StartServiceByName", "(su)", (_SERVICE, 0), "(u)")
    owner, = call(_BUS, _BUS_PATH, _BUS, "GetNameOwner", "(s)", (_SERVICE,), "(s)")
    if not Gio.dbus_is_unique_name(owner):
        raise PackageInstallError("Ubuntu’s package service does not have the expected system identity.")
    owner_uid, = call(_BUS, _BUS_PATH, _BUS, "GetConnectionUnixUser", "(s)", (owner,), "(u)")
    if owner_uid != 0:
        raise PackageInstallError("Ubuntu’s package service does not have the expected system identity.")
    roles, = call(owner, _ROOT, _BUS + ".Properties", "Get", "(ss)", (_SERVICE, "Roles"), "(v)")
    if type(roles) is not int or not (roles & (1 << ordinal)):
        raise PackageInstallError("Ubuntu’s package service does not support the required package operation.")
    return owner


def check_available():
    """Read capability only. No install, transaction creation, or approval prompt."""
    _normal_user()
    Gio, GLib = _gio()
    connection = None
    try:
        connection = _system_connection(Gio)
        _role_owner(_bus_calls(connection, Gio, GLib), Gio, 10)
    except (GLib.Error, OSError) as error:
        raise PackageInstallError(
            "Ubuntu’s desktop package service is unavailable. Open Symul in an Ubuntu desktop session "
            "with PackageKit and a graphical authorization agent.") from error
    finally:
        if connection is not None:
            try:
                connection.close_sync(None)
            except GLib.Error:
                pass


def _packagekit(operation, parameters, on_status, may_start):
    if operation == "install":
        method, signature, action, ordinal = "InstallFiles", "(tas)", "installation", 10
    elif operation == "lookup":
        method, signature, action, ordinal = "Resolve", "(tas)", "lookup", 17
    elif operation == "remove":
        method, signature, action, ordinal = "RemovePackages", "(tasbb)", "removal", 14
    else:
        raise PackageInstallError("Unsupported Ubuntu package operation.")
    interactive = operation != "lookup"
    Gio, GLib = _gio()
    context = GLib.MainContext.new()
    context.push_thread_default()
    connection = deadline = None
    subscriptions = []
    sent = False
    disconnected = False
    expired = False

    def on_expiry(*_):
        nonlocal expired
        expired = True
        return GLib.SOURCE_REMOVE

    def on_disconnected(*_):
        nonlocal disconnected
        disconnected = True

    try:
        connection = _system_connection(Gio)
        call = _bus_calls(connection, Gio, GLib)
        owner = _role_owner(call, Gio, ordinal)
        path, = call(owner, _ROOT, _SERVICE, "CreateTransaction", "()", (), "(o)")
        receipt = _Receipt(owner, path, operation)

        def signal(_connection, sender, object_path, _interface, name, params, _data):
            receipt.signal(sender, object_path, name, params.unpack())

        def owner_changed(_connection, sender, object_path, _interface, _name, params, _data):
            if sender == _BUS and object_path == _BUS_PATH:
                service, old, new = params.unpack()
                if service == _SERVICE and old == owner and new != owner:
                    on_disconnected()

        for name in (("ErrorCode", "Finished", "Package") if operation == "lookup" else ("ErrorCode", "Finished")):
            subscriptions.append(connection.signal_subscribe(
                owner, _TRANSACTION, name, path, None, Gio.DBusSignalFlags.NONE, signal, None))
        subscriptions.append(connection.signal_subscribe(
            _BUS, _BUS, "NameOwnerChanged", _BUS_PATH, _SERVICE,
            Gio.DBusSignalFlags.NONE, owner_changed, None))
        connection.connect("closed", on_disconnected)
        hint = "interactive=true" if interactive else "interactive=false"
        call(owner, path, _TRANSACTION, "SetHints", "(as)", ([hint, "background=false"],), "()")
        if operation == "remove":
            on_status(f"Approve the {action} in Ubuntu’s system prompt, then wait for it to finish.")
        if not may_start():
            raise PackageInstallCancelled("Package operation cancelled before requesting Ubuntu approval.")
        sent = interactive
        call(owner, path, _TRANSACTION, method, signature, parameters, "()", interactive=interactive)
        deadline = GLib.timeout_source_new_seconds(_WAIT_SECONDS)
        deadline.set_callback(on_expiry)
        deadline.attach(context)
        while not (receipt.exit_code is not None or receipt.invalid or disconnected or expired):
            context.iteration(True)
        receipt.require_success()
        return receipt.packages
    except (GLib.Error, OSError) as error:
        if sent:
            raise PackageInstallUnconfirmed(
                "Lost contact with Ubuntu’s package service. Check whether the operation finished before retrying.") from error
        raise PackageInstallError(
            "Couldn’t connect to Ubuntu’s desktop package service. Open Symul in a desktop session "
            "with PackageKit and a graphical authorization agent.") from error
    finally:
        if deadline is not None:
            deadline.destroy()
        if connection is not None:
            for handle in subscriptions:
                connection.signal_unsubscribe(handle)
            # Disconnect the client only; never call Cancel, terminate dpkg, or
            # automatically replay after a potentially accepted InstallFiles.
            try:
                connection.close_sync(None)
            except GLib.Error:
                pass
        context.pop_thread_default()


def _installed_version(*, allow_config_only=False):
    result = subprocess.run(
        ["/usr/bin/dpkg-query", "--show", "--showformat=${Status}\n${Architecture}\n${Version}\n",
         _PACKAGE], capture_output=True, text=True, timeout=15, check=False)
    fields = result.stdout.splitlines()
    if result.returncode == 1 and not fields:
        return None
    if (allow_config_only and result.returncode == 0 and len(fields) == 3
            and fields[:2] == ["deinstall ok config-files", "amd64"]):
        return None
    if result.returncode != 0 or len(fields) != 3 or fields[:2] != ["install ok installed", "amd64"]:
        raise PackageInstallError("Ubuntu reports an incomplete or mismatched Symul installation.")
    return fields[2]


def install_ubuntu(package, expected_version, *, expected_sha256, expected_size,
                   installed_launcher, on_status=lambda message: None, may_start=lambda: True):
    """Return the exact installed path only after authoritative install and version checks.

    may_start handles cancellation before the privileged request. After the
    request, users may decline Ubuntu's prompt; the caller must leave any
    authorized in-flight package transaction alone.
    """
    _normal_user()
    if not _VERSION.fullmatch(expected_version):
        raise PackageInstallError("Invalid verified Ubuntu version.")
    current = _installed_version(allow_config_only=True)
    if current is not None and current != expected_version:
        raise PackageInstallError("Another Symul Ubuntu build is installed. In-place upgrades aren’t supported.")
    if current is None:
        if not may_start():
            raise PackageInstallCancelled("Installation cancelled before requesting Ubuntu approval.")
        def check_before_submission():
            if not may_start():
                return False
            on_status("Checking the saved Ubuntu installer…")
            _check_file(package, expected_version, expected_sha256, expected_size)
            if not may_start():
                return False
            on_status("Approve the install in Ubuntu’s system prompt, then wait for it to finish.")
            return True

        # One local unsigned package. Zero flags do not grant trust or
        # request reinstall/downgrade. Ubuntu still authorizes locally.
        _packagekit("install", (0, [str(package)]), on_status, check_before_submission)
        on_status("Verifying the installed Symul package…")
        if _installed_version() != expected_version:
            raise PackageInstallError("Ubuntu didn’t report the exact verified Symul version as installed.")
    launcher = installed_launcher()
    if launcher != _LAUNCHER:
        raise PackageInstallError("The installed Symul browser launcher couldn’t be verified.")
    return launcher


def remove_ubuntu(expected_version, *, on_status=lambda message: None, may_start=lambda: True):
    """Remove only this installed Symul package, with no autoremove or dependency removal."""
    _normal_user()
    if not _VERSION.fullmatch(expected_version):
        raise PackageInstallError("Invalid installed Ubuntu version.")
    if _installed_version() != expected_version:
        raise PackageInstallError("The installed Symul package changed; review it again before removing it.")
    # PkFilterEnum.INSTALLED has ordinal 2; Resolve takes a bitfield.
    choices = _packagekit("lookup", (1 << 2, [_PACKAGE]), on_status, may_start)
    candidates = set()
    for info, package_id in choices:
        parts = package_id.split(";")
        if (info == _PK_INFO_INSTALLED and len(parts) == 4 and parts[:3] == [_PACKAGE, expected_version, "amd64"]
                and len(parts[3]) <= 120 and re.fullmatch(r"[A-Za-z0-9_.:+~-]+", parts[3], re.ASCII)):
            candidates.add(package_id)
    if len(candidates) != 1:
        raise PackageInstallError("Ubuntu’s package service couldn’t identify one exact installed Symul package.")

    def still_expected():
        if not may_start():
            return False
        if _installed_version() != expected_version:
            raise PackageInstallError("The installed Symul package changed; review it again before removing it.")
        return True

    _packagekit("remove", (0, list(candidates), False, False), on_status, still_expected)
    if _installed_version(allow_config_only=True) is not None:
        raise PackageInstallError("Ubuntu still reports Symul as installed.")
