#!/usr/bin/python3 -I
"""Inert checks of synthetic installed-layout receipts on ordinary-user Linux.

The fixture uses fake file contents and declares root:root only in JSON. The
tests do not invoke a launcher, inspect real installed paths, build a package,
or verify .deb data-tar ownership or execution on either target distro.
"""

import copy
import hashlib
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

CHECKER = Path(__file__).resolve().with_name("check-linux-installed-layout.py")
SPEC = runpy.run_path(str(CHECKER), run_name="symul_installed_layout_test_subject")


class InstalledLayoutTest(unittest.TestCase):
    def setUp(self):
        fixture = tempfile.TemporaryDirectory(prefix="symul-layout-test-", dir="/tmp")
        self.addCleanup(fixture.cleanup)
        self.root = Path(fixture.name)
        self.envelope = self.root / "symul-install-layout-synthetic"
        self.envelope.mkdir(mode=0o700)
        self.stage = self.envelope / "staged"
        self.stage.mkdir(mode=0o700)
        self.receipt = self.envelope / "layout-receipt.json"
        self.launcher = self.stage / "usr/bin/symul"
        self.cef_dir = self.stage / SPEC["CEF_DIR"]
        self.members = {}
        for name in sorted(SPEC["DIR_PATHS"]):
            path = self.stage / name
            path.mkdir()
            path.chmod(0o755)
            self.members[name] = {"kind": "directory", "uid": 0, "gid": 0, "mode": "0755"}
        for name in sorted(SPEC["REQUIRED"]):
            path = self.stage / name
            mode = "0755" if name in SPEC["EXECUTABLES"] else "0644"
            raw = b"synthetic fixture only, never execute\n"
            if name == f'{SPEC["CEF_DIR"]}/archive.json':
                raw = json.dumps({
                    "type": "minimal", "name": SPEC["CEF"], "sha1": SPEC["CEF_SHA1"],
                }).encode("ascii")
            path.write_bytes(raw)
            path.chmod(int(mode, 8))
            self.members[name] = {
                "kind": "file", "uid": 0, "gid": 0, "mode": mode,
                "sha256": hashlib.sha256(raw).hexdigest(), "bytes": len(raw),
            }
        self.meta = {
            "schema": 1, "package": "symul", "architecture": "amd64",
            "source_commit": "b" * 40, "cef_archive": SPEC["CEF"],
            "cef_catalog_sha1": SPEC["CEF_SHA1"], "members": self.members,
        }

    def run_fixture(self, *, error=None, witness=None):
        raw = json.dumps(self.meta if witness is None else witness).encode("ascii")
        self.receipt.write_bytes(raw)
        got = subprocess.run([
            sys.executable, "-I", str(CHECKER), "--fixture-root", str(self.envelope),
        ], text=True, capture_output=True, check=False, timeout=5)
        if error is not None:
            self.assertEqual(got.returncode, 1, got)
            self.assertFalse(got.stdout)
            self.assertIn(error, got.stderr)
            return
        self.assertEqual(got.returncode, 0, got)
        self.assertFalse(got.stderr)
        observed = json.loads(got.stdout)
        self.assertEqual(observed["result"], "synthetic_installed_layout_consistent")
        self.assertEqual(observed["declared_package_ownership"], {"gid": 0, "uid": 0})
        self.assertEqual(observed["observed_staging_ownership_uid"], os.getuid())
        self.assertTrue(observed["fixture_only"])
        self.assertTrue(observed["observed_staging_modes_match_layout"])
        self.assertEqual(observed["members_checked"], len(self.members))
        self.assertEqual(observed["source_commit"], self.meta["source_commit"])
        self.assertEqual(observed["layout_receipt_sha256"], hashlib.sha256(raw).hexdigest())
        for claim in ("installed_filesystem_verified", "deb_data_tar_ownership_verified",
                      "package_authenticity_verified", "launcher_execution_verified"):
            self.assertIs(observed[claim], False)

    def test_exact_synthetic_layout_and_separate_ownership_receipts(self):
        self.run_fixture()

    def test_system_fixture_path_is_rejected_before_any_filesystem_open(self):
        with (
            mock.patch.object(os, "open", side_effect=AssertionError("must not open")) as opened,
            self.assertRaisesRegex(ValueError, "Invalid disposable fixture root"),
        ):
            with SPEC["fixture_root"]("/usr/symul-install-layout-test"):
                self.fail("system paths must not be used as fixtures")
        opened.assert_not_called()

    def test_rejects_nonroot_declaration_even_when_it_matches_staging_uid(self):
        wrong = copy.deepcopy(self.meta)
        wrong["members"]["usr/bin/symul"]["uid"] = os.getuid()
        self.run_fixture(error="must declare exact root:root", witness=wrong)

    def test_rejects_missing_cef_license_member(self):
        wrong = copy.deepcopy(self.meta)
        del wrong["members"][f'{SPEC["DOC_DIR"]}/CEF-LICENSE.txt']
        self.run_fixture(error="Missing required layout member", witness=wrong)

    def test_rejects_traversal_in_receipt(self):
        wrong = copy.deepcopy(self.meta)
        wrong["members"]["../srv/private"] = self.members["usr/bin/symul"]
        self.run_fixture(error="Unapproved installed-layout path", witness=wrong)

    def move_launcher_outside_stage(self):
        other = self.root / "inert-outside"
        self.launcher.rename(other)
        return other

    def test_rejects_symlink_even_to_matching_bytes(self):
        self.launcher.symlink_to(self.move_launcher_outside_stage())
        self.run_fixture(error="symbolic links")

    def test_rejects_hardlink_even_to_matching_bytes(self):
        os.link(self.move_launcher_outside_stage(), self.launcher)
        self.run_fixture(error="single-link file")

    def test_rejects_fifo_without_reading_it_or_hanging(self):
        self.launcher.unlink()
        os.mkfifo(self.launcher, 0o755)
        self.run_fixture(error="regular, single-link file")

    def test_rejects_world_writable_file(self):
        self.launcher.chmod(0o777)
        self.run_fixture(error="single-link file")

    def test_rejects_setid_mode_on_fake_payload(self):
        self.launcher.chmod(0o4755)
        self.run_fixture(error="single-link file")

    def test_rejects_world_writable_directory(self):
        self.cef_dir.chmod(0o777)
        self.run_fixture(error="Wrong staged directory owner or mode")

    def test_rejects_unlisted_staged_member(self):
        (self.stage / "usr/local-private").symlink_to(self.launcher)
        self.run_fixture(error="Synthetic tree contains an unexpected member")

    def test_rejects_changed_content_with_same_length(self):
        self.launcher.write_bytes(b"x" * self.launcher.stat().st_size)
        self.run_fixture(error="Staged file digest or byte count differs")

    def test_rejects_conflicting_cef_metadata_even_with_matching_file_hash(self):
        archive = self.cef_dir / "archive.json"
        original = archive.read_bytes()
        altered = original.replace(SPEC["CEF_SHA1"].encode("ascii"), b"0" * 40)
        self.assertNotEqual(original, altered)
        archive.write_bytes(altered)
        wrong = copy.deepcopy(self.meta)
        wrong["members"][f'{SPEC["CEF_DIR"]}/archive.json']["sha256"] = (
            hashlib.sha256(altered).hexdigest()
        )
        self.run_fixture(error="Staged runtime catalog metadata differs", witness=wrong)

    def test_accepts_restored_stage_without_mutating_it(self):
        archive = self.cef_dir / "archive.json"
        original = archive.read_bytes()
        archive.write_bytes(b"temporary fixture bytes")
        archive.write_bytes(original)
        before = archive.stat()
        self.run_fixture()
        after = archive.stat()
        self.assertEqual(archive.read_bytes(), original)
        self.assertEqual((before.st_mode, before.st_uid, before.st_mtime_ns),
                         (after.st_mode, after.st_uid, after.st_mtime_ns))


if __name__ == "__main__":
    if sys.platform != "linux" or os.getuid() == 0 or os.getuid() != os.geteuid():
        sys.exit("Run these fixtures on Linux as an ordinary (non-root) user.")
    unittest.main()
