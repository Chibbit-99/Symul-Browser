#!/usr/bin/env python3
"""Verify the native About shortcut without relaxing the ordinary stock Menu fixture."""

import hashlib
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

STOCK = "1e35e45b40a5e59928a2d2faa1a5fa50276020d4"

PROBE = r'''
    if mode in ("about-idle", "about-hover", "about-absent", "about-pointer"):
        if height.value != 620:
            raise SystemExit(1)
        cx, cy = wide - 60, 59
        crop = pixels(cx - 14, cy - 14, 28, 28)
        normal, hot, pressed = 0x6e54ec, 0x6246d8, 0x5539ca
        known = (normal, hot, pressed)
        if mode == "about-absent":
            if wide != 719 or any(pixel in known for row in crop for pixel in row):
                raise SystemExit(1)
            raise SystemExit(0)
        if wide < 720:
            raise SystemExit(1)
        color = hot if mode in ("about-hover", "about-pointer") else normal
        # Independently see purple fill, white session mark and rounded corners.
        if (sum(p == color for row in crop for p in row) < 300
                or sum(p == 0xffffff for row in crop[6:22] for p in row[6:22]) < 24
                or any(crop[a][b] != 0xffffff
                       for a, b in ((0, 0), (0, 27), (27, 0), (27, 27)))):
            raise SystemExit(1)
        if mode == "about-pointer":
            x.XQueryPointer.argtypes = [
                ptr, wid, ct.POINTER(wid), ct.POINTER(wid),
                ct.POINTER(num), ct.POINTER(num), ct.POINTER(num), ct.POINTER(num),
                ct.POINTER(unsigned),
            ]
            x.XQueryPointer.restype = num
            child, rx, ry, wx, wy, mask = wid(), num(), num(), num(), num(), unsigned()
            current = root.value
            for _ in range(8):
                if not x.XQueryPointer(display, current, *(ct.byref(value)
                                       for value in (root, child, rx, ry, wx, wy, mask))):
                    raise SystemExit(1)
                if current == xid:
                    if child.value or (wx.value, wy.value) != (cx, cy):
                        raise SystemExit(1)
                    break
                if child.value in (0, current):
                    raise SystemExit(1)
                current = child.value
            else:
                raise SystemExit(1)
        raise SystemExit(0)
'''

CHECKS = r'''
toolbar_snapshot() {
  foreground "$wid" && xdo windowsize "$wid" "$width" 620 &&
    at "$wid" && xdo mousemove --window "$wid" 300 440 &&
    wait_for 8 capture_closed && wait_for 8 probe "$wid" "$width" about-idle
}
toolbar_version() {
  about_top=$(probe "$wid" "$width" version 2>/dev/null) &&
    (( about_top - closed_top >= 128 && about_top - closed_top <= 140 ))
}
toolbar_click() {
  local x=$((width - 60)) y=59
  at "$wid" && xdo mousemove --window "$wid" "$x" "$y" &&
    wait_for 6 probe "$wid" "$width" about-pointer &&
    at "$wid" && xdo click 1
}

phase='wide keyboard role, owned About focus and Escape restores the exact shortcut'
width=1000
# Without an opted-in bookmark preview, normal wide order is Extensions,
# Downloads, then About. All three are real native tab stops.
toolbar_snapshot && key "$wid" ctrl+l &&
  key "$wid" Tab && key "$wid" Tab && key "$wid" Tab &&
  key "$wid" space && wait_for 8 toolbar_version ||
  fail 'The extra native focus stop did not open the actual About disclosure.'
menu_top=$((about_top - 32))
key "$wid" space && wait_for 8 stock_menu && key "$wid" space &&
  wait_for 8 toolbar_version && key "$wid" Escape && wait_for 8 closed_again &&
  key "$wid" space && wait_for 8 toolbar_version &&
  key "$wid" Escape && wait_for 8 closed_again && only_one_fixture_get ||
  fail 'Native About focus was wrong, Escape restored the wrong trigger, or the ledger changed.'
point_page && key "$wid" k && retained=$((retained + 1)) &&
  wait_for 8 has_title "$wid" "About Draft Retained $retained" ||
  fail 'The verified document draft or page input did not survive the shortcut.'

phase='painted physical activation and exact 720/719 ownership transition'
width=719
foreground "$wid" && xdo windowsize "$wid" "$width" 620 &&
  wait_for 8 probe "$wid" "$width" about-absent && wait_for 8 capture_closed ||
  fail 'Could not establish the compact client without the shortcut.'
compact_closed_top=$closed_top
width=720
toolbar_snapshot && toolbar_click && wait_for 8 toolbar_version ||
  fail 'The physically owned button did not reveal the native version at 720px.'
wide_closed_top=$closed_top
width=719
closed_top=$compact_closed_top
at "$wid" && xdo windowsize "$wid" "$width" 620 &&
  wait_for 8 probe "$wid" "$width" about-absent &&
  wait_for 8 closed_again && only_one_fixture_get ||
  fail 'The compact transition retained the toolbar shortcut or its source-owned disclosure.'
width=720
toolbar_snapshot && [[ "$closed_top" == "$wide_closed_top" ]] &&
  toolbar_click && wait_for 8 toolbar_version &&
  key "$wid" Escape && wait_for 8 closed_again && only_one_fixture_get ||
  fail 'Restoring wide geometry lost the true painted shortcut or mounted page.'

phase='separate normal window gets its own fitted About and never modifies primary'
primary="$wid"
width=320
foreground "$primary" && xdo windowsize "$primary" "$width" 620 && wait_for 8 capture_closed
key "$primary" alt+f && wait_for 8 stock_menu && point "$primary" 64 "$((menu_top - 84))"
wait_for 12 find_title Start
wid=$found_window
new_window=$wid
[[ "$wid" != "$primary" ]] || fail 'Second browser client was not distinct.'
width=720
foreground "$wid" && xdo windowsize "$wid" "$width" 620 && wait_for 8 probe "$wid" "$width" about-idle
key "$wid" ctrl+l && at "$wid" && xdo type --clearmodifiers "http://127.0.0.1:$port/about-other"
key "$wid" Return && wait_for 8 has_title "$wid" 'About Other Ready' ||
  fail 'The separate synthetic client did not mount.'
wait_for 8 capture_closed && toolbar_click && wait_for 8 toolbar_version ||
  fail 'Second-window toolbar input did not resolve to its own About row.'
foreground "$primary"
wid=$primary
width=320
wait_for 8 capture_closed && [[ "$closed_top" == "$primary_closed_top" ]] &&
  has_title "$primary" "About Draft Retained $retained" && point_page &&
  key "$primary" k && retained=$((retained + 1)) &&
  wait_for 8 has_title "$primary" "About Draft Retained $retained" ||
  fail 'The secondary client changed the primary disclosure, document or draft.'
foreground "$new_window" && key "$new_window" alt+F4 && wait_for 10 new_window_gone
printf 'draft\nother\n' | cmp -s - "$scratch/requests" ||
  fail 'The two real clients did not have the exact isolated synthetic requests.'

'''

