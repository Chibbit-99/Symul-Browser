#!/usr/bin/python3 -I
"""Inert CLI tests for verify-linux-preview.py, using the #101 packager fixture.

Run as a regular user with a private, loader-safe home directory. The native
smoke mode is intentionally not invoked; these cases do not run bundled code.
"""

import gzip
import hashlib
import importlib.util
import os
import pathlib
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

SCRIPTS = pathlib.Path(__file__).resolve().parent
VERIFIER = SCRIPTS / "verify-linux-preview.py"
PACKAGER_TEST = SCRIPTS / "test-package-linux-preview.py"
# Load these trusted sibling sources without writing bytecode into the checkout.
sys.dont_write_bytecode = True


def load_sibling(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


packager_test = load_sibling("symul_packager_fixture", PACKAGER_TEST)
verifier = load_sibling("symul_staged_verifier", VERIFIER)


class VerifyArchiveTest(unittest.TestCase):
    def setUp(self):
        fixture = packager_test.ArchiveTest()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        self.receipt = fixture.meta
        completed = fixture.run_package()
        self.package_sha256, self.asset_name = completed.stdout.strip().split("  ")
        self.archive = fixture.output / self.asset_name
        self.scratch = pathlib.Path(self.enter_private_temporary_directory())
        self.fake = self.scratch / self.asset_name

    def enter_private_temporary_directory(self):
        temporary = tempfile.TemporaryDirectory(prefix=".symul-verifier-test-",
                                                dir=pathlib.Path.home())
        self.addCleanup(temporary.cleanup)
        return temporary.name

    def verify(self, *, archive=None, sha256=None, commit=None, error=None):
        archive = self.archive if archive is None else archive
        if sha256 is None:
            sha256 = (self.package_sha256 if archive == self.archive
                      else hashlib.sha256(archive.read_bytes()).hexdigest())
        completed = subprocess.run([
            sys.executable, "-I", str(VERIFIER), "--archive", str(archive),
            "--sha256", sha256, "--source-commit", commit or self.receipt["source_commit"],
            "--scratch-parent", str(self.scratch),
        ], check=False, capture_output=True, text=True, timeout=10)
        if error:
            self.assertEqual(completed.returncode, 1, completed)
            self.assertIn(error, completed.stderr)
            self.assertFalse(completed.stdout)
        else:
            self.assertEqual(completed.returncode, 0, completed)
            self.assertIn("without running any bundled code", completed.stdout)
            self.assertFalse(completed.stderr)
        self.assertEqual(list(self.scratch.glob("symul-portable-smoke-*")), [])

    def add_one(self, name, kind=tarfile.REGTYPE, fmt=tarfile.USTAR_FORMAT):
        with tarfile.open(self.fake, "w:gz", format=fmt) as tar:
            entry = tarfile.TarInfo(name)
            entry.type = kind
            tar.addfile(entry)

    def test_verifies_exact_synthetic_packager_output(self):
        self.verify()

    def test_rejects_outer_hash_mismatch(self):
        self.verify(sha256="a" * 64, error="Outer archive SHA-256 mismatch")

    def test_rejects_other_full_commit_with_same_filename_prefix(self):
        impostor = self.receipt["source_commit"][:12] + "a" * 28
        self.verify(commit=impostor, error="Manifest contradicts")

    def test_rejects_tar_symbolic_link_header(self):
        self.add_one(packager_test.STEM + "/cef/libcef.so", kind=tarfile.SYMTYPE)
        self.verify(archive=self.fake, error="Only ordinary USTAR")

    def test_rejects_pax_header_before_extended_payload(self):
        self.add_one(packager_test.STEM + "/" + "long" * 80, fmt=tarfile.PAX_FORMAT)
        self.verify(archive=self.fake, error="Only ordinary USTAR")

    def test_rejects_dotdot_under_expected_bundle_root(self):
        self.add_one(packager_test.STEM + "/cef/../escaped")
        self.verify(archive=self.fake, error="Unexpected payload member")

    def test_rejects_absolute_archive_member(self):
        self.add_one("/tmp/outside")
        self.verify(archive=self.fake, error="Unexpected archive root")

    def test_rejects_bytes_after_tar_end(self):
        raw = gzip.decompress(self.archive.read_bytes())
        self.fake.write_bytes(gzip.compress(raw + b"trailing data"))
        self.verify(archive=self.fake, error="unexpected trailing data")

    def test_rejects_payload_change_even_with_matching_outer_hash(self):
        raw = gzip.decompress(self.archive.read_bytes())
        changed = raw.replace(b"not a real runtime\n", b"not a bad runtime!\n", 1)
        self.assertNotEqual(raw, changed)
        self.assertEqual(len(raw), len(changed))
        self.fake.write_bytes(gzip.compress(changed))
        self.verify(archive=self.fake, error="Payload does not match")

    def test_rejects_truncated_gzip(self):
        self.fake.write_bytes(self.archive.read_bytes()[:-5])
        self.verify(archive=self.fake, error="Compressed file ended")

    def test_rejects_archive_symlink(self):
        self.fake.symlink_to(self.archive)
        self.verify(archive=self.fake, error="symbolic links")


class CheckedOutHarnessTest(unittest.TestCase):
    def test_reviewed_checkout_can_prepare_complete_harness_without_launching(self):
        # These are checked-out sources, not scripts supplied by an archive.
        with tempfile.TemporaryDirectory(prefix="symul-reviewed-harness-") as temp:
            root = pathlib.Path(temp)
            bundle = root / "bundle"
            bundle.mkdir(mode=0o700)
            launcher = bundle / verifier.ARCHIVED_LAUNCHER
            launcher.write_bytes((SCRIPTS / launcher.name).read_bytes())
            harness = verifier.prepare_trusted_harness(SCRIPTS, bundle, root)
            self.assertIn(
                b'source "$(dirname "$0")/linux-start-guide-fixture.sh"',
                (harness / "linux-smoke.sh").read_bytes(),
            )
            helper = harness / "linux-start-guide-fixture.sh"
            self.assertFalse(helper.is_symlink())
            self.assertEqual(helper.read_bytes(), (SCRIPTS / helper.name).read_bytes())
            server = harness / "native-browser-smoke-server.py"
            self.assertFalse(server.is_symlink())
            self.assertEqual(server.read_bytes(), (SCRIPTS / server.name).read_bytes())


class HarnessIntegrityTest(unittest.TestCase):
    """Only validate the prelaunch check, never even mock a successful process."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="symul-helper-integrity-")
        self.addCleanup(temp.cleanup)
        root = pathlib.Path(temp.name)
        self.source, self.bundle, self.work = (root / key for key in ("source", "bundle", "work"))
        for directory in (self.source, self.bundle, self.work):
            directory.mkdir(mode=0o700)
        self.launcher = self.bundle / verifier.ARCHIVED_LAUNCHER
        self.inputs = {}
        # Small intentionally nonexecutable fixture sources, not archived code.
        for name in verifier.HARNESS_SHA256:
            raw = f"synthetic helper {name}; must never run\n".encode("ascii")
            path = self.launcher if name == verifier.ARCHIVED_LAUNCHER else self.source / name
            path.write_bytes(raw)
            self.inputs[name] = raw
        patcher = mock.patch.object(verifier, "HARNESS_SHA256", {
            name: hashlib.sha256(raw).hexdigest() for name, raw in self.inputs.items()
        })
        patcher.start()
        self.addCleanup(patcher.stop)

    def assert_fails_before_native(self, message):
        with (
            mock.patch.object(verifier, "__file__", str(self.source / VERIFIER.name)),
            mock.patch.object(verifier.platform, "freedesktop_os_release",
                              return_value={"ID": "ubuntu", "VERSION_ID": "22.04"}),
            mock.patch.object(verifier.subprocess, "Popen",
                              side_effect=AssertionError("must not launch")) as launch,
            self.assertRaisesRegex(ValueError, message),
        ):
            verifier.native_smoke(self.bundle, self.work)
        launch.assert_not_called()
        self.assertFalse((self.work / "scripts").exists())

    def test_copies_exact_verified_bytes_but_does_not_launch(self):
        harness = verifier.prepare_trusted_harness(self.source, self.bundle, self.work)
        self.assertEqual({entry.name for entry in harness.iterdir()}, self.inputs.keys())
        for name, raw in self.inputs.items():
            target = harness / name
            self.assertEqual(target.read_bytes(), raw)
            self.assertEqual(target.is_symlink(), name == verifier.ARCHIVED_LAUNCHER)
        self.assertEqual((harness / verifier.ARCHIVED_LAUNCHER).resolve(), self.launcher)
        self.assertEqual(harness.stat().st_mode & 0o777, 0o700)

    def test_refuses_checkout_helper_digest_drift_before_launch(self):
        wrong = self.source / "linux-deck-paint.py"
        wrong.write_bytes(self.inputs[wrong.name] + b"modified")
        self.assert_fails_before_native("digest mismatch: linux-deck-paint.py")

    def test_identical_damaged_bundle_and_checkout_launchers_do_not_pass(self):
        wrong = self.inputs[self.launcher.name] + b"modified"
        self.launcher.write_bytes(wrong)
        (self.source / self.launcher.name).write_bytes(wrong)
        self.assert_fails_before_native("digest mismatch: run-linux-preview.sh")

    def test_refuses_symlink_even_to_bytes_with_the_expected_digest(self):
        helper = self.source / "linux-deck-paint.py"
        real = self.work / "real"
        helper.rename(real)
        helper.symlink_to(real)
        self.assert_fails_before_native("Missing or unsafe native smoke input: linux-deck-paint.py")

    def test_refuses_fifo_without_opening_a_native_session(self):
        helper = self.source / "linux-deck-paint.py"
        helper.unlink()
        os.mkfifo(helper, 0o600)
        self.assert_fails_before_native("Unsafe or oversized native smoke script: linux-deck-paint.py")

    def test_refuses_oversized_regular_script_before_launch(self):
        wrong = self.source / "linux-deck-paint.py"
        wrong.write_bytes(bytes(verifier.MAX_HARNESS_SCRIPT + 1))
        self.assert_fails_before_native("Unsafe or oversized native smoke script: linux-deck-paint.py")


if __name__ == "__main__":
    unittest.main()
