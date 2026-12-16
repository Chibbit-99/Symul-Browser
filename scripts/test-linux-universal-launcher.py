#!/usr/bin/python3 -I
"""Portable release-selection tests and the real default AppImage PTY smoke."""

from contextlib import nullcontext, redirect_stdout
from io import BytesIO, StringIO
import hashlib
import json
import os
from pathlib import Path
import pty
import select
import signal
import subprocess
import sys
import tempfile
import time
from types import ModuleType
from unittest import TestCase, main as unittest_main
from unittest.mock import patch

SOURCE = Path(__file__).with_name("symul-universal-launcher.py")
F = ModuleType("launcher_under_test")
F.__file__ = str(SOURCE)
exec(compile(SOURCE.read_bytes(), str(SOURCE), "exec"), vars(F))
VERSION = "1.2.3"
TAG = f"v{VERSION}-linux-universal"
COMMIT = "a" * 40


def manifest():
    targets = F.platform_contract(VERSION)
    names = [F.FILENAME, "build.json", "install.sh", "symul-launcher",
             f"symul-{VERSION}-linux-x86_64-{COMMIT[:12]}.tar.gz"]
    for distro in ("24.04", "26.04"):
        names += [targets["ubuntu-" + distro]["package"], f"ubuntu-{distro}-producer.json",
                  f"ubuntu-{distro}-acceptance.json"]
    return {"schema": 1, "tag": TAG, "version": VERSION, "commit": COMMIT,
            "architecture": "x86_64", "prerelease": False, "platforms": targets,
            "assets": {name: {"sha256": "2" * 64, "size": 234} for name in names}}


