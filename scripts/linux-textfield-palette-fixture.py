#!/usr/bin/env python3
"""Rootless, opt-in native CEF fixture. No product or system theme changes."""

from collections import Counter
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import hashlib
import os
from pathlib import Path
import re
import runpy
import stat
import subprocess
import sys
import tempfile
import threading
import time


ROOT = Path(__file__).resolve().parent
PINS = {
    "linux-omnibox-surface-fixture.py": "f9ded4e5731043ebdbdb443223f8fd0dee8ab4f4",
    "linux-offline-x11-ready.py": "8c015722c4a8f43ece84512565bf9eeb2183bb6a",
}
WIDTH, HEIGHT = 520, 420
TEST_BG = 0x161616
TEST_INK = 0xE8EAED
TITLE = {"probe": "Symul native palette probe", "peer": "Symul native palette peer"}
PAGE_BASE = {
    "probe": "#17ac79",
    "peer": "#21aacc",
}
SAMPLE = re.compile(
    r"PALETTE_SAMPLE (probe|peer) (\d+) (\d+) (\d+) (empty|draft)"
    r" (\d+) (\d+) (\d+) (\d+) (\d+) (\d+) (\d+)"
    + r" ([0-9a-f]{8})" * 12
)
MEDIA = re.compile(r"PALETTE_MEDIA (probe|peer) (light|dark) (on|off) (\d+)")
WINDOW = re.compile(r"PALETTE_WINDOW (probe|peer) ([1-9a-f][0-9a-f]{0,13})")
HTML_EDITOR = re.compile(r"PALETTE_HTML (address|search) (light|dark) (field|anchor|other|inactive)"
                         r" (empty|ascii|replacement|unicode|other)"
                         r" (\d+) (\d+) (normal|forced) (\d+) (\d+) (\d+) (\d+)")
HTML_CONTROL = re.compile(r"PALETTE_HTML_CONTROL (\d+) (\d+) (\d+) (\d+)")
IME = re.compile(
    r"PALETTE_IME (address|search) (dark) (field|anchor|other|inactive)"
    r" ([0-9]{1,3}) ([0-9]{1,3}) ([0-9]{1,3}) ([0-9]{1,3}) ([01]) ([0-9]{1,3})"
    + r" (none|empty|kana-a|kana-i|hex-a|hex-i|other)" * 3
)
PHASE = "preflight"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def helper(name):
    path = ROOT / name
    data = path.read_bytes()
    blob = hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest()
    require(blob == PINS[name], "the exact owned X11 helper does not match its pin")
    return path


def ratio(a, b):
    def lumi(rgb):
        normalized = tuple(((rgb >> shift) & 255) / 255 for shift in (16, 8, 0))
        linear = (n / 12.92 if n <= 0.04045 else ((n + 0.055) / 1.055) ** 2.4
                  for n in normalized)
        return sum(w * n for w, n in zip((.2126, .7152, .0722), linear, strict=True))

    lo, hi = sorted((lumi(a), lumi(b)))
    return (hi + .05) / (lo + .05)


def page(side):
    return f"""<!doctype html><meta charset=utf-8><link rel=icon href="data:,">
<style>html,body{{background:{PAGE_BASE[side]}}}
@media(prefers-color-scheme:dark){{html,body{{background:#EF337A}}}}
@media(forced-colors:active){{html,body{{forced-color-adjust:none;background:#FFC143}}}}
</style>
<script>
const d=matchMedia("(prefers-color-scheme: dark)"), f=matchMedia("(forced-colors: active)");
let changes=0;
const report=()=>{{
  document.title=["Palette","{side}",d.matches?"dark":"light",f.matches?"on":"off",changes].join(":");
}};
for(const m of [d,f]) m.addEventListener("change",()=>{{++changes;report();}});
report();
</script>""".encode()


class Source(BaseHTTPRequestHandler):
    def do_GET(self):
        side = self.path.removeprefix("/")
        server = self.server
        if (side not in PAGE_BASE or self.path != "/" + side
                or self.headers.get("Host") != f"127.0.0.1:{server.server_port}"):
            with server.receipt_lock:
                server.hits["unexpected"] += 1
            self.send_error(404)
            return
        contents = page(side)
        with server.receipt_lock:
            server.hits[side] += 1
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(contents)))
        self.end_headers()
        self.wfile.write(contents)

    def log_message(self, *_):
        pass


def color_count(image, rgb):
    return sum(pixel == rgb for row in image for pixel in row)


def current_log(log):
    require(log.stat().st_size < 400_000, "fixture child exceeded its synthetic receipt bound")
    lines = log.read_text(errors="replace").splitlines()
    require(not any(line.startswith("PALETTE_REJECT ") for line in lines),
            "strongly owned CEF fixture rejected a native receipt")
    return lines


def receipts(log, pattern):
    return [matched.groups() for line in current_log(log) if (matched := pattern.fullmatch(line))]


def ime_exit_evidence(log, status):
    # The ephemeral child log can contain paths and service diagnostics.
    # Report only fixed, exact-stage labels and bounded numeric evidence.
    with log.open("rb") as stream:
        raw = stream.read(400_001)
    if len(raw) > 400_000:
        return f"IME startup status={status}; child evidence exceeds bound"
    phase = "no-primary-entry"
    categories = set()
    windows = set()
    for line in raw.decode(errors="replace").splitlines():
        if line in ("PALETTE_IME_START primary", "PALETTE_IME_START initialize",
                    "PALETTE_IME_START message-loop", "PALETTE_IME_START loop-returned"):
            phase = line.split()[-1]
        if matched := WINDOW.fullmatch(line):
            windows.add(matched[1])
        if re.fullmatch(r"\[[^\]\r\n]{1,180}:FATAL:process_singleton_posix\.cc:\d+\]"
                        r" Socket path too long: .{1,256}\.", line):
            categories.add("singleton-socket-path-too-long")
        if re.fullmatch(r"\[[^\]\r\n]{1,180}:FATAL:[^\]\r\n]{1,180}\].{0,512}", line):
            categories.add("cef-fatal")
        if line.startswith("PALETTE_REJECT "):
            categories.add("native-receipt-rejected")
        if "error while loading shared libraries:" in line:
            categories.add("dynamic-loader")
        if re.fullmatch(r"thread '[^'\r\n]{1,80}'(?: \(\d+\))? panicked at .{1,300}", line):
            categories.add("rust-panic")
    return (f"IME startup status={status}; phase={phase}; owned-window-receipts={len(windows)};"
            f" native-categories={','.join(sorted(categories)) or 'none'}")


