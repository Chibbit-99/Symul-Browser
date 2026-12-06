#!/usr/bin/env python3
"""Exercise only invented source archives; do not access a Cargo cache."""

from dataclasses import replace
import gzip
import hashlib
import io
from pathlib import Path
import runpy
import tarfile
import unittest
from unittest.mock import patch
import zlib

MODEL = runpy.run_path(str(Path(__file__).with_name("rust-notice-source-receipt.py")))
SourcePin = MODEL["SourcePin"]
InvalidArchive = MODEL["InvalidArchive"]
collect_notice = MODEL["collect_notice"]
ROOT = "fixture-crate-1.2.3"
NOTICE = b"Fixture notice only.\n"


def tar_bytes(entries, *, archive_format=tarfile.USTAR_FORMAT):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w", format=archive_format) as archive:
        for name, kind, body in entries:
            header = tarfile.TarInfo(name)
            header.type = kind
            header.mode = 0o755 if kind == tarfile.DIRTYPE else 0o644
            header.size = len(body)
            if kind in (tarfile.SYMTYPE, tarfile.LNKTYPE):
                header.linkname = f"{ROOT}/LICENSE"
            archive.addfile(header, io.BytesIO(body))
    return buffer.getvalue()


def regular(path, body=NOTICE):
    return path, tarfile.REGTYPE, body


def fixture(raw, *, version="1.2.3", notice="LICENSE"):
    archive = gzip.compress(raw, mtime=0)
    pin = SourcePin("fixture-crate", version, MODEL["REGISTRY"],
                    hashlib.sha256(archive).hexdigest(), notice)
    return pin, archive


def refresh(pin, archive):
    return replace(pin, archive_sha256=hashlib.sha256(archive).hexdigest()), archive


