#!/usr/bin/python3 -I
"""Integrate GUI actions, exact-package verification, and ordinary browser start."""
from pathlib import Path
import os
import runpy
import tempfile
import threading
from types import ModuleType
from unittest import TestCase, main
from unittest.mock import patch

SOURCE = Path(__file__).with_name("symul-universal-launcher.py")
F = ModuleType("launcher")
F.__file__ = str(SOURCE)
exec(compile(SOURCE.read_bytes(), str(SOURCE), "exec"), vars(F))
TARGET = "ubuntu-26.04"
VERSION = "0.0.3~test-1~ubuntu26.04"
NATIVE = Path("/usr/bin/symul-managed")


class Cancelled(Exception):
    pass


class PackageCancelled(ValueError):
    pass


class GraphicalEntryTests(TestCase):
    def run_flow(self, *, fail_install=False, installed=False):
        events, notifications = [], []

        def report(message, **measurement):
            notifications.append((message, measurement))

        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory).resolve()
            root = home / ".local/share/symul-universal"
            root.mkdir(mode=0o700, parents=True)
            image = root / F.FILENAME
            image.write_bytes(b"synthetic")
            image.chmod(0o700)
            local = root / "exact.deb"
            digest, size = "e" * 64, 100
            name = "browser.deb"
            manifest = {"platforms": {TARGET: {"package": name}}, "assets": {name: {"sha256": digest, "size": size}}}
            state = [NATIVE if installed else None]

            def run_ui(start, *, installed, uninstall, manage, managed):
                self.assertFalse(manage)
                self.assertTrue(managed)
                self.assertEqual(installed, state[0] is not None)
                self.assertIsNotNone(uninstall)
                cancel = threading.Event()
                if fail_install:
                    with self.assertRaisesRegex(ValueError, "Not approved"):
                        start(True, report, cancel)
                else:
                    self.assertEqual(start(not installed, report, cancel),
                                     "Browser start requested. Close this window when Symul opens.")

            def verify_service():
                events.append("check-service")

            def release(prerelease, work):
                self.assertTrue(prerelease)
                events.append("verify-release")
                return {}, manifest

            def retain(release, metadata, target, work, *, report, checkpoint):
                self.assertEqual((target, metadata), (TARGET, manifest))
                progress = F.transfer_status(report, checkpoint)
                progress(0, size)
                progress(31, size)
                progress(size, size)
                report("Verifying the browser package…")
                events.append("use-package")
                return local, VERSION

            def install(package, version, *, expected_sha256, expected_size, installed_launcher, on_status, may_start):
                self.assertEqual((package, version, expected_sha256, expected_size), (local, VERSION, digest, size))
                self.assertTrue(may_start())
                self.assertIsNone(installed_launcher())
                events.append("authorize-install")
                if fail_install:
                    raise PackageCancelled("Not approved")
                state[0] = NATIVE
                return installed_launcher()

            def load(path):
                if path.endswith("symul-launcher-ui.py"):
                    return {"run": run_ui, "Cancelled": Cancelled,
                            "show_error": lambda error: self.fail(error)}
                if path.endswith("symul-ubuntu-packagekit.py"):
                    return {"check_available": verify_service, "install_ubuntu": install,
                            "PackageInstallCancelled": PackageCancelled}
                return {}

            # The UI can authorize opening; it cannot pass an arbitrary executable.
            def start_process(argv, **kwargs):
                self.assertEqual(argv, [str(NATIVE)])
                self.assertNotIn("APPIMAGE", kwargs["env"])
                self.assertTrue(kwargs["start_new_session"])
                events.append("start-normal-browser")
                return type("Started", (), {"wait": lambda self, timeout: 0})()

            with (patch.object(F, "protected_home", return_value=home),
                  patch.object(F, "first_mount", return_value=True),
                  patch.object(F, "installed_ubuntu", side_effect=lambda target: state[0]),
                  patch.object(F.runpy, "run_path", side_effect=load),
                  patch.object(F, "published_release", side_effect=release),
                  patch.object(F, "retain_ubuntu", side_effect=retain),
                  patch.object(F.subprocess, "Popen", side_effect=start_process),
                  patch.dict(os.environ, {"APPIMAGE": str(image)})):
                # Current opener loads the removal callback only when the user selects it.
                F.gui_browser(TARGET)
        counts = [(values["received"], values["total"]) for _, values in notifications if values]
        self.assertEqual(counts, [] if installed else [(0, 100), (31, 100), (100, 100)])
        return events

    def test_config_only_after_removal_is_absent_but_orphaned_files_still_fail(self):
        receipt = F.subprocess.CompletedProcess([], 0, stdout="deinstall ok config-files\namd64\n" + VERSION + "\n")
        with patch.object(F.subprocess, "run", return_value=receipt):
            with patch.object(F.os.path, "lexists", return_value=False):
                self.assertIsNone(F.installed_ubuntu(TARGET))
            with patch.object(F.os.path, "lexists", return_value=True):
                with self.assertRaisesRegex(ValueError, "matching Ubuntu package"):
                    F.installed_ubuntu(TARGET)

    def test_verified_install_precedes_browser_start(self):
        self.assertEqual(self.run_flow(), ["check-service", "verify-release", "use-package",
                                          "authorize-install", "start-normal-browser"])

    def test_failed_approval_does_not_launch_browser(self):
        self.assertEqual(self.run_flow(fail_install=True), ["check-service", "verify-release", "use-package",
                                                          "authorize-install"])

    def test_installed_browser_opens_without_network_or_package_service(self):
        self.assertEqual(self.run_flow(installed=True), ["start-normal-browser"])


if __name__ == "__main__":
    main()
