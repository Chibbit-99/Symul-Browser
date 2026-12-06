#!/usr/bin/env python3
"""Exercise identical inert receipt cases on Linux and Windows."""

from dataclasses import replace
import hashlib
import json
from pathlib import Path
import runpy
import unittest
from unittest.mock import patch

MODEL = runpy.run_path(str(Path(__file__).with_name("release-candidate-receipt-fixture.py")))
Fixture = MODEL["Fixture"]
FixtureMismatch = MODEL["FixtureMismatch"]
SyntheticPin = MODEL["SyntheticPin"]
verify_inventory = MODEL["verify_inventory"]

ARTIFACT = b"symul-stage-fixture-v1\n"
ARTIFACT_SHA = "b51221ab19319d1d53c335ccb81c598863b2d2460698cb59f24bfc293dc810e6"
SOURCE = "0123456789abcdef0123456789abcdef01234567"
CEF_SHA = "82f4893a110a16026204b791d1e474891e5665d60315e9c19a44d1e189181489"
WINDOWS_CEF_SHA = "42ba11e0342662c5ff1d3365c3dee0fa1b3f2857d55dda4e15cd925433f50c1c"
PREVIEW_NAME = "symul-0.1.0-preview.1-linux-x86_64-0123456789ab.tar.gz"
PIN = SyntheticPin(
    channel="preview",
    version="0.1.0-preview.1",
    platform="linux",
    architecture="x86_64",
    kind="preview-tar",
    source_commit=SOURCE,
    cef_archive="cef-fixture-linux64-minimal.tar.bz2",
    cef_provenance="synthetic-linux-intake-v1",
    cef_sha256=CEF_SHA,
    artifact_size=23,
    artifact_sha256=ARTIFACT_SHA,
)
STATEMENT = {
    "schema": 1,
    "product": "symul",
    "channel": "preview",
    "version": "0.1.0-preview.1",
    "platform": "linux",
    "architecture": "x86_64",
    "kind": "preview-tar",
    "basename": PREVIEW_NAME,
    "source_commit": SOURCE,
    "cef_archive": "cef-fixture-linux64-minimal.tar.bz2",
    "cef_provenance": "synthetic-linux-intake-v1",
    "cef_sha256": CEF_SHA,
    "bytes": 23,
    "sha256": ARTIFACT_SHA,
}


def fixture(patch=None, *, artifact=ARTIFACT, pin=PIN):
    values = {**STATEMENT, **(patch or {})}
    return Fixture(json.dumps(values).encode("ascii"), artifact, pin)


