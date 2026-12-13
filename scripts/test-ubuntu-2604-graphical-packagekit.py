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
from itertools import islice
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
# Independent expected readings of the stock PackageKit wire enums.
PK_EXIT_SUCCESS = 1
PK_EXIT_FAILED = 2
PK_ERROR_NOT_AUTHORIZED = 48
PK_INFO_INSTALLED = 1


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


def wait_agent(helper, pid, *, observation=None, bus=None, path=None, timeout=540):
    roles = helper["Atspi"].Role

    def find():
        frames, visible, own_apps = [], 0, 0
        for app in helper["tree_applications"]():
            if app.get_process_id() != pid:
                continue
            own_apps += 1
            for w in helper["tree"](app):
                if w.get_role() not in (roles.DIALOG, roles.FRAME, roles.WINDOW) or not helper["showing"](w):
                    continue
                visible += 1
                if w.get_name() == "Authentication required":
                    frames.append(w)
        if observation is not None:
            observation.agent_surface = {"owned_atspi_apps": own_apps, "visible_surfaces": visible,
                                         "recognized_dialogs": len(frames)}
        require(len(frames) <= 1, "Ambiguous native authentication dialogs.")
        if not frames and bus is not None:
            observation.check_dialog_wait(bus, path)
        return frames[0] if frames else None

    return helper["wait"](find, "Stock visible Polkit dialog did not appear after the owned package request.",
                          timeout=timeout)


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



# Store only fixed tags and numeric metadata. Never include raw GTK text,
# release URLs, an auth entry's contents, or even arbitrary exception text.
_LAUNCHER_LABELS = {
    "Checking for a matching build…": "starting",
    "Checking Ubuntu’s desktop installer…": "packagekit-capability",
    "Checking the selected Symul release…": "release-metadata",
    "Checking or downloading the verified browser package…": "verified-payload",
    "Starting Symul…": "browser-start",
}
_LAUNCHER_ERRORS = (
    ("Couldn’t connect to Ubuntu", "desktop-package-service-unavailable"),
    ("Ubuntu’s desktop package service is unavailable", "desktop-package-service-unavailable"),
    ("Ubuntu’s local system package bus is unavailable", "desktop-package-bus-unavailable"),
    ("Ubuntu’s desktop package interface", "python-gio-unavailable"),
    ("Ubuntu’s package service does not support", "packagekit-role-unavailable"),
    ("Ubuntu’s package service does not have", "packagekit-owner-mismatch"),
    ("Ubuntu didn’t approve", "package-auth-refused"),
    ("Ubuntu cancelled the package operation", "package-operation-cancelled"),
    ("Ubuntu ran out of disk space", "package-disk-full"),
    ("Ubuntu’s package service reported a package operation failure", "packagekit-transaction-failed"),
    ("Lost contact with Ubuntu", "packagekit-transaction-unconfirmed"),
    ("HTTP Error ", "http-error"),
    ("<urlopen error", "network-error"),
    ("No published universal Linux release", "no-selected-release"),
    ("GitHub release changed", "release-changed"),
    ("The exact lightweight GitHub release tag", "release-tag-mismatch"),
    ("GitHub and the manifest disagree", "release-inventory-mismatch"),
    ("The Ubuntu native acceptance descriptor", "release-native-receipt-mismatch"),
    ("Unexpected Ubuntu candidate metadata", "release-candidate-mismatch"),
    ("Size or SHA-256 mismatch", "asset-integrity-failed"),
    ("The retained Ubuntu package", "cache-file-mismatch"),
    ("An unexpected launcher error", "launcher-unexpected-error"),
)


_RELEASE_HTTP_LABEL = re.compile(
    r"HTTP Error ([1-5][0-9]{2}): "
    r"(release-(?:list-api|tag-api|tag-ref-api|other-api|manifest-asset|producer-asset|"
    r"acceptance-asset|package-asset|other-asset|request)) "
    r"\((rate-limit-primary|rate-limited|retry-after-requested|forbidden-unclassified|http-failure)\)\."
    r"(?: Try again later\.| Wait ([0-9]{1,5}) seconds before trying again\.)?")


def launcher_http_observation(labels):
    reports = [match for label in labels if (match := _RELEASE_HTTP_LABEL.fullmatch(label))]
    if len(reports) == 1:
        code, stage, classification, wait = reports[0].groups()
        return int(code), stage, classification, int(wait) if wait is not None and 1 <= int(wait) <= 86400 else None
    # Keep older build diagnostics useful without echoing any label/URL text.
    status = [int(match[1]) for label in labels if (match := re.match(r"HTTP Error ([1-5][0-9]{2})(?::|$)", label))]
    return status[0] if len(status) == 1 else None, None, None, None


