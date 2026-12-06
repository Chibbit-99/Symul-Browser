#!/usr/bin/env python3
"""Loopback-only cross-origin image fixture; no Symul policy implementation."""
import json
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

# Distinct hostnames and ports, so a future site-key test can distinguish hosts.
class Fixture(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        print(format % args, flush=True)

    def do_GET(self):
        top = f"http://127.0.0.1:{self.server.top_port}"
        frame = f"http://localhost:{self.server.frame_port}"
        if self.server.role == "top" and self.path == "/image-rule":
            body = f'''<!doctype html><title>Image fixture loading</title>
<script>
addEventListener('message', e => {{
  if (e.origin !== {json.dumps(frame)} || e.source !== document.querySelector('iframe').contentWindow) return;
  document.title = e.data === 'loaded' ? 'Cross Origin Image Loaded' : 'Cross Origin Image Failed';
}});
</script><iframe src="{frame}/frame"></iframe>'''.encode()
            content_type = "text/html; charset=utf-8"
        elif self.server.role == "top" and self.path == "/reset":
            body = b"<!doctype html><title>Image Fixture Reset</title>"
            content_type = "text/html; charset=utf-8"
        elif self.server.role == "frame" and self.path == "/frame":
            body = f'''<!doctype html><body><script>
const image = new Image();
image.onload = () => parent.postMessage(image.naturalWidth === 4 && image.naturalHeight === 4 && location.origin !== {json.dumps(top)} ? 'loaded' : 'failed', {json.dumps(top)});
image.onerror = () => parent.postMessage('failed', {json.dumps(top)});
image.src = '/image.svg';
document.body.appendChild(image);
</script>'''.encode()
            content_type = "text/html; charset=utf-8"
        elif self.server.role == "frame" and self.path == "/image.svg":
            body = b'<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="red"/></svg>'
            content_type = "image/svg+xml"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Cache-Control", "no-store, max-age=0")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def publish_port(port_file, port):
    ready = Path(port_file)
    # Publish only a complete, closed file to both existence and size pollers.
    staged = tempfile.NamedTemporaryFile(
        mode="w", encoding="ascii", dir=ready.parent, prefix=f".{ready.name}.", delete=False,
    )
    pending = Path(staged.name)
    try:
        with staged:
            staged.write(str(port))
        pending.replace(ready)
    finally:
        pending.unlink(missing_ok=True)


def serve(port_file):
    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as top, \
            ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as frame:
        for server, role in ((top, "top"), (frame, "frame")):
            server.role = role
            server.top_port = top.server_port
            server.frame_port = frame.server_port
        threading.Thread(target=frame.serve_forever, daemon=True).start()
        publish_port(port_file, top.server_port)
        top.serve_forever()


if __name__ == "__main__":
    serve(sys.argv[1])
