#!/usr/bin/python3 -I
"""Native GTK launcher view; no package, network, or privilege operations here."""

import ctypes as C
import subprocess
import threading


class Cancelled(Exception):
    """The worker stopped at a safe boundary before completing its operation."""


class UiUnavailable(RuntimeError):
    """A GTK 3 desktop session is required."""


def display_text(value):
    return "".join(c if c.isprintable() or c in "\n\t" else "�"
                   for c in str(value)[:800]).strip()


class Controller:
    """Main-thread state; the worker can only publish progress and an outcome."""

    def __init__(self, start, installed=False):
        self.start = start
        self.installed = installed
        self.state = "idle"
        self.operation = "open"
        self.status = ("Ready to open your installed browser." if installed else
                       "Choose which version of Symul to install.")
        self.cancelled = threading.Event()
        self._lock = threading.Lock()
        self._progress = self._outcome = None

    def allowed(self, prerelease, acknowledgement):
        return self.state in ("idle", "error", "cancelled") and (
            not prerelease or not self.installed and acknowledgement == "PRERELEASE"
        )

    def begin(self, prerelease, acknowledgement=""):
        if not self.allowed(prerelease, acknowledgement):
            return False
        return self._begin(self.start, prerelease, "open",
                           "Starting your installed browser…" if self.installed else "Checking for a matching build…")

    def can_uninstall(self, remove_browser):
        return self.state not in ("working", "cancelling") and (not remove_browser or self.installed) and (
            self.state != "done" or self.operation != "uninstall"
        )

    def begin_uninstall(self, uninstall, remove_browser):
        if not self.can_uninstall(remove_browser):
            return False
        return self._begin(uninstall, remove_browser, "uninstall", "Preparing the confirmed removal…")

    def _begin(self, action, choice, operation, message):
        self.cancelled = threading.Event()
        self.state = "working"
        self.operation = operation
        self.status = message
        worker = threading.Thread(target=self._work, args=(action, choice, self.cancelled), name="symul-launcher")
        try:
            worker.start()
        except RuntimeError:
            self.state = "error"
            self.status = "Could not start the requested operation. Try again."
        return True

    def _report(self, message):
        with self._lock:
            self._progress = display_text(message)

    def _work(self, action, choice, cancelled):
        try:
            message = display_text(action(choice, self._report, cancelled) or "")
            if message:
                result = "done", message
            elif self.operation == "open" and self.installed:
                result = "done", "Browser start requested. Close this window when Symul opens."
            else:
                result = "error", "No installation or removal result was reported. Check the system before retrying."
        except Cancelled:
            result = "cancelled", "Cancelled. You can try again."
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
            result = "error", display_text(error) or "Symul couldn’t complete this step. Try again."
        except Exception:
            result = "error", "An unexpected launcher error occurred. Try again."
        with self._lock:
            self._outcome = result

    def cancel(self):
        if self.state == "working":
            self.cancelled.set()
            self.state = "cancelling"
            self.status = "Cancel requested. Waiting for the current step to finish safely."

    def poll(self):
        with self._lock:
            progress, outcome = self._progress, self._outcome
            self._progress = self._outcome = None
        if outcome is not None:
            self.state, self.status = outcome
        elif progress and self.state == "working":
            self.status = progress
        return bool(outcome or progress)


P, I, U, B = C.c_void_p, C.c_int, C.c_uint, C.c_char_p
SIGNAL = C.CFUNCTYPE(None, P, P)
EVENT = C.CFUNCTYPE(I, P, P, P)
TIMER = C.CFUNCTYPE(I, P)


