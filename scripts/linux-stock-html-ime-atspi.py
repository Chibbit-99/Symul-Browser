"""Read-only native AT-SPI witness for the exact hosted IBus fixture."""
import os
from pathlib import Path
import stat
import sys
import time


def check(ok):
    if not ok:
        raise RuntimeError("unverified native accessible editor")


def inspect(Atspi, pid, label, focused, expected_value):
    desktop = Atspi.get_desktop(0)
    if desktop is None:
        return False
    app_count = desktop.get_child_count()
    check(0 <= app_count <= 32)
    apps = []
    for index in range(app_count):
        app = desktop.get_child_at_index(index)
        if app and app.get_process_id() == pid:
            apps.append(app)
    if not apps:
        return False
    check(len(apps) == 1)
    pending, visited, matches = [(apps[0], False, 0)], 0, []
    while pending:
        node, under_document, depth = pending.pop()
        visited += 1
        check(visited <= 400 and depth <= 30)
        node.clear_cache()
        role = node.get_role()
        under_document |= (role == Atspi.Role.DOCUMENT_WEB
                           and node.get_name().startswith("SymulHtmlProbe:"))
        if under_document and role in {Atspi.Role.ENTRY, Atspi.Role.TEXT} and node.get_name() == label:
            matches.append(node)
        count = node.get_child_count()
        check(0 <= count <= 64)
        for index in range(count):
            child = node.get_child_at_index(index)
            if child:
                pending.append((child, under_document, depth + 1))
    if not matches:
        return False
    check(len(matches) == 1)
    field = matches[0]
    states = field.get_state_set()
    if not all(states.contains(item) for item in (
            Atspi.StateType.EDITABLE, Atspi.StateType.FOCUSABLE, Atspi.StateType.SHOWING)):
        return False
    if bool(states.contains(Atspi.StateType.FOCUSED)) != focused:
        return False
    text = field.get_text_iface()
    if text is None or text.get_character_count() != len(expected_value):
        return False
    if expected_value and text.get_text(0, len(expected_value)) != expected_value:
        return False
    return True


def main():
    check(os.environ.get("GITHUB_ACTIONS") == "true"
          and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
          and os.environ.get("SYMUL_FIXTURE_IME") == "1")
    pid, role, focus, value = sys.argv[1:]
    check(pid.isdecimal() and int(pid) > 1 and role in {"address", "search"}
          and focus in {"0", "1"} and value in {"empty", "kana-a"})
    runtime = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True) / "ime-run"
    endpoint = runtime / "session.sock"
    check(endpoint.is_socket() and runtime.stat().st_uid == os.getuid()
          and stat.S_IMODE(runtime.stat().st_mode) == 0o700
          and os.environ.get("DBUS_SESSION_BUS_ADDRESS") == f"unix:path={endpoint}")
    process = Path("/proc") / pid
    exe = (process / "exe").resolve(strict=True)
    check(exe.name.startswith("linux_textfield_palette_fixture-")
          and process.stat().st_uid == os.getuid())

    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    Atspi.init()
    label = {"address": "Address", "search": "Search Tabs"}[role]
    expected = {"empty": "", "kana-a": "\u3042"}[value]
    deadline = time.monotonic() + 7
    while time.monotonic() < deadline:
        try:
            if inspect(Atspi, int(pid), label, focus == "1", expected):
                check((process / "exe").resolve(strict=True) == exe)
                print("PALETTE_ATSPI_EDITABLE", flush=True)
                return
        except GLib.Error:
            # Native tree registration/focus can arrive asynchronously.
            pass
        time.sleep(.10)
    raise RuntimeError("unverified native accessible editor")


if __name__ == "__main__":
    try:
        main()
    except (ImportError, OSError, RuntimeError, ValueError, KeyError):
        sys.exit("PALETTE_ATSPI_WITHHELD")
