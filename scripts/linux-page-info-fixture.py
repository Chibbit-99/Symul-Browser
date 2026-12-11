#!/usr/bin/env python3
"""Native read-only Page & app info; only disposable loopback data."""

from contextlib import ExitStack
import ctypes as c
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import re
import runpy
import subprocess
import sys
import tempfile
import threading

HERE = Path(__file__).resolve().parent
H = runpy.run_path(str(HERE / "linux-omnibox-surface-fixture.py"))
P = runpy.run_path(str(HERE / "linux-picker-endpoints-fixture.py"))
GREEN, BLUE = 0x17AC79, 0x0B57D0
MID_MIN, WIDE_MIN = 560, 734
MID_SLOT_X, SLOT_WIDTH = 415, 112
PHASE = "authenticate private display"
DETAIL = "waiting for isolated native witness"


def known_info_caption(items):
    """Finite synthetic caption classes, never include observed OCR strings."""
    return {
        ("page", "info"): "exact-page-info",
        ("page", "app", "info"): "prior-three-word-caption",
        ("page", "appinfo"): "joined-tail",
        ("pageapp", "info"): "joined-front",
        ("page", "app"): "missing-final-word",
        ("app", "info"): "missing-first-word",
        ("page", "8", "app", "info"): "ampersand-as-eight",
        ("page", "and", "app", "info"): "spelled-connector",
        (): "none",
    }.get(tuple(items), f"unclassified-{min(len(items), 9)}-tokens")


