#!/usr/bin/env python3
"""Check the Debian artifact boundary with synthetic, inert fixtures."""

import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import time
import unittest
import zipfile


REPO = Path(__file__).resolve().parents[1]
SCRIPT = REPO / "scripts/debian-candidate-receipt.py"
SPEC = importlib.util.spec_from_file_location("receipt", SCRIPT)
receipt = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(receipt)
COMMIT = "a" * 40
BASELINE = "b" * 40
RUN = "1230000000000"
VERSION = "0.1.0"


class DebianCandidate(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory(prefix="symul-debian-test-")
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.assets = self.root / "source/candidate/assets"
        (self.assets / "notices").mkdir(parents=True)
        self.command("build", self.root / "source", "--commit", COMMIT, "--baseline", BASELINE,
                     "--producer-run", RUN, "--version", VERSION, "--mode", "manual").check_returncode()
        build = receipt.read_json(self.assets / "build.json")
        for name in receipt.asset_names(build):
            (self.assets / name).write_text("SYNTHETIC FILE. No browser or executable.\n")
        (self.assets / "debian13-vm.log").write_text("\n".join((
            "SYNTHETIC LOG. No VM was launched.",
            "Debian GNU/Linux 13", "Linux x86_64", "AppArmor=Y",
            "guest-ordinary-account=1000", "vm-image-sha512=" + receipt.VM_IMAGE,
            receipt.sums(receipt.expected_assets(self.assets, build)).rstrip(),
            "fresh-candidate-start", f"Installed {COMMIT} synthetic",
            receipt.PASS_LINES[0], receipt.PASS_LINES[1], receipt.PASS_LINES[3],
            "fresh-candidate-pass", "upgrade-start", f"Installed {BASELINE} synthetic",
            f"Installed {COMMIT} synthetic", *receipt.PASS_LINES, "upgrade-pass", "",
        )))
        receipt.record(self.assets)

    def command(self, action, work, *args):
        return subprocess.run(["python3", "-BI", str(SCRIPT), action, "--work", str(work), *args],
                              cwd=REPO, capture_output=True, text=True, timeout=15)

    def pack(self, extra=None):
        path = self.root / "candidate.zip"
        with zipfile.ZipFile(path, "w") as artifact:
            for member in self.assets.rglob("*"):
                artifact.write(member, member.relative_to(self.assets).as_posix())
            if extra:
                artifact.writestr(extra, "unexpected")
        return path

    def verify(self, work, commit=COMMIT, run=RUN, version=VERSION, *args):
        return self.command("check", work, "--require-approved", "--commit", commit,
                            "--producer-run", run, "--version", version, *args)

    def reject(self, result, reason):
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn(reason, result.stderr)

    def test_valid_archive_passes(self):
        artifact = self.pack()
        result = self.verify(self.root / "extracted", COMMIT, RUN, VERSION, "--artifact-zip",
                             str(artifact), "--artifact-digest", "sha256:" + receipt.sha(artifact))
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_wrong_commit_run_and_version(self):
        for commit, run, version, reason in (
            ("c" * 40, RUN, VERSION, "approved main commit"),
            (COMMIT, "1230000000001", VERSION, "approved Actions run"),
            (COMMIT, RUN, "0.1.1", "approved version"),
        ):
            with self.subTest(reason=reason):
                self.reject(self.verify(self.root / "source", commit, run, version), reason)

    def test_bad_digest_and_unexpected_member_fail_before_extraction(self):
        artifact = self.pack(extra="../unexpected")
        destination = self.root / "extracted"
        for digest, reason in (
            ("sha256:" + "0" * 64, "Actions artifact SHA-256 does not match"),
            ("sha256:" + receipt.sha(artifact), "Unexpected Actions artifact archive contents"),
        ):
            self.reject(self.verify(destination, COMMIT, RUN, VERSION, "--artifact-zip", str(artifact),
                                    "--artifact-digest", digest), reason)
            self.assertFalse(destination.exists())

    def test_modified_bytes_fail_even_with_matching_archive_digest(self):
        (self.assets / "symul-launcher").write_text("tampered fixture")
        artifact = self.pack()
        self.reject(self.verify(self.root / "extracted", COMMIT, RUN, VERSION, "--artifact-zip", str(artifact),
                                "--artifact-digest", "sha256:" + receipt.sha(artifact)),
                    "Candidate SHA-256 manifest does not match")

    def test_expiry_and_rehearsal_fail(self):
        path = self.assets / "build.json"
        build = receipt.read_json(path)
        path.write_text(json.dumps(build | {"built_at": int(time.time()) - 120,
                                            "expires_at": int(time.time()) - 60}))
        self.reject(self.verify(self.root / "source"), "Expired or invalid candidate lifetime")
        path.write_text(json.dumps(build | {"mode": "rehearsal"}))
        self.reject(self.verify(self.root / "source"), "Draft staging requires a manually built candidate")


if __name__ == "__main__":
    unittest.main()