def exact(source, old, new):
    if source.count(old) != 1:
        raise RuntimeError("exact native About fixture anchor missing")
    return source.replace(old, new)


def harness(source, scripts):
    source = exact(source, 'dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)',
                   "dir=" + shlex.quote(str(scripts)))
    source = exact(source, 'wide not in (320, 1000)', 'wide not in (320, 719, 720, 1000)')
    source = exact(source, '    # The measured concept rail', PROBE + '    # The measured concept rail')
    source = exact(source, '        admitted = self.path == "/about-draft"',
                   '        admitted = self.path in ("/about-draft", "/about-other")')
    source = exact(source, '            print("draft" if admitted else "unexpected", file=log)',
                   '            route = {"/about-draft": "draft", "/about-other": "other"}\n'
                   '            print(route.get(self.path, "unexpected"), file=log)')
    source = exact(source, '        self.send_response(200)',
                   '        if self.path == "/about-other":\n'
                   '            body = body.replace(b"About Fixture Ready", b"About Other Ready")\n'
                   '        self.send_response(200)')
    boundary = "phase='normal browser exit'"
    source = exact(source, boundary, CHECKS + boundary)
    source = exact(source, 'width=320\nforeground "$primary" && xdo windowsize "$primary" "$width" 620 && wait_for 8 capture_closed\n',
                   'width=320\nforeground "$primary" && xdo windowsize "$primary" "$width" 620 && wait_for 8 capture_closed\n'
                   'primary_closed_top=$closed_top\n')
    source = exact(source, 'only_one_fixture_get\necho \'Menu About displayed', 
                   'printf \'draft\\nother\\n\' | cmp -s - "$scratch/requests"\necho \'Menu About displayed')
    return source


def main(args):
    if len(args) != 2:
        raise RuntimeError("supply the pinned native Symul binary and CEF library")
    scripts = Path(__file__).resolve().parent
    raw = (scripts / "linux-about-fixture.sh").read_bytes()
    if hashlib.sha1(f"blob {len(raw)}\0".encode() + raw).hexdigest() != STOCK:
        raise RuntimeError("native About fixture hash mismatch")
    with tempfile.TemporaryDirectory(prefix="symul-toolbar-about-wrapper-") as temp:
        shell = Path(temp) / "about.sh"
        shell.write_text(harness(raw.decode(), scripts), encoding="utf-8")
        subprocess.run(["/bin/bash", str(shell), *args], check=True, timeout=200)
    print("Native wide About: real Space and pointer routes, Escape owner, resize and separate windows.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        sys.exit(f"Could not prove native wide About ({type(error).__name__}).")
