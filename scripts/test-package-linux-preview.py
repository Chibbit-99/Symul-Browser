#!/usr/bin/python3 -I
"""Exercise the portable archive CLI with inert synthetic bytes, never a browser."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("package-linux-preview.py")
STEM = "symul-0.1.0-preview.1-linux-x86_64-" + "0123456789ab"
CEF = "cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_linux64_minimal.tar.bz2"
SHA1 = "ec558d6b418d5e31c8ee630f53c3983128d1cbe0"
RUNTIME = (
    "archive.json", "libcef.so", "chrome-sandbox", "libvk_swiftshader.so",
    "libvulkan.so.1", "vk_swiftshader_icd.json", "v8_context_snapshot.bin",
    "chrome_100_percent.pak", "chrome_200_percent.pak", "resources.pak", "icudtl.dat",
    "locales/en-US.pak", "locales/en-GB.pak", "CREDITS.html",
)
NOTICES = ("Symul-LICENSE.txt", "CEF-LICENSE.txt", "RUST-DEPENDENCIES.txt")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_elf(path, machine=62):
    path.write_bytes(b"\x7fELF\x02\x01\x01" + bytes(9) + struct.pack("<HHI", 3, machine, 1))


@unittest.skipIf(os.getuid() == 0, "Packaging intentionally refuses root.")
class ArchiveTest(unittest.TestCase):
    def setUp(self):
        private = tempfile.TemporaryDirectory(prefix="symul-package-test-")
        self.addCleanup(private.cleanup)
        self.root = Path(private.name)
        self.runtime = self.root / "runtime"
        self.notices = self.root / "notices"
        self.output = self.root / "output"
        for folder in (self.runtime, self.runtime / "locales", self.notices, self.output):
            folder.mkdir(mode=0o700)
        self.app = self.root / "symul"
        self.launcher = self.root / "run-linux-preview.sh"
        self.receipt = self.root / "receipt.json"
        write_elf(self.app)
        self.launcher.write_text("#!/bin/sh\nexit 77\n", encoding="ascii")
        for executable in (self.app, self.launcher):
            executable.chmod(0o700)
        for name in RUNTIME:
            path = self.runtime / name
            if ".so" in name or name == "chrome-sandbox":
                write_elf(path)
            else:
                path.write_text("not a real runtime\n", encoding="ascii")
        (self.runtime / "chrome-sandbox").chmod(0o700)
        (self.runtime / "archive.json").write_text(
            json.dumps({"name": CEF, "type": "minimal", "sha1": SHA1}), encoding="ascii"
        )
        for name in NOTICES:
            (self.notices / name).write_text("fixture notice\n", encoding="ascii")
        # Unlisted files are not selected, even when an input tree has them.
        (self.runtime / "include").mkdir()
        (self.runtime / "profile-private.db").write_text("DO NOT PACKAGE\n", encoding="ascii")
        (self.runtime / "unlisted").symlink_to(self.app)
        self.meta = {
            "schema": 1, "version": "0.1.0-preview.1", "source_commit": "0123456789abcdef" * 2
            + "01234567", "source_date_epoch": 1760000000, "app_sha256": digest(self.app),
            "launcher_sha256": digest(self.launcher),
            "runtime": {name: digest(self.runtime / name) for name in RUNTIME},
            "notices": {name: digest(self.notices / name) for name in NOTICES},
        }

    def run_package(self, *, failure=None, alternate=None):
        self.receipt.write_text(json.dumps(self.meta), encoding="ascii")
        values = {"receipt": self.receipt, "binary": self.app, "launcher": self.launcher,
                  "runtime": self.runtime, "notices": self.notices, "output-dir": self.output}
        values.update(alternate or {})
        cmd = [sys.executable, "-I", str(SCRIPT)]
        for name, value in values.items():
            cmd += ["--" + name, str(value)]
        done = subprocess.run(cmd, text=True, capture_output=True, check=False, timeout=8)
        if failure:
            self.assertEqual(done.returncode, 1, done)
            self.assertIn(failure, done.stderr)
            self.assertFalse(done.stdout)
        else:
            self.assertEqual(done.returncode, 0, done)
            self.assertFalse(done.stderr)
        return done

    def test_archive_content_hashes_modes_and_reproducibility(self):
        completed = self.run_package()
        archive = self.output / (STEM + ".tar.gz")
        self.assertEqual(completed.stdout, f"{digest(archive)}  {archive.name}\n")
        with tarfile.open(archive) as tar:
            members = tar.getmembers()
            folders = {STEM + ("/" + p if p else "") for p in ("", "cef", "cef/locales", "notices")}
            payload = {"symul", "run-linux-preview.sh", *("cef/" + p for p in RUNTIME),
                       *("notices/" + p for p in NOTICES)}
            self.assertEqual({m.name for m in members}, folders | {
                STEM + "/" + p for p in payload | {"MANIFEST.json"}
            })
            def content(name):
                with tar.extractfile(STEM + "/" + name) as stream:
                    return stream.read()

            manifest = json.loads(content("MANIFEST.json"))
            self.assertEqual(set(manifest["files"]), payload)
            self.assertEqual(manifest["source_commit"], self.meta["source_commit"])
            for item in members:
                self.assertEqual((item.uid, item.gid, item.mtime), (0, 0, 1760000000))
                self.assertFalse(item.issym() or item.islnk() or item.pax_headers)
                short = item.name.removeprefix(STEM + "/")
                executable = short in {"symul", "run-linux-preview.sh", "cef/chrome-sandbox"}
                self.assertEqual(item.mode, 0o755 if executable or item.isdir() else 0o644)
                if short in payload:
                    raw = content(short)
                    self.assertEqual(manifest["files"][short]["sha256"],
                                     hashlib.sha256(raw).hexdigest())
                    self.assertEqual(manifest["files"][short]["bytes"], len(raw))
        second = self.root / "second"
        second.mkdir()
        for path in (self.app, self.runtime / "libcef.so", self.launcher, self.receipt):
            os.utime(path, (1769123456, 1769123456))
        self.run_package(alternate={"output-dir": second})
        self.assertEqual(archive.read_bytes(), (second / archive.name).read_bytes())

    def test_never_overwrites_existing_file_or_dead_symlink(self):
        target = self.output / (STEM + ".tar.gz")
        target.write_bytes(b"leave existing bytes")
        self.run_package(failure="destination already exists")
        self.assertEqual(target.read_bytes(), b"leave existing bytes")
        target.unlink()
        target.symlink_to(self.root / "not-created")
        self.run_package(failure="destination already exists")
        self.assertTrue(target.is_symlink())
        self.assertFalse((self.root / "not-created").exists())

    def test_refuses_linked_inputs_and_output_directory(self):
        library = self.runtime / "libcef.so"
        real = self.root / "real.so"
        shutil.move(library, real)
        library.symlink_to(real)
        self.run_package(failure="symbolic links")
        library.unlink()
        os.link(real, library)
        self.run_package(failure="singly linked")
        library.unlink()
        shutil.move(real, library)
        shortcut = self.root / "output-link"
        shortcut.symlink_to(self.output, target_is_directory=True)
        self.run_package(failure="Not a directory", alternate={"output-dir": shortcut})
        self.assertEqual(list(self.output.iterdir()), [])

    def test_refuses_hash_metadata_and_input_mode_mismatch(self):
        original = (self.runtime / "resources.pak").read_bytes()
        (self.runtime / "resources.pak").write_bytes(b"drift")
        self.run_package(failure="SHA-256 or file size mismatch")
        (self.runtime / "resources.pak").write_bytes(original)
        archive = self.runtime / "archive.json"
        archive.write_text(json.dumps({"name": CEF, "type": "minimal", "sha1": "wrong"}))
        self.meta["runtime"]["archive.json"] = digest(archive)
        self.run_package(failure="Wrong pinned CEF archive receipt")
        archive.write_text(json.dumps({"name": CEF, "type": "minimal", "sha1": SHA1}))
        self.meta["runtime"]["archive.json"] = digest(archive)
        write_elf(self.app, machine=183)
        self.meta["app_sha256"] = digest(self.app)
        self.run_package(failure="x86-64 Linux ELF")
        write_elf(self.app)
        self.meta["app_sha256"] = digest(self.app)
        (self.runtime / "libcef.so").chmod(0o666)
        self.run_package(failure="unsafe modes")
        self.assertEqual(list(self.output.iterdir()), [])

    def test_refuses_unapproved_members_and_missing_notices(self):
        self.meta["runtime"]["locales/../secret.pak"] = self.meta["app_sha256"]
        self.run_package(failure="unapproved runtime path")
        del self.meta["runtime"]["locales/../secret.pak"]
        del self.meta["notices"]["CEF-LICENSE.txt"]
        self.run_package(failure="reviewed Symul, CEF and Rust notices")
        self.assertEqual(list(self.output.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
