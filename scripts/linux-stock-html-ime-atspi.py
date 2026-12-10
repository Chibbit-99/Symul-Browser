"""Read-only native AT-SPI witness for the exact hosted IBus fixture."""
from collections import Counter
import os
from pathlib import Path
import re
import stat
import sys
import time


# Fixed roles only, no names, values, coordinates, process IDs, or raw errors.
ROLES = ("APPLICATION", "FRAME", "WINDOW", "INTERNAL_FRAME", "PANEL", "FILLER",
         "EMBEDDED", "DOCUMENT_FRAME", "DOCUMENT_WEB", "ENTRY", "TEXT")


class Withheld(RuntimeError):
    pass


class Trace:
    order = ("arguments", "private-bus", "exact-owner", "gi-import", "atspi-init",
             "registry-desktop", "registry-apps", "owned-app", "owned-app-unique",
             "document-role", "document-name", "editor-role", "editor-name",
             "editor-unique", "editable-states", "focus", "text-interface",
             "value-length", "value", "owner-end", "tree-bound")

    def __init__(self):
        self.phase = "arguments"
        self.inventory = None

    def at(self, stage):
        if self.order.index(stage) > self.order.index(self.phase):
            self.phase = stage

    def require(self, condition):
        if not condition:
            raise Withheld()


def inspect(t, Atspi, pid, label, focused, expected_value):
    t.at("registry-desktop")
    desktop = Atspi.get_desktop(0)
    if desktop is None:
        return False
    t.at("registry-apps")
    app_count = desktop.get_child_count()
    t.require(0 <= app_count <= 32)
    t.at("owned-app")
    apps = []
    for index in range(app_count):
        app = desktop.get_child_at_index(index)
        # Kernel-reported D-Bus peer PID, not an advertised accessible name.
        if app and app.get_process_id() == pid:
            apps.append(app)
    if not apps:
        return False
    t.at("owned-app-unique")
    t.require(len(apps) == 1)
    t.at("document-role")
    pending, visited, matches = [(apps[0], False, 0)], 0, []
    fixed_roles = {getattr(Atspi.Role, name): name.lower() for name in ROLES}
    inventory = Counter()
    while pending:
        node, under_document, depth = pending.pop()
        visited += 1
        if visited > 400 or depth > 30:
            t.at("tree-bound")
            raise Withheld()
        node.clear_cache()
        role = node.get_role()
        inventory[fixed_roles.get(role, "other")] += 1
        if role == Atspi.Role.DOCUMENT_WEB:
            t.at("document-name")
            if node.get_name().startswith("SymulHtmlProbe:"):
                t.at("editor-role")
                under_document = True
        if under_document and role in {Atspi.Role.ENTRY, Atspi.Role.TEXT}:
            t.at("editor-name")
            if node.get_name() == label:
                matches.append(node)
        count = node.get_child_count()
        if not 0 <= count <= 64:
            t.at("tree-bound")
            raise Withheld()
        for index in range(count):
            child = node.get_child_at_index(index)
            if child:
                pending.append((child, under_document, depth + 1))
    t.inventory = inventory
    if not matches:
        return False
    t.at("editor-unique")
    t.require(len(matches) == 1)
    field = matches[0]
    t.at("editable-states")
    states = field.get_state_set()
    if not states or not all(states.contains(item) for item in (
            Atspi.StateType.EDITABLE, Atspi.StateType.FOCUSABLE, Atspi.StateType.SHOWING)):
        return False
    t.at("focus")
    if bool(states.contains(Atspi.StateType.FOCUSED)) != focused:
        return False
    t.at("text-interface")
    text = field.get_text_iface()
    if text is None:
        return False
    t.at("value-length")
    if text.get_character_count() != len(expected_value):
        return False
    t.at("value")
    if expected_value and text.get_text(0, len(expected_value)) != expected_value:
        return False
    return True


def private_socket(t, path):
    directory = path.parent
    t.require(path.is_socket() and not path.is_symlink() and path.stat().st_uid == os.getuid()
              and not directory.is_symlink() and directory.stat().st_uid == os.getuid()
              and stat.S_IMODE(directory.stat().st_mode) == 0o700)


def main(t):
    t.require(os.environ.get("GITHUB_ACTIONS") == "true"
              and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
              and os.environ.get("SYMUL_FIXTURE_IME") == "1")
    pid, role, focus, value = sys.argv[1:]
    t.require(pid.isdecimal() and int(pid) > 1 and role in {"address", "search"}
              and focus in {"0", "1"} and value in {"empty", "kana-a"})
    t.at("private-bus")
    runtime = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True) / "ime-run"
    display = os.environ["DISPLAY"]
    t.require(re.fullmatch(r":[0-9]{1,5}(?:\.[0-9]{1,2})?", display))
    session = runtime / "session.sock"
    access = runtime / "at-spi" / f"bus_{display[1:]}"
    private_socket(t, session)
    private_socket(t, access)
    t.require(os.environ.get("DBUS_SESSION_BUS_ADDRESS") == f"unix:path={session}"
              and os.environ.get("AT_SPI_BUS_ADDRESS") == f"unix:path={access}")

    t.at("exact-owner")
    process = Path("/proc") / pid
    exe = (process / "exe").resolve(strict=True)
    t.require(exe.name.startswith("linux_textfield_palette_fixture-")
              and process.stat().st_uid == os.getuid())

    t.at("gi-import")
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    t.at("atspi-init")
    t.require(Atspi.init() == 0)
    Atspi.set_timeout(1000, 1000)
    label = {"address": "Address", "search": "Search Tabs"}[role]
    expected = {"empty": "", "kana-a": "\u3042"}[value]
    deadline = time.monotonic() + 7
    while time.monotonic() < deadline:
        try:
            if inspect(t, Atspi, int(pid), label, focus == "1", expected):
                t.at("owner-end")
                t.require((process / "exe").resolve(strict=True) == exe)
                print("PALETTE_ATSPI_EDITABLE", flush=True)
                return
        except GLib.Error:
            # Native tree registration/focus can arrive asynchronously.
            pass
        time.sleep(.10)
    raise Withheld()


if __name__ == "__main__":
    trace = Trace()
    try:
        main(trace)
    except (ImportError, OSError, RuntimeError, ValueError, KeyError, AttributeError, TypeError):
        print(f"PALETTE_ATSPI_WITHHELD {trace.phase}", flush=True)
        if trace.inventory is not None:
            roles = [name.lower() for name in ROLES] + ["other"]
            summary = " ".join(f"{name}={trace.inventory[name]}" for name in roles)
            print(f"PALETTE_ATSPI_OWNED_ROLES {summary}", flush=True)
        sys.exit(1)
