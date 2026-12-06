#!/usr/bin/python3 -I
"""Synthetic-only tests; no vendor archive, license, binary or credits are read."""

import bz2
from dataclasses import replace
import hashlib
from io import BytesIO
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

SUBJECT = runpy.run_path(str(Path(__file__).with_name("verify-linux-cef-notices.py")))
ROOT = SUBJECT["ROOT"]
LICENSE = b"synthetic bytes; not the CEF license\n"
CREDITS = b"<!doctype html><title>fake synthetic credits only</title>"
L = ROOT + "/LICENSE.txt"
C = ROOT + "/CREDITS.html"
B = ROOT + "/Release/libcef.so"
LIB_BYTES = b"inert containment fixture; not a shared library\n"


def sha(raw):
    return hashlib.sha256(raw).hexdigest()


def tar_bytes(extra=(), *, notices=None, dialect=tarfile.GNU_FORMAT):
    stream = BytesIO()
    fake_notices = [(L, LICENSE), (C, CREDITS)] if notices is None else notices
    with tarfile.open(fileobj=stream, mode="w", format=dialect) as tar:
        root = tarfile.TarInfo(ROOT)
        root.type = tarfile.DIRTYPE
        tar.addfile(root)
        for name, payload in [*fake_notices, *extra]:
            if isinstance(name, tarfile.TarInfo):
                member = name
            else:
                member = tarfile.TarInfo(name)
            member.size = len(payload)
            tar.addfile(member, BytesIO(payload))
    return stream.getvalue()


def fixture_policy(packed, **overrides):
    return replace(SUBJECT["VENDOR"], archive_bytes=len(packed),
                   catalog_sha1=hashlib.sha1(packed, usedforsecurity=False).hexdigest(),
                   license_bytes=len(LICENSE), license_sha256=sha(LICENSE), **overrides)


def verify(packed, *, policy=None, outer=None, credits=None, stream=None, libcef=None):
    return SUBJECT["verify"](
        BytesIO(packed) if stream is None else stream,
        sha(packed) if outer is None else outer,
        sha(CREDITS) if credits is None else credits,
        libcef_pin=libcef,
        policy=fixture_policy(packed) if policy is None else policy,
    )