class RustNoticeSourceTest(unittest.TestCase):
    def setUp(self):
        self.entries = [(ROOT + "/", tarfile.DIRTYPE, b""), regular(f"{ROOT}/LICENSE"),
                        regular(f"{ROOT}/src/lib.rs", b"not a notice")]
        self.raw = tar_bytes(self.entries)
        self.pin, self.archive = fixture(self.raw)

    def rejects(self, reason, raw):
        with self.assertRaisesRegex(InvalidArchive, reason):
            collect_notice(*fixture(raw))

    def test_identical_notice_is_independently_keyed_for_each_crate_archive(self):
        first = collect_notice(self.pin, self.archive)
        pin2, archive2 = fixture(
            tar_bytes([regular("fixture-crate-1.2.4/LICENSE")]), version="1.2.4"
        )
        second = collect_notice(pin2, archive2)
        self.assertEqual((first.pin, second.pin), (self.pin, pin2))
        self.assertNotEqual(first.pin.archive_sha256, second.pin.archive_sha256)
        self.assertEqual(first.notice_bytes, len(NOTICE))
        self.assertEqual(first.notice_sha256, hashlib.sha256(NOTICE).hexdigest())
        self.assertEqual(second.notice_sha256, first.notice_sha256)
        self.assertEqual(collect_notice(self.pin, self.archive), first)

    def test_ustar_prefix_and_exact_case_sensitive_name(self):
        notice = "a" * 70 + "/" + "b" * 70 + "/LICENSE"
        pin, archive = fixture(tar_bytes([regular(f"{ROOT}/{notice}")]), notice=notice)
        self.assertEqual(collect_notice(pin, archive).notice_bytes, len(NOTICE))
        with self.assertRaisesRegex(InvalidArchive, "exact notice missing"):
            collect_notice(replace(pin, notice_path=notice.lower()), archive)

    def test_locked_digest_precedes_even_the_start_of_gzip_processing(self):
        changed = gzip.compress(tar_bytes(self.entries + [regular(f"{ROOT}/README")]), mtime=0)
        with patch.object(zlib, "decompressobj", wraps=zlib.decompressobj) as decoder:
            with self.assertRaisesRegex(InvalidArchive, "locked archive checksum mismatch"):
                collect_notice(self.pin, changed)
            decoder.assert_not_called()
        for pin in (
            replace(self.pin, source="git+https://example.invalid"),
            replace(self.pin, version="01.2.3"),
            replace(self.pin, notice_path="../LICENSE"),
        ):
            with self.subTest(pin=pin), self.assertRaises(InvalidArchive):
                collect_notice(pin, self.archive)

    def test_digest_valid_hostile_members_fail_even_after_notice(self):
        for entry, reason in (
            ((f"{ROOT}/link", tarfile.SYMTYPE, b""), "unsupported tar member"),
            ((f"{ROOT}/link", tarfile.LNKTYPE, b""), "unsupported tar member"),
            ((f"{ROOT}/fifo", tarfile.FIFOTYPE, b""), "unsupported tar member"),
            (regular(f"{ROOT}/a/../README"), "unsafe member path"),
            (regular(f"{ROOT}/./README"), "unsafe member path"),
            (regular(f"{ROOT}//README"), "unsafe member path"),
            (regular(f"{ROOT}/a\\README"), "unsafe member path"),
            (regular("/LICENSE"), "unsafe member path"),
            (regular("another-1.2.3/LICENSE"), "wrong package root"),
        ):
            with self.subTest(entry=entry):
                self.rejects(reason, tar_bytes(self.entries + [entry]))
        self.rejects("unsupported tar header", tar_bytes(self.entries, archive_format=tarfile.GNU_FORMAT))
        self.rejects("unsupported tar member", tar_bytes(
            self.entries + [regular(f"{ROOT}/" + "z" * 101)], archive_format=tarfile.PAX_FORMAT
        ))

    def test_late_duplicates_and_case_collisions_fail(self):
        for path in (f"{ROOT}/LICENSE", f"{ROOT}/license", f"{ROOT}/SRC/lib.rs"):
            with self.subTest(path=path):
                self.rejects("duplicate or case-colliding", tar_bytes(self.entries + [regular(path)]))

    def test_missing_empty_and_nonregular_target(self):
        for entries, reason in (
            ([regular(f"{ROOT}/License")], "exact notice missing"),
            ([regular(f"{ROOT}/LICENSE", b"")], "invalid selected regular notice"),
            ([(f"{ROOT}/LICENSE/", tarfile.DIRTYPE, b"")], "invalid selected regular notice"),
        ):
            with self.subTest(reason=reason):
                self.rejects(reason, tar_bytes(entries))

    def test_compressed_expanded_notice_and_member_budgets(self):
        oversized = bytes(MODEL["MAX_COMPRESSED"] + 1)
        with self.assertRaisesRegex(InvalidArchive, "compressed budget exceeded"):
            collect_notice(*refresh(self.pin, oversized))
        self.rejects("expanded budget exceeded", bytes(MODEL["MAX_EXPANDED"] + 1))
        self.rejects("invalid selected regular notice", tar_bytes(
            [regular(f"{ROOT}/LICENSE", bytes(MODEL["MAX_NOTICE"] + 1))]
        ))
        self.rejects("member budget exceeded", tar_bytes(
            self.entries + [regular(f"{ROOT}/extra/{i}", b"") for i in range(MODEL["MAX_MEMBERS"])]
        ))

    def test_gzip_and_tar_end_requirements(self):
        for archive, reason in (
            (self.archive[:-2], "incomplete gzip stream"),
            (self.archive + b"extra", "trailing gzip data"),
            (self.archive + self.archive, "trailing gzip data"),
        ):
            with self.subTest(reason=reason), self.assertRaisesRegex(InvalidArchive, reason):
                collect_notice(*refresh(self.pin, archive))
        self.rejects("truncated tar block", self.raw[:-1])
        self.rejects("truncated tar member", self.raw[:512 * 4])
        self.rejects("missing tar end marker", self.raw[:512 * 5])
        self.rejects("incomplete tar ending", self.raw[:512 * 6])
        self.rejects("nonzero trailing tar data", self.raw + self.raw)
        corrupt = bytearray(self.raw)
        corrupt[512] ^= 1
        self.rejects("invalid tar checksum", bytes(corrupt))
        corrupt = bytearray(self.raw)
        corrupt[512 * 3 - 1] = 1
        self.rejects("nonzero member padding", bytes(corrupt))


if __name__ == "__main__":
    unittest.main()
