"""Offline checks for the reviewed Symul removal controller."""

from contextlib import contextmanager
import fcntl
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
from types import SimpleNamespace
from unittest import TestCase, main, skipIf
from unittest.mock import Mock, patch


F = SimpleNamespace(**runpy.run_path(str(Path(__file__).with_name("symul-launcher-uninstall.py"))))
G = F.uninstall.__globals__
CACHED = "0123456789abcdef-symul-0.0.2-ubuntu-26.04-amd64.deb"


@contextmanager
def fixture(action=True):
    with tempfile.TemporaryDirectory() as scratch:
        home = Path(scratch).resolve()
        data = home / ".local/share"
        cache = data / "symul-universal"
        apps = data / "applications"
        cache.mkdir(parents=True, mode=0o700)
        apps.mkdir()
        for folder in (home, home / ".local", data, cache, apps):
            folder.chmod(0o700)
        image = cache / F.IMAGE
        ident = bytearray(20)
        ident[:6], ident[8:11], ident[18:20] = b"\x7fELF\x02\x01", b"AI\x02", b"\x3e\x00"
        image.write_bytes(ident)
        image.chmod(0o700)
        lock = cache / F.LOCK
        lock.touch(mode=0o600)
        shortcut = apps / F.SHORTCUT
        shortcut.write_bytes(F.desktop_entry(image, uninstall_action=action))
        package = cache / CACHED
        package.write_bytes(b"inert cached package")
        package.chmod(0o600)
        profile = data / "symul-ubuntu-managed/profile/Default/Cookies"
        profile.parent.mkdir(parents=True)
        profile.write_bytes(b"profile marker")
        with patch.object(F.Path, "home", return_value=home), patch.dict(os.environ, XDG_DATA_HOME=str(data)):
            yield SimpleNamespace(home=home, data=data, cache=cache, apps=apps, image=image,
                                  lock=lock, shortcut=shortcut, package=package, profile=profile)


