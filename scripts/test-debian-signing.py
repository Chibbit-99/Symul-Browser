#!/usr/bin/env python3
"""Exercise signing using only synthetic assets and a disposable keyring."""

import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest


REPO = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("receipt", REPO / "scripts/debian-candidate-receipt.py")
receipt = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(receipt)
COMMIT = "a" * 40
BASELINE = "b" * 40
RUN = "1230000000000"
VERSION = "0.1.0"


class DebianSigning(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = tempfile.TemporaryDirectory(prefix="symul-synthetic-", dir="/tmp")
        cls.addClassCleanup(directory.cleanup)
        cls.root = Path(directory.name)
        keyring = cls.root / "keys"
        keyring.mkdir(mode=0o700)
        cls.env = os.environ | {"GNUPGHOME": str(keyring), "TMPDIR": str(cls.root)}
        cls.addClassCleanup(subprocess.run, ["gpgconf", "--homedir", str(keyring), "--kill", "all"],
                            check=True, env=cls.env)
        cls.gpg = ("gpg", "--batch", "--pinentry-mode", "loopback", "--passphrase", "")
        cls.run_ok(*cls.gpg, "--quick-generate-key", "Synthetic test <synthetic@example.invalid>",
                   "ed25519", "sign", "1d")
        keys = cls.run_ok(*cls.gpg, "--with-colons", "--list-secret-keys")
        cls.fingerprint = next(line.split(":")[9] for line in keys.splitlines() if line.startswith("fpr:"))
        cls.valid = cls.fixture("valid", "manual")
        cls.handoff = cls.root / "handoff"
        cls.run_ok("bash", "scripts/sign-debian-candidate-handoff.sh",
                   str(cls.valid), COMMIT, RUN, VERSION, cls.fingerprint, str(cls.handoff))
        cls.public = cls.handoff / "debian-release-public.asc"
        for sig in ("install.sh.asc", "SHA256SUMS.asc"):
            shutil.copyfile(cls.handoff / sig, cls.assets(cls.valid) / sig)

    @classmethod
    def run_command(cls, *args):
        return subprocess.run(args, cwd=REPO, env=cls.env, capture_output=True, text=True, timeout=20)

    @classmethod
    def run_ok(cls, *args):
        result = cls.run_command(*args)
        if result.returncode:
            raise RuntimeError(result.stdout + result.stderr)
        return result.stdout

    @staticmethod
    def assets(work):
        return work / "candidate/assets"

    @classmethod
    def fixture(cls, name, mode):
        work = cls.root / name
        assets = cls.assets(work)
        (assets / "notices").mkdir(parents=True)
        cls.run_ok("python3", "-BI", "scripts/debian-candidate-receipt.py", "build", "--work", str(work),
                   "--commit", COMMIT, "--baseline", BASELINE, "--version", VERSION,
                   "--producer-run", RUN, "--mode", mode)
        build = receipt.read_json(assets / "build.json")
        for name in receipt.asset_names(build):
            (assets / name).write_text("SYNTHETIC ONLY. No executable, browser, or test evidence.\n")
        (assets / "debian13-vm.log").write_text("\n".join((
            "SYNTHETIC ONLY. This log was not produced by a VM.",
            "Debian GNU/Linux 13", "Linux x86_64", "AppArmor=Y", "guest-ordinary-account=1000",
            "vm-image-sha512=" + receipt.VM_IMAGE,
            receipt.sums(receipt.expected_assets(assets, build)).rstrip(),
            "fresh-candidate-start", f"Installed {COMMIT} synthetic",
            receipt.PASS_LINES[0], receipt.PASS_LINES[1], receipt.PASS_LINES[3],
            "fresh-candidate-pass", "upgrade-start", f"Installed {BASELINE} synthetic",
            f"Installed {COMMIT} synthetic", *receipt.PASS_LINES, "upgrade-pass", "",
        )))
        receipt.record(assets)
        return work

    def verify(self, work, commit=COMMIT, run=RUN, version=VERSION, fingerprint=None):
        return self.run_command("bash", "scripts/debian-publisher-dry-run.sh", str(work), "--signed",
                                commit, run, version, str(self.public), fingerprint or self.fingerprint)

    def reject(self, result, reason):
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn(reason, result.stderr)

    def test_valid_and_wrong_fingerprint(self):
        good = self.verify(self.valid)
        self.assertEqual(good.returncode, 0, good.stderr)
        self.reject(self.verify(self.valid, fingerprint="C" * 40), "Unexpected OpenPGP primary fingerprint")

    def test_independently_recorded_identity_is_required_by_both_commands(self):
        for commit, run, version, reason in (
            ("c" * 40, RUN, VERSION, "approved main commit"),
            (COMMIT, "1230000000001", VERSION, "approved Actions run"),
            (COMMIT, RUN, "0.1.1", "approved version"),
            ("", "", "", "--require-approved needs"),
        ):
            with self.subTest(reason=reason):
                self.reject(self.verify(self.valid, commit, run, version), reason)
                output = self.root / "must-not-sign"
                signing = self.run_command("bash", "scripts/sign-debian-candidate-handoff.sh",
                                           str(self.valid), commit, run, version, self.fingerprint, str(output))
                self.reject(signing, reason)
                self.assertFalse(output.exists())

    def test_tampering_and_expiry(self):
        changed = self.root / "changed"
        shutil.copytree(self.valid, changed)
        (self.assets(changed) / "symul-launcher").write_text("SYNTHETIC edit")
        self.reject(self.verify(changed), "Candidate SHA-256 manifest does not match")

        expired = self.root / "expired"
        shutil.copytree(self.valid, expired)
        expired_assets = self.assets(expired)
        build = receipt.read_json(expired_assets / "build.json")
        build.update(built_at=int(time.time()) - 120, expires_at=int(time.time()) - 60)
        (expired_assets / "build.json").write_text(json.dumps(build))
        manifest = expired_assets / "SHA256SUMS"
        inventory = {line.split("  ", 1)[1]: line.split("  ", 1)[0] for line in manifest.read_text().splitlines()}
        inventory["build.json"] = receipt.sha(expired_assets / "build.json")
        manifest.write_text(receipt.sums(inventory))
        (expired_assets / "SHA256SUMS.asc").unlink()
        self.run_ok(*self.gpg, "--armor", "--detach-sign", str(manifest))
        self.reject(self.verify(expired), "Expired or invalid candidate lifetime")

    def test_rehearsal_with_valid_signatures_still_rejected(self):
        rehearsal = self.fixture("rehearsal", "rehearsal")
        for name in ("install.sh", "SHA256SUMS"):
            self.run_ok(*self.gpg, "--armor", "--detach-sign", str(self.assets(rehearsal) / name))
        self.reject(self.verify(rehearsal), "Signing requires a manually built candidate")


if __name__ == "__main__":
    unittest.main()
