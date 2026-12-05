#!/usr/bin/env python3
"""Read-only AX diagnostic for a previously witnessed synthetic X11 modal."""

import importlib.util
from pathlib import Path
import re
import sys

sys.dont_write_bytecode = True


def exact_id(value):
    return re.fullmatch(r"[1-9][0-9]{0,9}", value) and int(value) <= 0xffffffff


def ownership_witness():
    path = Path(__file__).with_name("linux-beforeunload-witness.py")
    spec = importlib.util.spec_from_file_location("symul_unload_ownership", path)
    if spec is None or spec.loader is None:
        raise ValueError("the exact X11 ownership witness is unavailable")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def x11_frame(witness, window):
    measured = witness.extract_geometry(witness.command("xwininfo", "-id", str(window)))
    fields = dict(pair.split("=", 1) for pair in measured.split(",") if "=" in pair)
    if fields.get("map") != "IsViewable" or fields.get("depth") != "24":
        raise ValueError("the exact dialog is not viewable")
    x, y, width, height = (int(fields[key]) for key in ("x", "y", "width", "height"))
    if not (0 <= x < 1024 and 0 <= y < 768 and 180 <= width <= 660 and 65 <= height <= 340):
        raise ValueError("the exact dialog has ambiguous client geometry")
    if x + width > 1024 or y + height > 768:
        raise ValueError("the dialog client extends outside the owned Xvfb")
    return x, y, width, height


class ScopedRead(ValueError):
    """A fixed local guard result, not a D-Bus message or accessibility value."""


class PhaseRead(RuntimeError):
    pass


def read_phase(phase, glib_error, operation):
    try:
        return operation()
    except PhaseRead:
        raise
    except Exception as error:
        if isinstance(error, ScopedRead):
            reason = error.args[0]
        elif isinstance(error, AttributeError):
            reason = "API_MISSING"
        elif isinstance(error, TypeError):
            reason = "API_TYPE"
        elif isinstance(error, glib_error):
            reason = "DBUS"
        else:
            reason = "UNCLASSIFIED"
        raise PhaseRead(f"AX_RECEIPT_UNAVAILABLE:{phase}:{reason}") from None


def checked_children(node, maximum):
    count = node.get_child_count()
    if not 0 <= count <= maximum:
        raise ScopedRead("CHILD_LIMIT")
    children = [node.get_child_at_index(index) for index in range(count)]
    if any(child is None for child in children):
        raise ScopedRead("CHILD_CHANGED")
    return children


def bounded_branch(root, document_roles):
    queue = [(root, 0)]
    while queue:
        node, depth = queue.pop(0)
        role = node.get_role()
        if role in document_roles:
            continue
        yield node, role
        if depth < 6:
            queue.extend((child, depth + 1) for child in checked_children(node, 32))
        if len(queue) > 64:
            raise ScopedRead("QUEUE_LIMIT")


def bounded_nodes(root, document_roles):
    for count, entry in enumerate(bounded_branch(root, document_roles), 1):
        if count > 64:
            raise ScopedRead("NODE_LIMIT")
        yield entry


def rectangle(node, atspi):
    component = node.get_component_iface()
    if component is None:
        raise ScopedRead("NO_COMPONENT")
    value = component.get_extents(atspi.CoordType.SCREEN)
    if value is None or not (0 < value.width <= 1024 and 0 < value.height <= 768):
        raise ScopedRead("NO_EXTENT")
    return value.x, value.y, value.width, value.height


def inside(child, outer):
    x, y, w, h = child
    ox, oy, ow, oh = outer
    return ox <= x and oy <= y and x + w <= ox + ow and y + h <= oy + oh


def overlaps(first, second):
    x, y, width, height = first
    ox, oy, ow, oh = second
    return x < ox + ow and ox < x + width and y < oy + oh and oy < y + height


def state_contains(node, *states):
    actual = node.get_state_set()
    return actual is not None and all(actual.contains(state) for state in states)


