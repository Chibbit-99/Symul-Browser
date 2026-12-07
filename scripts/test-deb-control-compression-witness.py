#!/usr/bin/env python3
"""Test-only witness for one synthetic Debian control gzip stream.

The outer envelope check intentionally does not validate gzip contents. This
fixture exercises the next seam in memory, against invented archives only.
Neither result proves package metadata, safety, or permission to distribute.
"""

import gzip
import hashlib
from io import BytesIO
from pathlib import Path
import random
import re
import runpy
import tarfile
import unittest
import zlib

ENVELOPE = runpy.run_path(str(Path(__file__).with_name("deb-envelope-preflight.py")))
OuterPin = ENVELOPE["OuterPin"]
verify_envelope = ENVELOPE["verify_envelope"]
COMPRESSED_LIMIT = 128 * 1024
DECODED_LIMIT = 64 * 1024
READ_BYTES = 23  # Small on purpose: split test fixtures across decoder calls.
LOWER_SHA256 = re.compile(r"[0-9a-f]{64}", re.ASCII)


def sha(value):
    return hashlib.sha256(value).hexdigest()


def check_control_bytes(raw, outer_pin, expected_size, expected_sha):
    """Synthetic observation only; no path lookup, payload extraction or output."""
    if not (
        type(raw) is bytes and type(expected_size) is int and 0 < expected_size <= DECODED_LIMIT
        and type(expected_sha) is str and LOWER_SHA256.fullmatch(expected_sha)
    ):
        raise ValueError("invalid independently selected control witness")
    verified = verify_envelope(BytesIO(raw), outer_pin)
    control = verified.members[1]
    if control.name != "control.tar.gz" or control.size > COMPRESSED_LIMIT:
        raise ValueError("unsupported fixture control member")
    selected = memoryview(raw)[control.offset:control.offset + control.size]
    decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)
    digest = hashlib.sha256()
    seen = 0
    for offset in range(0, len(selected), READ_BYTES):
        part = selected[offset:offset + READ_BYTES]
        try:
            plain = decoder.decompress(part, DECODED_LIMIT - seen + 1)
        except zlib.error as error:
            raise ValueError("corrupt control gzip stream or trailer") from error
        seen += len(plain)
        if seen > DECODED_LIMIT or decoder.unconsumed_tail:
            raise ValueError("decoded control exceeds fixture bound")
        if decoder.unused_data or (decoder.eof and offset + len(part) != len(selected)):
            raise ValueError("extra bytes or gzip member after control stream")
        digest.update(plain)
    if not decoder.eof:
        raise ValueError("control gzip stream did not complete")
    observed_sha = digest.hexdigest()
    if (seen, observed_sha) != (expected_size, expected_sha):
        raise ValueError("decoded control differs from independent witness")
    return seen, observed_sha