def calibrated_text_tokens(crop):
    # Same bounded grayscale, fourfold scale, white border and OCR mode used
    # by the existing native About version regression. Diagnostic only.
    gray = [[(77*(p >> 16) + 150*((p >> 8) & 255) + 29*(p & 255)) >> 8 for p in row]
            for row in crop]
    values = sorted(value for row in gray for value in row)
    low, high = values[len(values) // 200], values[len(values) * 3 // 4]
    if high - low < 32:
        return None
    scale, pad = 4, 16
    width = len(gray[0]) * scale + 2 * pad
    rows = [b"\xff" * width] * pad
    for row in gray:
        mono = bytes(max(0, min(255, (p-low)*255//(high-low))) for p in row)
        expanded = b"\xff" * pad + b"".join(bytes([p]) * scale for p in mono) + b"\xff" * pad
        rows.extend([expanded] * scale)
    rows.extend([b"\xff" * width] * pad)
    header = f"P5\n{width} {len(rows)}\n255\n".encode("ascii")
    done = subprocess.run(["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "7",
                           "--dpi", "300"], input=header+b"".join(rows),
                          capture_output=True, check=True, timeout=4,
                          env={**os.environ, "OMP_THREAD_LIMIT": "1"})
    return re.findall(r"[a-z0-9]+", done.stdout.decode("utf-8").lower())


def calibrated_caption(crop):
    tokens = calibrated_text_tokens(crop)
    return "unreadable-contrast" if tokens is None else known_info_caption(tokens)


def authority_caption_shape(tokens, expected_port, sibling_port):
    """Classify only synthetic witnesses; never show actual caption content."""
    if tokens is None:
        return "unreadable-contrast"
    prefix = ["http", "address", "127", "0", "0", "1"]
    if tokens == prefix + [str(expected_port)]:
        return "exact-expected-fixture-port"
    if tokens == prefix + [str(sibling_port)]:
        return "exact-other-window-fixture-port"
    if len(tokens) == 7 and tokens[:6] == prefix:
        if re.fullmatch(r"[0-9]{1,5}", tokens[6]):
            return "different-numeric-port"
        return "malformed-port-token"
    if tokens[:2] == prefix[:2]:
        return f"http-caption-different-shape/{min(len(tokens), 10)} tokens"
    return f"no-http-caption/{min(len(tokens), 10)} tokens" if tokens else "no-recognized-tokens"


def slot_ink(crop):
    # 112x30 exact stock button, before pointer/keyboard focus is moved there.
    # Original sampled crop is [5,107) x [4,26) within this native slot.
    assert len(crop) == 30 and all(len(row) == 112 for row in crop)
    ink = [(x, y) for y, row in enumerate(crop) for x, p in enumerate(row)
           if max((p >> 16) & 255, (p >> 8) & 255, p & 255) < 156]
    if not ink:
        return "no-dark-ink"
    xs, ys = zip(*ink)
    guards = {
        key for x, y in ink for key, hit in
        (("left", x < 5), ("right", x >= 107), ("top", y < 4), ("bottom", y >= 26))
        if hit
    }
    return f"ink x={min(xs)}..{max(xs)} y={min(ys)}..{max(ys)} guards={','.join(sorted(guards)) or 'none'}"


def wide_start_edge(frame, win, width):
    # The current 252px rail has 8px insets. Sample both outer gutters,
    # never the selected-tab card at x8..243. The native Menu canvas and
    # Start canvas can both be white, so require independent rail and
    # document witnesses for the same painted edge.
    rail_width = 252
    rule, rail = 0xDADCE0, 0xDEE1E6
    rails, deck = (4, rail_width-8), (rail_width+4, width-21)

    def flat(x, y, h, color):
        return all(p == color for row in frame.capture(win, width, x, y, 4, h) for p in row)

    if not all(flat(x, 82, 1, rule) for x in (4, *deck)):
        return None, "wide native y=82 toolbar rule not witnessed across rail and deck"
    edges, floors = [], []
    for x in rails:
        rows = frame.capture(win, width, x, 83, 4, 260)
        solid = [all(p == rail for p in row) for row in rows]
        edges.append(next((83+i for i in range(251) if all(solid[i:i+10])), None))
        floors.append(flat(x, 608, 8, rail))
    if edges[0] is None or edges[0] != edges[1] or not all(floors):
        return None, f"wide native rail boundaries {edges}; lower rail strips {floors}"
    edge = edges[0]
    canvas = frame.pixel(win, width, deck[0], 608)
    if canvas not in (0xFFFFFF, 0x202124):
        return None, "wide Start canvas is neither its known light nor known dark color"
    paint = [flat(x, edge, 10, canvas) and flat(x, 608, 8, canvas) for x in deck]
    if not all(paint):
        return None, f"wide rail boundary {edge}; distinct Start canvas strips {paint}"
    # As in the stock Start paint probe, require both centered heading
    # and hint ink bands, not just a white rectangle or the X11 title.
    left, right = rail_width + 16, width - 16
    body = frame.capture(win, width, left, edge, right-left, 54)
    bands = []
    for y, row in enumerate(body):
        ink = [x for x, pixel in enumerate(row, left) if pixel != canvas]
        if not ink:
            continue
        if not bands or y > bands[-1][3]:
            bands.append([ink[0], y, ink[-1]+1, y+1])
        else:
            band = bands[-1]
            band[0], band[2], band[3] = min(band[0], ink[0]), max(band[2], ink[-1]+1), y+1
    if len(bands) != 2:
        return None, f"wide Start heading/hint not painted: {len(bands)} exact ink bands"
    heading, hint = bands
    center = (rail_width + width) / 2
    if (heading[1] > 11 or hint[3] >= 54
            or not 14 <= heading[3]-heading[1] <= 24
            or not 10 <= hint[3]-hint[1] <= 20
            or not 0 < hint[1]-heading[3] <= 18
            or any(abs((x0+x1)/2-center) > 11 for x0, _, x1, _ in bands)):
        return None, f"wide Start heading/hint outside owned deck bounds: {bands}"
    return edge, f"wide matching rail gutters {edge} and independent Start heading/hint bands"



class Source(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        exact = self.headers.get("Host") == f"127.0.0.1:{self.server.server_port}"
        ordinary = self.path == "/private-path?hidden=secret"
        failed = self.path == "/failed"
        route = self.server.name if exact and ordinary else ("failed" if exact and failed else "unexpected")
        with self.server.guard:
            self.server.ledger.append(route)
        title = {"Amber": "Amber", "Boreal": "Boreal", "failed": "Failed",
                 "unexpected": "Unexpected"}[route]
        html = (
            f'<!doctype html><meta charset="utf-8"><title>{title}</title>'
            '<link rel="icon" href="data:,"><meta http-equiv="Content-Security-Policy" '
            'content="default-src \'none\'; style-src \'unsafe-inline\'; img-src data:; '
            'script-src \'nonce-bodyFocus\'">'
            '<style>html,body{margin:0;width:100%;height:100%;background:#17ac79}</style>'
            '<body tabindex="0"><script nonce="bodyFocus">'
            'const t=document.title;document.addEventListener("keydown",e=>{'
            'if(!e.isTrusted||e.repeat||e.altKey||e.ctrlKey||e.shiftKey||e.metaKey||'
            'e.target!==document.body||document.activeElement!==document.body)return;'
            'if(e.key==="b")document.title=t+" Body";if(e.key==="v")document.title=t;'
            '});</script>'
        ).encode("ascii")
        self.send_response(200 if exact and ordinary else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(html)))
        self.end_headers()
        self.wfile.write(html)


def run(binary, lib, version, home, frame, width, amber, boreal):
    global PHASE, DETAIL
    PHASE = f"ordinary browser launch at {width}px"
    h = home / str(width)
    h.mkdir(mode=0o700)
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           "DISPLAY": os.environ["DISPLAY"], "XAUTHORITY": os.environ["XAUTHORITY"],
           "LD_LIBRARY_PATH": str(lib.parent), "LD_PRELOAD": str(lib),
           "SYMUL_CEF_RESOURCES": str(lib.parent), "SYMUL_CHROME_THEME": "light"}
    for name in ("HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME",
                 "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "XDG_STATE_HOME"):
        d = h / name
        d.mkdir(mode=0o700)
        env[name] = str(d)
    proc = subprocess.Popen([binary], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait, xdo, owned, focused = (H[k] for k in ("wait", "xdo", "owned", "focused"))
    expected = []
    baseline = len(amber.ledger)

    try:
        def traffic():
            global DETAIL
            with amber.guard:
                if amber.ledger[baseline:] != expected:
                    DETAIL = "loopback request ledger changed"
                    raise AssertionError

        def exact_title(win, title):
            return owned(win, proc.pid) and xdo("getwindowname", win) == f"Symul | {title}"

        def start():
            try:
                ids = xdo("search", "--all", "--onlyvisible", "--pid", proc.pid,
                          "--name", r"^Symul \| Start$").splitlines()
                if len(ids) == 1 and ids[0].isdecimal() and owned(int(ids[0]), proc.pid):
                    return int(ids[0])
            except subprocess.SubprocessError:
                pass
            return None

        def use(win, *args):
            H["deliver"](win, proc.pid, *args)

        def keys(win, *args):
            use(win, "key", "--clearmodifiers", *args)

        def stage(name):
            global DETAIL
            DETAIL = name

        def activate(win):
            stage("window activation: exact process ownership")
            assert owned(win, proc.pid)
            stage("window activation: exact active XID and X input focus")
            xdo("windowactivate", "--sync", win)
            wait(lambda: focused(win, proc.pid))

        def resize(win, new_width=None):
            nonlocal width
            target = width if new_width is None else new_width
            stage("owned native client resize input")
            use(win, "windowsize", win, target, 620)

            def resized():
                actual = frame.bounds(win)
                stage(f"owned client geometry: {actual}, expected {target}x620 depth 24")
                return actual == (target, 620, 24) and focused(win, proc.pid)

            wait(resized)
            width = target

        def address(win, port, route, title):
            keys(win, "ctrl+l", "ctrl+a")
            use(win, "type", "--clearmodifiers", f"http://127.0.0.1:{port}{route}")
            keys(win, "Return")
            wait(lambda: exact_title(win, title))
            traffic()

        def edge(win, title):
            if not focused(win, proc.pid):
                stage("exact owned foreground/focused client not witnessed")
                return None
            if not exact_title(win, title):
                stage("exact synthetic browser title not witnessed")
                return None
            if title != "Start":
                value = P["green_edge"](frame, win, width)
                stage(f"HTTP client dual-stripe boundary {value}")
                return value
            if frame.bounds(win) != (width, 620, 24):
                stage("offline Start client native geometry changed")
                return None
            if width >= 720:
                value, detail = wide_start_edge(frame, win, width)
                stage(detail)
                return value
            # The already witnessed compact offline canvas margin path.
            positions = (4, width - 21)
            color = frame.pixel(win, width, positions[0], 608)
            if color not in (0xFFFFFF, 0x202124):
                stage("offline Start baseline is neither known light nor known dark canvas")
                return None
            result, floors = [], []
            for x in positions:
                rows = frame.capture(win, width, x, 71, 4, 260)
                flat = [all(p == color for p in row) for row in rows]
                result.append(next((71+i for i in range(251) if all(flat[i:i+10])), None))
                floors.append(all(p == color for r in
                                  frame.capture(win, width, x, 608, 4, 8) for p in r))
            stage(f"offline Start dual-stripe boundaries {result}; lower margins {floors}")
            return result[0] if all(floors) and result[0] == result[1] else None

        def words(win, x, y, w, h):
            return P["text_tokens"](frame.capture(win, width, x, y, w, h), 7, "[a-z0-9]+")

        def mid_slot():
            return MID_MIN <= width < WIDE_MIN

        def info_box(base, menu):
            return (MID_SLOT_X, menu-34, SLOT_WIDTH, 28) if mid_slot() else (598, base+39, 112, 30)

        def exact_middle_focus(win, base, menu):
            # There can be no Return without the exact isolated middle
            # button's two full paired native blue rails. Require both ends
            # of the same width; never accept just a line or a neighboring ring.
            x, w = MID_SLOT_X, SLOT_WIDTH
            top = menu-42
            paint = frame.capture(win, width, x-1, top, w+2, 42)
            def run(row, left, right):
                return (all(px == BLUE for px in row[left:right])
                        and row[left-1] != BLUE and row[right] != BLUE)

            tops = [y for y in range(12) if run(paint[y], 4, 110) and run(paint[y+1], 1, 113)]
            bottoms = [y for y in range(28, 42)
                       if run(paint[y-1], 1, 113) and run(paint[y], 4, 110)]
            stage(f"exact middle Page info rails: top {tops}, bottom {bottoms}")
            return len(tops) == len(bottoms) == 1 and 30 <= bottoms[0]-tops[0] <= 38

        def pointer_state(win):
            query = frame.x.XQueryPointer
            ptr, wid, i, u = c.c_void_p, c.c_ulong, c.c_int, c.c_uint
            query.argtypes = [ptr, wid, c.POINTER(wid), c.POINTER(wid),
                              *([c.POINTER(i)]*4), c.POINTER(u)]
            query.restype = i
            root, child = wid(), wid()
            root_x, root_y, x, y, mask = i(), i(), i(), i(), u()
            assert query(frame.display, win, *(c.byref(value) for value in
                         (root, child, root_x, root_y, x, y, mask)))
            return x.value, y.value, mask.value

        def open_menu(win, title, base=None, *, page_info=True):
            if base is None:
                base = wait(lambda: edge(win, title))
            assert focused(win, proc.pid) and exact_title(win, title)
            stage("physical Alt+F to exact owned client")
            keys(win, "alt+f")

            def stock_boundary():
                value = edge(win, title)
                if value is not None:
                    stage(f"stock menu offset {value-base}; expected 98-106px")
                return value if value is not None and 98 <= value-base <= 106 else None

            menu = wait(stock_boundary)
            if not page_info:
                return base, menu

            def exact_slot():
                if not (focused(win, proc.pid) and exact_title(win, title)):
                    stage("stock menu existed; exact owner/title lost before slot paint")
                    return False
                x, y, w, h = info_box(base, menu)
                stage("exact stock menu; OCR of the 112px Page info slot")
                actual = words(win, x+5, y+4, w-10, h-8)
                if actual == ["page", "info"]:
                    stage("exact native Page info caption in the owned slot")
                    return True
                # Whole slot is exact and still inside the owned row. The
                # alternate readings explain failure only; they approve nothing.
                if edge(win, title) != menu:
                    stage("stock menu changed before isolated slot re-capture")
                    return False
                crop = frame.capture(win, width, x, y, w, h)
                inner = [row[5:w-5] for row in crop[4:h-4]]
                stage(f"slot original={known_info_caption(actual)}, "
                      f"calibrated-inner={calibrated_caption(inner)}, "
                      f"calibrated-112px={calibrated_caption(crop)}; {slot_ink(crop)}")
                return False

            wait(exact_slot)
            return base, menu

        def info_point(base, menu):
            x, y, w, h = info_box(base, menu)
            return x + w//2, y + h//2 - (0 if mid_slot() else 1)

        def click_info(win, base, menu):
            stage("pointer press in verified 112px native Page info slot")
            use(win, "mousemove", "--window", win, *info_point(base, menu))
            use(win, "click", "1")

        def new_is_focused(win, title, base, menu):
            if edge(win, title) != menu:
                stage("exact owned Menu edge or title lost before proving New focus")
                return False
            # The verified New focus paint has paired horizontal rails:
            # x11..74 at y115/152 and x8..77 at y116/151, relative to
            # the 83px closed page edge from the calibration run.
            y = base + 32
            paint = frame.capture(win, width, 8, y, 70, 38)
            outer_top, inner_top, inner_bottom, outer_bottom = (
                paint[0][3:67].count(BLUE), paint[1].count(BLUE),
                paint[36].count(BLUE), paint[37][3:67].count(BLUE),
            )
            stage(f"New focus at x8..77, y{y}..{y+37}: "
                  f"exact top rails={outer_top}/64,{inner_top}/70; "
                  f"exact bottom rails={inner_bottom}/70,{outer_bottom}/64")
            return (outer_top, inner_top, inner_bottom, outer_bottom) == (64, 70, 70, 64)

        def keyboard_info(win, title, base, menu, *, activate=True):
            # Require native focus paint inside the exact Page info slot.
            # Menu opening has already recognized its caption separately.
            diagnostics = []

            wait(lambda: new_is_focused(win, title, base, menu))
            traffic()
            if mid_slot():
                for _ in range(16):
                    if edge(win, title) != menu:
                        break
                    keys(win, "Tab")
                    traffic()
                    if edge(win, title) == menu and exact_middle_focus(win, base, menu):
                        if activate:
                            stage("exact owned middle Page info focus; physical Return")
                            keys(win, "Return")
                        return
                raise AssertionError("the exact middle info button never received stock focus")
            # New is first in the action row. Six actual Tab transitions
            # reach the appended action without changing the stock controls.
            steps = 6
            for index in range(steps):
                attempt = f"forward keyboard focus sample {index+1}/{steps}"
                if edge(win, title) != menu:
                    diagnostics.append(f"{attempt}: exact owned Menu edge or title lost")
                    break
                stage(f"{attempt}: sending physical Tab from the owned Menu")
                keys(win, "Tab")
                traffic()
                if edge(win, title) == menu:
                    stage(f"{attempt}: capture the owned native Menu rows")
                    paint = frame.capture(win, width, 0, base, width, menu-base)
                    # Independent focus proof for the new action row position.
                    # The stock New ring at this same row supplies y geometry.
                    # No approximate color or unrelated slot enables Return.
                    rails = ((32, 601, 707), (33, 598, 710),
                             (68, 598, 710), (69, 601, 707))
                    counts = tuple(paint[y][left:right].count(BLUE) for y, left, right in rails)
                    bounded = all(paint[y][left-1] != BLUE and paint[y][right] != BLUE
                                  for y, left, right in rails)
                    if counts == (106, 112, 112, 106) and bounded and edge(win, title) == menu:
                        stage(f"{attempt}: exact Page info focus paint; sending physical Return")
                        keys(win, "Return")
                        stage(f"{attempt}: physical Return issued from exact stock ring")
                        return

                    # Native paint diagnostics only. Log horizontal blue runs
                    # and their position across the menu, not texts or images.
                    # Approximate colors cannot authorize activation.
                    bands = {}
                    for dy, row in enumerate(paint):
                        start, previous = 0, None
                        for x, pixel in enumerate((*row, -1)):
                            if previous is not None and pixel != previous:
                                rgb = previous
                                red, green, blue = rgb >> 16, (rgb >> 8) & 255, rgb & 255
                                if x-start >= 24 and blue >= 110 and blue-red >= 60 and blue-green >= 28:
                                    key = (start, x-1, rgb)
                                    bands.setdefault(key, []).append(base+dy)
                            if pixel != previous:
                                start, previous = x, pixel
                    spans = sorted(bands.items(), key=lambda item: item[0][0]-item[0][1])[:12]
                    shapes = " ".join(f"{x0}..{x1}@{min(ys)}..{max(ys)}#{rgb:06x}"
                                      for (x0, x1, rgb), ys in spans)
                    diagnostics.append(f"{attempt}: Page info rails={counts}/(106, 112, 112, 106); "
                                       f"bounded={bounded}; "
                                       f"menu blue runs {shapes or 'none'}")
                else:
                    diagnostics.append(f"{attempt}: exact owned Menu edge or title lost after input")
                    break
            for row in diagnostics:
                print(row, file=sys.stderr)
            stage("no exact Page info focus after bounded forward samples from proven New; "
                  "no Return sent")
            raise AssertionError("the exact info button never received stock focus")

        def info(win, title, menu, port=None):
            height = 32 + (28 if port is not None else 0)
            failures = []
            last_owned_crop = None
            sibling_port = boreal.server_port if port == amber.server_port else amber.server_port

            def exact():
                nonlocal last_owned_crop
                y = edge(win, title)
                if y != menu + height:
                    if y is not None:
                        extra = ""
                        if port is None and y - menu == height + 28:
                            row = words(win, 8, menu+29, 304, 28)
                            extra = ("; extra row has protocol-address shape" if
                                     row[:2] in (["http", "address"], ["https", "address"])
                                     else f"; extra row has {len(row)} recognized tokens")
                        stage(f"disclosure offset {y-menu}; expected exact {height}px{extra}")
                    return False
                v = re.findall("[a-z0-9]+", f"Symul {version} Linux developer preview".lower())
                actual = words(win, 8, menu+1, 304, 28)
                if actual != v:
                    stage(f"exact disclosure height; native app caption probe returned {len(actual)} tokens")
                    return False
                if port is None:
                    return True
                stage("exact disclosed app version; exact known HTTP authority caption not witnessed")
                # Capture only the normal 304x28 caption area from the exact
                # owned, focused, titled window proven by edge() above.
                crop = frame.capture(win, width, 8, menu+29, 304, 28)
                observed = P["text_tokens"](crop, 7, "[a-z0-9]+")
                if observed == ["http", "address", "127", "0", "0", "1", str(port)]:
                    return True
                last_owned_crop = crop
                failures.append(authority_caption_shape(observed, port, sibling_port))
                del failures[:-6]
                return False

            try:
                wait(exact)
            except RuntimeError:
                if last_owned_crop is not None:
                    # Independent preprocessing examines the exact same
                    # pixels once. It cannot turn a failure into a pass.
                    try:
                        alternate = authority_caption_shape(
                            calibrated_text_tokens(last_owned_crop), port, sibling_port)
                    except (subprocess.SubprocessError, UnicodeError, ValueError):
                        alternate = "calibrated-probe-unavailable"
                    stage(f"{DETAIL}; original authority OCR shapes: {', '.join(failures)}; "
                          f"calibrated same-frame OCR: {alternate}")
                raise
            traffic()

        main = wait(start)
        activate(main)
        resize(main)
        PHASE = f"ordinary primary exact committed HTTP at {width}px"
        expected.append("Amber")
        address(main, amber.server_port, "/private-path?hidden=secret#fragment", "Amber")
        use(main, "mousemove", "--window", main, width//2, 420)
        use(main, "click", "1")
        keys(main, "b")
        wait(lambda: exact_title(main, "Amber Body"))
        keys(main, "v")
        wait(lambda: exact_title(main, "Amber"))
        if width < MID_MIN:
            PHASE = f"Page info hidden at {width}px; stock About and focus remain"
            base, menu = open_menu(main, "Amber", page_info=False)
            use(main, "mousemove", "--window", main, 182, base+17)
            use(main, "click", "1")
            info(main, "Amber", menu)
            keys(main, "Escape")
            wait(lambda: edge(main, "Amber") == base)
            keys(main, "Return")
            wait(lambda: edge(main, "Amber") == menu)
            keys(main, "Escape", "alt+F4")
            assert proc.wait(timeout=12) == 0
            traffic()
            return

        if mid_slot():
            PHASE = f"held middle Page info action across exact resize and new view at {width}px"
            stable_width = width
            nearby = MID_MIN-1 if width == MID_MIN else WIDE_MIN
            held_base, held_menu = open_menu(main, "Amber")
            if stable_width == WIDE_MIN-1:
                # The old wide slot is still blank before the wide breakpoint.
                rows = frame.capture(main, width, 598, held_base+39, 112, 30)
                assert all(len(set(row)) == 1 for row in rows)
            keyboard_info(main, "Amber", held_base, held_menu, activate=False)
            point = info_point(held_base, held_menu)
            use(main, "mousemove", "--window", main, *point)
            assert pointer_state(main) == (*point, 0)
            use(main, "mousedown", "1")
            try:
                assert pointer_state(main) == (*point, 256)
                assert edge(main, "Amber") == held_menu
                resize(main, nearby)
                wait(lambda: new_is_focused(main, "Amber", held_base, held_menu))
                assert pointer_state(main) == (*point, 256)
                resize(main, stable_width)
                wait(lambda: new_is_focused(main, "Amber", held_base, held_menu))
                assert pointer_state(main) == (*point, 256)
                use(main, "mouseup", "1")
            finally:
                if pointer_state(main)[2] & 256:
                    xdo("mouseup", "1")
            assert pointer_state(main) == (*point, 0)
            wait(lambda: edge(main, "Amber") == held_menu)
            traffic()
            keys(main, "Escape")
            wait(lambda: edge(main, "Amber") == held_base)

        PHASE = f"distinct ordinary second XID from trusted primary Body at {width}px"
        stage("physical Ctrl+N to primary with authenticated Body focus")
        keys(main, "ctrl+n")
        stage("unique visible exact Start title and browser PID")
        other = wait(start)
        stage("secondary XID differs from primary; both still owned")
        assert other != main and owned(other, proc.pid) and exact_title(main, "Amber")
        traffic()

        PHASE = f"activate and size exact second owned offline Start at {width}px"
        activate(other)
        resize(other)
        traffic()
        PHASE = f"closed offline Start deck paint before opening menu at {width}px"
        def closed_start():
            value = edge(other, "Start")
            if width >= 734 and value is not None and value != 83:
                stage(f"wide closed Start requires rail directly below y=82 rule; got y={value}")
                return None
            return value

        base = wait(closed_start)
        PHASE = f"offline Start exact stock menu and native info trigger at {width}px"
        base, menu = open_menu(other, "Start", base)
        traffic()
        PHASE = f"offline Start actual pointer disclosure is positively app-only at {width}px"
        click_info(other, base, menu)
        info(other, "Start", menu)
        PHASE = f"offline Start Escape restores native deck and no IO at {width}px"
        keys(other, "Escape")
        wait(lambda: edge(other, "Start") == base)
        traffic()

        PHASE = f"primary exact disclosed port and no path/query/fragment at {width}px"
        activate(main)
        base, menu = open_menu(main, "Amber")
        PHASE = f"primary physical Page info activation from exact stock Menu at {width}px"
        keyboard_info(main, "Amber", base, menu)
        PHASE = f"primary post-input owned disclosure paint and ledger at {width}px"
        info(main, "Amber", menu, amber.server_port)

        PHASE = f"secondary exact distinct disclosed port at {width}px"
        activate(other)
        expected.append("Boreal")
        address(other, boreal.server_port, "/private-path?hidden=secret#fragment", "Boreal")
        second_base, second_menu = open_menu(other, "Boreal")
        click_info(other, second_base, second_menu)
        info(other, "Boreal", second_menu, boreal.server_port)

        PHASE = f"primary stays app-only after window loss until deliberate fresh reopen at {width}px"
        activate(main)
        info(main, "Amber", menu)
        click_info(main, base, menu)
        wait(lambda: edge(main, "Amber") == menu)
        click_info(main, base, menu)
        info(main, "Amber", menu, amber.server_port)
        keys(main, "Escape")
        wait(lambda: edge(main, "Amber") == base)

        PHASE = f"same owned window changes selected page receipt at {width}px"
        use(main, "mousemove", "--window", main, width//2, 420)
        use(main, "click", "1")
        keys(main, "b")
        wait(lambda: exact_title(main, "Amber Body"))
        keys(main, "v")
        wait(lambda: exact_title(main, "Amber"))
        keys(main, "ctrl+t")
        wait(lambda: exact_title(main, "Start"))
        expected.append("Boreal")
        address(main, boreal.server_port, "/private-path?hidden=secret#fragment", "Boreal")
        tab_base, tab_menu = open_menu(main, "Boreal")
        click_info(main, tab_base, tab_menu)
        info(main, "Boreal", tab_menu, boreal.server_port)
        keys(main, "Escape")
        wait(lambda: edge(main, "Boreal") == tab_base)
        use(main, "mousemove", "--window", main, width//2, 420)
        use(main, "click", "1")
        keys(main, "b")
        wait(lambda: exact_title(main, "Boreal Body"))
        keys(main, "v", "ctrl+shift+Tab")
        wait(lambda: exact_title(main, "Amber"))
        base, menu = open_menu(main, "Amber")
        click_info(main, base, menu)
        info(main, "Amber", menu, amber.server_port)
        keys(main, "Escape")
        wait(lambda: edge(main, "Amber") == base)

        PHASE = f"failed top-level response does not disclose an address at {width}px"
        expected.append("failed")
        address(main, amber.server_port, "/failed", "Failed")
        base, menu = open_menu(main, "Failed")
        click_info(main, base, menu)
        info(main, "Failed", menu)
        keys(main, "Escape")
        wait(lambda: edge(main, "Failed") == base)

        PHASE = f"clean separate owners and exact request ledger at {width}px"
        activate(other)
        info(other, "Boreal", second_menu)
        keys(other, "Escape", "alt+F4")
        activate(main)
        keys(main, "alt+F4")
        assert proc.wait(timeout=12) == 0
        traffic()
    finally:
        H["close_child"](proc)


def main(argv):
    H["assert_private_display"]()
    binary, lib = (Path(x).resolve(strict=True) for x in argv[:2])
    version, = argv[2:]
    assert re.fullmatch(r"[0-9]+(?:\.[0-9]+){2}(?:-[a-z0-9.]+)?", version)
    assert binary.name == "symul" and os.access(binary, os.X_OK)
    assert lib.name == "libcef.so" and (lib.parent / "resources.pak").is_file()
    assert (lib.parent / "locales").is_dir()
    with tempfile.TemporaryDirectory(prefix="symul-page-info-", dir="/tmp") as tmp, ExitStack() as stack:
        home = Path(tmp)
        ready = home / "wm"
        wm = subprocess.Popen([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                               "start", ready, "/usr/bin/openbox"], stdin=subprocess.DEVNULL,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        stack.callback(H["close_child"], wm)
        H["wait"](lambda: ready.exists() and ready.stat().st_size > 0)
        owner = ready.read_text(encoding="ascii").strip()
        assert re.fullmatch(r"[1-9][0-9]{0,9}", owner)
        subprocess.run([sys.executable, "-IB", HERE / "linux-offline-x11-ready.py",
                        "verify", owner], check=True, timeout=4,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        frame = H["NativeFrame"]()
        stack.callback(frame.close)
        ledger, guard = [], threading.Lock()
        servers = []
        for name in ("Amber", "Boreal"):
            server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Source))
            server.name, server.ledger, server.guard = name, ledger, guard
            worker = threading.Thread(target=server.serve_forever, daemon=True)
            worker.start()
            stack.callback(worker.join, 2)
            stack.callback(server.shutdown)
            servers.append(server)
        for width in (320, 559, 560, 733, 734, 900):
            run(binary, lib, version, home, frame, width, *servers)
    print("Page & app info: stock 320/559, pointer and keys at 560/733/734/900, "
          "resize revokes old input, exact selected HTTP ports, "
          "app-only Start/failure/deactivation, exact requests.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (AssertionError, OSError, KeyError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        sys.exit(f"Page & app info fixture did not prove: {PHASE}; {DETAIL}; {type(error).__name__}")
