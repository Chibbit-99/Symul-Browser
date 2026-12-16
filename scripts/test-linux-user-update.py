#!/usr/bin/python3 -I
"""Exercise the real offline update entry point with an inert trial launcher."""

import fcntl
import hashlib
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import unittest


SCRIPTS = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location(
    "symul_package_fixture", SCRIPTS / "test-package-linux-preview.py"
)
fixture_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture_module)


@unittest.skipIf(os.getuid() == 0, "Symul installation requires an ordinary user.")
class UserUpdateTest(unittest.TestCase):
    def setUp(self):
        fixture = fixture_module.ArchiveTest()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        archive_hash, filename = fixture.run_package().stdout.strip().split("  ")
        self.commit = fixture.meta["source_commit"]
        self.home = fixture.root / "home"
        self.home.mkdir(mode=0o700)
        self.data = self.home / "data"
        self.root = self.data / "symul"
        self.installed_launcher = self.root / "symul-launcher"
        self.selection = self.root / "installed-selection"
        self.selection_bytes = b"a" * 40 + b" profile-Synthetic001\n-\n"
        self.profile = self.root / "profiles" / "profile-Synthetic001"
        self.desktop = self.data / "applications" / "org.symul.BrowserUser.desktop"
        self.trials = self.home / "trial-log"
        self.fail_marker = self.home / "fail"
        self.cohort = self.root / "versions" / self.commit
        self.installer = fixture.root / "install.sh"
        self.supplied_launcher = fixture.root / "trial-launcher"
        self.supplied_launcher.write_text(
            '#!/bin/sh\nset -eu\nprintf "%s\\n" "$*" >> "$HOME/trial-log"\n'
            'if test -e "$HOME/fail"; then echo "Synthetic trial refused." >&2; exit 1; fi\n',
            encoding="utf-8"
        )
        self.supplied_launcher.chmod(0o700)
        subprocess.run([sys.executable, "-BI", str(SCRIPTS / "build-linux-installer.py"),
                        str(self.installer)], check=True, timeout=10)
        self.args = [
            str(self.installer), "update", "--archive", str(fixture.output / filename),
            "--sha256", archive_hash, "--source-commit", self.commit,
            "--launcher", str(self.supplied_launcher), "--launcher-sha256",
            hashlib.sha256(self.supplied_launcher.read_bytes()).hexdigest(),
        ]
        self.env = os.environ | {"HOME": str(self.home), "XDG_DATA_HOME": str(self.data), "LC_ALL": "C"}

    def arrange_installed(self):
        for folder in (self.data, self.root, self.profile.parent, self.profile, self.desktop.parent):
            folder.mkdir(mode=0o700, exist_ok=True)
        self.selection.write_bytes(self.selection_bytes)
        (self.profile / "Cookies").write_bytes(b"synthetic cookie")
        self.desktop.write_bytes(b"existing shortcut")
        self.installed_launcher.write_bytes(self.supplied_launcher.read_bytes())
        self.installed_launcher.chmod(0o700)

    def update(self, error=None):
        result = subprocess.run(self.args, env=self.env, text=True, capture_output=True, timeout=10)
        if error is None:
            self.assertEqual(result.returncode, 0, result)
        else:
            self.assertNotEqual(result.returncode, 0, result)
            self.assertIn(error, result.stderr)

    def verify_unchanged(self):
        self.assertEqual(self.selection.read_bytes(), self.selection_bytes)
        self.assertEqual((self.profile / "Cookies").read_bytes(), b"synthetic cookie")
        self.assertEqual(self.desktop.read_bytes(), b"existing shortcut")

    def test_update_passes_verified_build_to_installed_trial_only(self):
        self.arrange_installed()
        self.update()
        self.assertTrue((self.cohort / "MANIFEST.json").is_file())
        self.assertEqual(self.trials.read_text().splitlines(), [f"--installed trial {self.commit}"])
        self.verify_unchanged()

    def test_refuses_to_turn_update_into_first_install(self):
        self.update("Install and open Symul before updating")
        self.assertFalse(self.root.exists())
        self.assertFalse(self.trials.exists())

    def test_refuses_mismatched_installed_launcher_before_staging(self):
        self.arrange_installed()
        self.installed_launcher.write_text("wrong launcher")
        self.update("installed launcher does not match")
        self.assertFalse(self.cohort.exists())
        self.assertFalse(self.trials.exists())
        self.verify_unchanged()

    def test_failure_leaves_selection_and_verified_retry_available(self):
        self.arrange_installed()
        self.fail_marker.touch()
        self.update("Synthetic trial refused")
        self.verify_unchanged()
        self.fail_marker.unlink()
        self.update()
        self.assertEqual(self.trials.read_text().splitlines(), [f"--installed trial {self.commit}"] * 2)
        self.verify_unchanged()

    def test_tampered_candidate_is_not_run_on_retry(self):
        self.arrange_installed()
        self.update()
        payload = self.cohort / "cef" / "icudtl.dat"
        original = payload.read_bytes()
        payload.write_bytes(bytes([original[0] ^ 1]) + original[1:])
        self.update("does not match the verified candidate")
        self.assertEqual(len(self.trials.read_text().splitlines()), 1)
        self.verify_unchanged()

    def test_active_session_lock_refuses_update(self):
        self.arrange_installed()
        fd = os.open(self.root, os.O_RDONLY | os.O_DIRECTORY)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.update("Resource temporarily unavailable")
        finally:
            os.close(fd)
        self.assertFalse(self.cohort.exists())
        self.assertFalse(self.trials.exists())
        self.verify_unchanged()


if __name__ == "__main__":
    unittest.main()