def fake_tar(contents):
    buffer = BytesIO()
    with tarfile.open(fileobj=buffer, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        row = tarfile.TarInfo("./control")
        row.size = len(contents)
        tar.addfile(row, BytesIO(contents))
    return buffer.getvalue()


EXPECTED = fake_tar(b"Package: synthetic-only\nDescription: inert control envelope\n")
OTHER = fake_tar(b"Package: synthetic-only\nDescription: alternate fixture text\n")


def ar_entry(name, contents):
    name_bytes = name.encode("ascii")
    header = b"".join((
        name_bytes.ljust(16), b"1710000123  ", b"0     0     ", b"100644  ",
        str(len(contents)).encode("ascii").ljust(10), b"`\n",
    ))
    assert len(header) == 60
    return header + contents + (b"\n" if len(contents) & 1 else b"")


def synthetic_envelope(control, data=None):
    if data is None:
        data = gzip.compress(b"inert data lane; never a package payload", mtime=0)
    raw = b"".join((
        b"!<arch>\n", ar_entry("debian-binary", b"2.0\n"),
        ar_entry("control.tar.gz", control), ar_entry("data.tar.gz", data),
    ))
    return raw, OuterPin(len(raw), sha(raw))


class ControlCompressionWitnessTest(unittest.TestCase):
    def rejects_after_outer_success(self, control, reason):
        raw, outer = synthetic_envelope(control)
        envelope = verify_envelope(BytesIO(raw), outer)
        self.assertEqual(envelope.members[1].sha256, sha(control))
        with self.assertRaisesRegex(ValueError, reason):
            check_control_bytes(raw, outer, len(EXPECTED), sha(EXPECTED))

    def test_exact_control_completes_even_with_separate_valid_data_stream(self):
        control = gzip.compress(EXPECTED, mtime=0)
        raw, outer = synthetic_envelope(control, gzip.compress(OTHER, mtime=0))
        self.assertGreater(len(control), READ_BYTES)
        self.assertEqual(
            check_control_bytes(raw, outer, len(EXPECTED), sha(EXPECTED)),
            (len(EXPECTED), sha(EXPECTED)),
        )

    def test_valid_but_wrong_control_cannot_borrow_the_expected_decoded_pin(self):
        self.assertEqual(len(EXPECTED), len(OTHER))
        self.assertNotEqual(sha(EXPECTED), sha(OTHER))
        self.rejects_after_outer_success(gzip.compress(OTHER, mtime=0), "independent witness")
        raw, outer = synthetic_envelope(
            gzip.compress(OTHER, mtime=0), gzip.compress(EXPECTED, mtime=0),
        )
        with self.assertRaisesRegex(ValueError, "independent witness"):
            check_control_bytes(raw, outer, len(EXPECTED), sha(EXPECTED))

    def test_late_crc_size_and_truncation_produce_no_witness(self):
        good = gzip.compress(EXPECTED, mtime=0)
        for where in (-8, -4):
            damaged = bytearray(good)
            damaged[where] ^= 0x80
            with self.subTest(trailer_offset=where):
                self.rejects_after_outer_success(bytes(damaged), "stream or trailer")
        self.rejects_after_outer_success(good[:-1], "did not complete")

    def test_additional_gzip_member_or_raw_tail_fails_at_exact_selected_eof(self):
        good = gzip.compress(EXPECTED, mtime=0)
        for tail in (gzip.compress(b"second fixture", mtime=0), b"\0", b"trailing text"):
            with self.subTest(tail_size=len(tail)):
                self.rejects_after_outer_success(good + tail, "extra bytes or gzip member")

    def test_expansion_bound_is_enforced_before_complete_decoding(self):
        self.rejects_after_outer_success(
            gzip.compress(b"x" * (DECODED_LIMIT + 1), mtime=0), "fixture bound"
        )

        exact = b"x" * DECODED_LIMIT
        raw, outer = synthetic_envelope(gzip.compress(exact, mtime=0))
        self.assertEqual(check_control_bytes(raw, outer, len(exact), sha(exact)),
                         (len(exact), sha(exact)))

    def test_selected_compressed_member_has_its_own_bound(self):
        # Deterministic incompressible fixture to exceed the compressed cap.
        data = random.Random(52).randbytes(COMPRESSED_LIMIT + 1)
        control = gzip.compress(data, mtime=0)
        self.assertGreater(len(control), COMPRESSED_LIMIT)
        self.rejects_after_outer_success(control, "unsupported fixture control member")

    def test_cannot_substitute_outer_pin_while_decoded_control_matches(self):
        control = gzip.compress(EXPECTED, mtime=0)
        raw, original = synthetic_envelope(control, gzip.compress(b"a", mtime=0))
        different, _ = synthetic_envelope(control, gzip.compress(b"b", mtime=0))
        self.assertEqual(len(raw), len(different))
        with self.assertRaisesRegex(ValueError, "outer SHA-256 mismatch"):
            check_control_bytes(different, original, len(EXPECTED), sha(EXPECTED))


if __name__ == "__main__":
    unittest.main()
