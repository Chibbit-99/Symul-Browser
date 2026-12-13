#!/usr/bin/python3 -I
"""Offline tests for Symul's PackageKit adapter; no system bus or dpkg mutation."""
from pathlib import Path
from types import ModuleType
from unittest import TestCase, main
from unittest.mock import Mock, patch

SOURCE = Path(__file__).with_name("symul-ubuntu-packagekit.py")
F = ModuleType("packagekit_under_test")
exec(compile(SOURCE.read_bytes(), str(SOURCE), "exec"), vars(F))

VERSION = "0.0.2~test-1~ubuntu26.04"
ID = "symul-ubuntu-managed;" + VERSION + ";amd64;installed:local"
PACKAGE = Path("/fictional/already-verified.deb")
LAUNCHER = Path("/usr/bin/symul-managed")


class FakeBus:
    owner = ":1.999"
    path = "/999_symul"

    def __init__(self, result=1, error=None, state_lost=False, wrong_signal_only=False, roles=(1 << 10) | (1 << 14) | (1 << 17)):
        self.result = result
        self.roles = roles
        self.error = error
        self.state_lost = state_lost
        self.wrong_signal_only = wrong_signal_only
        self.calls = []
        self.subscriptions = {}
        self.closed = False

    def connect(self, name, handler):
        self.assert_closed = (name, handler)

    def signal_subscribe(self, owner, interface, name, path, arg0, flags, handler, data):
        ident = len(self.subscriptions)
        self.subscriptions[ident] = (owner, interface, name, path, arg0, handler, data)
        return ident + 1

    def signal_unsubscribe(self, ident):
        del self.subscriptions[ident - 1]

    def close_sync(self, _):
        self.closed = True

    def _emit(self, sender, path, name, signature, values):
        from gi.repository import GLib
        for owner, iface, member, obj, _, handler, data in self.subscriptions.values():
            if member == name:
                handler(self, sender, path, iface, name, GLib.Variant(signature, values), data)

    def call_sync(self, owner, path, interface, method, params, reply_type, flags, timeout, cancel):
        from gi.repository import GLib
        values = params.unpack()
        self.calls.append((owner, path, interface, method, params.get_type_string(), values, int(flags)))
        if method == "StartServiceByName":
            return GLib.Variant("(u)", (1,))
        if method == "GetNameOwner":
            return GLib.Variant("(s)", (self.owner,))
        if method == "GetConnectionUnixUser":
            return GLib.Variant("(u)", (0,))
        if method == "Get":
            return GLib.Variant("(v)", (GLib.Variant("t", self.roles),))
        if method == "CreateTransaction":
            return GLib.Variant("(o)", (self.path,))
        if method in ("Resolve", "InstallFiles", "RemovePackages"):
            self._emit(":1.998", self.path, "Finished", "(uu)", (1, 10))
            self._emit(self.owner, "/other", "Finished", "(uu)", (1, 10))
            if self.state_lost or self.wrong_signal_only:
                self._emit(F._BUS, F._BUS_PATH, "NameOwnerChanged", "(sss)", (F._SERVICE, self.owner, ""))
            else:
                if method == "Resolve":
                    self._emit(self.owner, self.path, "Package", "(uss)", (1, ID, "Inert fixture"))
                if self.error is not None:
                    self._emit(self.owner, self.path, "ErrorCode", "(us)", (self.error, "Synthetic error"))
                self._emit(self.owner, self.path, "Finished", "(uu)", (self.result, 10))
        return GLib.Variant("()", ())