def package_cache_progress(cache, retained):
    def safe_size(path, parent):
        try:
            d, f = parent.lstat(), path.lstat()
            if (stat.S_ISDIR(d.st_mode) and d.st_uid == os.getuid() and stat.S_IMODE(d.st_mode) == 0o700
                    and stat.S_ISREG(f.st_mode) and f.st_uid == os.getuid() and not f.st_mode & 0o077
                    and 0 <= f.st_size <= DEB_SIZE):
                return f.st_size
        except FileNotFoundError:
            pass
        return None

    # This is only progress. The exact retained inode, mode, size and SHA-256
    # are still verified by cache_stat at the owned package request.
    temporary = list(islice(cache.glob(".symul-universal-*"), 8))
    staged = [safe_size(folder / DEB_NAME, folder) for folder in temporary]
    return {"staged_bytes": max((size for size in staged if size is not None), default=0),
            "retained_bytes": safe_size(retained, cache)}


class InstallObservation:
    def __init__(self, helper, frame, process, cache, retained):
        self.h, self.frame, self.process = helper, frame, process
        self.cache, self.retained = cache, retained
        self.high_water = 0
        self.seen_stage = "none"
        self.error = "none"
        self.http_status = self.http_stage = self.http_classification = self.http_retry_after_seconds = None
        self.controls = []
        self.stage = "before-click"
        self.agent_surface = None
        self.browser_close = None
        self.tx_counts = None
        self.next_observation = 0.0

    def observe(self):
        labels = set()
        controls = []
        atspi = self.h["Atspi"]
        for node in self.h["tree"](self.frame):
            role = node.get_role()
            if role not in (atspi.Role.PUSH_BUTTON, atspi.Role.LABEL) or not self.h["showing"](node):
                continue
            name = node.get_name()
            if role == atspi.Role.LABEL and isinstance(name, str):
                labels.add(name)
            if role == atspi.Role.PUSH_BUTTON and name in ("Install Symul", "Try again", "Cancel", "Close"):
                controls.append((name, bool(self.h["eligible"](node))))
        for label, stage in _LAUNCHER_LABELS.items():
            if label in labels:
                self.seen_stage = stage
        self.error = "none"
        self.http_status = self.http_stage = self.http_classification = self.http_retry_after_seconds = None
        if any(label == "Try again" for label, _ in controls):
            self.error = next((code for prefix, code in _LAUNCHER_ERRORS
                               if any(label.startswith(prefix) for label in labels)), "unclassified-ui-failure")
            if self.error == "http-error":
                (self.http_status, self.http_stage, self.http_classification,
                 self.http_retry_after_seconds) = launcher_http_observation(labels)
        self.controls = sorted(controls)[:6]
        progress = package_cache_progress(self.cache, self.retained)
        self.high_water = max(self.high_water, progress["staged_bytes"])
        return progress

    def snapshot(self):
        try:
            current = self.observe()
        except (OSError, RuntimeError, self.h["GLib"].Error):
            current = {"staged_bytes": None, "retained_bytes": None}
        return {"stage": self.stage, "launcher_stage": self.seen_stage, "ui_error": self.error,
                "http_status": self.http_status, "http_stage": self.http_stage,
                "http_classification": self.http_classification, "http_retry_after_seconds": self.http_retry_after_seconds,
                "controls": self.controls, "staged_high_water": self.high_water, **current,
                "launcher_exit": self.process.poll(), "agent": self.agent_surface, "bus": self.tx_counts,
                "browser_close": self.browser_close}

    def check_request_wait(self, bus, path=None):
        if time.monotonic() < self.next_observation:
            return
        self.next_observation = time.monotonic() + 0.8
        try:
            self.observe()
        except self.h["GLib"].Error:
            pass
        self.tx_counts = bus.counts(path)
        require(self.process.poll() is None, "Owned launcher exited during the package request stage.")
        require(self.error == "none", "Owned launcher displayed failure while waiting for PackageKit.")

    def check_dialog_wait(self, bus, path):
        self.check_request_wait(bus, path)
        require(not self.tx_counts["finished"], "Exact PackageKit request finished without a visible approval dialog.")

    def wait_for_dispatch(self):
        def busy():
            self.observe()
            require(self.error == "none", "Owned launcher displayed failure on the install click.")
            return any(name == "Cancel" and enabled for name, enabled in self.controls)
        self.h["wait"](busy, "Install click did not enter the owned launcher’s working state.", timeout=20)


