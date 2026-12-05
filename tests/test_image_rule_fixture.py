"""Check fixture routing and cache headers, not browser or rule behavior."""
import re
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path

SERVER = Path(__file__).parent / "fixtures" / "image_rule_server.py"


class ImageFixtureTest(unittest.TestCase):
    def test_origins_and_uncached_image(self):
        with tempfile.TemporaryDirectory() as scratch:
            port_file = Path(scratch) / "port"
            process = subprocess.Popen([sys.executable, str(SERVER), str(port_file)],
                                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            try:
                for _ in range(100):
                    if port_file.exists():
                        break
                    if process.poll() is not None:
                        self.fail("fixture server exited before writing port")
                    time.sleep(0.02)
                self.assertTrue(port_file.exists(), "fixture server did not start")
                top = f"http://127.0.0.1:{int(port_file.read_text())}"
                with urllib.request.urlopen(top + "/image-rule", timeout=5) as response:
                    page = response.read().decode()
                    self.assertIn("no-store", response.headers["Cache-Control"])
                match = re.search(r'<iframe src="(http://localhost:(\d+))/frame">', page)
                self.assertIsNotNone(match)
                frame = match.group(1)
                self.assertNotEqual(frame, top)
                with urllib.request.urlopen(frame + "/frame", timeout=5) as response:
                    frame_page = response.read().decode()
                    self.assertIn("no-store", response.headers["Cache-Control"])
                self.assertIn("location.origin !== " + repr(top).replace("'", '"'), frame_page)
                self.assertIn("image.src = '/image.svg'", frame_page)
                for _ in range(2):
                    with urllib.request.urlopen(frame + "/image.svg", timeout=5) as response:
                        self.assertIn("no-store", response.headers["Cache-Control"])
                        self.assertEqual(response.headers.get_content_type(), "image/svg+xml")
                        self.assertIn(b'width="4" height="4"', response.read())
                with self.assertRaises(urllib.error.HTTPError) as error:
                    urllib.request.urlopen(top + "/image.svg", timeout=5)
                self.assertEqual(error.exception.code, 404)
            finally:
                process.terminate()
                process.communicate(timeout=5)


if __name__ == "__main__":
    unittest.main()