def ime_witness_outcome(current, before):
    # All strings originate in the exact Rust/JS synthetic categorical
    # receipt validated by IME. Never print the actual text or event payload.
    if current is None:
        return "no-owned-receipt"
    focus, starts, updates, ends, inputs, active, actions, preedit, result, value = current
    focus = focus if focus in {"field", "anchor", "other", "inactive"} else "unknown"
    preedit_class = {"hex-a": "expected-first", "hex-i": "expected-second",
                     "empty": "empty", "none": "not-observed"}.get(preedit, "unexpected")
    end_class = {"kana-a": "expected", "empty": "empty",
                 "none": "not-observed"}.get(result, "unexpected")
    value_class = {"kana-a": "expected", "empty": "empty", "hex-a": "first-preedit",
                   "hex-i": "second-preedit"}.get(value, "unexpected")
    changed = "uncompared" if before is None else ("no" if before == current else "yes")
    return (f"focus={focus} starts={starts} updates={updates} ends={ends}"
            f" composing-inputs={inputs} composing={active} unconsumed-actions={actions}"
            f" preedit-class={preedit_class} end-class={end_class} value-class={value_class}"
            f" changed-from-prior={changed}")


class Probe:
    def __init__(self, x, frame, child, log, server):
        self.x, self.frame, self.child, self.log, self.server = x, frame, child, log, server
        self.wait, self.xdo = x["wait"], x["xdo"]
        self.win = {}
        self.rects = {}
        self.sizes = {side: (WIDTH, HEIGHT) for side in PAGE_BASE}
        self.page_sample_y = 175
        self.record = []
        self.failures = []

    def native_alive(self):
        status = self.child.poll()
        if status is not None and os.environ.get("SYMUL_FIXTURE_IME") == "1":
            raise RuntimeError(ime_exit_evidence(self.log, status))
        require(status is None, "fixture exited before a measured receipt")
        current_log(self.log)

    def media(self):
        for side, scheme, forced, count in receipts(self.log, MEDIA):
            require((scheme, forced, count) == ("light", "off", "0"),
                    f"{side} host or webpage media changed / was not the expected stock light case")
        pair = receipts(self.log, MEDIA)
        require({r[0] for r in pair} == set(PAGE_BASE),
                "both independent native browsers must observe their synthetic pages")
        with self.server.receipt_lock:
            require(self.server.hits == Counter(probe=1, peer=1),
                    "unexpected traffic or repeated navigation from the color operation")
        for side, xid in self.win.items():
            require(self.x["owned"](xid, self.child.pid), "lost exact native window owner")
            width, height = self.sizes[side]
            require(self.frame.bounds(xid) == (width, height, 24), "native geometry changed")
            require(self.frame.pixel(xid, width, 20, self.page_sample_y) == int(PAGE_BASE[side][1:], 16),
                    f"{side} actual BrowserView sample changed from its authored light paint")

    def windows(self):
        def ready():
            self.native_alive()
            rows = receipts(self.log, WINDOW)
            return rows if sorted(side for side, _ in rows) == ["peer", "probe"] else None

        self.win = {side: int(xid, 16) for side, xid in self.wait(ready)}
        require(len(set(self.win.values())) == 2, "native XIDs are not distinct")
        for side, xid in self.win.items():
            require(self.x["owned"](xid, self.child.pid), "wrong native PID")
            self.wait(lambda: self.xdo("getwindowname", xid) == TITLE[side])
            self.xdo("windowsize", "--sync", xid, WIDTH, HEIGHT)
            self.xdo("windowmove", "--sync", xid, 30 if side == "probe" else 650, 80)
            corners = subprocess.run(
                ["xwininfo", "-id", str(xid)], check=True, text=True, capture_output=True,
                timeout=4,
            ).stdout
            x = re.search(r"Absolute upper-left X:\s*(-?\d+)", corners)
            y = re.search(r"Absolute upper-left Y:\s*(-?\d+)", corners)
            require(x and y, "missing exact native client coordinates")
            self.rects[side] = int(x[1]), int(y[1])
        (px, py), (cx, cy) = self.rects["probe"], self.rects["peer"]
        require(0 <= px < px + WIDTH + 8 < cx < cx + WIDTH <= 1280
                and all(0 <= y < y + HEIGHT <= 800 for y in (py, cy)),
                "the two exact owned clients are not visibly disjoint")
        self.wait(lambda: len({row[0] for row in receipts(self.log, MEDIA)}) == 2)
        self.wait(lambda: all(self.frame.pixel(self.win[s], WIDTH, 20, self.page_sample_y)
                              == int(PAGE_BASE[s][1:], 16) for s in PAGE_BASE))
        self.media()

    def activate(self, side):
        xid = self.win[side]
        require(self.x["owned"](xid, self.child.pid), "window activation owner")
        self.xdo("windowactivate", "--sync", xid)
        self.wait(lambda: self.x["focused"](xid, self.child.pid))

    def send(self, side, *args):
        self.x["deliver"](self.win[side], self.child.pid, *args)

    def click(self, side, x, y):
        self.activate(side)
        self.send(side, "mousemove", "--window", self.win[side], x, y)
        self.send(side, "click", "1")

    def sample(self, side, mode, value):
        previous = max((int(row[1]) for row in receipts(self.log, SAMPLE)), default=0)
        self.send(side, "key", "F9")

        def next_sample():
            self.native_alive()
            fresh = [row for row in receipts(self.log, SAMPLE)
                     if row[0] == side and int(row[1]) > previous]
            return fresh[-1] if fresh else None

        row = self.wait(next_sample)
        require(int(row[2]) == mode and row[4] == value, "wrong native edit value or palette state")
        a, b, cursor, x, y, w, h = map(int, row[5:12])
        require(0 <= a <= len("MMMM HHHH") and 0 <= b <= len("MMMM HHHH")
                and 0 <= cursor <= len("MMMM HHHH")
                and 8 <= x <= 16 and 8 <= y <= 16 and w <= WIDTH - x and h == 44,
                "native view bounds and cursor/selection receipt are not credible")
        argb = tuple(int(item, 16) for item in row[12:])
        require(len(argb) == 12, "incomplete provider tuple")
        return {
            "selection": tuple(sorted((a, b))),
            "caret": cursor,
            "bounds": (x, y, w, h),
            "colors": argb[:8],
            "reference_roles": argb[8:],
            "theme_ticks": int(row[3]),
        }

    def raster(self, side, bounds, focused=True):
        xid = self.win[side]
        require(self.x["owned"](xid, self.child.pid), "capture lost exact client process")
        if focused:
            require(self.x["focused"](xid, self.child.pid), "capture exact field lost active owner")
        width, height = self.sizes[side]
        require(self.frame.bounds(xid) == (width, height, 24), "wrong raster depth or extent")
        x, y, w, h = bounds
        require(0 <= x < x+w <= width and 0 <= y < y+h <= height, "raster outside the owned client")
        return self.frame.capture(xid, width, x, y, w, h)

    def score(self, label, foreground, background, minimum):
        value = ratio(foreground, background)
        self.record.append(f"{label}={value:.3f}")
        if value < minimum:
            self.failures.append(label)

    def must_paint(self, side, bounds, colors, counts, label, *, report_colors=False):
        last = None

        def have():
            nonlocal last
            image = self.raster(side, bounds)
            if report_colors:
                last = image
            if all(color_count(image, pv) >= n for pv, n in zip(colors, counts, strict=True)):
                return image
            return None

        try:
            return self.wait(have)
        except RuntimeError as error:
            detail = ""
            if last is not None:
                measured = Counter(pixel for row in last for pixel in row)
                expected = " ".join(f"{pv:06x}:{measured[pv]}/{n}"
                                    for pv, n in zip(colors, counts, strict=True))
                leading = " ".join(f"{pv:06x}:{n}" for pv, n in measured.most_common(4))
                detail = f"; last owned crop {bounds}, expected RGB observed/min {expected}, leading {leading}"
            raise RuntimeError(f"owned native raster lacked {label}{detail}") from error

    def aim_editor(self, side):
        # Known fixture grid before first emitted bounds; validate exact
        # installed editor rect and native field focus before trusting F9.
        self.click(side, 84, 34)

    def check_peer(self, baseline):
        self.aim_editor("peer")
        sample = self.sample("peer", 0, "empty")
        require(sample["colors"] == baseline["colors"] and sample["bounds"] == baseline["bounds"],
                "peer provider/field changed after probe-only styling")
        x, y, w, h = sample["bounds"]
        fill = sample["colors"][0] & 0xFFFFFF
        self.must_paint("peer", (x + w - 48, y + 8, 32, h - 16), (fill,), (512,),
                        "untouched stock peer fill")
        self.media()

    def caret_column(self, side, bx, ink):
        x, y, w, h = bx
        box = (x + 6, y + 7, min(w - 12, 235), h - 14)
        frames = []
        for _ in range(15):
            frames.append(self.raster(side, box))
            time.sleep(.12)
        rows, cols = len(frames[0]), len(frames[0][0])
        persistent = []
        for cx in range(cols):
            changed = [
                cy for cy in range(rows)
                if len({image[cy][cx] for image in frames}) > 1
                and any(image[cy][cx] == ink for image in frames)
            ]
            if len(changed) >= 11:
                persistent.append(cx)
        require(1 <= len(persistent) <= 3 and max(persistent) - min(persistent) <= 2,
                "no isolated blinking caret column atop static glyphs")
        return persistent[0]

    def html_witness(self, role, theme, state=None):
        width, height = self.sizes["probe"]

        def witness():
            self.native_alive()
            rows = receipts(self.log, HTML_EDITOR)
            if not rows:
                return None
            proof_role, proof_theme, focus, contents, start, end, colors, *geometry = rows[-1]
            require((proof_role, proof_theme, colors) == (role, theme, "normal"),
                    "wrong HTML editor variant, role or forced colors state")
            x, y, w, h = map(int, geometry)
            if w != width - 24:
                return None
            require((x, h) == (12, 60) and 64 <= y < 180 and y + h < height,
                    "HTML editor row was not within the exact owned probe client")
            observed = (focus, contents, int(start), int(end))
            return (x, y, w, h) if state is None or state == observed else None

        return self.wait(witness)

    def control_row(self):
        width, height = self.sizes["probe"]

        def witness():
            rows = receipts(self.log, HTML_CONTROL)
            if not rows:
                return None
            x, y, w, h = map(int, rows[-1])
            if w != width - 24:
                return None
            require((x, h) == (12, 60) and 64 <= y < 180 and y + h < height,
                    "control spacer was outside the exact owned probe client")
            return x, y, w, h

        return self.wait(witness)

    def resize_probe(self, width):
        xid = self.win["probe"]
        self.activate("probe")
        try:
            self.xdo("windowsize", "--sync", xid, width, HEIGHT)
            self.wait(lambda: self.x["owned"](xid, self.child.pid)
                      and self.frame.bounds(xid) == (width, HEIGHT, 24))
        except (RuntimeError, subprocess.SubprocessError) as failed:
            self.native_alive()
            require(self.x["owned"](xid, self.child.pid), "lost exact resize window owner")
            actual = self.frame.bounds(xid)
            hints = subprocess.run(
                ["xprop", "-id", str(xid), "WM_NORMAL_HINTS"], check=True, text=True,
                capture_output=True, timeout=4,
            ).stdout
            sizes = re.findall(r"(?im)^\s*program specified (minimum|maximum) size:\s*"
                               r"(\d{1,4}) by (\d{1,4})\s*$", hints)
            raise RuntimeError(f"owned client resize failed: requested={width}x{HEIGHT} "
                               f"actual={actual} wm_size_hints={sizes[:2]}") from failed
        self.sizes["probe"] = (width, HEIGHT)

    def idle_pss(self, measure, editor):
        if measure is None:
            return None
        # Same visible window and focused but untouched stock field in both runs.
        self.aim_editor("probe")
        self.media()
        value = measure.sample(editor)
        self.native_alive()
        self.media()
        require(self.x["focused"](self.win["probe"], self.child.pid), "measurement focus moved")
        return value

    def atspi_ime_witness(self, role, focused, value):
        self.native_alive()
        require(self.x["focused"](self.win["probe"], self.child.pid),
                "AX query did not have the exact foreground native owner")
        command = ["/usr/bin/python3", "-IB", str(ROOT / "linux-stock-html-ime-atspi.py"),
                   str(self.child.pid), role, str(int(focused)), value]
        try:
            result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                    text=True, timeout=12, check=False)
        except subprocess.TimeoutExpired:
            raise RuntimeError("exact AT-SPI witness transport timed out") from None
        if result.returncode != 0 or result.stdout.splitlines() != ["PALETTE_ATSPI_EDITABLE"]:
            stages = {"arguments", "private-bus", "exact-owner", "gi-import", "atspi-init",
                      "registry-desktop", "registry-apps", "owned-app", "owned-app-unique",
                      "document-role", "document-name", "editor-role", "editor-name",
                      "editor-unique", "editable-states", "focus", "text-interface",
                      "value-length", "value", "owner-end", "tree-bound"}
            failure = result.stdout.splitlines()
            phase = (failure[0].removeprefix("PALETTE_ATSPI_WITHHELD ")
                     if len(failure) in (1, 2) and failure[0].startswith("PALETTE_ATSPI_WITHHELD ")
                     else "unclassified")
            if phase not in stages:
                phase = "unclassified"
            roles = ("application", "frame", "window", "internal_frame", "panel", "filler",
                     "embedded", "document_frame", "document_web", "entry", "text", "other")
            if len(failure) == 2 and phase != "unclassified":
                pattern = "PALETTE_ATSPI_OWNED_ROLES" + "".join(fr" {name}=([0-9]{{1,3}})" for name in roles)
                count = re.fullmatch(pattern, failure[1])
                if count and 1 <= sum(map(int, count.groups())) <= 400:
                    print(failure[1], flush=True)
            raise RuntimeError(f"exact AT-SPI witness withheld at {phase} (status {result.returncode})")
        self.native_alive()
        require(self.x["focused"](self.win["probe"], self.child.pid),
                "AX query lost its exact foreground native owner")

    def ime(self, role, x, y, scope, commit_key):
        def step(name):
            global PHASE
            PHASE = f"{role} native IME {name} ({scope})"
            print(f"PALETTE_IME_STEP {role} {scope} {name}", flush=True)

        def accessibility(focused, value):
            if scope == "dual":
                self.atspi_ime_witness(role, focused, value)

        step("owned-gtk-module")
        # Require the fixture actually mapped the installed GTK input module.
        # Configuration variables alone do not prove the native route exists.
        with Path(f"/proc/{self.child.pid}/maps").open("rb") as stream:
            mappings = stream.read(2_000_001)
        require(len(mappings) <= 2_000_000 and re.search(
            rb"(?m) /usr/lib/(?:[a-z0-9_+-]+/)?gtk-3\.0/[0-9.]+/immodules/im-ibus\.so$", mappings),
                "owned CEF process did not map the installed Gtk IBus input module")

        def observe(predicate, action="initial", before=None):
            last = None

            def witness():
                nonlocal last
                self.native_alive()
                require(self.x["focused"](self.win["probe"], self.child.pid),
                        "native composition lost the exact foreground window")
                rows = receipts(self.log, IME)
                if not rows:
                    return None
                source, theme, focus, *fields = rows[-1]
                require((source, theme) == (role, "dark"), "wrong isolated IME fixture identity")
                starts, updates, ends, inputs, active, keys = map(int, fields[:6])
                preedit, result, value = fields[6:]
                last = (focus, starts, updates, ends, inputs, active, keys, preedit, result, value)
                require(keys == 0, "a non-composing Enter or Escape reached the focused editor")
                return last if predicate(last) else None
            try:
                return self.wait(witness)
            except RuntimeError:
                print(f"PALETTE_IME_WITHHELD role={role} scope={scope} action={action}"
                      f" native-commit-key={commit_key} {ime_witness_outcome(last, before)}",
                      flush=True)
                raise

        self.send("probe", "key", "ctrl+a", "BackSpace")
        observe(lambda row: row == ("field", 0, 0, 0, 0, 0, 0, "none", "none", "empty"))
        bridge = "mapped" if re.search(rb"(?m) /usr/lib/(?:[a-z0-9_+-]+/)?libatk-bridge-2\.0\.so"
                                       rb"[.0-9]*$", mappings) else "not-observed"
        print(f"PALETTE_IME_PREAX {role} owned windows, GTK IBus module and focused empty editor;"
              f" GTK accessibility bridge={bridge}", flush=True)
        step("focused-empty")
        accessibility(True, "empty")
        step("tab-away")
        self.send("probe", "key", "Tab")
        self.html_witness(role, "dark", ("anchor", "empty", 0, 0))
        accessibility(False, "empty")
        step("shift-tab-return")
        self.send("probe", "key", "shift+Tab")
        self.html_witness(role, "dark", ("field", "empty", 0, 0))
        accessibility(True, "empty")

        # Actual XTEST key presses, interpreted by the native IBus/GTK route.
        # Waiting for trusted preedit *before* commit distinguishes this from
        # pasted Unicode, DOM-dispatched CompositionEvents, and plain typing.
        step("first-preedit")
        self.send("probe", "key", "ctrl+shift+u", "3", "0", "4", "2")
        pre = observe(lambda row: row[0] == "field" and row[1] == 1 and row[2] >= 2
                      and row[3] == 0 and row[4] > 0 and row[5:9] == (1, 0, "hex-a", "none"),
                      action="first-preedit")
        self.must_paint("probe", (x+22, y+15, 190, 25), (0x161616, 0xE3E3E3), (2900, 10),
                        "native IME preedit ink and dark field")
        step("commit")
        self.send("probe", "key", commit_key)
        commit = observe(lambda row: row[0] == "field" and row[1] == 1 and row[3] == 1
                         and row[4] >= pre[4] and row[5:7] == (0, 0)
                         and row[8:] == ("kana-a", "kana-a"),
                         action="commit", before=pre)
        print(f"PALETTE_IME_COMMIT_VERIFIED role={role} scope={scope} key={commit_key}"
              " (native composition end and value match; cancel still pending)", flush=True)
        accessibility(True, "kana-a")
        step("clear-committed-value")
        self.send("probe", "key", "ctrl+a", "BackSpace")
        cleared = observe(lambda row: row[0] == "field" and row[1] == 1 and row[3] == 1
                          and row[5:7] == (0, 0) and row[9] == "empty",
                          action="clear-committed-value", before=commit)
        step("second-preedit")
        self.send("probe", "key", "ctrl+shift+u", "3", "0", "4", "4")
        second = observe(lambda row: row[0] == "field" and row[1] == 2 and row[3] == 1
                         and row[4] > pre[4] and row[5:8] == (1, 0, "hex-i"),
                         action="second-preedit", before=cleared)
        step("cancel")
        self.send("probe", "key", "Escape")
        observe(lambda row: row[0] == "field" and row[1] == 2 and row[3] == 2
                and row[5:7] == (0, 0) and row[8:] == ("empty", "empty"),
                action="cancel", before=second)
        accessibility(True, "empty")
        self.media()
        if scope == "dual":
            print(f"PALETTE_IME_NATIVE_AND_ATSPI {role} ibus-gtk-x11 hex-preedit commit cancel keyboard-focus",
                  flush=True)
        else:
            print(f"PALETTE_IME_NATIVE_ONLY {role} ibus-gtk-x11 hex-preedit commit cancel"
                  f" key={commit_key}; AT-SPI not tested; not a shipping gate", flush=True)

    def drive_html(self, mode, role, theme, measure, ime_scope=None, ime_commit_key=None):
        self.page_sample_y = 240
        self.windows()
        self.aim_editor("peer")
        peer = self.sample("peer", 0, "empty")
        self.aim_editor("probe")
        native = self.sample("probe", 0, "empty")
        require(native["colors"] == peer["colors"], "stock native controls differ before the trial")
        if mode == "stock-html-control":
            x, y, w, h = self.control_row()
            self.must_paint("probe", (x+15, y+6, 230, h-12), (0x35363A,), (9000,),
                            "inert matched-area control row", report_colors=True)
            self.resize_probe(440)
            sx, sy, sw, sh = self.control_row()
            require((sx, sy, sw, sh) == (x, y, w-80, h), "control did not resize consistently")
            require(not receipts(self.log, HTML_EDITOR), "unexpected editor in native control run")
            self.check_peer(peer)
            self.media()
            pss = self.idle_pss(measure, False)
            self.drain(mode)
            if measure is not None:
                measure.finish(mode, role, pss)
            print(f"PALETTE_HTML_MATCHED_CONTROL {role} {theme} {y} {h} {w} {sw}", flush=True)
            return

        if theme == "dark":
            fill, ink, placeholder, accent, selected, surround = (
                0x161616, 0xE3E3E3, 0xC7C7C7, 0xA8C7FA, 0x000000, 0x35363A)
        else:
            fill, ink, placeholder, accent, selected, surround = (
                0xFFFFFF, 0x202124, 0x555555, 0x174EA6, 0xF1F4FF, 0xF5F4F4)
        for label, a, b, threshold in (
            ("ink", ink, fill, 4.5), ("placeholder", placeholder, fill, 4.5),
            ("selected ink", selected, accent, 4.5), ("selected background", accent, fill, 3.0),
            ("focus outside", accent, surround, 3.0),
        ):
            require(ratio(a, b) >= threshold, f"HTML fixture {label} contrast threshold")
        x, y, w, h = self.html_witness(role, theme)
        self.click("probe", x+48, y+26)
        self.html_witness(role, theme, ("field", "empty", 0, 0))
        self.send("probe", "key", "Tab")
        self.html_witness(role, theme, ("anchor", "empty", 0, 0))
        self.send("probe", "key", "shift+Tab")
        self.html_witness(role, theme, ("field", "empty", 0, 0))
        inner = (x+20, y+14, 226, 28)
        focus = (x+32, y+3, 180, 6)
        self.must_paint("probe", inner, (fill, placeholder), (3400, 8), "HTML fill and placeholder")
        self.must_paint("probe", focus, (accent, surround), (40, 120), "keyboard focus ring and surrounding paint")

        self.send("probe", "type", "--clearmodifiers", "MMMM HHHH")
        self.html_witness(role, theme, ("field", "ascii", 9, 9))
        self.must_paint("probe", inner, (fill, ink), (3800, 24), "unselected HTML glyphs and fill")
        caret_rect = (x+12, y+9, 270, 40)
        end_column = self.caret_column("probe", caret_rect, ink)
        self.send("probe", "key", "Home")
        self.html_witness(role, theme, ("field", "ascii", 0, 0))
        start_column = self.caret_column("probe", caret_rect, ink)
        require(end_column > start_column + 50, "HTML caret did not track physical Home")
        self.send("probe", "key", "ctrl+a")
        self.html_witness(role, theme, ("field", "ascii", 0, 9))
        self.must_paint("probe", inner, (accent, selected), (180, 24), "HTML selected glyphs and background")
        self.send("probe", "key", "End", "shift+Left", "shift+Left", "shift+Left", "shift+Left")
        self.html_witness(role, theme, ("field", "ascii", 5, 9))
        self.must_paint("probe", inner, (accent, selected, ink), (170, 12, 12), "scoped partial HTML selection")

        self.resize_probe(440)
        sx, sy, sw, sh = self.html_witness(role, theme, ("field", "ascii", 5, 9))
        require((sx, sy, sw, sh) == (x, y, w-80, h), "HTML editor changed logical state or row on resize")
        self.send("probe", "key", "ctrl+a")
        self.html_witness(role, theme, ("field", "ascii", 0, 9))
        self.send("probe", "type", "--clearmodifiers", "X")
        self.html_witness(role, theme, ("field", "replacement", 1, 1))
        self.check_peer(peer)
        self.aim_editor("probe")
        current = self.sample("probe", 0, "empty")
        require(current["colors"] == native["colors"], "sibling stock native editor changed")
        if ime_scope:
            self.click("probe", sx+48, sy+26)
            self.html_witness(role, theme, ("field", "replacement", 1, 1))
            self.ime(role, sx, sy, ime_scope, ime_commit_key)
            self.check_peer(peer)
        self.media()
        pss = self.idle_pss(measure, True)
        self.drain(mode)
        if measure is not None:
            measure.finish(mode, role, pss)
        print(f"PALETTE_HTML_PROBE_VERIFIED {role} {theme} {y} {h} {w} {sw}", flush=True)

    def verify_stock_reference_roles(self, stock, peer):
        refs = stock["reference_roles"]
        require(refs == peer["reference_roles"]
                and all(v >> 24 == 255 and v != 0xffff00ff for v in refs),
                "reference roles were not opaque resolved entries on both stock windows")
        neutral0, neutral80, neutral90, primary80 = (v & 0xFFFFFF for v in refs)
        scores = {
            "text-on-fill": (ratio(neutral90, TEST_BG), 4.5),
            "placeholder-on-fill": (ratio(neutral80, TEST_BG), 4.5),
            "selected-ink-on-selection": (ratio(neutral0, primary80), 4.5),
            "selection-and-focus-on-fill": (ratio(primary80, TEST_BG), 3.0),
            "focus-on-planned-surround": (ratio(primary80, 0x35363A), 3.0),
        }
        print("NATIVE_STOCK_READBACK neutral0 neutral80 neutral90 primary80="
              + " ".join(f"{v:06x}" for v in (neutral0, neutral80, neutral90, primary80))
              + " planned-surround=35363a "
              + " ".join(f"{name}={value:.3f}" for name, (value, _) in scores.items()),
              flush=True)
        self.check_peer(peer)
        self.aim_editor("probe")
        again = self.sample("probe", 0, "empty")
        require(again["colors"] == stock["colors"] and again["reference_roles"] == refs
                and again["bounds"] == stock["bounds"]
                and again["theme_ticks"] == stock["theme_ticks"],
                "a stock field or native theme changed during readback")
        self.media()
        self.drain("stock-reference-readback")
        require(all(value >= minimum for value, minimum in scores.values()),
                "stock role readback rejects the proposed adapter palette; nothing was painted dark")

    def drive(self, readback_only=False):
        self.windows()
        self.aim_editor("peer")
        peer = self.sample("peer", 0, "empty")
        self.aim_editor("probe")
        stock = self.sample("probe", 0, "empty")
        require(stock["colors"] == peer["colors"], "initial provider tuples were not equal")
        require(stock["reference_roles"] == peer["reference_roles"],
                "reference role readback differs between the two initial windows")
        fill = stock["colors"][0] & 0xFFFFFF
        require(min(fill >> 16, (fill >> 8) & 255, fill & 255) >= 224,
                "initial stock editor was not native light")
        x, y, w, h = stock["bounds"]
        inner = (x + 6, y + 7, min(w - 12, 240), h - 14)
        self.must_paint("probe", inner, (fill,), (3500,), "stock light fill")
        if readback_only:
            self.verify_stock_reference_roles(stock, peer)
            return

        anchor = "PALETTE_ANCHOR probe"
        before_anchor = current_log(self.log).count(anchor)
        self.click("probe", 84, 76)
        self.wait(lambda: current_log(self.log).count(anchor) > before_anchor)
        self.send("probe", "key", "shift+Tab")
        require(self.sample("probe", 0, "empty")["caret"] == 0,
                "native Shift+Tab did not return to the empty editor")
        self.send("probe", "key", "F8")
        self.wait(lambda: "PALETTE_SWITCH 1" in current_log(self.log))
        dark = self.sample("probe", 1, "empty")
        require(dark["bounds"] == stock["bounds"] and dark["colors"][1:] == stock["colors"][1:],
                "field scope changed geometry or native provider entries")
        require(dark["colors"][0] == (0xFF000000 | TEST_BG), "local background override absent")
        require(all(value >> 24 == 255 for value in dark["colors"]),
                "translucent provider requires an independent composition receipt")
        _, _, hint, selected_ink, selected_fill, _, focus, _ = (v & 0xFFFFFF for v in dark["colors"])
        self.score("empty-placeholder", hint, TEST_BG, 4.5)
        self.score("normal-ink", TEST_INK, TEST_BG, 4.5)
        self.score("stock-selected-ink", selected_ink, selected_fill, 4.5)
        self.score("stock-selected-state", selected_fill, TEST_BG, 3.0)
        self.score("stock-focus-interior", focus, TEST_BG, 3.0)
        self.score("stock-focus-exterior", focus, 0x35363A, 3.0)
        print("NATIVE_PROVIDER_RGBA fill placeholder selected-fg selected-bg focus="
              + f"{TEST_BG:06x} {hint:06x} {selected_ink:06x} {selected_fill:06x} {focus:06x}",
              flush=True)
        print("NATIVE_PROVIDER_CONTRAST " + " ".join(self.record), flush=True)
        self.must_paint("probe", inner, (TEST_BG, hint), (3200, 4),
                        "dark fill and stock placeholder")
        outer = (x, y, w, h)
        self.must_paint("probe", outer, (focus,), (40,), "stock keyboard focus ink")

        self.click("probe", 20, 175)
        self.wait(lambda: "PALETTE_BLUR probe" in current_log(self.log))
        self.must_paint("probe", inner, (TEST_BG, hint), (3200, 4),
                        "blurred dark placeholder")
        self.check_peer(peer)
        self.aim_editor("probe")
        self.send("probe", "type", "--clearmodifiers", "MMMM HHHH")
        require(self.sample("probe", 1, "draft")["caret"] == 9, "native End caret mismatch")
        self.must_paint("probe", inner, (TEST_BG, TEST_INK), (3000, 25),
                        "dark fill and typed glyphs")
        end = self.caret_column("probe", dark["bounds"], TEST_INK)
        self.send("probe", "key", "Home")
        require(self.sample("probe", 1, "draft")["caret"] == 0, "native Home caret mismatch")
        start = self.caret_column("probe", dark["bounds"], TEST_INK)
        require(end > start + 50, "caret pixels did not follow native cursor movement")

        self.send("probe", "key", "ctrl+a")
        require(self.sample("probe", 1, "draft")["selection"] == (0, 9),
                "actual native Ctrl+A did not select all")
        self.must_paint("probe", inner, (TEST_BG, selected_fill, selected_ink), (1500, 180, 20),
                        "actual selected fill and selected glyphs")
        self.send("probe", "key", "End", "shift+Left", "shift+Left", "shift+Left", "shift+Left")
        require(self.sample("probe", 1, "draft")["selection"] == (5, 9),
                "actual native partial selection range")
        self.must_paint("probe", inner,
                        (TEST_BG, TEST_INK, selected_fill, selected_ink), (1700, 10, 60, 8),
                        "mixed selected and unselected native glyphs")
        self.send("probe", "key", "ctrl+a", "BackSpace")
        self.sample("probe", 1, "empty")
        self.check_peer(peer)

        self.aim_editor("probe")
        self.send("probe", "key", "F8")
        self.wait(lambda: "PALETTE_SWITCH 2" in current_log(self.log))
        restored = self.sample("probe", 2, "empty")
        require(restored["colors"] == stock["colors"],
                "per-view return to stock colors did not restore original palette")
        self.must_paint("probe", inner, (fill, hint), (3200, 4), "return to stock native palette")
        self.send("probe", "key", "F8")
        self.wait(lambda: "PALETTE_SWITCH 3" in current_log(self.log))
        dark_again = self.sample("probe", 3, "empty")
        require(dark_again["colors"] == dark["colors"], "second local dark activation changed scope")
        self.must_paint("probe", inner, (TEST_BG, hint), (3200, 4), "second dark placeholder")
        self.check_peer(peer)
        self.media()

        self.drain("palette")
        print("NATIVE_PALETTE_CONTRAST " + " ".join(self.record))
        if self.failures:
            raise RuntimeError("native contrast gates failed: " + ",".join(self.failures))

    def drain(self, mode):
        stock_modes = ("stock-reference-readback", "stock-html-control", "stock-html-editor")
        require(mode in ("palette", *stock_modes), "unknown drain contract")
        for side in ("probe", "peer"):
            self.activate(side)
            self.send(side, "key", "alt+F4")
            self.wait(lambda: f"PALETTE_CLOSED {side}" in current_log(self.log))
        status = self.child.wait(timeout=8)
        lines = current_log(self.log)
        drained = [line for line in lines if line.startswith("PALETTE_DRAINED")]
        exact = drained == [f"PALETTE_DRAINED {mode}"]
        require(status == 0 and exact,
                f"standalone test normal window/browser drain failed: exit={status}, exact_receipt={exact}")
        if mode in stock_modes:
            require(not any(line.startswith("PALETTE_SWITCH ") for line in lines),
                    "stock-only run emitted a palette switch")
        require(lines.count("PALETTE_HTML_CLOSED") == int(mode == "stock-html-editor"),
                "missing or unexpected isolated editor close receipt")
        with self.server.receipt_lock:
            require(self.server.hits == Counter(probe=1, peer=1),
                    "normal drain should not cause additional traffic")


