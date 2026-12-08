"""The shared protocol witness checks fixture inputs, not a browser launch."""

from http.client import HTTPConnection
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import unittest

SERVER = Path(__file__).resolve().with_name("native-browser-smoke-server.py")
PAYLOAD = "Symul isolated attachment test."


class NativeSmokeFixtureTest(unittest.TestCase):
    def test_same_navigation_failure_and_attachment_inputs_on_both_platforms(self):
        with tempfile.TemporaryDirectory(prefix="symul-native-smoke-") as temp:
            port_file = Path(temp) / "fixture.port"
            process = subprocess.Popen(
                [sys.executable, "-I", "-u", str(SERVER), str(port_file), PAYLOAD],
                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            try:
                until = time.monotonic() + 8
                while (not port_file.exists() or not port_file.stat().st_size) and time.monotonic() < until:
                    self.assertIsNone(process.poll(), "The disposable loopback fixture exited.")
                    time.sleep(0.025)
                port = int(port_file.read_text(encoding="ascii"))
                refused = int(port_file.with_name("refused.port").read_text(encoding="ascii"))
                self.assertNotEqual(port, refused)

                def get(route):
                    connection = HTTPConnection("127.0.0.1", port, timeout=3)
                    try:
                        connection.request("GET", route)
                        response = connection.getresponse()
                        return response.status, dict(response.getheaders()), response.read()
                    finally:
                        connection.close()

                status, headers, body = get("/symul-smoke")
                self.assertEqual(status, 200)
                self.assertEqual(headers["Cache-Control"], "no-store")
                self.assertIn(b"<title>Local Fixture Ready</title>", body)
                status, headers, _ = get("/symul-redirect")
                self.assertEqual(status, 302)
                self.assertEqual(headers["Location"], "/symul-second")
                self.assertEqual(get(headers["Location"])[0], 200)
                self.assertIn(b"<title>Symul Extra Tab 6</title>", get("/symul-extra-6")[2])
                self.assertEqual(get("/not-in-the-fixture")[0], 404)
                status, headers, body = get("/symul-alloy-default-attachment")
                self.assertEqual(status, 200)
                self.assertEqual(headers["Content-Disposition"],
                                 'attachment; filename="symul-alloy-default-proof.txt"')
                self.assertEqual(body, (PAYLOAD + "\n").encode("ascii"))
                with self.assertRaises(ConnectionRefusedError):
                    socket.create_connection(("127.0.0.1", refused), timeout=3).close()
            finally:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)


if __name__ == "__main__":
    unittest.main()
