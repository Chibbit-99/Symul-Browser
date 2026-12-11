#!/usr/bin/python3 -I
"""Verify candidate construction/extraction; all app and CEF bytes are inert stubs."""
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tarfile
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parent
BUILDER = SCRIPTS / "build-ubuntu-managed-deb.py"
PACKAGE = runpy.run_path(str(BUILDER))
COMMIT = "1234567890abcdef1234567890abcdef12345678"
ARCHIVE = "1" * 64
BINARY = f"/usr/lib/symul/versions/{COMMIT}/symul"
CEF = f"/usr/lib/symul/versions/{COMMIT}/cef/libcef.so"
LABEL = f"symul-managed-{COMMIT}"
POLICY = f"profile {LABEL} {BINARY} flags=(enforce) {{\n  userns,\n}}\n".encode()


def shasum(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def dependency_data(**updates):
    base = {"schema": 1, "ubuntu": "26.04", "archive_sha256": ARCHIVE,
            "depends": ["libc6 (>= 2.42)", "libnss3"]}
    base.update(updates)
    return json.dumps(base).encode()


class PureContract(unittest.TestCase):
    def test_exact_approved_target_dependency_file(self):
        self.assertEqual(PACKAGE["dependency_fields"](dependency_data(), "26.04", ARCHIVE),
                         "apparmor, libc6 (>= 2.42), libnss3")

    def test_unbound_or_injected_dependency_receipts_never_render(self):
        for overrides in ({"ubuntu": "24.04"}, {"archive_sha256": "2"*64}, {"schema": True},
                          {"depends": ["libnss3"]}, {"depends": ["libc6", "libc6 (>= 2)"]},
                          {"depends": ["libc6", "symul-ubuntu-managed"]},
                          {"depends": ["libc6", "libnss3\nReplaces: existing-browser"]},
                          {"depends": ["libc6", "libfoo | libbar"]}):
            with self.subTest(overrides=overrides), self.assertRaises(ValueError):
                PACKAGE["dependency_fields"](dependency_data(**overrides), "26.04", ARCHIVE)

    def test_only_stable_or_exact_test_suffix_and_same_target_version_order(self):
        for target in ("24.04", "26.04"):
            version = PACKAGE["managed_version"]
            self.assertEqual(version("0.1.0-test", target), f"0.1.0~test-1~ubuntu{target}")
            subprocess.run(["/usr/bin/dpkg", "--compare-versions",
                            version("0.1.0-test", target), "lt", version("0.1.0", target)],
                           check=True)
        for refused in ("0.1.0-rc.1", "0.1.0-beta", "0.1.0-test.1", "00.1.0", "0.1.0~test"):
            with self.subTest(version=refused), self.assertRaises(ValueError):
                PACKAGE["managed_version"](refused, "26.04")

    def test_only_exact_enforced_profile_attachment(self):
        PACKAGE["policy_attachment"](POLICY, LABEL, BINARY)
        for change in (POLICY.replace(COMMIT.encode()+b"/", b"*/"),
                       POLICY.replace(b"(enforce)", b"(unconfined)"),
                       POLICY.replace(b"(enforce)", b"(complain)"),
                       POLICY.replace(b"userns", b"network"),
                       POLICY + b"profile unrelated /usr/bin/unrelated {\n}\n"):
            with self.subTest(policy=change), self.assertRaises(ValueError):
                PACKAGE["policy_attachment"](change, LABEL, BINARY)

    def test_narrow_app_specific_maintainer_hooks_parse_as_shell(self):
        hooks = PACKAGE["activation_hooks"](LABEL, "b"*64, "26.04")
        for hook in hooks:
            self.assertNotIn(b"systemctl", hook)
            self.assertNotIn(b"sysctl", hook)
            self.assertNotIn(b"--no-sandbox", hook)
            self.assertNotIn(b"setuid", hook)
            subprocess.run(["/bin/sh", "-n"], input=hook, check=True)
        self.assertIn(b'VERSION_ID="26.04"', hooks[0])
        self.assertIn(b"reboot before reinstall", hooks[0])
        self.assertIn(b'apparmor_parser --add --skip-cache "$conf"', hooks[1])
        self.assertIn(b"unconfigured cohort is not sealed", hooks[1])
        self.assertLess(hooks[1].index(b"apparmor_parser --add"),
                        hooks[1].rindex(b"open_cohort"))
        self.assertIn(b'upgrade|failed-upgrade|deconfigure)', hooks[2])
        self.assertIn(b'close all managed Symul Browser windows', hooks[2])
        self.assertLess(hooks[2].index(b"\ndie_if_managed_active\n"),
                        hooks[2].index(b"chmod 0700 --"))
        self.assertIn(b"retained for safety until reboot", hooks[3])
        self.assertIn(b'managed executable remains on disk', hooks[3])
        for hook in hooks:
            self.assertNotIn(b"apparmor_parser --remove", hook)
            self.assertNotIn(b"apparmor_parser --replace", hook)
            self.assertNotIn(b"kill ", hook)

    def test_distinct_desktop_without_default_browser_or_flags(self):
        desktop = PACKAGE["DESKTOP"]
        self.assertIn("\nExec=/usr/bin/symul-managed\n", desktop)
        self.assertIn("\nTerminal=false\n", desktop)
        self.assertNotIn("MimeType", desktop)
        self.assertNotIn("DBusActivatable", desktop)
        self.assertNotIn(".local", desktop)


class PackageEnvelope(unittest.TestCase):
    def setUp(self):
        # Access to an ordinary-user-owned path (not /tmp) is an existing verifier gate.
        self.temp = tempfile.TemporaryDirectory(prefix=".symul-managed-fixture-", dir=Path.home())
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.launcher = self.root / "launcher"
        self.lib = self.root / "libfixture.so"
        stub = f"""
            #include <stdio.h>
            int main(void) {{
                puts("{BINARY}");
                puts("{CEF}");
                return 77;
            }}
        """.encode()
        self.gcc(self.launcher, stub, "-static")
        self.gcc(self.lib, b"int inert(void) { return 1; }\n", "-shared", "-fPIC")
        self.policy = self.root / "approved.profile"
        self.policy.write_bytes(POLICY)
        self.open_archive("1.2.3")
        self.audit = self.root / "target-audit.json"
        self.audit.write_bytes(dependency_data(archive_sha256=shasum(self.tar)))
        self.deb = self.root / "candidate.deb"

    def gcc(self, path, source, *flags):
        subprocess.run(["/usr/bin/gcc", "-x", "c", *flags, "-o", str(path), "-"],
                       input=source, check=True, env={**os.environ, "TMPDIR": str(self.root)})

    def open_archive(self, version):
        self.stem = f"symul-{version}-linux-x86_64-{COMMIT[:12]}"
        self.tar = self.root / (self.stem + ".tar.gz")
        self.make_archive(version)

    def make_archive(self, version):
        verifier = runpy.run_path(str(SCRIPTS / "verify-linux-preview.py"))
        files = {}
        for name in verifier["REQUIRED_FILES"]:
            if name in ("symul", "cef/chrome-sandbox"):
                files[name] = self.launcher.read_bytes()
            elif ".so" in name:
                files[name] = self.lib.read_bytes()
            elif name == "cef/archive.json":
                files[name] = json.dumps({"type": "minimal", "name": verifier["CEF"],
                                          "sha1": verifier["CEF_SHA1"]}).encode()
            else:
                files[name] = f"Inert fixture: {name}\n".encode()
        epoch = 1760000000
        executables = verifier["EXECUTABLES"]
        manifest = {"schema": 1, "platform": "linux-x86_64", "version": version,
                    "source_commit": COMMIT, "source_date_epoch": epoch,
                    "cef_archive": verifier["CEF"], "cef_catalog_sha1": verifier["CEF_SHA1"],
                    "files": {name: {"sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data),
                                     "mode": "755" if name in executables else "644"}
                              for name, data in files.items()}}
        files["MANIFEST.json"] = json.dumps(manifest).encode()
        with tarfile.open(self.tar, "w:gz", format=tarfile.USTAR_FORMAT) as archive:
            for name in ("", "cef", "cef/locales", "notices"):
                info = tarfile.TarInfo(self.stem + ("/"+name if name else ""))
                info.type, info.mode, info.mtime = tarfile.DIRTYPE, 0o755, epoch
                archive.addfile(info)
            for name, data in sorted(files.items()):
                info = tarfile.TarInfo(self.stem + "/" + name)
                info.size, info.mtime = len(data), epoch
                info.mode = 0o755 if name in executables else 0o644
                archive.addfile(info, io.BytesIO(data))

    def build(self, **overrides):
        opts = {"archive": self.tar, "sha256": shasum(self.tar), "source-commit": COMMIT,
                "scratch-parent": self.root, "launcher": self.launcher,
                "launcher-sha256": shasum(self.launcher), "apparmor-profile": self.policy,
                "apparmor-sha256": shasum(self.policy), "depends-audited": self.audit,
                "depends-sha256": shasum(self.audit), "output": self.deb, "ubuntu": "26.04"}
        opts.update(overrides)
        arguments = [word for key, value in opts.items() for word in ("--"+key, str(value))]
        return subprocess.run([sys.executable, "-I", str(BUILDER), *arguments],
                              capture_output=True, text=True, timeout=60)

    def dpkg(self, *options):
        return subprocess.check_output(["/usr/bin/dpkg-deb", *map(str, options)])

    def test_real_dpkg_build_and_extract_without_loading_profile_or_bundled_code(self):
        result = self.build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("no package was installed or policy loaded", result.stdout)
        receipt = json.loads(self.deb.with_suffix(".receipt.json").read_bytes())
        self.assertEqual(receipt["status"], "candidate-unverified-install")
        self.assertEqual(receipt["package_sha256"], shasum(self.deb))
        self.assertEqual(receipt["apparmor_label"], LABEL)
        self.assertEqual(receipt["browser"], BINARY)
        self.assertEqual(receipt["cef_library"], CEF)
        self.assertEqual(receipt["desktop_id"], "org.symul.ManagedBrowser.desktop")
        result = self.dpkg("-f", self.deb, "Package", "Version", "Architecture", "Depends").decode()
        self.assertIn("Package: symul-ubuntu-managed", result)
        self.assertIn("Version: 1.2.3-1~ubuntu26.04", result)
        self.assertIn("Architecture: amd64", result)
        with tarfile.open(fileobj=io.BytesIO(self.dpkg("--fsys-tarfile", self.deb))) as archive:
            paths = {}
            for info in archive:
                if info.name.removeprefix("./").rstrip("/") == BINARY[1:].rsplit("/", 1)[0]:
                    self.assertTrue(info.isdir())
                    self.assertEqual((info.uid, info.gid, info.mode), (0, 0, 0o700))
                else:
                    self.assertIn((info.uid, info.gid, info.mode), ((0, 0, 0o644), (0, 0, 0o755)))
                self.assertTrue(info.isdir() or info.isreg())
                if info.isreg():
                    paths[info.name.removeprefix("./")] = archive.extractfile(info).read()
        self.assertEqual(paths[BINARY[1:]], self.launcher.read_bytes())
        self.assertEqual(paths[CEF[1:]], self.lib.read_bytes())
        self.assertIn("usr/share/doc/symul-ubuntu-managed/copyright", paths)
        self.assertIn("usr/share/applications/org.symul.ManagedBrowser.desktop", paths)
        self.assertEqual(paths["usr/share/symul-ubuntu-managed/apparmor.policy"], POLICY)
        self.assertFalse(any("run-linux-preview.sh" in p or p.startswith(("home/", "etc/"))
                             for p in paths))
        with tarfile.open(fileobj=io.BytesIO(self.dpkg("--ctrl-tarfile", self.deb))) as control:
            self.assertEqual({p.name.removeprefix("./") for p in control if p.isreg()},
                             {"control", "preinst", "postinst", "prerm", "postrm"})
        self.assertNotEqual(self.build().returncode, 0)

    def test_refuses_exact_executable_and_scoped_label_in_synthetic_proc(self):
        generated = PACKAGE["activation_hooks"](LABEL, "a"*64, "26.04")[2].decode()
        proc = self.root / "proc"
        (proc / "self").mkdir(parents=True)
        (proc / "self/status").write_text("synthetic status")
        task = proc / "301"
        (task / "attr/apparmor").mkdir(parents=True)
        attr = task / "attr/apparmor/current"
        probe = task / "exe"
        # This private executable fixture changes only what the hook can see.
        # No synthetic path is a production flag or usable by a packaged hook.
        generated = (generated.replace("/proc/", f"{proc}/")
                     .replace("/var/lib/symul-ubuntu-managed", f"{self.root}/absent-state")
                     .replace("/etc/apparmor.d/symul-ubuntu-managed", f"{self.root}/absent-policy")
                     .replace(f"cohort={BINARY.rsplit('/', 1)[0]}", f"cohort={self.root}/absent-cohort"))
        def removal():
            return subprocess.run(["/bin/sh", "-s", "remove"], input=generated, text=True,
                                  capture_output=True, timeout=10)
        probe.symlink_to(BINARY)
        fail = removal()
        self.assertEqual(fail.returncode, 1)
        self.assertIn("close all managed Symul Browser windows before removal", fail.stderr)
        probe.unlink()
        attr.write_text(f"{LABEL}//renderer (enforce)")
        fail = removal()
        self.assertEqual(fail.returncode, 1)
        self.assertIn("close all managed Symul Browser windows before removal", fail.stderr)
        attr.write_text(f"{LABEL}-unrelated (enforce)")
        self.assertEqual(removal().returncode, 0)

    def test_exact_shared_test_archive_builds_without_renaming_or_repacking_the_input(self):
        self.open_archive("0.1.0-test")
        original_pin = shasum(self.tar)
        self.audit.write_bytes(dependency_data(archive_sha256=original_pin))
        result = self.build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.tar.name, f"symul-0.1.0-test-linux-x86_64-{COMMIT[:12]}.tar.gz")
        self.assertEqual(shasum(self.tar), original_pin)
        self.assertEqual(self.dpkg("-f", self.deb, "Version").decode().strip(),
                         "0.1.0~test-1~ubuntu26.04")

    def test_rejects_untrusted_assets_or_wrong_abi_target_without_output(self):
        rows = [{"sha256": "b"*64}, {"launcher-sha256": "b"*64},
                {"apparmor-sha256": "b"*64}, {"ubuntu": "24.04"}]
        for row in rows:
            with self.subTest(options=row):
                self.assertNotEqual(self.build(**row).returncode, 0)
                self.assertFalse(self.deb.exists())

    def test_rejects_a_dynamically_linked_launcher_even_with_approved_bytes(self):
        elf = self.root / "dynamic"
        stub = f"""
            #include <stdio.h>
            int main(void) {{
                puts("{BINARY}");
                puts("{CEF}");
                return 73;
            }}
        """.encode()
        self.gcc(elf, stub)
        fail = self.build(**{"launcher": elf, "launcher-sha256": shasum(elf)})
        self.assertNotEqual(fail.returncode, 0)
        self.assertIn("must not contain an ELF interpreter", fail.stderr)
        self.assertFalse(self.deb.exists())


if __name__ == "__main__":
    unittest.main()