class ReceiptFixtureTests(unittest.TestCase):
    def test_pinned_bytes_and_four_canonical_names_only_report_a_fixture_match(self):
        self.assertEqual(len(ARTIFACT), 23)
        self.assertEqual(hashlib.sha256(ARTIFACT).hexdigest(), ARTIFACT_SHA)
        self.assertEqual(
            hashlib.sha256(b"symul-cef-fixture-linux64-v1\n").hexdigest(), CEF_SHA
        )
        self.assertEqual(
            hashlib.sha256(b"symul-cef-fixture-windows64-v1\n").hexdigest(), WINDOWS_CEF_SHA
        )
        examples = [fixture()]
        for platform, kind, basename in (
            ("linux", "deb", "symul-0.1.0-linux-amd64.deb"),
            ("linux", "appimage", "Symul-0.1.0-linux-x86_64.AppImage"),
            ("windows", "exe", "Symul-0.1.0-windows-x64-setup.exe"),
        ):
            fields = {
                "channel": "stable", "version": "0.1.0", "platform": platform, "kind": kind
            }
            if platform == "windows":
                fields.update(
                    cef_archive="cef-fixture-windows64-signed.tar.xz",
                    cef_provenance="synthetic-windows-intake-v1",
                    cef_sha256=WINDOWS_CEF_SHA,
                )
            # These are only proposed names: all artifacts are the same inert text bytes.
            examples.append(
                fixture({**fields, "basename": basename}, pin=replace(PIN, **fields))
            )
        self.assertEqual(verify_inventory(tuple(examples)), "synthetic-consistency")

    def test_maximum_version_components_match_only_in_their_own_channel(self):
        stable = "65535.65535.65535"
        preview = "65535.65535.65535-preview.4294967295"
        cases = (
            ("stable", "deb", stable, "symul-65535.65535.65535-linux-amd64.deb"),
            (
                "preview", "preview-tar", preview,
                "symul-65535.65535.65535-preview.4294967295-linux-x86_64-0123456789ab.tar.gz",
            ),
        )
        examples = []
        for channel, kind, version, basename in cases:
            fields = {"channel": channel, "version": version, "kind": kind}
            examples.append(fixture({**fields, "basename": basename}, pin=replace(PIN, **fields)))
        self.assertEqual(verify_inventory(tuple(examples)), "synthetic-consistency")

        for channel, version in (("stable", preview), ("preview", stable)):
            fields = {"channel": channel, "version": version, "kind": "deb"}
            receipt = fixture(
                {**fields, "basename": f"symul-{version}-linux-amd64.deb"},
                pin=replace(PIN, **fields),
            )
            with self.subTest(channel=channel), self.assertRaisesRegex(
                FixtureMismatch, "invalid fixture version for channel"
            ):
                verify_inventory((receipt,))

    def test_agreeing_overflowed_pin_and_statement_fail_before_hashing(self):
        bound_error = "fixture version component exceeds its numeric bound"
        syntax_error = "invalid fixture version for channel"
        cases = (
            ("stable", "65536.1.0", bound_error),
            ("stable", "0.65536.0", bound_error),
            ("stable", "0.1.65536", bound_error),
            ("preview", "65536.1.0-preview.1", bound_error),
            ("preview", "0.65536.0-preview.1", bound_error),
            ("preview", "0.1.65536-preview.1", bound_error),
            ("preview", "0.1.0-preview.4294967296", bound_error),
            ("stable", "100000.1.0", syntax_error),
            ("preview", "0.1.0-preview.10000000000", syntax_error),
            ("stable", "9" * 1024 + ".1.0", syntax_error),
        )
        self.assertEqual(len(ARTIFACT), PIN.artifact_size)
        self.assertEqual(hashlib.sha256(ARTIFACT).hexdigest(), PIN.artifact_sha256)
        for channel, version, reason in cases:
            fields = {"channel": channel, "version": version, "kind": "deb"}
            receipt = fixture(
                {**fields, "basename": f"symul-{version}-linux-amd64.deb"},
                pin=replace(PIN, **fields),
            )
            with self.subTest(channel=channel, version=version[:48]):
                # Observe calls without replacing the real digest computation.
                with patch.object(hashlib, "sha256", wraps=hashlib.sha256) as sha256:
                    with self.assertRaisesRegex(FixtureMismatch, reason):
                        verify_inventory((receipt,))
                    sha256.assert_not_called()

    def test_wrong_scope_aliases_and_source_or_cef_drift(self):
        cases = (
            {"channel": "stable"}, {"channel": "nightly"}, {"version": "0.1.0-preview.01"},
            {"version": "00.1.0-preview.1"}, {"architecture": "amd64"},
            {"platform": "windows", "kind": "deb"}, {"kind": "unknown"},
            {"basename": "../" + PREVIEW_NAME}, {"basename": "..\\" + PREVIEW_NAME},
            {"basename": PREVIEW_NAME.upper()}, {"basename": PREVIEW_NAME + ".exe"},
            {"basename": PREVIEW_NAME.replace("symul", "s\u03c5mul")},
            {"source_commit": SOURCE[:-1] + "0"},
            {"source_commit": "f" + SOURCE[1:], "basename": PREVIEW_NAME.replace("0123", "f123")},
            {"cef_archive": "cef-fixture-windows64-signed.tar.xz"},
            {"cef_provenance": "other-source"}, {"cef_sha256": "0" * 64},
            {"cef_sha256": "0" * 40},
        )
        for patch in cases:
            with self.subTest(patch=patch), self.assertRaises(FixtureMismatch):
                verify_inventory((fixture(patch),))
        for platform, kind, alias in (
            ("linux", "deb", "symul-0.1.0-linux-x86_64.deb"),
            ("windows", "exe", "Symul-0.1.0-windows-amd64-setup.exe"),
        ):
            fields = {
                "channel": "stable", "version": "0.1.0", "platform": platform, "kind": kind
            }
            with self.subTest(alias=alias), self.assertRaises(FixtureMismatch):
                verify_inventory(
                    (fixture({**fields, "basename": alias}, pin=replace(PIN, **fields)),)
                )

    def test_invalid_expected_target_and_names_cannot_authorize_a_match(self):
        pins = (
            replace(PIN, platform="windows", kind="deb"),
            replace(PIN, architecture="x64"),
            replace(PIN, channel="stable"),
            replace(PIN, version="0.1.0-preview.0"),
            replace(PIN, source_commit="a" * 39),
            replace(PIN, cef_archive="../runtime"),
            replace(PIN, artifact_size=True),
            replace(PIN, artifact_size=0),
            replace(PIN, artifact_size=4097),
        )
        for invalid in pins:
            with self.subTest(pin=invalid), self.assertRaises(FixtureMismatch):
                verify_inventory((fixture(pin=invalid),))

    def test_invalid_schema_types_duplicates_and_authority_fields(self):
        for patch in (
            {"schema": True}, {"schema": 2}, {"bytes": 23.0}, {"bytes": True},
            {"sha256": ARTIFACT_SHA.upper()}, {"sha256": None},
            {"approved": True}, {"trusted": True}, {"native_verified": True}, {"publish": True},
        ):
            with self.subTest(patch=patch), self.assertRaises(FixtureMismatch):
                verify_inventory((fixture(patch),))
        base = fixture()
        statements = (
            b"{", b"[]", b"\xff", b'{"bytes":NaN}', b" " * 8193,
            b'{"schema":1,' + base.statement[1:],
            b'{"schem\\u0061":1,' + base.statement[1:],
            b"[" * 1800 + b"]" * 1800,
            json.dumps({key: value for key, value in STATEMENT.items() if key != "schema"}).encode(),
        )
        for raw in statements:
            with self.subTest(raw=raw[:45]), self.assertRaises(FixtureMismatch):
                verify_inventory((replace(base, statement=raw),))

    def test_same_length_changes_and_coordinated_receipt_rewrite_fail(self):
        edited = b"X" + ARTIFACT[1:]
        for artifact in (ARTIFACT[:-1], ARTIFACT + b"x", edited, bytearray(ARTIFACT)):
            with self.subTest(artifact=artifact), self.assertRaises(FixtureMismatch):
                verify_inventory((fixture(artifact=artifact),))
        for patch in ({"bytes": 24}, {"sha256": "a" * 64}):
            with self.subTest(patch=patch), self.assertRaises(FixtureMismatch):
                verify_inventory((fixture(patch),))
        for altered in (edited, edited + b"!"):
            patch = {"bytes": len(altered), "sha256": hashlib.sha256(altered).hexdigest()}
            with self.subTest(patch=patch), self.assertRaises(FixtureMismatch):
                verify_inventory((fixture(patch, artifact=altered),))

    def test_duplicate_scopes_or_casefold_collisions_fail_before_artifact_check(self):
        first = fixture(artifact=b"not the pinned bytes")
        other_commit = "f" + SOURCE[1:]
        same_scope = fixture(
            {"source_commit": other_commit, "basename": PREVIEW_NAME.replace("0123", "f123")},
            pin=replace(PIN, source_commit=other_commit),
        )
        for second in (fixture(), fixture({"basename": PREVIEW_NAME.upper()}), same_scope):
            with self.assertRaisesRegex(FixtureMismatch, "duplicate fixture inventory identity"):
                verify_inventory((first, second))
        with self.assertRaises(FixtureMismatch):
            verify_inventory(())
        with self.assertRaises(FixtureMismatch):
            verify_inventory((fixture(),) * 17)


if __name__ == "__main__":
    unittest.main()