class NoticePreflightTest(unittest.TestCase):
    def test_exact_notices_for_synthetic_gnu_and_ustar(self):
        for dialect, kind in ((tarfile.GNU_FORMAT, "gnu"), (tarfile.USTAR_FORMAT, "ustar")):
            with self.subTest(dialect=dialect):
                got = verify(bz2.compress(tar_bytes(dialect=dialect)))
                self.assertEqual(got["tar_dialect"], kind)
                self.assertEqual(got["notice_members"], {
                    "LICENSE.txt": {"bytes": len(LICENSE), "sha256": sha(LICENSE)},
                    "CREDITS.html": {"bytes": len(CREDITS), "sha256": sha(CREDITS)},
                })
                self.assertIs(got["archive_origin_or_redistribution_approved_here"], False)

    def test_canonical_gnu_long_sdk_name_does_not_alias_notices(self):
        path = ROOT + "/include/" + "fixture_subdir/" * 4 + "fake_header.h"
        self.assertGreater(len(path), 100)
        got = verify(bz2.compress(tar_bytes([(path, b"inert header")])))
        self.assertEqual(set(got["notice_members"]), {"LICENSE.txt", "CREDITS.html"})

    def test_opt_in_libcef_binding_only_compares_the_short_regular_member(self):
        expected_flattened = sha(LIB_BYTES)
        for dialect in (tarfile.GNU_FORMAT, tarfile.USTAR_FORMAT):
            with self.subTest(dialect=dialect):
                self.assertLess(len(B), 100)
                packed = bz2.compress(tar_bytes([(B, LIB_BYTES)], dialect=dialect))
                notice_only = verify(packed)
                self.assertNotIn("runtime_member", notice_only)
                got = verify(packed, libcef=expected_flattened)
                self.assertEqual(got.pop("runtime_member"), {
                    "source_member": "Release/libcef.so",
                    "flattened_name": "libcef.so",
                    "bytes": len(LIB_BYTES),
                    "sha256": expected_flattened,
                })
                self.assertEqual(got, notice_only)

    def test_opt_in_does_not_accept_mismatched_or_missing_flattened_identity(self):
        packed = bz2.compress(tar_bytes([(B, LIB_BYTES)]))
        altered = b"X" + LIB_BYTES[1:]
        with self.assertRaisesRegex(ValueError, "differs from the independent flattened"):
            verify(packed, libcef=sha(altered))
        with self.assertRaisesRegex(ValueError, "Missing exact Release/libcef.so"):
            verify(bz2.compress(tar_bytes()), libcef=sha(LIB_BYTES))
        with patch.object(bz2, "BZ2Decompressor", wraps=bz2.BZ2Decompressor) as decoder:
            with self.assertRaisesRegex(ValueError, "independent lowercase SHA-256 pin"):
                verify(packed, libcef="wrong")
            with self.assertRaisesRegex(ValueError, "Archive SHA-256 differs"):
                verify(packed, outer="0" * 64, libcef=sha(LIB_BYTES))
            decoder.assert_not_called()

    def test_opt_in_rejects_aliases_even_after_exact_member(self):
        for alias in (
            ROOT + "/libcef.so", ROOT + "/release/libcef.so",
            ROOT + "/Release/LibCef.so", ROOT + "/Resources/libcef.so",
            ROOT + "/sdk/" + "subdir/" * 10 + "libcef.so",
        ):
            with self.subTest(alias=alias):
                packed = bz2.compress(tar_bytes([(B, LIB_BYTES), (alias, LIB_BYTES)]))
                # The original notice-only format neither selects nor binds a library.
                self.assertNotIn("runtime_member", verify(packed))
                with self.assertRaisesRegex(ValueError, "libcef.so path or case alias"):
                    verify(packed, libcef=sha(LIB_BYTES))
        with self.assertRaisesRegex(ValueError, "Duplicate archive member"):
            verify(bz2.compress(tar_bytes([(B, LIB_BYTES), (B, LIB_BYTES)])),
                   libcef=sha(LIB_BYTES))

    def test_opt_in_rejects_a_link_empty_or_alternative_short_header(self):
        for kind in (tarfile.DIRTYPE, tarfile.SYMTYPE, tarfile.LNKTYPE):
            member = tarfile.TarInfo(B)
            member.type = kind
            if kind != tarfile.DIRTYPE:
                member.linkname = C
            with self.subTest(kind=kind), self.assertRaisesRegex(
                ValueError, "Unsupported tar record|nonempty short regular"
            ):
                verify(bz2.compress(tar_bytes([(member, b"")])), libcef=sha(LIB_BYTES))
        with self.assertRaisesRegex(ValueError, "nonempty short regular"):
            verify(bz2.compress(tar_bytes([(B, b"")])), libcef=sha(LIB_BYTES))

        def rewrite(offset, value, dialect):
            raw = bytearray(tar_bytes([(B, LIB_BYTES)], dialect=dialect))
            block = 5 * 512  # root, then two one-block notice bodies and their headers
            raw[block + offset:block + offset + len(value)] = value
            raw[block + 148:block + 156] = b" " * 8
            digest = sum(raw[block:block + 512])
            raw[block + 148:block + 156] = f"{digest:06o}".encode("ascii") + b"\0 "
            return bz2.compress(raw)

        with self.assertRaisesRegex(ValueError, "Unsupported GNU metadata"):
            verify(rewrite(482, b"1", tarfile.GNU_FORMAT), libcef=sha(LIB_BYTES))
        # Independently forge a USTAR path-prefix alias of the same logical
        # leaf. It is syntactically readable, but not the one short identity.
        raw = bytearray(tar_bytes([(B, LIB_BYTES)], dialect=tarfile.USTAR_FORMAT))
        block = 5 * 512
        raw[block:block + 100] = b"libcef.so".ljust(100, b"\0")
        raw[block + 345:block + 500] = (ROOT + "/Release").encode().ljust(155, b"\0")
        raw[block + 148:block + 156] = b" " * 8
        digest = sum(raw[block:block + 512])
        raw[block + 148:block + 156] = f"{digest:06o}".encode("ascii") + b"\0 "
        with self.assertRaisesRegex(ValueError, "nonempty short regular"):
            verify(bz2.compress(raw), libcef=sha(LIB_BYTES))

    def test_opt_in_never_emits_a_receipt_before_notices_and_end_of_archive(self):
        raw = tar_bytes([(B, LIB_BYTES)])
        packed = bz2.compress(raw)
        for damaged, reason in (
            (packed[:-7], "Truncated BZip2"),
            (packed + bz2.compress(b"late"), "trailing compressed data"),
            (bz2.compress(raw + b"damaged end"), "trailing tar data"),
            (bz2.compress(tar_bytes([(B, LIB_BYTES)],
                                    notices=[(L, LICENSE), (C, b"other credits")])),
             "credits differ"),
        ):
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                verify(damaged, libcef=sha(LIB_BYTES))

    def test_catalog_consistency_cannot_cover_a_bad_outer_pin(self):
        packed = bz2.compress(tar_bytes())
        with self.assertRaisesRegex(ValueError, "SHA-256 differs"):
            verify(packed, outer="0" * 64)
        with self.assertRaisesRegex(ValueError, "catalog SHA-1"):
            verify(packed, policy=replace(fixture_policy(packed), catalog_sha1="0" * 40))

    def test_missing_duplicate_and_path_alias_notice_fail(self):
        cases = [
            ([(L, LICENSE)], "missing notice member"),
            ([(L, LICENSE), (L, LICENSE), (C, CREDITS)], "Duplicate archive member"),
            ([(ROOT + "/./LICENSE.txt", LICENSE), (C, CREDITS)], "non-canonical tar path"),
            ([(ROOT + "/sdk/../LICENSE.txt", LICENSE), (C, CREDITS)], "non-canonical tar path"),
            ([("/" + L, LICENSE), (C, CREDITS)], "non-canonical tar path"),
        ]
        for members, error in cases:
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                verify(bz2.compress(tar_bytes(notices=members)))

    def test_even_approved_outer_hash_cannot_replace_pinned_license_or_credits(self):
        wrong_license = b"X" + LICENSE[1:]
        wrong_credits = CREDITS.replace(b"fake", b"junk")
        for contents, error in (
            ([(L, wrong_license), (C, CREDITS)], "license bytes differ"),
            ([(L, LICENSE), (C, wrong_credits)], "credits differ"),
        ):
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                verify(bz2.compress(tar_bytes(notices=contents)))

    def test_sample_credits_marker_split_across_blocks_is_denied(self):
        sample = b"x" * (SUBJECT["CHUNK"] - 7) + b"This is sample credits page."
        packed = bz2.compress(tar_bytes(notices=[(L, LICENSE), (C, sample)]))
        with self.assertRaisesRegex(ValueError, "sample credits"):
            verify(packed, credits=sha(sample))

    def test_links_and_pax_extensions_are_not_interpreted(self):
        for typ in (tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.GNUTYPE_SPARSE):
            member = tarfile.TarInfo(C)
            member.type = typ
            if typ in (tarfile.SYMTYPE, tarfile.LNKTYPE):
                member.linkname = L
            with self.subTest(typ=typ), self.assertRaisesRegex(ValueError, "Unsupported tar record"):
                verify(bz2.compress(tar_bytes(notices=[(L, LICENSE), (member, b"")])))
        member = tarfile.TarInfo(C)
        member.pax_headers = {"path": C}
        with self.assertRaisesRegex(ValueError, "Unsupported tar record"):
            verify(bz2.compress(tar_bytes(notices=[(L, LICENSE), (member, CREDITS)],
                                          dialect=tarfile.PAX_FORMAT)))

    def test_rejects_gnu_long_record_for_short_notice_identity(self):
        long = tarfile.TarInfo("././@LongLink")
        long.type = tarfile.GNUTYPE_LONGNAME
        with self.assertRaisesRegex(ValueError, "GNU long-name"):
            verify(bz2.compress(tar_bytes(notices=[(L, LICENSE), (long, C.encode() + b"\0"),
                                                  (C, CREDITS)])))

    def test_rejects_wrong_magic_and_wrong_size(self):
        raw = bytearray(tar_bytes())
        raw[257:265] = b"unknown!"
        with self.assertRaisesRegex(ValueError, "Unsupported tar dialect"):
            verify(bz2.compress(raw))
        packed = bz2.compress(tar_bytes())
        with self.assertRaisesRegex(ValueError, "compressed archive size"):
            verify(packed, policy=replace(fixture_policy(packed), archive_bytes=len(packed) - 1))

    def test_member_count_and_uncompressed_budget_fail_closed(self):
        packed = bz2.compress(tar_bytes())
        for policy, error in (
            (fixture_policy(packed, max_members=2), "Too many tar records"),
            (fixture_policy(packed, max_tar_bytes=2 * SUBJECT["BLOCK"]), "Oversized decompressed"),
        ):
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                verify(packed, policy=policy)

    def test_truncated_extra_tar_and_extra_bz2_members_fail(self):
        raw = tar_bytes()
        packed = bz2.compress(raw)
        for changed, error in (
            (packed[:-7], "Truncated BZip2"),
            (bz2.compress(raw + b"extra"), "trailing tar data"),
            (packed + bz2.compress(b"extra"), "trailing compressed data"),
            (packed + b"\0", "trailing compressed data"),
        ):
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                verify(changed)

    def test_rehashes_the_same_stream_after_initial_verification(self):
        sizes = {}
        for i in range(100):
            packed = bz2.compress(tar_bytes([(ROOT + "/fake", bytes([i]))]))
            if len(packed) in sizes:
                original, substituted = sizes[len(packed)], packed
                break
            sizes[len(packed)] = packed
        else:
            self.fail("synthetic same-compressed-length pair unavailable")
        self.assertNotEqual(sha(original), sha(substituted))

        class MutableSource(BytesIO):
            def seek(self, offset, whence=0):
                super().seek(0)
                self.write(substituted)
                return super().seek(offset, whence)

        with self.assertRaisesRegex(ValueError, "bytes changed"):
            verify(original, stream=MutableSource(original))


    def test_cli_refuses_symlink_hardlink_and_fifo_without_a_blocking_open(self):
        with tempfile.TemporaryDirectory(prefix="symul-cef-fake-input-") as work:
            root = Path(work)
            archive = root / SUBJECT["ARCHIVE"]
            other = root / "inert"
            other.write_bytes(b"synthetic, never compressed")
            helper = Path(__file__).with_name("verify-linux-cef-notices.py")
            for kind, error in (("symlink", "symbolic links"),
                                ("hardlink", "regular, single-link"), ("fifo", "regular, single-link")):
                with self.subTest(kind=kind):
                    if kind == "symlink":
                        archive.symlink_to(other)
                    elif kind == "hardlink":
                        os.link(other, archive)
                    else:
                        os.mkfifo(archive, 0o600)
                    finished = subprocess.run(
                        [sys.executable, "-I", str(helper), "--archive", str(archive),
                         "--archive-sha256", "a" * 64, "--credits-sha256", "b" * 64],
                        text=True, capture_output=True, check=False, timeout=3,
                    )
                    self.assertEqual(finished.returncode, 1, finished)
                    self.assertIn(error, finished.stderr)
                    self.assertFalse(finished.stdout)
                    archive.unlink()

if __name__ == "__main__":
    unittest.main()
