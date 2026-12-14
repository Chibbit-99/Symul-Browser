#!/usr/bin/python3 -I
"""Integrate GUI actions, exact-package verification, and ordinary browser start."""
from pathlib import Path
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
import runpy
import tempfile
import threading
import time
from types import ModuleType
from unittest import TestCase, main
from unittest.mock import patch
from urllib.request import ProxyHandler, build_opener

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

            def retain(release, metadata, target, work, *, report, checkpoint, cancelled):
                self.assertEqual((target, metadata), (TARGET, manifest))
                self.assertIs(cancelled.is_set(), False)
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

    def test_cancel_interrupts_stalled_body_then_retry_verifies_before_install(self):
        ui = runpy.run_path(str(SOURCE.with_name("symul-launcher-ui.py")))
        first_block = b"x" * 1024**2
        payload = first_block + b"verified retry"
        size, sha = len(payload), hashlib.sha256(payload).hexdigest()
        name = "browser.deb"
        manifest = {"platforms": {TARGET: {"package": name}}, "assets": {name: {"sha256": sha, "size": size}}}
        stalled, unblock = threading.Event(), threading.Event()
        requests, holds, events = [], [], []
        state = [None]

        class Serve(BaseHTTPRequestHandler):
            def do_GET(self):
                requests.append(self.path)
                first = len(requests) == 1
                self.send_response(200)
                self.send_header("Content-Length", str(size))
                self.end_headers()
                self.wfile.write(first_block if first else payload)
                self.wfile.flush()
                if first:
                    unblock.wait(8)  # Never send the missing tail; retry gets a new response.

            def log_message(self, *_args):
                pass

        class WitnessResponse:
            def __init__(self, response, first):
                self.response, self.first, self.calls = response, first, 0

            def __enter__(self):
                return self

            def __exit__(self, *_args):
                self.response.close()

            def fileno(self):
                return self.response.fileno()

            def read(self, count):
                self.calls += 1
                if self.first and self.calls == 2:
                    stalled.set()
                block = self.response.read(count)
                if self.first and self.calls == 2 and not block:
                    # Some transports report a cancellation shutdown as an exception, not EOF.
                    raise ConnectionError("Synthetic interrupted body")
                return block

        def poll_until(model, expected, *, timeout=2):
            deadline = time.monotonic() + timeout
            while model.state != expected and time.monotonic() < deadline:
                model.poll()
                if model.state != expected:
                    time.sleep(0.005)
            self.assertEqual(model.state, expected, model.status)

        with ThreadingHTTPServer(("127.0.0.1", 0), Serve) as server, tempfile.TemporaryDirectory() as directory:
            server_thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.01})
            server_thread.start()
            try:
                address = f"http://127.0.0.1:{server.server_port}/fixture.deb"
                home = Path(directory).resolve()
                root = home / ".local/share/symul-universal"
                root.mkdir(mode=0o700, parents=True)
                image = home / F.FILENAME
                image.write_bytes(b"synthetic")
                retained = root / name
                opener = build_opener(ProxyHandler({}))

                def receive(url):
                    self.assertEqual(url, address)
                    response = opener.open(url, timeout=5)
                    holds.append(response)
                    return WitnessResponse(response, len(holds) == 1)

                def retain(release, m, target, work, *, report, checkpoint, cancelled):
                    self.assertEqual((m, target), (manifest, TARGET))
                    partial = work / name
                    F.download((address, size, "sha256:" + sha), partial,
                               on_bytes=F.transfer_status(report, checkpoint), cancelled=cancelled)
                    checkpoint()
                    os.link(partial, retained)
                    return retained, VERSION

                def install(package, version, *, expected_sha256, expected_size, installed_launcher, on_status, may_start):
                    self.assertTrue(may_start())
                    self.assertEqual((package, version, expected_sha256, expected_size), (retained, VERSION, sha, size))
                    self.assertEqual(package.read_bytes(), payload)
                    events.append("authorized-install")
                    state[0] = NATIVE
                    return installed_launcher()

                def start_browser(argv, **kwargs):
                    self.assertEqual(argv, [str(NATIVE)])
                    events.append("browser-start")
                    return type("Started", (), {"wait": lambda self, timeout: 0})()

                def run_ui(start, *, installed, uninstall, manage, managed):
                    self.assertFalse(installed or manage)
                    self.assertTrue(managed)
                    model = ui["Controller"](start)
                    self.assertTrue(model.begin(False))
                    self.assertTrue(stalled.wait(2), model.status)
                    model.poll()
                    self.assertEqual(model.transfer, (len(first_block), size))
                    self.assertEqual(model.state, "working")
                    cancel_at = time.monotonic()
                    model.cancel()
                    self.assertEqual(model.state, "cancelling")
                    self.assertIsNone(model.transfer)
                    self.assertIn("Waiting for the current step to finish safely", model.status)
                    poll_until(model, "cancelled")
                    elapsed = time.monotonic() - cancel_at
                    self.assertLess(elapsed, 2)
                    self.assertFalse(unblock.is_set())  # Neither the peer nor the 5-second transport timeout ended the read.
                    self.assertEqual(model.status, "Cancelled. You can try again.")
                    self.assertFalse(retained.exists())
                    self.assertEqual(list(root.glob(".symul-universal-*")), [])
                    self.assertEqual(events, [])
                    self.assertEqual(requests, ["/fixture.deb"])
                    self.assertTrue(holds[0].closed)
                    self.assertFalse(any(t.name == "symul-download-cancel" for t in threading.enumerate()))
                    self.assertTrue(model.begin(False))
                    poll_until(model, "done")
                    self.assertEqual(events, ["authorized-install", "browser-start"])
                    self.assertEqual(requests, ["/fixture.deb", "/fixture.deb"])
                    self.assertTrue(all(response.closed for response in holds))
                    self.assertFalse(any(t.name == "symul-download-cancel" for t in threading.enumerate()))
                    print(f"Stalled launcher download cancelled in {elapsed:.3f}s; verified retry installed once.")

                def load(path):
                    if path.endswith("symul-launcher-ui.py"):
                        return {**ui, "run": run_ui, "show_error": lambda error: self.fail(error)}
                    if path.endswith("symul-ubuntu-packagekit.py"):
                        return {"check_available": lambda: None, "install_ubuntu": install,
                                "PackageInstallCancelled": PackageCancelled}
                    return {}

                with (patch.object(F, "protected_home", return_value=home),
                      patch.object(F, "first_mount", return_value=True),
                      patch.object(F, "installed_ubuntu", side_effect=lambda target: state[0]),
                      patch.object(F.runpy, "run_path", side_effect=load),
                      patch.object(F, "published_release", return_value=({}, manifest)),
                      patch.object(F, "retain_ubuntu", side_effect=retain),
                      patch.dict(F.download.__globals__, {"get": receive}),
                      patch.object(F.subprocess, "Popen", side_effect=start_browser),
                      patch.dict(os.environ, {"APPIMAGE": str(image)})):
                    F.gui_browser(TARGET)
            finally:
                unblock.set()
                server.shutdown()
                server_thread.join(timeout=2)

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