def acknowledge_prerelease(helper, process, frame, button_label):
    atspi = helper["Atspi"]
    states, roles = atspi.StateType, atspi.Role
    preview = helper["button"](frame, "Prerelease", roles.RADIO_BUTTON)
    require(helper["has"](preview, states.CHECKED), "Prerelease consent is not selected.")
    entries = [node for node in helper["tree"](frame) if node.get_role() in (roles.TEXT, roles.ENTRY)
               and helper["showing"](node) and helper["has"](node, states.EDITABLE)]
    require(len(entries) == 1, "Missing exact explicit prerelease acknowledgement.")
    entry = entries[0]

    def entry_text():
        return atspi.Text.get_text(entry, 0, atspi.Text.get_character_count(entry))

    control = helper["button"](frame, button_label)
    helper["wait"](lambda: entry_text() == "" and not helper["eligible"](control),
                   "Prerelease action was not independently disabled before consent.")
    helper["click"](process, entry)
    require(helper["active_owned"](process), "Launcher lost focus before prerelease acknowledgement.")
    helper["x"]("type", "--clearmodifiers", "PRERELEASE")
    helper["wait"](lambda: entry_text() == "PRERELEASE" and helper["eligible"](control),
                   "Exact prerelease acknowledgement did not enable the owned action.")
    helper["click"](process, control)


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

    def counts(self, path=None):
        events = [e for e in self.events() if e.get("interface") == TRANS]
        requests = [e for e in events if e.get("type") == "method_call" and e.get("member") == "InstallFiles"]
        signals = [e for e in events if e.get("type") == "signal" and e.get("sender") == self.owner
                   and (path is None or e.get("path") == path)]

        def codes(name):
            found = []
            for item in signals:
                body = item.get("payload", {}).get("data")
                if item.get("member") == name and isinstance(body, list) and body and type(body[0]) is int:
                    found.append(body[0])
            return found[-6:]

        return {"install_calls": len(requests), "calls_to_expected_owner":
                sum(e.get("destination") in (SERVICE, self.owner) for e in requests),
                "finished": codes("Finished"), "errors": codes("ErrorCode"), "statuses": codes("StatusChanged")}

    def requests(self, retained):
        return [e for e in self.events() if e.get("interface") == TRANS and e.get("member") == "InstallFiles"
                and e.get("type") == "method_call" and e.get("destination") in (SERVICE, self.owner)
                and e.get("payload") == {"type": "tas", "data": [0, [str(retained)]]}]

    def request(self, helper, launched, retained, ordinal, observation, *, timeout):
        def select():
            observation.check_request_wait(self)
            requests = self.requests(retained)
            require(len(requests) <= ordinal, "More candidate package requests than explicit clicks.")
            if len(requests) != ordinal:
                return None
            current = requests[-1]
            observation.tx_counts = self.counts(current.get("path"))
            if observation.tx_counts["finished"]:
                raise RuntimeError("The package transaction finished before a live launcher sender could be witnessed.")
            pid = self.lookup("GetConnectionUnixProcessID", current["sender"], "(u)")
            require(os.getsid(pid) == launched.pid and Path(f"/proc/{pid}").stat().st_uid == os.getuid(),
                    "PackageKit request does not belong to the real ordinary launcher.")
            require(re.fullmatch(r"/[a-zA-Z0-9_/]+", current["path"]), "Invalid PackageKit transaction path.")
            return current["path"]

        return helper["wait"](select, f"No exact owned PackageKit request for user click {ordinal}.", timeout=timeout)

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
            require(any(row["payload"]["data"][:2] == [PK_INFO_INSTALLED, body[1][0]] for row in package_rows),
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
            expected = (PK_EXIT_SUCCESS, []) if allowed else (PK_EXIT_FAILED, [PK_ERROR_NOT_AUTHORIZED])
            require((code, errors) == expected,
                    f"Unexpected real PackageKit terminal state: exit={code}, errors={errors}.")
            return (code, errors)

        return helper["wait"](select, "Exact PackageKit terminal signal was not observed.",
                              timeout=480 if allowed else 20)


def known_missing_browser_component(error, root, retained, profile):
    """Disclose only fixed fixture member identifiers, never filename text."""
    if error.filename is None:
        return "unknown"
    path = os.fsdecode(error.filename)
    programs = ("xprop", "xdotool", "dpkg-deb", "dpkg-query")
    known = {entry: name for name in programs for entry in (name, "/usr/bin/" + name)}
    cohort = "/usr/lib/symul/versions/" + SOURCE
    known.update({
        str(root / "test-linux-user-install.py"): "browser-witness-helper",
        str(root / "symul_managed_ubuntu_witness.py"): "sandbox-witness-helper",
        str(root / "ubuntu-26.04-producer.json"): "producer-receipt",
        str(retained): "retained-candidate",
        "/usr/bin/symul-managed": "managed-launcher",
        "/usr/share/applications/org.symul.ManagedBrowser.desktop": "managed-desktop-entry",
        "/etc/apparmor.d/symul-ubuntu-managed": "managed-active-policy",
        "/usr/share/symul-ubuntu-managed/apparmor.policy": "managed-package-policy",
        cohort: "managed-cohort",
        cohort + "/symul": "managed-browser",
        cohort + "/cef/libcef.so": "managed-cef",
        str(profile): "managed-profile",
        str(profile / "Default"): "default-profile",
        str(profile / "Default/Cookies"): "profile-cookie-store",
        str(profile / "Default/Network/Cookies"): "profile-cookie-store",
    })
    if path in known:
        return known[path]
    field = re.fullmatch(
        r"/proc/[0-9]+(?:/task(?:/[0-9]+)?)?(?:/(comm|stat|status|maps|cmdline|exe|attr/current|ns/user|ns/pid|children))?",
        path)
    if field is not None:
        return "browser-process-" + (field[1] or "task").replace("/", "-")
    return "unknown"


def browser_process_state(pid):
    """Read identity/state of one PID without logging its argv or proc path."""
    try:
        fields = (Path("/proc") / str(pid) / "stat").read_text().rsplit(")", 1)[1].split()
    except (FileNotFoundError, ProcessLookupError):
        return None
    require(len(fields) > 19 and len(fields[0]) == 1 and fields[19].isdecimal(),
            "A tracked browser process returned malformed kernel status.")
    return int(fields[19]), fields[0]


def exact_browser_close_counts(tracked, read_state=browser_process_state):
    result = {"running": 0, "exited_unreaped": 0, "gone": 0, "pid_reused": 0}
    for pid, start in tracked:
        current = read_state(pid)
        if current is None:
            result["gone"] += 1
        elif current[0] != start:
            result["pid_reused"] += 1
        elif current[1] in ("Z", "X"):
            result["exited_unreaped"] += 1
        else:
            result["running"] += 1
    return result


def owned_xwindow_gone(window, env):
    # A vanished exact XID yields BadWindow. A generic xprop/display failure
    # or an existing window with no protocols is not a close receipt.
    result = subprocess.run(["/usr/bin/xprop", "-id", window, "WM_PROTOCOLS"], env=env | {"LC_ALL": "C"},
                            capture_output=True, text=True, timeout=6)
    if result.returncode == 0:
        return False
    require(re.search(r"\bBadWindow\b", result.stderr) is not None,
            "Could not inspect exact X11 window destruction.")
    return True


def send_owned_browser_close(helper, window, env):
    try:
        helper["close_window"](window, env | {"SYMUL_X11_NATIVE_CLOSE": "1"})
    except AssertionError as error:
        reason = str(error)
        if reason.startswith("xprop failed:"):
            tag = "ICCCM protocol query failed"
        elif reason == "Could not connect to the test X11 display":
            tag = "ICCCM close could not connect"
        elif reason == "Window close request was not sent":
            tag = "ICCCM close was not dispatched"
        else:
            tag = "owned window did not advertise WM_DELETE_WINDOW"
        raise RuntimeError("Normal browser close failed: " + tag + ".") from None


def await_exact_browser_reap(observation, tracked, helper, profile):
    observation.stage = "approved-browser-reaped-after-launcher-close"

    def reaped():
        sample = exact_browser_close_counts(tracked)
        observation.browser_close = sample
        # A fresh kernel start tick proves a PID's old process is gone. Do
        # not inspect, wait on, or ever signal that new unrelated process.
        return not (sample["running"] or sample["exited_unreaped"])

    try:
        helper["wait_for"](reaped, "reaping the exact browser and CEF process identities after launcher close")
    except AssertionError:
        raise RuntimeError("Some old browser or CEF processes remained after normal launcher close.") from None
    observation.stage = "approved-browser-retained-cookie"
    cookie_paths = [profile / "Default/Cookies", profile / "Default/Network/Cookies"]
    choices = [candidate for candidate in cookie_paths if candidate.is_file() and not candidate.is_symlink()]
    require(len(choices) == 1 and choices[0].stat().st_uid == os.getuid(), "Expected exact retained fixture cookie data.")
    return choices[0], quiet_digest(choices[0])


def witness_local_window(managed, root, retained, path, observation):
    """Witness the already-open browser, never start a substitute browser."""
    observation.stage = "approved-browser-witness-helpers"
    helper = runpy.run_path(str(root / "test-linux-user-install.py"))
    sandbox = runpy.run_path(str(root / "symul_managed_ubuntu_witness.py"))
    observation.stage = "approved-browser-producer-receipt"
    producer = root / "ubuntu-26.04-producer.json"
    require(quiet_digest(producer) == PRODUCER_SHA, "Public producer receipt digest mismatch.")
    observation.stage = "approved-browser-exact-installed-package"
    app, cef, metadata, _, receipt = managed["verify_package"](
        SimpleNamespace(distro="26.04", commit=SOURCE, sha256=DEB_SHA, deb=retained, candidate_receipt=producer))
    require(metadata["Version"] == VERSION and receipt == PRODUCER_SHA, "Not the exact published Ubuntu package.")
    env = {**os.environ, "PATH": "/usr/bin:/bin"}
    observation.stage = "approved-browser-owned-window"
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
            observation.stage = "approved-browser-owned-loopback-javascript"
            command(x + ["windowactivate", "--sync", window])
            require(int(command(x + ["getwindowpid", window])) == pid
                    and command(x + ["getactivewindow"]) == window, "Refusing input to any other browser window.")
            command(x + ["key", "--clearmodifiers", "ctrl+l"])
            command(x + ["type", f"http://127.0.0.1:{server.server_port}{url_path}"])
            command(x + ["key", "Return"])
            require(receipts.get(timeout=22) == (url_path, None)
                    and receipts.get(timeout=22) == ("/js" + url_path, cookie),
                    "The owned browser did not run the synthetic loopback JavaScript.")
            observation.stage = "approved-browser-live-cef-sandbox"
            witness = sandbox["capture_process_witness"](
                pid, app, cef, f"symul-managed-{SOURCE}", lambda stage, count: challenge.drive("first", stage, count))
            challenge.complete("first")
            observation.stage = "approved-browser-owned-profile"
            managed["owned_profile"](path)
            tracked = {(witness[name]["pid"], witness[name]["start_tick"])
                       for name in ("browser", "zygote", "renderer")}
            browser_start = witness["browser"]["start_tick"]
            require(witness["browser"]["pid"] == pid and len({child for child, _ in tracked}) == 3,
                    "The owned browser close must retain its exact sandbox process identities.")
            for child, _ in helper["descendants"](pid):
                current = browser_process_state(child)
                if current is not None:
                    tracked.add((child, current[0]))
            observation.stage = "approved-browser-normal-close-request"
            current = browser_process_state(pid)
            require(current is not None and current[0] == browser_start and current[1] not in ("Z", "X")
                    and int(command(x + ["getwindowpid", window])) == pid,
                    "Exact browser process or window changed before normal close.")
            send_owned_browser_close(helper, window, env)
            observation.stage = "approved-browser-normal-window-and-exit"

            def exited():
                sample = exact_browser_close_counts(tracked)
                observation.browser_close = sample
                main = browser_process_state(pid)
                original_exited = main is None or main[0] != browser_start or main[1] in ("Z", "X")
                return original_exited and owned_xwindow_gone(window, env)

            # The GTK launcher retains the Python Popen for this exec'ed
            # direct child. A normally exited child can remain a zombie until
            # the original launcher also closes. This first receipt proves
            # browser exit/window destruction, not reaping.
            try:
                helper["wait_for"](exited, "normal exit and destruction of the exact GUI-launched browser window")
            except AssertionError:
                raise RuntimeError("The owned browser window or live process did not exit normally.") from None
        finally:
            server.shutdown()
    return witness, tracked, helper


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
        observation = None
        try:
            frame = helper["wait"](lambda: helper["owned_window"](process), "No owned GUI launcher with closed stdin.")
            observation = InstallObservation(helper, frame, process, cache, retained)
            roles, states = helper["Atspi"].Role, helper["Atspi"].StateType
            stable = helper["button"](frame, "Stable (recommended)", roles.RADIO_BUTTON)
            require(helper["has"](stable, states.CHECKED), "Unexpected default release channel.")
            helper["click"](process, helper["button"](frame, "Prerelease", roles.RADIO_BUTTON))
            observation.stage = "first-explicit-consent"
            acknowledge_prerelease(helper, process, frame, "Install Symul")
            observation.wait_for_dispatch()
            observation.stage = "first-owned-package-request"
            first_path = bus.request(helper, process, retained, 1, observation, timeout=450)
            observation.stage = "first-verified-cache"
            first_file = cache_stat(retained)
            observation.stage = "first-visible-system-approval"
            first = wait_agent(helper, agent, observation=observation, bus=bus, path=first_path, timeout=90)
            reply_agent(helper, first, agent, allow=False)
            observation.stage = "first-system-denial-receipt"
            first_result = bus.result(helper, first_path, allowed=False)
            observation.tx_counts = bus.counts(first_path)
            require(installed_version() is None and not profile.exists(),
                    "Declining graphical authorization installed or launched Symul.")
            before_rx = rx_bytes()
            observation.stage = "second-explicit-consent"
            acknowledge_prerelease(helper, process, frame, "Try again")
            observation.wait_for_dispatch()
            observation.stage = "second-owned-package-request"
            second_path = bus.request(helper, process, retained, 2, observation, timeout=100)
            received = rx_bytes() - before_rx
            observation.stage = "second-verified-cache"
            require(second_path != first_path and 0 <= received < 64 * 1024**2
                    and cache_stat(retained) == first_file and installed_version() is None,
                    "The retry did not reuse the same verified package before new approval.")
            observation.stage = "second-visible-system-approval"
            second = wait_agent(helper, agent, observation=observation, bus=bus, path=second_path, timeout=90)
            reply_agent(helper, second, agent, allow=True, password=password)
            observation.stage = "second-system-approval-receipt"
            second_result = bus.result(helper, second_path, allowed=True)
            observation.tx_counts = bus.counts(second_path)
            require(installed_version() == VERSION and len(bus.requests(retained)) == 2,
                    "Approved PackageKit transaction did not install the exact browser.")
            observation.stage = "approved-browser-window-and-sandbox"
            sandbox, tracked, browser_helper = witness_local_window(managed, root, retained, profile, observation)
            observation.stage = "approved-original-launcher-normal-close"
            app_pid = frame.get_application().get_process_id()
            matches = helper["x"]("search", "--all", "--onlyvisible", "--pid", str(app_pid),
                                  "--name", "^Symul Launcher$").splitlines()
            require(len(matches) == 1 and os.getsid(app_pid) == process.pid
                    and int(helper["x"]("getwindowpid", matches[0])) == app_pid,
                    "The original launcher window could not be identified for normal close.")
            helper["x"]("windowactivate", "--sync", matches[0])
            helper["key"](process, "Escape")
            require(process.wait(timeout=12) == 0, "The original launcher did not close normally.")
            cookie_file, cookie_sha = await_exact_browser_reap(observation, tracked, browser_helper, profile)
        except Exception as e:
            state = observation.snapshot() if observation is not None else {"stage": "owned-launcher-window"}
            if isinstance(e, FileNotFoundError):
                state["missing_component"] = known_missing_browser_component(e, root, retained, profile)
            print("Launcher/package witness: " + json.dumps(state, sort_keys=True), flush=True)
            # Preserve our fixed assertion messages, never a raw native error,
            # arbitrary worker output, or D-Bus/PAM payload.
            if type(e) is RuntimeError and re.fullmatch(r"[ A-Za-z0-9.,:;()_’=\[\]-]{1,200}", str(e)):
                raise RuntimeError(str(e)) from None
            raise RuntimeError("Native witness failed: " + type(e).__name__) from None

    require(read_policy() == baseline and quiet_digest(retained) == DEB_SHA,
            "Ubuntu stock policy or exact cached package changed.")
    result = {"schema": 1, "launcher_sha256": launcher_sha, "previous_phase": phase_one["tested_commit"],
              "published_tag": TAG, "package_source_commit": SOURCE, "package_version": VERSION,
              "deb_sha256": DEB_SHA, "native_stock_polkit_decline_then_approve": True,
              "transactions": [first_path, second_path], "terminal_results": [first_result, second_result],
              "retry_same_inode_receipt": True, "retry_guest_rx_bytes": received, "native_browser_window": True,
              "sandbox": sandbox, "profile_cookie_sha256": cookie_sha,
              "normal_browser_close": {"exact_xwindow_destroyed": True, "launcher_normal_exit": True,
                                       "tracked_processes": observation.browser_close}, "removal_tested": False}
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
