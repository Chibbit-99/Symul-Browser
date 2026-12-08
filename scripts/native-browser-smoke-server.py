"""Synthetic loopback inputs shared by native desktop smoke harnesses."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import socket
import sys
import time

release_stop = Path(sys.argv[1]).with_name("release-stop-image")

class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/symul-held-image":
            print("Held image request entered.", flush=True)
            deadline = time.monotonic() + 60
            while not release_stop.exists() and time.monotonic() < deadline:
                time.sleep(0.05)
            if not release_stop.exists():
                self.send_error(503)
                return
            body = b'<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>'
            try:
                self.send_response(200)
                self.send_header("Content-Type", "image/svg+xml")
                self.send_header("Cache-Control", "no-store")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass  # An explicit browser Stop may close this connection.
            return
        if self.path == "/symul-redirect":
            self.send_response(302)
            self.send_header("Location", "/symul-second")
            self.end_headers()
            return
        if self.path == "/symul-alloy-default-attachment":
            body = (sys.argv[2] + "\n").encode("ascii")
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Disposition", 'attachment; filename="symul-alloy-default-proof.txt"')
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(body)))
            try:
                self.end_headers()
                print("Alloy fixture attachment headers sent.", flush=True)
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass  # A canceled download can close the response immediately.
            return
        pages = {
            "/": b"<!doctype html><title>Session Site Root Ready</title><h1>Exact site root</h1>",
            "/?probe=unavailable": b"<!doctype html><title>Session Queried Root Ready</title><h1>Not a site root</h1>",
            "/symul-alloy-default-page": (
                b'<!doctype html><meta charset="utf-8"><title>Alloy Download Fixture Ready</title>'
                b'<style>html,body{margin:0}a,button{position:fixed;left:0;width:100%;height:50%;'
                b'box-sizing:border-box;font:24px sans-serif}a{top:0;display:grid;place-items:center;'
                b'background:#def}button{bottom:0}</style>'
                b'<a href="/symul-alloy-default-attachment">Try test attachment</a>'
                b'<button onclick="document.title=\'Alloy Source Still Active\'">Check source page</button>'
            ),
            "/symul-smoke": b"<!doctype html><title>Local Fixture Ready</title><h1>Symul smoke fixture</h1>",
            "/symul-find": b"<!doctype html><title>Find Fixture Ready</title><style>html{background:#17ac79}body{margin:0;font:32px/56px sans-serif;color:#101010}p{box-sizing:border-box;height:56px;margin:0;padding-left:24px}</style><p>amber</p><p>amber</p><p>amber</p><p>cobalt</p>",
            "/symul-find-case": (
                b"<!doctype html><title>Find Case Fixture Ready</title>"
                b"<style>html{background:#17ac79}body{margin:0;font:32px/56px sans-serif;color:#101010}"
                b"p{box-sizing:border-box;height:56px;margin:0;padding-left:24px}</style>"
                b"<p>amber</p><p>AMBER</p><p>amber</p><p>cobalt</p>"
                b"<script>addEventListener('keydown', event => {"
                b"if (event.isTrusted && event.key === 'j') document.title = 'Find Case Page Focus Restored';"
                b"});</script>"
            ),
            "/symul-narrow-address": b"<!doctype html><title>Narrow Address Ready</title><h1>Typed at 320 pixels</h1>",
            "/symul-mute-same-title": (
                b'<!doctype html><title>Local Navigation Ready</title>'
                b'<button style="position:fixed;left:0;bottom:0;width:100%;height:50%" '
                b'onclick="document.title=\'Same Title Destination Confirmed\'">Confirm same-title page</button>'
            ),
            "/symul-keyboard-editor": (
                b'<!doctype html><title>Shortcut Editor Loading</title><h1>Shortcut editor</h1>'
                b'<style>input{position:fixed;top:12px;left:16px;width:240px;height:36px;box-sizing:border-box}</style>'
                b'<input aria-label="Shortcut test field" autofocus '
                b'onfocus="document.title = \'Shortcut Editor Ready\'" '
                b'onblur="document.title = \'Shortcut Page Focused\'" '
                b'onkeydown="if(event.isTrusted&&event.ctrlKey&&event.key===\'2\')document.title=\'Tab Digit Editor Kept Chord\'" '
                b'oninput="if (this.value === \'safe\') document.title = \'Web Editor Retained\'">'
            ),
            "/symul-session-link": b"<!doctype html><title>Session Link Ready</title><h1>Opened only by explicit choice</h1>",
            "/symul-link-menu-source": (
                b'<!doctype html><meta charset="utf-8"><title>Link Menu Fixture Loading</title>'
                b'<style>html,body{margin:0}a,button{position:fixed;left:0;width:100%;height:50%;'
                b'box-sizing:border-box;font:24px sans-serif}a{top:0;display:grid;place-items:center;'
                b'background:#fff}button{bottom:0}</style>'
                b'<a href="/symul-link-menu-target?native=1" target="_blank">Open using the native menu</a>'
                b'<button type="button" id="script-popup">Try a web-script popup</button>'
                b'<script>'
                b"const attemptPopup=()=>window.open('/symul-script-popup');"
                b"document.getElementById('script-popup').onclick=()=>{"
                b"document.title='Script Popup Clicked';"
                b"try{attemptPopup()}finally{document.title='Script Popup Tried'}};"
                b"let painted=false,automaticAttempted=false;"
                b"const ready=()=>{if(painted&&automaticAttempted)document.title='Link Menu Fixture Ready'};"
                b"addEventListener('load',()=>requestAnimationFrame(()=>requestAnimationFrame(()=>"
                b"{painted=true;ready()})));"
                b"setTimeout(()=>{try{attemptPopup()}finally{automaticAttempted=true;ready()}},100);"
                b'</script>'
            ),
            "/symul-link-menu-target": b"<!doctype html><title>Unexpected opener</title><h1>Synthetic target</h1><script>if(!window.opener)document.title='Independent Link Tab Ready'</script>",
            "/symul-stop": b'<!doctype html><title>Held Resource Ready</title><img src="/symul-held-image" alt="">',
            "/symul-second": b"<!doctype html><title>Local Navigation Ready</title><h1>Symul second fixture</h1>",
            "/symul-third": b"<!doctype html><title>Second Live Tab Ready</title><h1>Symul independent tab fixture</h1>",
            "/symul-tab-digit-native-draft": b"<!doctype html><title>Tab Digit Draft Submitted</title>",
            "/symul-focus-owner-one": (
                b"<!doctype html><title>Focus Owner One Ready</title><h1>First synthetic page</h1>"
                b"<script>addEventListener('keydown', e => {"
                b"if (!e.isTrusted || e.ctrlKey || e.altKey || e.metaKey) return;"
                b"if (e.key === 'j') document.title = 'Focus Owner One Confirmed';"
                b"if (e.key === 'k') document.title = 'Focus Owner One Wrong Key';"
                b"if (e.key === 'm') document.title = 'Focus Owner One After Editor';"
                b"if (e.key === 'p') document.title = 'Focus Owner One After Digit';"
                b"if (e.key === 'n') document.title = 'Focus Owner One Wrong Key';"
                b"});</script>"
            ),
            "/symul-focus-owner-two": (
                b"<!doctype html><title>Focus Owner Two Ready</title><h1>Second synthetic page</h1>"
                b"<script>addEventListener('keydown', e => {"
                b"if (!e.isTrusted || e.ctrlKey || e.altKey || e.metaKey) return;"
                b"if (e.key === 'k') document.title = 'Focus Owner Two Confirmed';"
                b"if (e.key === 'n') document.title = 'Focus Owner Two After Digit';"
                b"});</script>"
            ),
            "/symul-product-history-alpha": (
                b'<!doctype html><title>History Loading</title><style>html{background:#17ac79}</style>'
                b'<script>addEventListener("load",()=>requestAnimationFrame(()=>document.title="History Alpha"));</script>'
            ),
            "/symul-product-history-beta": (
                b'<!doctype html><title>History Loading</title><style>html{background:#17ac79}</style>'
                b'<script>addEventListener("load",()=>requestAnimationFrame(()=>document.title="History Beta"));</script>'
            ),
            "/symul-product-history-gamma": (
                b'<!doctype html><title>History Loading</title><style>html{background:#17ac79}</style>'
                b'<script>addEventListener("load",()=>requestAnimationFrame(()=>document.title="History Gamma"));</script>'
            ),
            "/symul-product-history-current": (
                b'<!doctype html><title>History Loading</title>'
                b'<style>html{background:#17ac79}button{position:fixed;left:16px;top:10px;width:150px;height:36px}</style>'
                b'<button id="arm">Change fixture fragment</button><script>'
                b'addEventListener("load",()=>requestAnimationFrame(()=>document.title="History Current"));'
                b'document.getElementById("arm").onclick=()=>{document.title="History Current Armed";'
                b'setTimeout(()=>{location.hash="same-document";document.title="History Current Changed"},9000);};'
                b'</script>'
            ),
            "/symul-omni-alpha": (
                b"<!doctype html><title>Omni Alpha Ready</title><style>html{background:#17ac79}</style>"
            ),
            "/symul-omni-bravo": (
                b"<!doctype html><title>Omni Bravo Ready</title><style>html{background:#17ac79}</style>"
                b"<script>addEventListener('keydown', e => {"
                b"if (e.isTrusted && e.key === 'j') document.title = 'Omni Bravo Reverted';"
                b"});</script>"
            ),
            "/symul-omni-charlie": (
                b"<!doctype html><title>Omni Charlie Ready</title><style>html{background:#17ac79}</style>"
            ),
            "/symul-omni-": (
                b"<!doctype html><title>Omni Raw Submitted</title><style>html{background:#17ac79}</style>"
            ),
            "/symul-content-deck-one": (
                b"<!doctype html><title>Content Deck One</title><style>html{background:#1d7358}</style>"
            ),
            "/symul-content-deck-two": (
                b"<!doctype html><title>Content Deck Two</title><style>html{background:#29689d}</style>"
            ),
            "/symul-site-path-only-marker": (
                b"<!doctype html><title>Host One Loading</title><style>"
                b"button{position:fixed;top:12px;left:16px;width:130px;height:56px}</style>"
                b'<button onclick="location.hash=\'fragment-only-marker\'">Change fragment</button>'
                b"<script>addEventListener('load', () => requestAnimationFrame(() =>"
                b"document.title = 'Host One Fixture Ready'));"
                b"addEventListener('hashchange', () => document.title = 'Host One Same Document');</script>"
            ),
            "/symul-site-second": (
                b"<!doctype html><title>Host Two Loading</title><h1>Independent web fixture</h1>"
                b"<script>addEventListener('load', () => requestAnimationFrame(() =>"
                b"document.title = 'Host Two Fixture Ready'));</script>"
            ),
        }
        body = pages.get(self.path)
        if body is None:
            body = pages.get(self.path.split("?", 1)[0])
        extra = {f"/symul-extra-{index}": index for index in range(2, 7)}
        if self.path in extra:
            index = extra[self.path]
            body = f"<!doctype html><title>Symul Extra Tab {index}</title><h1>Synthetic tab {index}</h1>".encode("ascii")
        if body is None:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

# Reserving an unlistened loopback port makes the fixture refuse connections.
with socket.socket(socket.AF_INET) as refusal, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    refusal.bind(("127.0.0.1", 0))
    Path(sys.argv[1]).with_name("refused.port").write_text(str(refusal.getsockname()[1]), encoding="ascii")
    Path(sys.argv[1]).write_text(str(server.server_port), encoding="ascii")
    server.serve_forever()