class LauncherTests(TestCase):
    def test_group_writable_launcher_parent_is_named_and_not_modified(self):
        with tempfile.TemporaryDirectory() as scratch:
            home = Path(scratch).resolve()
            local = home / ".local"
            local.mkdir()
            local.chmod(0o775)
            with self.assertRaisesRegex(ValueError, r"\.local is group- or world-writable \(mode 0775\)"):
                F.PrivatePaths(home).directories()
            self.assertEqual(local.stat().st_mode & 0o777, 0o775)
            self.assertFalse((local / "share").exists())
            local.chmod(0o755)
            data, folder = F.PrivatePaths(home).directories()
            self.assertEqual(data, local / "share")
            self.assertEqual(folder.stat().st_mode & 0o777, 0o700)

    def test_prepare_private_folders_only_after_all_remain_eligible(self):
        with tempfile.TemporaryDirectory() as scratch:
            local = Path(scratch).resolve() / ".local"
            data = local / "share"
            apps = data / "applications"
            apps.mkdir(parents=True)
            untouched = data / "unrelated"
            untouched.mkdir()
            for path in (local, data, apps, untouched):
                path.chmod(0o775)
            with patch.object(F, "ordinary_private_group", return_value=None):
                with self.assertRaisesRegex(ValueError, "not an ordinary private-group folder"):
                    F.prepare_launcher_folders(local.parent)
            with patch.object(F, "ordinary_private_group", return_value=os.getgid()):
                apps.chmod(0o777)
                with self.assertRaisesRegex(ValueError, "applications has mode 0777"):
                    F.prepare_launcher_folders(local.parent)
                self.assertEqual(local.stat().st_mode & 0o777, 0o775)
                apps.rmdir()
                apps.symlink_to(untouched, target_is_directory=True)
                with self.assertRaisesRegex(ValueError, "not a symlink"):
                    F.prepare_launcher_folders(local.parent)
                apps.unlink()
                apps.mkdir()
                apps.chmod(0o775)
                with patch.object(F.os, "getxattr", return_value=b"custom rules"):
                    with self.assertRaisesRegex(ValueError, "custom access rules"):
                        F.prepare_launcher_folders(local.parent)
                self.assertEqual(local.stat().st_mode & 0o777, 0o775)
                with redirect_stdout(StringIO()):
                    F.prepare_launcher_folders(local.parent)
                    F.prepare_launcher_folders(local.parent)
            self.assertTrue(all(path.stat().st_mode & 0o777 == 0o755 for path in (local, data, apps)))
            self.assertEqual(untouched.stat().st_mode & 0o777, 0o775)

    def test_manifest_rejects_tampered_mapping_and_identity(self):
        data = manifest()
        self.assertEqual(F.validate_manifest(json.dumps(data).encode(), TAG, VERSION, False), data)
        with self.assertRaises(ValueError):
            F.validate_manifest(json.dumps(data).encode(), TAG, VERSION, True)
        data["platforms"]["ubuntu-24.04"] = data["platforms"]["ubuntu-26.04"]
        with self.assertRaises(ValueError):
            F.validate_manifest(json.dumps(data).encode(), TAG, VERSION, False)

    def test_duplicate_and_pathlike_manifest_assets_do_not_work(self):
        base = manifest()
        base["assets"]["foo/../candidate.deb"] = {"sha256": "2" * 64, "size": 1}
        with self.assertRaises(ValueError):
            F.validate_manifest(json.dumps(base).encode(), TAG, VERSION, False)
        with self.assertRaises(ValueError):
            F.validate_manifest(b'{"schema":1,"schema":2}', TAG, VERSION, False)

    def test_github_and_manifest_mismatch_fails_closed(self):
        expected = manifest()
        with patch.object(F, "asset", return_value=("https://example.invalid", 234, "sha256:"+"3"*64)):
            with self.assertRaises(ValueError):
                F.asset_in_release({}, expected, "install.sh")

    def test_stable_ignores_draft_legacy_and_prerelease(self):
        def release(tag, draft=False, preview=False):
            return {"tag_name": tag, "draft": draft, "prerelease": preview, "id": 123,
                    "published_at": "2026-12-11T02:00:00Z"}
        sample = [release(TAG), release("v9.8.7-linux-universal", draft=True),
                  release("v8.9.0-debian13-x64"),
                  release("v2.1.0-linux-universal", preview=True)]
        with patch.object(F, "api", return_value=sample):
            self.assertEqual(F.latest(False), (TAG, VERSION, 123))
            self.assertEqual(F.latest(True), ("v2.1.0-linux-universal", "2.1.0", 123))

    def test_prerelease_needs_specific_acknowledgement_before_network(self):
        class Terminal(StringIO):
            def isatty(self): return True
        for replies, wanted in ((["2", "yes"], None), (["2", "PRERELEASE"], True),
                                ([""], False), (["q"], None)):
            with (patch.object(F.sys, "stdin", Terminal()), patch("builtins.input", side_effect=replies),
                  patch.object(F, "api") as api, redirect_stdout(StringIO())):
                self.assertIs(F.choose_channel(), wanted)
                api.assert_not_called()


    def test_browser_byte_counts_follow_stream_and_do_not_replace_verification(self):
        limit = 1024**2
        source = b"x" * (2 * limit + 19)
        good = "sha256:" + hashlib.sha256(source).hexdigest()

        class BufferTarget:
            name = "browser.deb"

            def __init__(self):
                self.output = BytesIO()

            def open(self, mode):
                if mode != "xb":
                    raise AssertionError("download must create its private file exclusively")
                return nullcontext(self.output)

        out, events = BufferTarget(), []
        with patch.dict(F.download.__globals__, {"get": lambda url: BytesIO(source)}):
            F.download(("fixture", len(source), good), out,
                       on_bytes=lambda received, total: events.append((received, total, out.output.tell())))
        self.assertEqual(events, [(count, len(source), count) for count in (0, limit, 2 * limit, len(source))])
        self.assertEqual(out.output.getvalue(), source)

        with patch.dict(F.download.__globals__, {"get": lambda url: BytesIO(source)}):
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                F.download(("fixture", len(source), "sha256:" + "0" * 64), BufferTarget(), on_bytes=lambda *_: None)
            oversized = []
            with self.assertRaisesRegex(ValueError, "exceeded declared size"):
                F.download(("fixture", len(source) - 1, good), BufferTarget(), on_bytes=lambda *args: oversized.append(args))
            self.assertEqual(oversized[-1], (2 * limit, len(source) - 1))

    def test_download_progress_checks_cancellation_before_more_bytes_are_read(self):
        class Cancelled(Exception):
            pass

        def checkpoint():
            raise Cancelled()

        callback = F.transfer_status(lambda *args, **kwargs: self.fail("Reported cancelled progress"), checkpoint)
        with patch.dict(F.download.__globals__, {"get": lambda url: self.fail("Started a cancelled download")}):
            with self.assertRaises(Cancelled):
                F.download(("fixture", 7, "sha256:" + "0" * 64), Path("unused"), on_bytes=callback)

        class ReadOnce(BytesIO):
            def read(self, size):
                if self.tell():
                    raise AssertionError("read again after download cancellation")
                return super().read(size)

        partial = BytesIO()
        state = []

        def after_bytes(received, total):
            state.append((received, total))
            if received:
                raise Cancelled()

        target = type("DisposableTarget", (), {"name": "partial.deb", "open": lambda *_: nullcontext(partial)})()
        block = b"y" * 1024**2
        with patch.dict(F.download.__globals__, {"get": lambda url: ReadOnce(block + b"!")}):
            with self.assertRaises(Cancelled):
                F.download(("fixture", len(block) + 1, "sha256:" + "0" * 64), target, on_bytes=after_bytes)
        self.assertEqual(state, [(0, len(block) + 1), (len(block), len(block) + 1)])
        self.assertEqual(partial.getvalue(), block)

    def run_ubuntu_first_open(self, distro, prerelease, metadata_version, deb_version,
                              expected_error=None, fetch_package=True, cached=None):
        # Exercise the no-argument launcher path. Fake only published GitHub
        # transport, absence of a system install, and the graphical handoff.
        # Download hashing, real dpkg-deb checks and ordinary private staging
        # must all happen before the handoff.
        with tempfile.TemporaryDirectory(prefix="symul-ubuntu-first-open-") as scratch:
            root = Path(scratch)
            home = root / "home"
            home.mkdir(mode=0o700)
            control = root / "minimal" / "DEBIAN"
            control.mkdir(parents=True)
            (control / "control").write_text(
                f"Package: {F.DEB_NAME}\nVersion: {deb_version}\nArchitecture: amd64\n"
                "Maintainer: Symul test <fixture@example.invalid>\n"
                "Description: inert launcher verification fixture\n", encoding="ascii",
            )
            target = "ubuntu-" + distro
            bundle = manifest()
            bundle["prerelease"] = prerelease
            package = bundle["platforms"][target]["package"]
            deb = root / package
            subprocess.run(["/usr/bin/dpkg-deb", "--build", "--root-owner-group",
                            str(control.parent), str(deb)], check=True, capture_output=True)
            package_bytes = deb.read_bytes()

            def metadata(raw):
                return {"sha256": hashlib.sha256(raw).hexdigest(), "size": len(raw)}

            producer = f"ubuntu-{distro}-producer.json"
            acceptance = f"ubuntu-{distro}-acceptance.json"
            package_info = metadata(package_bytes)
            producer_bytes = json.dumps({
                "schema": 1, "architecture": "amd64", "package": F.DEB_NAME,
                "ubuntu": distro, "source_commit": COMMIT, "dpkg_version": metadata_version,
                "package_sha256": package_info["sha256"], "package_size": package_info["size"],
            }).encode()
            acceptance_bytes = json.dumps({
                "schema": "symul-ubuntu-managed/1", "commit": COMMIT,
                "candidate_sha256": package_info["sha256"],
                "candidate_receipt_sha256": metadata(producer_bytes)["sha256"],
                "stock_policy": {"ubuntu": distro}, "shared_ordinary_profile": True,
                "cookie_reopen": True,
                "candidate_package": {
                    "Package": F.DEB_NAME, "Version": metadata_version, "Architecture": "amd64",
                },
            }).encode()
            release_assets = {name: b"fixture" for name in bundle["assets"]}
            release_assets.update({package: package_bytes, producer: producer_bytes,
                                   acceptance: acceptance_bytes})
            bundle["assets"] = {name: metadata(raw) for name, raw in release_assets.items()}
            release_assets[F.MANIFEST] = json.dumps(bundle).encode()
            api_url = F.BASE["API"]
            asset_url = F.BASE["DOWNLOAD"] + TAG + "/"
            release = {
                "tag_name": TAG, "draft": False, "prerelease": prerelease, "id": 17,
                "published_at": "2026-12-11T02:00:00Z",
                "assets": [
                    {"name": name, "state": "uploaded", "browser_download_url": asset_url + name,
                     "size": len(raw), "digest": "sha256:" + metadata(raw)["sha256"]}
                    for name, raw in release_assets.items()
                ],
            }
            pages = {
                api_url + "/releases?per_page=100&page=1": json.dumps([release]).encode(),
                api_url + "/releases/tags/" + TAG: json.dumps(release).encode(),
                api_url + "/git/ref/tags/" + TAG: json.dumps({
                    "ref": "refs/tags/" + TAG, "object": {"type": "commit", "sha": COMMIT},
                }).encode(),
                **{asset_url + name: raw for name, raw in release_assets.items()},
            }
            downloads = []

            def get(url):
                downloads.append(url)
                self.assertIn(url, pages)
                return BytesIO(pages[url])

            retained = (home / ".local/share/symul-universal" /
                        (package_info["sha256"][:16] + "-" + package))
            if cached is not None:
                retained.parent.mkdir(parents=True, mode=0o700)
                if cached == "symlink":
                    retained.symlink_to(deb)
                else:
                    retained.write_bytes(package_bytes if cached == "valid" else package_bytes[:-1] + bytes([package_bytes[-1] ^ 1]))
                    retained.chmod(0o600)
            real_run = subprocess.run
            dpkg_fields, graphical = [], []

            def run(arguments, **kwargs):
                if arguments[:2] == ["/usr/bin/gio", "open"]:
                    self.assertEqual(arguments, ["/usr/bin/gio", "open", str(retained)])
                    self.assertEqual(retained.read_bytes(), package_bytes)
                    graphical.append(tuple(arguments))
                    return subprocess.CompletedProcess(arguments, 0)
                self.assertEqual(arguments[:2], ["/usr/bin/dpkg-deb", "--field"])
                self.assertEqual(Path(arguments[2]).read_bytes(), package_bytes)
                dpkg_fields.append(arguments[3])
                return real_run(arguments, **kwargs)

            class Terminal(StringIO):
                def isatty(self):
                    return True

            answers = ["2", "PRERELEASE"] if prerelease else [""]
            previous_umask = os.umask(0o077)
            try:
                with (patch.object(F.platform, "freedesktop_os_release",
                                   return_value={"ID": "ubuntu", "VERSION_ID": distro}),
                      patch.object(F, "installed_ubuntu", return_value=None),
                      patch.object(Path, "home", return_value=home),
                      patch.object(F.sys, "argv", [str(SOURCE)]),
                      patch.object(F.sys, "stdin", Terminal()),
                      patch("builtins.input", side_effect=answers),
                      patch.dict(F.download.__globals__, {"get": get}),
                      patch.object(F.subprocess, "run", side_effect=run),
                      redirect_stdout(StringIO())):
                    if expected_error is None:
                        F.main()
                    else:
                        with self.assertRaisesRegex(ValueError, expected_error):
                            F.main()
            finally:
                os.umask(previous_umask)

            self.assertEqual(downloads, [
                api_url + "/releases?per_page=100&page=1",
                api_url + "/releases/tags/" + TAG,
                asset_url + F.MANIFEST,
                api_url + "/git/ref/tags/" + TAG,
                asset_url + producer,
                asset_url + acceptance,
                *([asset_url + package] if fetch_package else []),
            ])
            self.assertCountEqual(dpkg_fields, ["Package", "Version", "Architecture"]
                                  if fetch_package or cached == "valid" else [])
            self.assertEqual(len(graphical), int(expected_error is None))
            self.assertEqual(retained.exists(), expected_error is None or cached is not None)
            if cached == "symlink":
                self.assertTrue(retained.is_symlink())
            elif cached == "tampered":
                self.assertNotEqual(retained.read_bytes(), package_bytes)

    def test_first_open_verifies_real_deb_on_both_ubuntu_targets_and_channels(self):
        for distro in ("24.04", "26.04"):
            for prerelease in (False, True):
                with self.subTest(distro=distro, prerelease=prerelease):
                    suffix = "~test" if prerelease else ""
                    version = f"{VERSION}{suffix}-17~ubuntu{distro}"
                    self.run_ubuntu_first_open(distro, prerelease, version, version)

    def test_first_open_rejects_crossed_version_channels_before_deb_download(self):
        for prerelease in (False, True):
            with self.subTest(prerelease=prerelease):
                wrong_suffix = "" if prerelease else "~test"
                wrong_version = f"{VERSION}{wrong_suffix}-1~ubuntu26.04"
                self.run_ubuntu_first_open("26.04", prerelease, wrong_version, wrong_version,
                                           "Unexpected Ubuntu candidate metadata", fetch_package=False)

    def test_ubuntu_reopen_reuses_only_exact_previously_downloaded_deb(self):
        version = f"{VERSION}~test-17~ubuntu26.04"
        self.run_ubuntu_first_open("26.04", True, version, version, fetch_package=False, cached="valid")
        self.run_ubuntu_first_open("26.04", True, version, version,
                                   "saved Ubuntu installer does not match", fetch_package=False, cached="tampered")
        self.run_ubuntu_first_open("26.04", True, version, version,
                                   "Unexpected file", fetch_package=False, cached="symlink")

    def test_first_open_never_hands_off_deb_with_wrong_actual_identity(self):
        self.run_ubuntu_first_open("24.04", True, f"{VERSION}~test-1~ubuntu24.04",
                                   f"{VERSION}~test-1~ubuntu26.04",
                                   "The downloaded .deb identity does not match")


