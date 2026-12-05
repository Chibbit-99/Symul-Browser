#!/usr/bin/env python3
"""Bounded tests for the detached Windows delay-link overlay and PE policy."""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

HELPER = Path(__file__).with_name("windows-delay-link-probe.py")
EXPECTED_AUDIT_FIXTURE = "b4f9b238d81306b5f6d022c6de604a84d4f8fd51"


class TestDelayLinkDiagnostic(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="symul-delay-link-probe-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.dll = self.root / "synthetic.dll"

    def cli(self, *args):
        return subprocess.run(
            [sys.executable, str(HELPER), *map(str, args)],
            capture_output=True, text=True, timeout=10,
        )

    def rejected(self, result, evidence):
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(evidence, result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_source_overlay_changes_only_the_entry_point_prefix(self):
        output = self.root / "fresh"
        run = self.cli("stage", self.client_crate, output)
        self.assertEqual(run.returncode, 0, run.stderr)
        for name in ("Cargo.toml", "Cargo.lock"):
            original = (self.client_crate / name).read_bytes().replace(b"\r\n", b"\n")
            self.assertEqual((output / name).read_bytes(), original)
        source = (output / "src/lib.rs").read_text(encoding="utf-8")
        original = (self.client_crate / "src/lib.rs").read_text(encoding="utf-8")
        self.assertEqual(source.count('unsafe(export_name = "RunWinMain")'), 1)
        self.assertIn("    pub extern \"C\" fn blocked_delay_link_probe(", source)
        self.assertIn("std::hint::black_box(delay_link_fixture_body as *const ());\n        74",
                      source)
        self.assertIn('    unsafe extern "C" fn delay_link_fixture_body(', source)
        self.assertNotIn("pub unsafe extern \"C\" fn delay_link_fixture_body(", source)
        self.assertEqual(source.count("delay_link_fixture_body("), 1)
        self.assertEqual(
            source.replace(self.entry_patch["DIAGNOSTIC"], self.entry_patch["ORIGINAL"], 1),
            original,
        )
        self.rejected(self.cli("stage", self.client_crate, output), "diagnostic output already exists")

    def test_wrong_client_source_fails_before_output(self):
        fake = self.root / "changed"
        fake.mkdir()
        (fake / "Cargo.toml").write_text("# not the audited client", encoding="utf-8")
        dest = self.root / "out"
        self.rejected(self.cli("stage", fake, dest), "reviewed source blob mismatch")
        self.assertFalse(dest.exists())

    def test_synthetic_delay_descriptor_passes_static_gate(self):
        self.dll.write_bytes(self.fixture["example"](delay=(b"LIBCEF.DLL",)))
        result = self.cli("check", self.auditor, self.dll)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Required delayed libcef.dll and no eager direct import", result.stdout)
        self.assertIn("No loader, signer, launch, or sandbox proof", result.stdout)

    def test_absence_or_noncanonical_suffix_is_not_success(self):
        for delay in ((), (b"USER32.dll",), (b"LIBCEF",)):
            with self.subTest(delay=delay):
                self.dll.write_bytes(self.fixture["example"](delay=delay))
                self.rejected(self.cli("check", self.auditor, self.dll),
                              "no demonstrated delayed libcef.dll descriptor")

    def test_eager_import_is_still_rejected_if_delay_descriptor_exists(self):
        self.dll.write_bytes(self.fixture["example"](eager=(b"LIBCEF.dll",),
                                                     delay=(b"libcef.dll",)))
        self.rejected(self.cli("check", self.auditor, self.dll), "eager libcef.dll import")

    def test_extra_ordinal_export_is_rejected(self):
        data = self.fixture["example"](delay=(b"libcef.dll",))
        self.fixture["put"](data, self.fixture["DATA_FILE"] + 20, "I", 2)
        self.dll.write_bytes(data)
        self.rejected(self.cli("check", self.auditor, self.dll),
                      "only the inert RunWinMain export")

    def test_wrong_auditor_is_not_executed(self):
        bad = self.root / "other.py"
        bad.write_text("raise SystemExit('must not execute')\n", encoding="utf-8")
        self.rejected(self.cli("check", bad, self.dll), "reviewed source blob mismatch")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client_crate", type=Path)
    parser.add_argument("auditor_dir", type=Path)
    args = parser.parse_args()
    task = TestDelayLinkDiagnostic
    task.client_crate = args.client_crate.resolve()
    task.auditor = args.auditor_dir.resolve() / "windows-pe-import-audit.py"
    task.entry_patch = {"__name__": "_delay_link_probe_test"}
    exec(compile(HELPER.read_bytes(), str(HELPER), "exec"), task.entry_patch)
    fixture_path = args.auditor_dir.resolve() / "test-windows-pe-import-audit.py"
    fixture_code = task.entry_patch["read_source"](fixture_path, EXPECTED_AUDIT_FIXTURE)
    task.fixture = {"__name__": "_reviewed_pe_fixture", "__file__": str(fixture_path)}
    exec(compile(fixture_code, str(fixture_path), "exec"), task.fixture)
    del task  # Unittest discovers classes by each module-level name.
    unittest.main(argv=[sys.argv[0]])