def main(argv):
    global PHASE
    readback_only = len(argv) == 4 and argv[3] == "--stock-reference-readback"
    html_mode = (len(argv) == 5 and argv[3] in ("--stock-html-editor", "--stock-html-control")
                 and argv[4] in ("light", "dark"))
    if (html_mode and argv[2] in ("address", "search") and argv[4] == "dark"
            and os.environ.get("SYMUL_FIXTURE_PSS") == "1"):
        print(f"PALETTE_PSS_FIXTURE_ENTRY {argv[2]} {argv[3][2:]} dark", flush=True)
    require((len(argv) == 3 or readback_only or html_mode) and argv[2] in ("address", "search"),
            "expected fixture binary, libcef.so, role and optional isolated proof mode")
    require(os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted",
            "only the authorized hosted disposable Linux fixture")
    require(not any(os.environ.get(var) for var in ("GTK_THEME", "GTK2_RC_FILES", "GTK3_RC_FILES")),
            "refusing a synthetic host theme override")
    binary, library = (Path(arg).resolve(strict=True) for arg in argv[:2])
    role = argv[2]
    require(binary.is_file() and os.access(binary, os.X_OK)
            and binary.name.startswith("linux_textfield_palette_fixture-")
            and library.name == "libcef.so" and (library.parent / "resources.pak").is_file(),
            "not the dedicated compiled fixture and pinned CEF runtime")
    pss = os.environ.get("SYMUL_FIXTURE_PSS")
    ime = os.environ.get("SYMUL_FIXTURE_IME")
    ime_scope = os.environ.get("SYMUL_FIXTURE_IME_SCOPE")
    ime_commit_key = os.environ.get("SYMUL_FIXTURE_IME_COMMIT_KEY")
    require((ime is None and ime_scope is None and ime_commit_key is None)
            or (ime == "1" and html_mode and not pss
                and argv[3:] == ["--stock-html-editor", "dark"]
                and (ime_scope, ime_commit_key) in {
                    ("dual", "Return"), ("composition-only", "Return"), ("composition-only", "space")}),
            "native IME requires its explicit private editor scope and commit key")
    require(pss is None or (pss == "1" and html_mode and argv[4] == "dark"),
            "PSS is allowed only for the fixture's paired dark comparison")
    pss_census = (runpy.run_path(str(ROOT / "linux-stock-html-pss-census.py"))["Census"]
                  if pss else None)
    x = runpy.run_path(str(helper("linux-omnibox-surface-fixture.py")))
    wm_helper = helper("linux-offline-x11-ready.py")
    x["assert_private_display"]()
    if x["xdo"]("getdisplaygeometry") != "1280 800":
        raise RuntimeError("only the fixture's bounded Xvfb geometry is supported")
    require(stat.S_IMODE(Path(os.environ["XAUTHORITY"]).resolve().stat().st_mode) & 0o077 == 0,
            "Xvfb authorization file is not private")

    temp = Path(os.environ.get("RUNNER_TEMP", "/tmp"))
    if ime:
        expected = {"DBUS_SESSION_BUS_ADDRESS": temp / "ime-run" / "session.sock",
                    "IBUS_ADDRESS": temp / "ime-run" / "ibus.sock"}
        require(os.environ.get("GTK_IM_MODULE") == "ibus" and os.environ.get("XMODIFIERS") == "@im=ibus",
                "expected explicit private GTK IBus input method")
        for key, socket in expected.items():
            require(socket.is_socket() and socket.parent.stat().st_uid == os.getuid()
                    and stat.S_IMODE(socket.parent.stat().st_mode) == 0o700
                    and os.environ.get(key) == f"unix:path={socket}", "unowned IME service boundary")
    with tempfile.TemporaryDirectory(prefix="symul-native-palette-", dir=temp) as tmp:
        root = Path(tmp)
        wm_receipt = root / "wm.ready"
        env = {key: value for key, value in os.environ.items() if key in (
            "DISPLAY", "XAUTHORITY", "PATH", "GITHUB_ACTIONS", "RUNNER_ENVIRONMENT",
        )}
        for child_dir in ("home", "config", "data", "cache", "runtime", "tmp"):
            (root / child_dir).mkdir(mode=0o700)
        env.update(
            LC_ALL="C.UTF-8",
            HOME=str(root / "home"),
            TMPDIR=str(root / "tmp"),
            XDG_CONFIG_HOME=str(root / "config"),
            XDG_DATA_HOME=str(root / "data"),
            XDG_CACHE_HOME=str(root / "cache"),
            XDG_RUNTIME_DIR=str(root / "runtime"),
        )
        PHASE = "private Xvfb and Openbox"
        with (root / "wm.log").open("wb") as wm_log:
            wm = subprocess.Popen(
                [sys.executable, "-IB", str(wm_helper), "start", str(wm_receipt), "/usr/bin/openbox"],
                env=env, stdin=subprocess.DEVNULL, stdout=wm_log, stderr=subprocess.STDOUT,
                start_new_session=True,
            )
            try:
                x["wait"](lambda: wm.poll() is None and wm_receipt.is_file()
                          and wm_receipt.stat().st_size > 0)
                wm_owner = wm_receipt.read_text(encoding="ascii").strip()
                require(re.fullmatch(r"[1-9]\d{0,9}", wm_owner), "invalid Openbox witness")
                subprocess.run([sys.executable, "-IB", str(wm_helper), "verify", wm_owner],
                               env=env, check=True, timeout=4, stdout=subprocess.DEVNULL)
                PHASE = f"{role} two owned native fields"
                with ThreadingHTTPServer(("127.0.0.1", 0), Source) as server:
                    server.hits = Counter()
                    server.receipt_lock = threading.Lock()
                    worker = threading.Thread(target=server.serve_forever, daemon=True)
                    worker.start()
                    log = root / "fixture.log"
                    env.update(
                        LD_PRELOAD=str(library),
                        SYMUL_CEF_RESOURCES=str(library.parent),
                        SYMUL_TEST_PALETTE_PORT=str(server.server_port),
                        SYMUL_TEST_PALETTE_ROLE=role,
                    )
                    if readback_only:
                        env["SYMUL_TEST_PALETTE_MODE"] = "stock-reference-readback"
                    if html_mode:
                        env["SYMUL_TEST_PALETTE_MODE"] = argv[3][2:]
                        env["SYMUL_TEST_HTML_THEME"] = argv[4]
                    if pss_census is not None:
                        env["SYMUL_TEST_PSS_ROLE_WITNESS"] = "1"
                    if ime:
                        for key in ("DBUS_SESSION_BUS_ADDRESS", "IBUS_ADDRESS", "GTK_IM_MODULE", "XMODIFIERS",
                                    "AT_SPI_BUS_ADDRESS"):
                            env[key] = os.environ[key]
                        # Exact pinned Chromium's Linux ATK gate is separate
                        # from CEF's per-WebContents native AX mode.
                        env["ACCESSIBILITY_ENABLED"] = "1"
                        env["SYMUL_TEST_HTML_IME"] = "1"
                        socket = Path(env["TMPDIR"]) / "org.chromium.Chromium.XXXXXX" / "SingletonSocket"
                        socket_bytes = len(os.fsencode(socket))
                        print(f"PALETTE_IME_START singleton-path-bytes={socket_bytes} linux-limit=107", flush=True)
                    with log.open("wb") as output:
                        measure = pss_census(binary) if pss_census else None
                        child = subprocess.Popen([str(binary)], env=env, stdin=subprocess.DEVNULL,
                                                 stdout=output, stderr=subprocess.STDOUT,
                                                 start_new_session=True)
                        try:
                            if measure is not None:
                                measure.begin(child.pid)
                            frame = x["NativeFrame"]()
                            try:
                                probe = Probe(x, frame, child, log, server)
                                if html_mode:
                                    probe.drive_html(argv[3][2:], role, argv[4], measure, ime_scope=ime_scope,
                                                      ime_commit_key=ime_commit_key)
                                else:
                                    probe.drive(readback_only)
                            finally:
                                frame.close()
                        finally:
                            x["close_child"](child)
                            server.shutdown()
                            worker.join(timeout=2)
            finally:
                x["close_child"](wm)
    if html_mode:
        print(f"Verified synthetic {role} {argv[4]} {argv[3][2:]}; no production UI or memory result.")
    elif readback_only:
        print(f"Verified {role}: immutable stock role readback only; no dark editor was painted.")
    else:
        print(f"Verified {role}: native editing contrast and unchanged peer/page receipts.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, KeyError, OSError, RuntimeError, ValueError,
            subprocess.SubprocessError) as error:
        sys.exit(f"Native Textfield palette withheld ({PHASE}): {error}")