def cancel_appimage(image):
    assert image.is_absolute() and image.is_file() and not image.is_symlink() and os.getuid() != 0
    with tempfile.TemporaryDirectory(prefix="symul-appimage-entry-") as directory:
        base = Path(directory)
        env = {name: value for name, value in os.environ.items()
               if not name.startswith("APPIMAGE") and name not in {"APPDIR", "NO_CLEANUP"}}
        env.update(HOME=str(base), XDG_DATA_HOME=str(base / "data"),
                   XDG_CONFIG_HOME=str(base / "config"), XDG_CACHE_HOME=str(base / "cache"))
        master, slave = pty.openpty()
        output = bytearray()
        process = None
        try:
            process = subprocess.Popen([str(image), "--terminal-session"], env=env, start_new_session=True,
                                       stdin=slave, stdout=slave, stderr=slave)
            os.close(slave)
            slave = None
            deadline = time.monotonic() + 15
            sent = False
            while time.monotonic() < deadline:
                if not select.select([master], [], [], 0.2)[0]:
                    if process.poll() is not None:
                        break
                    continue
                try:
                    block = os.read(master, 1024)
                except OSError:
                    # Linux PTYs can produce EIO once the child closes its tty.
                    break
                if not block:
                    break
                output.extend(block)
                assert len(output) <= 16 * 1024, "Too much first-open launcher output"
                if not sent and b"Choose a channel [1]:" in output:
                    os.write(master, b"q\n")
                    sent = True
            assert process.wait(timeout=3) == 0 and sent, bytes(output)
            assert b"Cancelled. Nothing was downloaded or installed." in output, bytes(output)
            assert not (base / ".local/share/symul-universal").exists()
            roots = (base / "data/symul", base / ".local/share/symul")
            assert all(not (root / name).exists() for root in roots for name in
                       ("symul-launcher", "installed-selection", "first-build", "versions", "profiles"))
            print("Native AppImage no-argument first-use menu and cancel positively observed.")
        finally:
            if slave is not None:
                os.close(slave)
            os.close(master)
            if process is not None and process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=2)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--cancel-appimage":
        cancel_appimage(Path(sys.argv[2]))
    else:
        unittest_main()
