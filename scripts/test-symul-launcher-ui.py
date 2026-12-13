#!/usr/bin/python3 -I
"""Offline controller checks for the native Symul Launcher surface."""

from pathlib import Path
import runpy
import threading
import time
import unittest


UI = runpy.run_path(str(Path(__file__).with_name("symul-launcher-ui.py")))
Controller, Cancelled = UI["Controller"], UI["Cancelled"]


class LauncherControllerTests(unittest.TestCase):
    def settle(self, model):
        end = time.monotonic() + 3
        while time.monotonic() < end and model.state in ("working", "cancelling"):
            model.poll()
            time.sleep(0.005)
        self.assertNotIn(model.state, ("working", "cancelling"))

    def test_requires_exact_prerelease_acknowledgement(self):
        called = []
        model = Controller(lambda preview, *_: called.append(preview) or "Preview installer completed.")
        for word in ("", "prerelease", "PRERELEASE ", " PRERELEASE", "STABLE"):
            self.assertFalse(model.begin(True, word))
        self.assertEqual(called, [])
        self.assertTrue(model.begin(True, "PRERELEASE"))
        self.settle(model)
        self.assertEqual(called, [True])
        self.assertEqual((model.state, model.status), ("done", "Preview installer completed."))

    def test_worker_cannot_paint_or_run_twice(self):
        reported, finish = threading.Event(), threading.Event()
        calls = []

        def install(preview, report, cancelled):
            calls.append((preview, threading.get_ident()))
            report("Verifying the downloaded package…")
            reported.set()
            if not finish.wait(2):
                raise RuntimeError("test deadline")
            return "Installer finished; the browser startup request was sent."

        model = Controller(install)
        self.assertTrue(model.begin(False))
        self.assertTrue(reported.wait(2))
        self.assertNotIn("downloaded", model.status)
        self.assertFalse(model.begin(False))
        self.assertTrue(model.poll())
        self.assertEqual(model.status, "Verifying the downloaded package…")
        finish.set()
        self.settle(model)
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0][0], False)
        self.assertNotEqual(calls[0][1], threading.get_ident())
        self.assertEqual(model.state, "done")

    def test_worker_transfer_counts_are_exact_and_reset_for_install(self):
        writing, next_phase, installing, finish = (threading.Event() for _ in range(4))

        def install(preview, report, cancelled):
            report("Downloading", received=5 * 1024**2, total=20 * 1024**2)
            writing.set()
            if not next_phase.wait(2):
                raise RuntimeError("test deadline")
            report("Verifying")
            installing.set()
            if not finish.wait(2):
                raise RuntimeError("test deadline")
            return "Browser start requested."

        model = Controller(install)
        try:
            self.assertTrue(model.begin(False))
            self.assertTrue(writing.wait(2))
            self.assertIsNone(model.transfer)  # The worker cannot paint or mutate visible state.
            self.assertTrue(model.poll())
            self.assertEqual(model.transfer, (5 * 1024**2, 20 * 1024**2))
            self.assertEqual(UI["progress_text"](*model.transfer), "5.0 / 20.0 MiB · 25%")
            self.assertEqual(UI["progress_text"](1023, 1024), "1.0 / 1.0 KiB · 99%")
            next_phase.set()
            self.assertTrue(installing.wait(2))
            self.assertTrue(model.poll())
            self.assertEqual(model.status, "Verifying")
            self.assertIsNone(model.transfer)
        finally:
            next_phase.set()
            finish.set()
        self.settle(model)
        self.assertEqual((model.state, model.transfer), ("done", None))

    def test_cancel_waits_for_backend_then_retry_gets_fresh_signal(self):
        tokens = []

        def attempt(preview, report, cancelled):
            tokens.append(cancelled)
            if len(tokens) == 1:
                if not cancelled.wait(2):
                    raise RuntimeError("test deadline")
                report("Step is cancelling")
                raise Cancelled()
            return "Ready."

        model = Controller(attempt)
        model.begin(False)
        model.cancel()
        self.assertEqual(model.state, "cancelling")
        self.assertIn("Waiting", model.status)
        self.assertFalse(model.begin(False))
        self.settle(model)
        self.assertEqual(model.state, "cancelled")
        self.assertTrue(model.begin(False))
        self.settle(model)
        self.assertEqual(model.state, "done")
        self.assertEqual(len(tokens), 2)
        self.assertIsNot(tokens[0], tokens[1])
        self.assertFalse(tokens[1].is_set())

    def test_completed_transaction_is_not_misreported_as_cancelled(self):
        def transaction(preview, report, cancelled):
            if not cancelled.wait(2):
                raise RuntimeError("test deadline")
            return "The previously approved installation completed."

        model = Controller(transaction)
        model.begin(False)
        model.cancel()
        self.settle(model)
        self.assertEqual((model.state, model.status), ("done", "The previously approved installation completed."))

    def test_expected_failure_can_retry_and_installed_does_not_choose_a_channel(self):
        attempts = []

        def launch(preview, report, cancelled):
            attempts.append(preview)
            if len(attempts) == 1:
                raise OSError("Could not start the browser.")
            return None

        model = Controller(launch, installed=True)
        self.assertFalse(model.begin(True, "PRERELEASE"))
        self.assertTrue(model.begin(False))
        self.settle(model)
        self.assertEqual((model.state, model.status), ("error", "Could not start the browser."))
        self.assertTrue(model.begin(False))
        self.settle(model)
        self.assertEqual(model.state, "done")
        self.assertIn("Browser start requested.", model.status)
        self.assertEqual(attempts, [False, False])

    def test_explicit_removal_modes_and_no_duplicate_operation(self):
        calls = []
        launched = []

        def remove(browser, report, cancelled):
            calls.append(browser)
            return "Removed requested components. Browsing data was kept."

        model = Controller(lambda *_: launched.append(True))
        self.assertFalse(model.begin_uninstall(remove, True))
        self.assertTrue(model.begin_uninstall(remove, False))
        self.assertFalse(model.begin_uninstall(remove, False))
        self.settle(model)
        self.assertEqual((model.operation, model.state), ("uninstall", "done"))
        self.assertFalse(model.can_uninstall(False))
        self.assertEqual(calls, [False])
        self.assertEqual(launched, [])
        installed = Controller(lambda *_: launched.append(True), installed=True)
        self.assertTrue(installed.begin_uninstall(remove, True))
        self.settle(installed)
        self.assertEqual(calls, [False, True])
        self.assertEqual(launched, [])

    def test_no_positive_announcement_without_reported_install_result(self):
        model = Controller(lambda *_: None)
        model.begin(False)
        self.settle(model)
        self.assertEqual(model.state, "error")
        self.assertIn("No installation or removal result", model.status)


if __name__ == "__main__":
    unittest.main()