class UbuntuPackageKitTests(TestCase):
    def transact(self, bus, operation="install", parameters=(0, [str(PACKAGE)]), may_start=lambda: True):
        # Only the connection is fake. The production entry point formats
        # real GLib variants, subscribes and consumes same-transaction signals.
        with patch.object(F, "_system_connection", return_value=bus):
            return F._packagekit(operation, parameters, lambda _: None, may_start)

    def test_capability_check_never_creates_or_authorizes_a_transaction(self):
        for roles in (0, 1 << 10):
            bus = FakeBus(roles=roles)
            with patch.object(F, "_system_connection", return_value=bus):
                if roles:
                    F.check_available()
                else:
                    with self.assertRaises(F.PackageInstallError):
                        F.check_available()
            self.assertEqual([call[3] for call in bus.calls], [
                "StartServiceByName", "GetNameOwner", "GetConnectionUnixUser", "Get"])
            self.assertEqual(bus.calls[-1][5:], ((F._SERVICE, "Roles"), 0))
            self.assertTrue(bus.closed)

    def test_one_unsigned_local_install_with_real_interactive_indication(self):
        from gi.repository import Gio
        bus = FakeBus()
        self.assertEqual(self.transact(bus), [])
        install = [call for call in bus.calls if call[3] == "InstallFiles"]
        self.assertEqual(install, [
            (bus.owner, bus.path, F._TRANSACTION, "InstallFiles", "(tas)", (0, [str(PACKAGE)]),
             int(Gio.DBusCallFlags.ALLOW_INTERACTIVE_AUTHORIZATION)),
        ])
        self.assertIn((bus.owner, bus.path, F._TRANSACTION, "SetHints", "(as)",
                       (["interactive=true", "background=false"],), 0), bus.calls)
        self.assertTrue(bus.closed)
        self.assertFalse(bus.subscriptions)

    def test_wrong_sender_and_path_are_not_a_receipt(self):
        with self.assertRaises(F.PackageInstallUnconfirmed):
            self.transact(FakeBus(wrong_signal_only=True))

    def test_native_ubuntu_denial_is_a_retryable_cancellation(self):
        # Exact stock Ubuntu 26.04 reply after clicking the real Deny button.
        with self.assertRaisesRegex(F.PackageInstallCancelled, "didn’t approve"):
            self.transact(FakeBus(result=2, error=48))

    def test_backend_and_priority_cancellations_do_not_claim_user_denial(self):
        for exit_code in (3, 9):
            with self.subTest(exit_code=exit_code), self.assertRaisesRegex(
                    F.PackageInstallCancelled, "Ubuntu cancelled the package operation"):
                self.transact(FakeBus(result=exit_code))

    def test_disk_full_is_never_an_authorization_outcome(self):
        for exit_code in (2, 3, 1):
            with self.subTest(exit_code=exit_code), self.assertRaisesRegex(F.PackageInstallError, "disk space") as cm:
                self.transact(FakeBus(result=exit_code, error=46))
            self.assertIs(type(cm.exception), F.PackageInstallError)

    def test_need_untrusted_and_other_failures_are_not_cancellation(self):
        for exit_code, error in ((8, None), (2, 56)):
            with self.subTest(exit_code=exit_code, error=error), self.assertRaises(F.PackageInstallError) as cm:
                self.transact(FakeBus(result=exit_code, error=error))
            self.assertIs(type(cm.exception), F.PackageInstallError)

    def test_error_and_success_cannot_be_accepted_together(self):
        for error in (48, 56):
            with self.subTest(error=error), self.assertRaises(F.PackageInstallError) as cm:
                self.transact(FakeBus(error=error))
            self.assertIs(type(cm.exception), F.PackageInstallError)

    def test_cancel_before_submission_does_not_call_installfiles(self):
        bus = FakeBus()
        with self.assertRaises(F.PackageInstallCancelled):
            self.transact(bus, may_start=lambda: False)
        self.assertNotIn("InstallFiles", [call[3] for call in bus.calls])
        self.assertTrue(bus.closed)

    def install(self, bus, dpkg_versions, launcher):
        with (patch.object(F, "_check_file", return_value=PACKAGE) as check,
              patch.object(F, "_installed_version", side_effect=dpkg_versions) as dpkg,
              patch.object(F, "_system_connection", return_value=bus)):
            result = F.install_ubuntu(PACKAGE, VERSION, expected_sha256="a" * 64,
                                      expected_size=300, installed_launcher=launcher)
        return result, check.call_count, dpkg.call_count

    def test_launch_target_only_after_exact_dpkg_install(self):
        launcher = Mock(return_value=LAUNCHER)
        self.assertEqual(self.install(FakeBus(), [None, VERSION], launcher), (LAUNCHER, 1, 2))
        launcher.assert_called_once_with()

    def test_post_install_wrong_version_and_failed_approval_never_resolve_launcher(self):
        for bus, dpkg in ((FakeBus(), [None, VERSION.replace("0.0.2", "0.0.3")]),
                          (FakeBus(error=48, result=2), [None]),
                          (FakeBus(error=46, result=2), [None])):
            launcher = Mock(return_value=LAUNCHER)
            with self.assertRaises(F.PackageInstallError):
                self.install(bus, dpkg, launcher)
            launcher.assert_not_called()

    def test_existing_build_skips_reinstall_but_not_launcher_verification(self):
        bus = FakeBus()
        self.assertEqual(self.install(bus, [VERSION], lambda: LAUNCHER), (LAUNCHER, 0, 1))
        self.assertFalse(bus.calls)
        with self.assertRaises(F.PackageInstallError):
            self.install(bus, [VERSION], lambda: PACKAGE)

    def test_dpkg_query_alone_cannot_authorize_uninstall(self):
        with (patch.object(F, "_installed_version", return_value=VERSION),
              patch.object(F, "_packagekit", return_value=[(2, ID), (1, ID.replace("0.0.2", "0.0.3"))]) as call):
            with self.assertRaises(F.PackageInstallError):
                F.remove_ubuntu(VERSION)
            self.assertEqual([args.args[0] for args in call.call_args_list], ["lookup"])

    def test_remove_only_exact_package_with_no_autoremove_or_deps(self):
        buses = [FakeBus(), FakeBus()]
        with (patch.object(F, "_installed_version", side_effect=[VERSION, VERSION, None]) as installed,
              patch.object(F, "_system_connection", side_effect=buses)):
            F.remove_ubuntu(VERSION)
        resolve = [call for call in buses[0].calls if call[3] == "Resolve"]
        self.assertEqual([(call[4], call[5], call[6]) for call in resolve],
                         [("(tas)", (4, ["symul-ubuntu-managed"]), 0)])
        remove = [call for call in buses[1].calls if call[3] == "RemovePackages"]
        self.assertEqual([(call[4], call[5]) for call in remove], [("(tasbb)", (0, [ID], False, False))])
        self.assertEqual(installed.call_args.kwargs, {"allow_config_only": True})


if __name__ == "__main__":
    main()
