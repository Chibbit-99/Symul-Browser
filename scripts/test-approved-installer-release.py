#!/usr/bin/python3 -I
"""Exercise the signed receipt parser with inert, locally generated inputs."""

import json
from pathlib import Path
from runpy import run_path
import tempfile
import unittest

module = run_path(str(Path(__file__).with_name("verify-approved-installer-release.py")))
verify = module["verify"]
sha = module["stage"].sha
COMMIT = "a" * 40
VERSION = "1.2.3"
LINUX = f"symul-{VERSION}-linux-x86_64-{COMMIT[:12]}.tar.gz"
WINDOWS = f"symul-{VERSION}-windows-x86_64-{COMMIT[:12]}.zip"


class ApprovedReceiptTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for name in ("install.sh", "install.sh.asc", "symul-launcher", LINUX, WINDOWS, "Symul-Setup.exe",
                     "NOTICE.txt", "targets.json.asc", "release-approval.json.asc"):
            (self.root / name).write_text(f"inert test file {name}")
        targets = [
            {"version": VERSION, "channel": "stable", "platform": platform, "architecture": "x86_64",
             "purpose": "browser", "path": name, "bytes": (self.root / name).stat().st_size,
             "sha256": sha(self.root / name)}
            for platform, name in (("linux", LINUX), ("windows", WINDOWS))
        ]
        (self.root / "targets.json").write_text(json.dumps({
            "schema": 1, "issued": 1, "expires": 2000, "targets": targets,
        }))
        assets = {p.name: sha(p) for p in self.root.iterdir() if p.name != "release-approval.json.asc"}
        (self.root / "SHA256SUMS").write_text("".join(f"{assets[name]}  {name}\n" for name in sorted(assets)))
        assets["SHA256SUMS"] = sha(self.root / "SHA256SUMS")
        receipts = {}
        for platform in module["PLATFORMS"]:
            windows = platform == "windows-x64"
            receipts[platform] = {
                "kind": "installed-sandboxed-browser", "result": "pass",
                "bundle": assets[WINDOWS if windows else LINUX],
                "installer": assets["Symul-Setup.exe" if windows else "install.sh"],
                "evidence": "https://example.invalid/test-receipt",
            }
        self.approval = {
            "schema": 1, "commit": COMMIT, "version": VERSION, "artifact_run": "42",
            "issued": 1, "expires": 2000, "assets": assets, "installed_tests": receipts,
            "windows_publisher_sha1": "A" * 40, "notices_reviewed": True,
        }
        self.write_approval()

    def write_approval(self):
        (self.root / "release-approval.json").write_text(json.dumps(self.approval))

    def test_exact_inputs(self):
        self.assertEqual(verify(self.root, COMMIT, VERSION, "42", 1000), "A" * 40)

    def test_mismatched_artifact_run(self):
        with self.assertRaisesRegex(ValueError, "does not bind"):
            verify(self.root, COMMIT, VERSION, "43", 1000)

    def test_expired_approval(self):
        with self.assertRaisesRegex(ValueError, "expired approval"):
            verify(self.root, COMMIT, VERSION, "42", 2000)

    def test_wrong_platform_evidence(self):
        self.approval["installed_tests"]["debian-13"]["kind"] = "extracted-preview"
        self.write_approval()
        with self.assertRaisesRegex(ValueError, "debian-13"):
            verify(self.root, COMMIT, VERSION, "42", 1000)

    def test_missing_signature_and_replaced_bundle(self):
        for name in ("targets.json.asc", WINDOWS):
            with self.subTest(name=name):
                path = self.root / name
                data = path.read_bytes()
                path.write_bytes(b"")
                with self.assertRaisesRegex(ValueError, "mismatched production asset"):
                    verify(self.root, COMMIT, VERSION, "42", 1000)
                path.write_bytes(data)


if __name__ == "__main__":
    unittest.main()