def inspect(atspi, app, browser_pid, native, read):
    roles = atspi.Role
    state = atspi.StateType
    skip = frozenset({
        roles.DOCUMENT_EMAIL, roles.DOCUMENT_FRAME, roles.DOCUMENT_PRESENTATION,
        roles.DOCUMENT_SPREADSHEET, roles.DOCUMENT_TEXT, roles.DOCUMENT_WEB,
    })
    def find_modals():
        return [
            modal for modal, role in bounded_nodes(app, skip)
            if role in (roles.DIALOG, roles.ALERT)
            and modal.get_process_id() == browser_pid
            and state_contains(modal, state.SHOWING, state.VISIBLE)
        ]

    modals = read("MODAL_TREE", find_modals)
    if len(modals) != 1:
        return "NO_MODAL", None
    modal = modals[0]
    # Chromium returns DIPs for SCREEN. Require this exact AX dialog extent
    # to match the separately measured physical client, not a guessed scale.
    if read("MODAL_GEOMETRY", lambda: rectangle(modal, atspi)) != native:
        return "GEOMETRY_UNBOUND", None
    return read(
        "CONTROL_TREE",
        lambda: inspect_controls(atspi, modal, browser_pid, native, skip, read),
    )


def inspect_controls(atspi, modal, browser_pid, native, skip, read):
    roles = atspi.Role
    state = atspi.StateType
    controls = {}
    for node, role in bounded_nodes(modal, skip):
        if role != roles.PUSH_BUTTON:
            continue
        name = node.get_name()
        if name not in ("Cancel", "Leave"):
            continue
        if (
            name in controls
            or node.get_process_id() != browser_pid
            or not state_contains(node, state.SHOWING, state.VISIBLE, state.ENABLED, state.SENSITIVE)
        ):
            return "CONTROL_PAIR_UNAVAILABLE", None
        rect = read("CONTROL_GEOMETRY", lambda: rectangle(node, atspi))
        if not inside(rect, native) or not (20 <= rect[2] <= 240 and 10 <= rect[3] <= 60):
            return "GEOMETRY_UNBOUND", None
        controls[name] = rect
    if set(controls) != {"Cancel", "Leave"} or overlaps(controls["Cancel"], controls["Leave"]):
        return "CONTROL_PAIR_UNAVAILABLE", None
    return "TWO_CONTROLS", (native, controls["Cancel"], controls["Leave"])


def main():
    if len(sys.argv) != 5:
        return "BAD_FIXTURE_INPUT", None
    raw_main, raw_pid, prior, raw_modal = sys.argv[1:]
    if (
        not all(map(exact_id, (raw_main, raw_pid, raw_modal)))
        or prior != raw_main
        or raw_main == raw_modal
    ):
        return "BAD_FIXTURE_INPUT", None
    original, pid, dialog = map(int, (raw_main, raw_pid, raw_modal))

    try:
        witness = ownership_witness()
        _, before = witness.ownership_snapshot(
            original, pid, "Symul | Beforeunload Trusted Arm", dialog, {original},
        )
        native = x11_frame(witness, dialog)
    except (ImportError, KeyError, OSError, ValueError):
        return "X11_OWNER_UNVERIFIED", None

    try:
        import gi
        gi.require_version("Atspi", "2.0")
        from gi.repository import Atspi, GLib
    except (ImportError, ValueError, RuntimeError):
        return "NO_BRIDGE", None

    try:
        if Atspi.init() not in (0, 1) or Atspi.get_desktop_count() != 1:
            return "NO_BRIDGE", None
        desktop = Atspi.get_desktop(0)
        if desktop is None:
            return "NO_BRIDGE", None
    except (AttributeError, RuntimeError, GLib.Error):
        return "NO_BRIDGE", None

    def read(phase, operation):
        return read_phase(phase, GLib.Error, operation)

    try:
        # Inspect only root process IDs on this disposable bus, never another
        # app's name, contents, geometry, or descendants.
        apps = read(
            "APP_ROOT",
            lambda: [app for app in checked_children(desktop, 8) if app.get_process_id() == pid],
        )
        if len(apps) != 1:
            return "NO_APP", None
        verdict, facts = read("MODAL_TREE", lambda: inspect(Atspi, apps[0], pid, native, read))
    except PhaseRead as error:
        # The observer prints only phase and reason constants that it produced.
        return str(error), None

    try:
        _, after = witness.ownership_snapshot(
            original, pid, "Symul | Beforeunload Trusted Arm", dialog, {original},
        )
        if before != after or native != x11_frame(witness, dialog):
            return "X11_OWNER_UNVERIFIED", None
    except (KeyError, OSError, ValueError):
        return "X11_OWNER_UNVERIFIED", None
    return verdict, facts


if __name__ == "__main__":
    status, bounds = main()
    if bounds is None:
        print(status)
    else:
        print(status, *(",".join(map(str, rect)) for rect in bounds))
