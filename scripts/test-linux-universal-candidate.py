#!/usr/bin/env python3
"""Synthetic program-entry checks; no packages, network, credentials, or publishing."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import zipfile

TOOL = Path(__file__).with_name("linux-universal-candidate.py")
COMMIT = "a" * 40
VERSION = "0.1.0"
LABEL = "symul-managed-" + COMMIT
APP = "Symul-Launcher-x86_64.AppImage"
PROOF = "launcher-appimage.json"
DISTROS = ("24.04", "26.04")
APPIMAGE_GUESTS = {
    "debian-13": ("57c43b80ddfa1d097bbc97d4cade1b13e6804bbd292e529354a5abe492e43a4f9b215f38ec6229cd517621caa2970fba7905a3df5b7869de26faa42e5ad77795", None, None),
    "ubuntu-24.04": (None, "04e8f2461a16a44e78a370284471f29616cdd9baf1893df25807b71f985b6c94", "D2EB44626FDDC30B513D5BB71A5D6C4C7DB87C81"),
    "ubuntu-26.04": (None, "28e6cfe70a195c262710462f8047639f7948b48adcb4a3f1417fe1a53850ab6d", "D2EB44626FDDC30B513D5BB71A5D6C4C7DB87C81"),
}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def encode(data):
    return json.dumps(data, sort_keys=True, separators=(",", ":")).encode()


class Candidate(unittest.TestCase):
    def run_case(self, *, mode="prerelease", mutation=None, phrase=None):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp)
            assets = work / "debian"
            assets.mkdir()
            (assets / "install.sh").write_text("synthetic approved Debian installer\n")
            bins = {}
            for distro in DISTROS:
                package = f"symul-{VERSION}-ubuntu-{distro}-amd64.deb"
                producer_name = f"ubuntu-{distro}-producer.json"
                native_name = f"ubuntu-{distro}-acceptance.json"
                deb = b"!<arch>\nsynthetic-not-a-real-package"
                version = VERSION + ("" if mode == "release" else "~test")
                producer = dict(schema=1, status="candidate-unverified-install",
                                package="symul-ubuntu-managed", ubuntu=distro, architecture="amd64",
                                dpkg_version=f"{version}-1~ubuntu{distro}", source_commit=COMMIT,
                                package_sha256=sha(deb), package_size=len(deb), apparmor_label=LABEL,
                                desktop_id="org.symul.ManagedBrowser.desktop")
                browser = dict(uid=1000, filters=0, user_ns="user:[1]", pid_ns="pid:[1]")
                renderer = dict(uid=1000, filters=1, user_ns="user:[2]", pid_ns="pid:[2]",
                                seccomp=2, no_new_privs=1, label=LABEL + " (enforce)")
                witness = dict(profile=LABEL,
                               kernel_policy=dict(apparmor_enabled="Y", restricted_userns="1", kernel_userns="1"),
                               renderer_role_proof=dict(scope="owned-loopback-dedicated-worker", stages=[0, 1, 3, 0]),
                               browser=browser, renderer=renderer)
                native = dict(schema="symul-ubuntu-managed/1", commit=COMMIT, candidate_sha256=sha(deb),
                              candidate_receipt_sha256=sha(encode(producer)),
                              clean_ubuntu_server_vm=dict(distro=distro), shared_ordinary_profile=True,
                              cookie_reopen=True, package_removed_profile_preserved=True,
                              graphical_install_authentication_tested=False,
                              package_lifecycle=dict.fromkeys((
                                  "unpacked_cohort_root_only", "live_removal_refused_same_browser_responsive",
                                  "same_boot_policy_retained", "same_boot_reinstall_refused",
                                  "reboot_managed_policy_absent_stock_policy_preserved",
                              ), True),
                              launches=[dict(launch=phase, real_js=True, shutdown=True,
                                             actual_desktop_entry=producer["desktop_id"], witness=witness,
                                             live_removal_refused_same_browser_responsive=phase == "reopen")
                                        for phase in ("first", "reopen")])
                if distro == "26.04":
                    if mutation == "commit":
                        native["commit"] = "b" * 40
                    if mutation == "receipt":
                        native["candidate_receipt_sha256"] = "b" * 64
                    if mutation == "cookie":
                        native["cookie_reopen"] = False
                    if mutation == "seccomp":
                        renderer["no_new_privs"] = 0
                    if mutation == "binary":
                        deb += b"x"
                    if mutation == "traversal":
                        package = "../" + package
                    if mutation == "dupe":
                        producer_name = native_name
                bins[f"ubuntu-{distro}"] = {
                    package: deb, producer_name: encode(producer), native_name: encode(native)}
            app = b"\x7fELF\x02\x01\0\0AI\x02" + b"\0" * 7 + b"\x3e\x00" + b"fake-appimage"
            proof = dict(schema=1, commit=COMMIT, version=VERSION, architecture="x86_64", filename=APP,
                         sha256=sha(app), size=len(app), launcher_only=True, native_fuse_launch=True)
            if mutation == "fuse":
                proof["native_fuse_launch"] = False
            if mutation == "launcher-only":
                proof["launcher_only"] = False
            proof["target_witnesses"] = {
                target: dict(schema=1, target=target, filename=APP, architecture="x86_64",
                             sha256=sha(app), size=len(app), guest_image_sha512=pins[0],
                             guest_image_sha256=pins[1], guest_image_signer=pins[2],
                             ordinary_uid=1000, apparmor=True, fuse_device_unchanged=True,
                             native_fuse_launch=True, pty_cancel=True, prerequisites="stock",
                             namespace_sysctls=dict(apparmor_restrict_unprivileged_userns="1",
                                                    unprivileged_userns_clone="1"))
                for target, pins in APPIMAGE_GUESTS.items()
            }
            if mutation == "missing-guest":
                proof["target_witnesses"].pop("ubuntu-26.04")
            if mutation == "wrong-guest":
                proof["target_witnesses"]["ubuntu-26.04"]["guest_image_sha256"] = "b" * 64
            if mutation == "guest-root":
                proof["target_witnesses"]["ubuntu-26.04"]["ordinary_uid"] = 0
            if mutation == "guest-image-bytes":
                proof["target_witnesses"]["ubuntu-26.04"]["sha256"] = "b" * 64
            bins["launcher"] = {APP: app}
            if mutation != "missing-runtime-source":
                runtime_source = b"synthetic test input, not a redistribution kit"
                runtime_notices = b"synthetic test notices"
                bins["launcher"]["AppImage-Runtime-Source.tar.gz"] = runtime_source
                bins["launcher"]["AppImage-Runtime-Notices.txt"] = runtime_notices
                proof["runtime_source_sha256"] = sha(runtime_source)
                proof["runtime_notices_sha256"] = sha(runtime_notices)
                if mutation == "bad-runtime-hash":
                    proof["runtime_source_sha256"] = "b" * 64
            bins["launcher"][PROOF] = encode(proof)
            hashes = {}
            for key, files in bins.items():
                path = work / f"{key}.zip"
                with zipfile.ZipFile(path, "w") as archive:
                    for name, data in files.items():
                        archive.writestr(name, data)
                hashes[key] = sha(path.read_bytes())
            if mutation == "zip-hash":
                hashes["launcher"] = "b" * 64
            cmd = [sys.executable, "-BI", str(TOOL), "--work", str(work),
                   "--debian-assets", str(assets), "--commit", COMMIT, "--version", VERSION, "--mode", mode,
                   "--ubuntu24-digest", hashes["ubuntu-24.04"], "--ubuntu26-digest", hashes["ubuntu-26.04"],
                   "--launcher-digest", hashes["launcher"]]
            p = subprocess.run(cmd, capture_output=True, text=True, timeout=10)
            target = assets / "linux-universal.json"
            if phrase:
                self.assertNotEqual(p.returncode, 0)
                self.assertIn(phrase, p.stderr)
                self.assertFalse(target.exists())
            else:
                self.assertEqual(p.returncode, 0, p.stderr)
                result = json.loads(target.read_bytes())
                self.assertEqual(result["tag"], f"v{VERSION}-linux-universal")
                self.assertEqual(result["commit"], COMMIT)
                self.assertIs(result["prerelease"], True)
                self.assertEqual(set(result["platforms"]), {"debian-13", "ubuntu-24.04", "ubuntu-26.04"})
                self.assertEqual(result["assets"][APP], {"sha256": sha(app), "size": len(app)})
                self.assertEqual(len(result["assets"]), 11)

    def test_prerelease_and_test(self):
        self.run_case()
        self.run_case(mode="test")

    def test_forged_or_missing_evidence_rejected(self):
        for mutation, phrase in (
            ("zip-hash", "Wrong Actions ZIP digest"), ("traversal", "Wrong or duplicate"),
            ("dupe", "Wrong or duplicate"), ("binary", "Ubuntu producer"),
            ("commit", "Ubuntu install"), ("receipt", "Ubuntu install"), ("cookie", "Ubuntu install"),
            ("seccomp", "Incomplete Ubuntu sandbox"), ("fuse", "native FUSE proof"),
            ("launcher-only", "native FUSE proof"),
            ("missing-runtime-source", "Wrong or duplicate"),
            ("bad-runtime-hash", "runtime source/relink kit"),
            ("missing-guest", "all three exact native"), ("wrong-guest", "does not match ubuntu-26.04"),
            ("guest-root", "does not match ubuntu-26.04"), ("guest-image-bytes", "does not match ubuntu-26.04"),
        ):
            with self.subTest(mutation=mutation):
                self.run_case(mutation=mutation, phrase=phrase)

    def test_stable_not_qualified_by_server_rehearsal(self):
        self.run_case(mode="release", phrase="requires graphical install and installed reboot")


if __name__ == "__main__":
    unittest.main()