class Gtk:
    def __init__(self):
        try:
            self.lib = C.CDLL("libgtk-3.so.0")
            self.glib = C.CDLL("libglib-2.0.so.0")
            self.gobj = C.CDLL("libgobject-2.0.so.0")
        except OSError as error:
            raise UiUnavailable("Symul Launcher needs GTK 3 (libgtk-3-0t64) on this desktop.") from error
        self.bind("gtk_init_check", I, P, P)
        if not self.gtk_init_check(None, None):
            raise UiUnavailable("Open Symul Launcher in a logged-in graphical Linux desktop.")
        self.callbacks = []
        self.bind("g_signal_connect_data", C.c_ulong, P, B, P, P, P, I, lib=self.gobj)
        self.bind("g_timeout_add", U, U, TIMER, P, lib=self.glib)
        self.bind("g_source_remove", I, U, lib=self.glib)
        signatures = (
            ("gtk_window_new", P, I), ("gtk_window_set_title", None, P, B),
            ("gtk_window_set_default_size", None, P, I, I), ("gtk_window_set_position", None, P, I),
            ("gtk_window_set_icon_name", None, P, B), ("gtk_window_set_default", None, P, P),
            ("gtk_container_add", None, P, P), ("gtk_container_set_border_width", None, P, U),
            ("gtk_box_new", P, I, I), ("gtk_box_pack_start", None, P, P, I, I, U),
            ("gtk_box_pack_end", None, P, P, I, I, U),
            ("gtk_image_new_from_icon_name", P, B, I), ("gtk_label_new", P, B),
            ("gtk_label_new_with_mnemonic", P, B), ("gtk_label_set_mnemonic_widget", None, P, P),
            ("gtk_label_set_text", None, P, B), ("gtk_label_set_markup", None, P, B),
            ("gtk_label_set_xalign", None, P, C.c_float), ("gtk_label_set_line_wrap", None, P, I),
            ("gtk_label_set_max_width_chars", None, P, I), ("gtk_label_set_selectable", None, P, I),
            ("gtk_label_set_line_wrap_mode", None, P, I),
            ("gtk_radio_button_new_with_mnemonic", P, P, B),
            ("gtk_radio_button_new_with_mnemonic_from_widget", P, P, B),
            ("gtk_toggle_button_get_active", I, P),
            ("gtk_entry_new", P), ("gtk_entry_get_text", B, P), ("gtk_entry_set_text", None, P, B),
            ("gtk_entry_set_activates_default", None, P, I),
            ("gtk_button_new_with_mnemonic", P, B), ("gtk_button_set_label", None, P, B),
            ("gtk_button_set_use_underline", None, P, I), ("gtk_spinner_new", P),
            ("gtk_spinner_start", None, P), ("gtk_spinner_stop", None, P),
            ("gtk_widget_get_style_context", P, P), ("gtk_style_context_add_class", None, P, B),
            ("gtk_widget_show_all", None, P), ("gtk_widget_set_visible", None, P, I),
            ("gtk_widget_set_sensitive", None, P, I), ("gtk_widget_set_can_default", None, P, I),
            ("gtk_widget_grab_focus", None, P), ("gtk_widget_destroy", None, P),
            ("gtk_main", None), ("gtk_main_quit", None), ("gdk_event_get_keyval", I, P, C.POINTER(U)),
        )
        for name, result, *args in signatures:
            self.bind(name, result, *args)

    def bind(self, name, result, *args, lib=None):
        method = getattr(self.lib if lib is None else lib, name)
        method.argtypes, method.restype = args, result
        setattr(self, name, method)

    def connect(self, widget, signal, callback, kind=SIGNAL):
        fn = kind(callback)
        self.callbacks.append(fn)
        self.g_signal_connect_data(widget, signal, C.cast(fn, P), None, None, 0)

    def label(self, value=b""):
        label = self.gtk_label_new(value)
        self.gtk_label_set_xalign(label, 0)
        self.gtk_label_set_line_wrap(label, True)
        self.gtk_label_set_line_wrap_mode(label, 2)  # PANGO_WRAP_WORD_CHAR
        self.gtk_label_set_max_width_chars(label, 48)
        return label

    def pack(self, parent, child):
        self.gtk_box_pack_start(parent, child, False, True, 0)

    def window(self, title):
        window = self.gtk_window_new(0)  # GTK_WINDOW_TOPLEVEL
        self.gtk_window_set_title(window, title)
        self.gtk_window_set_default_size(window, 460, -1)
        self.gtk_window_set_position(window, 1)  # GTK_WIN_POS_CENTER
        self.gtk_window_set_icon_name(window, b"web-browser")
        content = self.gtk_box_new(1, 12)  # GTK_ORIENTATION_VERTICAL
        self.gtk_container_set_border_width(content, 22)
        self.gtk_container_add(window, content)
        return window, content


def _key(g, event, close):
    key = U()
    if g.gdk_event_get_keyval(event, C.byref(key)) and key.value == 0xff1b:  # GDK_KEY_Escape
        close()
        return True
    return False


