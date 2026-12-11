#!/usr/bin/python3 -I
"""Portable release-selection tests and the real default AppImage PTY smoke."""

from contextlib import redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import pty
import select
import signal
import subprocess
import sys
import tempfile
import time
from types import ModuleType
from unittest import TestCase, main as unittest_main
from unittest.mock import patch

SOURCE = Path(__file__).with_name("symul-universal-launcher.py")
F = ModuleType("launcher_under_test")
F.__file__ = str(SOURCE)
exec(compile(SOURCE.read_bytes(), str(SOURCE), "exec"), vars(F))
VERSION = "1.2.3"
TAG = f"v{VERSION}-linux-universal"
COMMIT = "a" * 40


def manifest():
    targets = F.platform_contract(VERSION)
    names = [F.FILENAME, "build.json", "install.sh", "symul-launcher",
             f"symul-{VERSION}-linux-x86_64-{COMMIT[:12]}.tar.gz"]
    for distro in ("24.04", "26.04"):
        names += [targets["ubuntu-" + distro]["package"], f"ubuntu-{distro}-producer.json",
                  f"ubuntu-{distro}-acceptance.json"]
    return {"schema": 1, "tag": TAG, "version": VERSION, "commit": COMMIT,
            "architecture": "x86_64", "prerelease": False, "platforms": targets,
            "assets": {name: {"sha256": "2" * 64, "size": 234} for name in names}}


class LauncherTests(TestCase):
    def test_manifest_rejects_tampered_mapping_and_identity(self):
        data = manifest()
        self.assertEqual(F.validate_manifest(json.dumps(data).encode(), TAG, VERSION, False), data)
        with self.assertRaises(ValueError):
            F.validate_manifest(json.dumps(data).encode(), TAG, VERSION, True)
        data["platforms"]["ubuntu-24.04"] = data["platforms"]["ubuntu-26.04"]
        with self.assertRaises(ValueError):
            F.validate_manifest(json.dumps(data).encode(), TAG, VERSION, False)

    def test_duplicate_and_pathlike_manifest_assets_do_not_work(self):
        base = manifest()
        base["assets"]["foo/../candidate.deb"] = {"sha256": "2" * 64, "size": 1}
        with self.assertRaises(ValueError):
            F.validate_manifest(json.dumps(base).encode(), TAG, VERSION, False)
        with self.assertRaises(ValueError):
            F.validate_manifest(b'{"schema":1,"schema":2}', TAG, VERSION, False)

    def test_github_and_manifest_mismatch_fails_closed(self):
        expected = manifest()
        with patch.object(F, "asset", return_value=("https://example.invalid", 234, "sha256:"+"3"*64)):
            with self.assertRaises(ValueError):
                F.asset_in_release({}, expected, "install.sh")

    def test_stable_ignores_draft_legacy_and_prerelease(self):
        def release(tag, draft=False, preview=False):
            return {"tag_name": tag, "draft": draft, "prerelease": preview, "id": 123,
                    "published_at": "2026-12-11T02:00:00Z"}
        sample = [release(TAG), release("v9.8.7-linux-universal", draft=True),
                  release("v8.9.0-debian13-x64"),
                  release("v2.1.0-linux-universal", preview=True)]
        with patch.object(F, "api", return_value=sample):
            self.assertEqual(F.latest(False), (TAG, VERSION, 123))
            self.assertEqual(F.latest(True), ("v2.1.0-linux-universal", "2.1.0", 123))

    def test_prerelease_needs_specific_acknowledgement_before_network(self):
        class Terminal(StringIO):
            def isatty(self): return True
        for replies, wanted in ((["2", "yes"], None), (["2", "PRERELEASE"], True),
                                ([""], False), (["q"], None)):
            with (patch.object(F.sys, "stdin", Terminal()), patch("builtins.input", side_effect=replies),
                  patch.object(F, "api") as api, redirect_stdout(StringIO())):
                self.assertIs(F.choose_channel(), wanted)
                api.assert_not_called()


def cancel_appimage(image):
    assert image.is_absolute() and image.is_file() and not image.is_symlink() and os.getuid() != 0
    with tempfile.TemporaryDirectory(prefix="symul-appimage-entry-") as directory:
        base = Path(directory)
        env = {name: value for name, value in os.environ.items()
               if not name.startswith("APPIMAGE") and name not in {"APPDIR", "NO_CLEANUP"}}
        env.update(HOME=str(base), XDG_DATA_HOME=str(base / "data"),
                   XDG_CONFIG_HOME=str(base / "config"), XDG_CACHE_HOME=str(base / "cache"))
        master, slave = pty.openpty()
        output = bytearray()
        process = None
        try:
            process = subprocess.Popen([str(image)], env=env, start_new_session=True,
                                       stdin=slave, stdout=slave, stderr=slave)
            os.close(slave)
            slave = None
            deadline = time.monotonic() + 15
            sent = False
            while time.monotonic() < deadline:
                if not select.select([master], [], [], 0.2)[0]:
                    if process.poll() is not None:
                        break
                    continue
                try:
                    block = os.read(master, 1024)
                except OSError:
                    # Linux PTYs can produce EIO once the child closes its tty.
                    break
                if not block:
                    break
                output.extend(block)
                assert len(output) <= 16 * 1024, "Too much first-open launcher output"
                if not sent and b"Choose a channel [1]:" in output:
                    os.write(master, b"q\n")
                    sent = True
            assert process.wait(timeout=3) == 0 and sent, bytes(output)
            assert b"Cancelled. Nothing was downloaded or installed." in output, bytes(output)
            assert not (base / ".local/share/symul-universal").exists()
            roots = (base / "data/symul", base / ".local/share/symul")
            assert all(not (root / name).exists() for root in roots for name in
                       ("symul-launcher", "installed-selection", "first-build", "versions", "profiles"))
            print("Native AppImage no-argument first-use menu and cancel positively observed.")
        finally:
            if slave is not None:
                os.close(slave)
            os.close(master)
            if process is not None and process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=2)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--cancel-appimage":
        cancel_appimage(Path(sys.argv[2]))
    else:
        unittest_main()
