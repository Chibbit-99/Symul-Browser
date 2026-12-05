#!/usr/bin/env python3
"""Exercise the actual staging CLI using disposable paths and no CEF binaries."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

STAGER = Path(__file__).with_name("package-windows-preview.py").resolve()


class WindowsLayoutPreview(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="symul-windows-layout-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()

    def cli(self, *args):
        return subprocess.run(
            [sys.executable, str(STAGER), *map(str, args)],
            cwd=self.root,
            capture_output=True,
            text=True,
            timeout=10,
        )

    def test_default_staging_is_inert_and_explicit(self):
        output = self.root / "layout with spaces"
        result = self.cli("--output", output)
        self.assertEqual(result.returncode, 0, result.stderr)
        receipt = json.loads((output / "layout-receipt.json").read_text(encoding="utf-8"))
        self.assertEqual(receipt["kind"], "windows-layout-fixture")
        self.assertIs(receipt["distributable"], False)
        self.assertIs(receipt["native_launch_verified"], False)
        self.assertIs(receipt["cef_archive_reference"]["checked_by_this_tool"], False)
        self.assertIn("app/Symul.exe", receipt["synthetic_slots"])
        self.assertIn("app/chrome_elf.dll", receipt["synthetic_slots"])
        self.assertIn("cef/Release/libcef.dll", receipt["synthetic_slots"])
        self.assertIn("cef/catalog.cat", receipt["synthetic_slots"])
        self.assertIn("cef/CREDITS.html", receipt["synthetic_slots"])

        files = {entry.relative_to(output).as_posix() for entry in output.rglob("*") if entry.is_file()}
        files.remove("layout-receipt.json")
        self.assertEqual(files, {slot + ".fixture.txt" for slot in receipt["synthetic_slots"]})
        for file in files:
            self.assertTrue((output / file).read_bytes().startswith(b"SYNTHETIC ONLY: "))

    def test_installer_mode_cannot_write(self):
        output = self.root / "release"
        result = self.cli("--mode", "installer", "--output", output)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Windows installer is blocked", result.stderr)
        self.assertFalse(output.exists())

    def test_prior_output_is_preserved(self):
        output = self.root / "previous"
        output.mkdir()
        marker = output / "keep"
        marker.write_bytes(b"existing")
        result = self.cli("--output", output)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual([(item.name, item.read_bytes()) for item in output.iterdir()],
                         [("keep", b"existing")])

    def test_relative_and_parent_traversal_paths_are_rejected(self):
        result = self.cli("--output", "relative")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root / "relative").exists())
        traversal = self.root / "uncreated" / ".." / "escape"
        self.assertNotEqual(self.cli("--output", traversal).returncode, 0)
        self.assertEqual(list(self.root.iterdir()), [])

    def test_linked_parent_is_not_followed(self):
        target = self.root / "real"
        target.mkdir()
        link = self.root / "alias"
        try:
            link.symlink_to(target, target_is_directory=True)
        except (OSError, NotImplementedError) as error:
            self.skipTest(f"Host does not allow directory symlinks: {error}")
        result = self.cli("--output", link / "escape")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(list(target.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