def run(start, *, installed=False, uninstall=None, manage=False):
    """Open the native launcher. Call on the main thread of the user process."""
    g = Gtk()
    model = Controller(start, installed)
    window, content = g.window(b"Symul Launcher")
    header = g.gtk_box_new(0, 12)
    g.pack(header, g.gtk_image_new_from_icon_name(b"web-browser-symbolic", 6))
    title = g.label()
    g.gtk_label_set_markup(title, b'<span size="x-large" weight="bold">Symul</span>')
    g.pack(header, title)
    g.pack(content, header)
    g.pack(content, g.label(b"Open your installed browser." if installed else
                            b"Install the verified browser for this Linux system."))
    choices = g.gtk_box_new(1, 4)
    stable = g.gtk_radio_button_new_with_mnemonic(None, b"_Stable (recommended)")
    preview = g.gtk_radio_button_new_with_mnemonic_from_widget(stable, b"_Prerelease")
    g.pack(choices, stable)
    g.pack(choices, preview)
    g.pack(content, choices)
    warning = g.gtk_box_new(1, 6)
    g.pack(warning, g.label(b"Prereleases can fail to launch or lose data. Use a disposable profile."))
    witness = g.gtk_entry_new()
    label = g.gtk_label_new_with_mnemonic(b"Type _PRERELEASE to continue:")
    g.gtk_label_set_xalign(label, 0)
    g.gtk_label_set_mnemonic_widget(label, witness)
    g.gtk_entry_set_activates_default(witness, True)
    g.pack(warning, label)
    g.pack(warning, witness)
    g.pack(content, warning)
    review = g.gtk_box_new(1, 8)
    g.pack(review, g.label(b"Choose what to remove. Your browsing profile will be kept."))
    if installed:
        g.pack(review, g.label(b"Close Symul first. On Ubuntu, reboot before reinstalling after browser removal."))
    remove_launcher = g.gtk_button_new_with_mnemonic(b"Remove _launcher only")
    remove_both = g.gtk_button_new_with_mnemonic(b"Remove _browser and launcher")
    back = g.gtk_button_new_with_mnemonic(b"_Back")
    for button in (remove_launcher, remove_both, back):
        g.pack(review, button)
    g.pack(content, review)
    progress = g.gtk_box_new(0, 8)
    spinner = g.gtk_spinner_new()
    status = g.label()
    g.gtk_label_set_selectable(status, True)
    g.pack(progress, spinner)
    g.gtk_box_pack_start(progress, status, True, True, 0)
    g.pack(content, progress)
    actions = g.gtk_box_new(0, 8)
    primary = g.gtk_button_new_with_mnemonic(b"_Open Symul" if installed else b"_Install Symul")
    dismiss = g.gtk_button_new_with_mnemonic(b"_Close")
    g.gtk_widget_set_can_default(primary, True)
    g.gtk_style_context_add_class(g.gtk_widget_get_style_context(primary), b"suggested-action")
    g.gtk_box_pack_end(actions, primary, False, True, 0)
    g.gtk_box_pack_end(actions, dismiss, False, True, 0)
    manage_button = g.gtk_button_new_with_mnemonic("_Uninstall Symul…".encode() if installed else "_Remove launcher…".encode())
    g.gtk_box_pack_start(actions, manage_button, False, True, 0)
    g.pack(content, actions)
    g.gtk_window_set_default(window, primary)
    reviewing = bool(manage and uninstall is not None)
    close_pending = False
    shown_status = None

    def selection():
        return bool(g.gtk_toggle_button_get_active(preview)), (g.gtk_entry_get_text(witness) or b"").decode("utf-8")

    def reflect():
        nonlocal shown_status
        prerelease, word = selection()
        working = model.state in ("working", "cancelling")
        g.gtk_widget_set_visible(choices, not installed and not reviewing)
        g.gtk_widget_set_visible(warning, not installed and prerelease and not reviewing)
        g.gtk_widget_set_visible(review, reviewing)
        g.gtk_widget_set_visible(remove_both, installed)
        g.gtk_widget_set_visible(manage_button, uninstall is not None and not working and not reviewing and
                                 model.can_uninstall(False))
        g.gtk_widget_set_sensitive(choices, not working and model.state != "done")
        g.gtk_widget_set_sensitive(warning, not working and model.state != "done")
        offer_start = not reviewing and model.operation != "uninstall"
        g.gtk_widget_set_sensitive(primary, offer_start and model.allowed(prerelease, word))
        g.gtk_widget_set_visible(primary, offer_start and model.state != "done")
        g.gtk_widget_set_visible(dismiss, not reviewing)
        text = (b"_Try again" if model.state in ("error", "cancelled") else
                b"_Open Symul" if installed else b"_Install Symul")
        g.gtk_button_set_label(primary, text)
        g.gtk_button_set_label(dismiss, b"_Cancel" if working else b"_Close")
        g.gtk_widget_set_sensitive(dismiss, model.state != "cancelling")
        g.gtk_widget_set_visible(spinner, working)
        (g.gtk_spinner_start if working else g.gtk_spinner_stop)(spinner)
        if shown_status != model.status:
            g.gtk_label_set_text(status, model.status.encode("utf-8", "replace"))
            shown_status = model.status

    def back_from_review(*args):
        nonlocal reviewing
        reviewing = False
        reflect()
        g.gtk_widget_grab_focus(manage_button)

    def open_review(*args):
        nonlocal reviewing
        if uninstall is not None and model.can_uninstall(False):
            reviewing = True
            reflect()
            g.gtk_widget_grab_focus(back)

    def remove(remove_browser):
        nonlocal reviewing
        if reviewing and uninstall is not None and model.begin_uninstall(uninstall, remove_browser):
            reviewing = False
            reflect()

    def close():
        nonlocal close_pending
        if reviewing:
            back_from_review()
        elif model.state in ("working", "cancelling"):
            close_pending = True
            model.cancel()
            reflect()
        else:
            g.gtk_widget_destroy(window)

    def active(_widget, _data):
        if reviewing or model.operation == "uninstall":
            return
        prerelease, word = selection()
        if model.begin(prerelease, word):
            g.gtk_entry_set_text(witness, b"")
        reflect()

    def channel_changed(_widget, _data):
        prerelease, _word = selection()
        if not prerelease:
            g.gtk_entry_set_text(witness, b"")
        reflect()

    def dismiss_clicked(_widget, _data):
        if model.state in ("working", "cancelling"):
            model.cancel()
            reflect()
        else:
            close()

    def tick(_data):
        nonlocal close_pending
        if model.poll():
            reflect()
            if model.state not in ("working", "cancelling"):
                should_close, close_pending = close_pending and model.state == "cancelled", False
                if should_close:
                    g.gtk_widget_destroy(window)
                elif model.state in ("error", "cancelled"):
                    prerelease, _word = selection()
                    g.gtk_widget_grab_focus(manage_button if model.operation == "uninstall" else
                                            witness if prerelease else primary)
                elif model.state == "done":
                    g.gtk_widget_grab_focus(dismiss)
        return True

    g.connect(window, b"delete-event", lambda *args: (close(), True)[1], EVENT)
    g.connect(window, b"key-press-event", lambda _w, e, _d: _key(g, e, close), EVENT)
    g.connect(window, b"destroy", lambda *args: g.gtk_main_quit())
    g.connect(preview, b"toggled", channel_changed)
    g.connect(witness, b"changed", lambda *args: reflect())
    g.connect(primary, b"clicked", active)
    g.connect(dismiss, b"clicked", dismiss_clicked)
    g.connect(manage_button, b"clicked", open_review)
    g.connect(remove_launcher, b"clicked", lambda *_: remove(False))
    g.connect(remove_both, b"clicked", lambda *_: remove(True))
    g.connect(back, b"clicked", back_from_review)
    g.gtk_button_set_use_underline(primary, True)
    g.gtk_button_set_use_underline(dismiss, True)
    g.gtk_widget_show_all(window)
    reflect()
    if reviewing:
        g.gtk_widget_grab_focus(back)
    elif installed and not manage:
        active(None, None)
    else:
        g.gtk_widget_grab_focus(primary if installed else stable)
    timer = TIMER(tick)
    source = g.g_timeout_add(80, timer, None)
    try:
        g.gtk_main()
    finally:
        g.g_source_remove(source)


def show_error(message):
    g = Gtk()
    window, content = g.window(b"Symul Launcher")
    g.pack(content, g.label(b"Symul Launcher could not start."))
    status = g.label(display_text(message).encode("utf-8", "replace"))
    g.gtk_label_set_selectable(status, True)
    g.pack(content, status)
    button = g.gtk_button_new_with_mnemonic(b"_Close")
    g.pack(content, button)
    g.connect(button, b"clicked", lambda *args: g.gtk_widget_destroy(window))
    g.connect(window, b"key-press-event",
              lambda _w, e, _d: _key(g, e, lambda: g.gtk_widget_destroy(window)), EVENT)
    g.connect(window, b"destroy", lambda *args: g.gtk_main_quit())
    g.gtk_widget_show_all(window)
    g.gtk_widget_grab_focus(button)
    g.gtk_main()