@skipIf(os.getuid() == 0, "launcher requires ordinary users")
class UninstallTests(TestCase):
    def kept(self, q):
        self.assertTrue(all(path.is_file() for path in (q.image, q.shortcut, q.package, q.lock)))
        self.assertEqual(q.profile.read_bytes(), b"profile marker")

    def test_launcher_only_skips_package_check_and_keeps_profiles_and_unknown_data(self):
        with fixture(action=False) as q, patch.dict(G, installed_ubuntu_version=Mock(side_effect=AssertionError())):
            unrelated = q.cache / "unrelated"
            unrelated.symlink_to(q.profile.parent)
            result = F.uninstall("ubuntu-26.04", remove_browser=False, running_image=q.image)
            self.assertIn("Unrecognized files", result)
            self.assertFalse(any(path.exists() for path in (q.image, q.shortcut, q.package, q.lock)))
            self.assertTrue(unrelated.is_symlink())
            self.assertEqual(q.profile.read_bytes(), b"profile marker")

    def test_browser_absent_is_full_launcher_cleanup_without_package_transaction(self):
        with fixture() as q, patch.dict(G, installed_ubuntu_version=Mock(return_value=None)):
            remove = Mock(side_effect=AssertionError())
            result = F.uninstall("ubuntu-26.04", remove_browser=True, running_image=q.image, remove_ubuntu=remove)
            self.assertEqual(result, "Symul launcher removed. Browsing profiles were kept.")
            remove.assert_not_called()
            self.assertFalse(q.cache.exists())
            self.assertFalse(q.shortcut.exists())

    def test_ubuntu_valid_removal_rechecks_before_cleaning_and_requires_reboot_before_reinstall(self):
        version = "0.0.2~test-1~ubuntu26.04"
        with fixture() as q:
            def remove(found, *, on_status, may_start):
                self.kept(q)
                self.assertEqual(found, version)
                self.assertTrue(may_start())
                on_status("Synthetic confirmation")

            checks = Mock(side_effect=[version, None])
            with patch.dict(G, installed_ubuntu_version=checks):
                result = F.uninstall("ubuntu-26.04", remove_browser=True, running_image=q.image, remove_ubuntu=remove)
            self.assertEqual(checks.call_count, 2)
            self.assertIn("Reboot before reinstalling", result)
            self.assertFalse(q.cache.exists())
            self.assertEqual(q.profile.read_bytes(), b"profile marker")

    def test_denied_or_unconfirmed_ubuntu_removal_preserves_launcher(self):
        version = "0.0.2~test-1~ubuntu26.04"
        for failure in (ValueError("Synthetic denial"), ValueError("Synthetic uncertain transaction"), None):
            with self.subTest(failure=failure), fixture() as q:
                remove = Mock(side_effect=failure)
                with patch.dict(G, installed_ubuntu_version=Mock(return_value=version)):
                    with self.assertRaises(ValueError):
                        F.uninstall("ubuntu-26.04", remove_browser=True, running_image=q.image, remove_ubuntu=remove)
                self.kept(q)

    def test_locked_cancelled_or_replaced_files_are_not_removed(self):
        with fixture() as q:
            with q.lock.open("rb") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                with self.assertRaisesRegex(ValueError, "another Symul|other Symul"):
                    F.uninstall("ubuntu-24.04", remove_browser=False, running_image=q.image)
            with self.assertRaises(F.UninstallCancelled):
                F.uninstall("ubuntu-24.04", remove_browser=False, running_image=q.image, may_start=lambda: False)
            self.kept(q)
            q.package.unlink()
            q.package.symlink_to(q.profile)
            with self.assertRaisesRegex(ValueError, "Unexpected file"):
                F.uninstall("ubuntu-24.04", remove_browser=False, running_image=q.image)
            self.assertTrue(q.package.is_symlink())
            self.kept(q)

    def test_debian_uses_exact_bundled_native_helper_only_and_keeps_archive_state(self):
        with fixture() as q:
            browser = q.data / "symul"
            browser.mkdir(mode=0o700)
            native = browser / "symul-launcher"
            native.touch()
            versions = browser / "versions"
            versions.mkdir(mode=0o700)
            selected = browser / "installed-selection"
            selected.write_text("synthetic selection")
            profile = browser / "profiles"
            profile.mkdir()
            helper = q.home / F.DEBIAN_UNINSTALLER
            module = q.home / "symul-launcher-uninstall.py"

            def remove(command, **kwargs):
                self.kept(q)
                self.assertEqual(command, ["/bin/sh", str(helper), "uninstall"])
                self.assertEqual(kwargs["env"]["XDG_DATA_HOME"], str(q.data))
                native.unlink()
                versions.rmdir()

            with patch.dict(G, __file__=str(module)), patch.object(F.subprocess, "run", side_effect=remove):
                with self.assertRaisesRegex(ValueError, "lacks the bundled Debian"):
                    F.uninstall("debian-13", remove_browser=True, running_image=q.image)
                self.kept(q)
                helper.touch(mode=0o700)
                result = F.uninstall("debian-13", remove_browser=True, running_image=q.image)
            self.assertIn("browser and launcher removed", result)
            self.assertTrue(profile.is_dir())
            self.assertEqual(selected.read_text(), "synthetic selection")
            self.assertFalse(q.cache.exists())

    def test_dpkg_absence_is_not_inferred_from_a_generic_command_error_or_residual_entrypoint(self):
        query = Mock(return_value=subprocess.CompletedProcess([], 1, stderr="database busy", stdout=""))
        with patch.object(F.subprocess, "run", query):
            with self.assertRaisesRegex(ValueError, "state is not recognized"):
                F.installed_ubuntu_version("ubuntu-26.04")
            query.return_value.stderr = "dpkg-query: no packages found matching symul-ubuntu-managed\n"
            with patch.object(F.os.path, "lexists", return_value=False):
                self.assertIsNone(F.installed_ubuntu_version("ubuntu-26.04"))
            with patch.object(F.os.path, "lexists", return_value=True):
                with self.assertRaisesRegex(ValueError, "state is not recognized"):
                    F.installed_ubuntu_version("ubuntu-26.04")


if __name__ == "__main__":
    main()
