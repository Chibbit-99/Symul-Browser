#!/usr/bin/env python3
"""Independently constructed inert ar envelopes; no dpkg, extraction, or I/O."""

from dataclasses import replace
from io import BytesIO
from pathlib import Path
import hashlib
import runpy
import unittest

M = runpy.run_path(str(Path(__file__).with_name("deb-envelope-preflight.py")))
OuterPin = M["OuterPin"]
InvalidEnvelope = M["InvalidEnvelope"]
verify_envelope = M["verify_envelope"]
VERSION = b"2.0\n"
# Fixed recognizable gzip header, arbitrary opaque bytes, fake trailer. The
# fixture deliberately does not contain a valid compressed tar archive.
GZIP = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\xff"
CONTROL = GZIP + b"fixture-control" + bytes(8)
DATA = GZIP + b"fixture-data" + bytes(8)


def frame(name, body, *, field=None, padded=True, padding=b"\n", slash=False):
    created = b"1710000123  "
    owner = b"0     0     "
    mode = b"100644  "
    name_field = (name + (b"/" if slash else b"")).ljust(16)
    length = str(len(body)).encode("ascii").ljust(10) if field is None else field
    header = name_field + created + owner + mode + length + b"`\n"
    assert len(header) == 60
    return header + body + (padding if len(body) % 2 and padded else b"")


def envelope(version=VERSION, control=CONTROL, data=DATA, *, slash=False):
    return (b"!<arch>\n" + frame(b"debian-binary", version, slash=slash)
            + frame(b"control.tar.gz", control, slash=slash)
            + frame(b"data.tar.gz", data, slash=slash))


def pin(raw):
    return OuterPin(len(raw), hashlib.sha256(raw).hexdigest())


class DebEnvelopeTest(unittest.TestCase):
    def rejects(self, raw, reason, *, expected=None):
        with self.assertRaisesRegex(InvalidEnvelope, reason):
            verify_envelope(BytesIO(raw), expected if expected is not None else pin(raw))

    def test_exact_three_member_evidence_and_independently_computed_offsets(self):
        self.assertEqual(len(CONTROL) % 2, 1)
        self.assertEqual(len(DATA) % 2, 0)
        for slash in (False, True):
            with self.subTest(slash=slash):
                raw = envelope(slash=slash)
                pinned = pin(raw)
                got = verify_envelope(BytesIO(raw), pinned)
                self.assertEqual(got.outer, pinned)
                self.assertEqual(
                    [(m.name, m.offset, m.size, m.sha256) for m in got.members],
                    [("debian-binary", 68, 4, hashlib.sha256(VERSION).hexdigest()),
                     ("control.tar.gz", 132, len(CONTROL), hashlib.sha256(CONTROL).hexdigest()),
                     ("data.tar.gz", 226, len(DATA), hashlib.sha256(DATA).hexdigest())],
                )

    def test_body_bound_uses_streaming_without_seek_or_unbounded_reads(self):
        data = GZIP + b"x" * (M["CHUNK"] + 7) + bytes(8)
        raw = envelope(data=data)

        class ShortStream:
            def __init__(self, source):
                self.source = BytesIO(source)
                self.calls = []

            def read(self, requested):
                self.calls.append(requested)
                assert 0 < requested <= M["CHUNK"]
                return self.source.read(min(requested, 2000))

        source = ShortStream(raw)
        evidence = verify_envelope(source, pin(raw))
        self.assertEqual(evidence.members[2].sha256, hashlib.sha256(data).hexdigest())
        self.assertIn(M["CHUNK"], source.calls)
        self.assertEqual(source.calls[-1], 1)

    def test_matching_outer_pin_cannot_admit_an_extra_member_or_bytes(self):
        raw = envelope()
        for trailing in (frame(b"_gpgorigin", b"not a signature"), b"\n", raw):
            with self.subTest(tail=len(trailing)):
                self.rejects(raw + trailing, "Extra data")
                self.rejects(raw + trailing, "trailing bytes", expected=pin(raw))

    def test_order_and_unsupported_names_have_no_compatibility_fallback(self):
        first = b"!<arch>\n" + frame(b"debian-binary", VERSION)
        last = frame(b"data.tar.gz", DATA)
        for substitute in (
            (b"data.tar.gz", DATA), (b"_compat", b"extra"),
            (b"//", b"names"), (b"#1/3", b"abc"), (b"control.tar.xz", CONTROL),
            (b"control.tar.gz/", CONTROL), (b"Control.tar.gz", CONTROL),
        ):
            name, body = substitute
            # Directly attach a second terminator for the slash case.
            middle = frame(name, body, slash=name.endswith(b"/") and name != b"//")
            with self.subTest(name=name):
                self.rejects(first + middle + last, "Unexpected ar member")
        self.rejects(first + frame(b"control.tar.gz", CONTROL) + frame(b"control.tar.gz", CONTROL),
                     "Unexpected ar member")

    def test_rejects_bad_ar_length_header_padding_and_eof(self):
        first = b"!<arch>\n" + frame(b"debian-binary", VERSION)
        last = frame(b"data.tar.gz", DATA)
        for field in (b"01        ", b"+33       ", b"33x       ", b" 33       "):
            with self.subTest(field=field):
                self.rejects(first + frame(b"control.tar.gz", CONTROL, field=field) + last,
                             "Noncanonical ar decimal")
        self.rejects(first + frame(b"control.tar.gz", CONTROL, field=b"9999999999") + last,
                     "beyond independently pinned size")
        self.rejects(first + frame(b"control.tar.gz", CONTROL, padding=b"\0") + last,
                     "Noncanonical odd ar member padding")
        self.rejects(first + frame(b"control.tar.gz", CONTROL, padded=False) + last,
                     "Noncanonical odd ar member padding")
        raw = envelope()
        self.rejects(raw[:-1], "beyond independently pinned size")
        self.rejects(raw[:-1], "Truncated or invalid", expected=pin(raw))
        changed = bytearray(raw)
        changed[8 + 58] = ord("!")
        self.rejects(bytes(changed), "header trailer")
        changed = bytearray(raw)
        changed[8 + 28] = ord("1")
        self.rejects(bytes(changed), "Unsupported ar owner")

    def test_requires_narrow_format_and_positive_gzip_marker(self):
        self.rejects(envelope(version=b"2.1\n"), "Debian format 2.0")
        self.rejects(envelope(version=b"2.0\nextra"), "Debian format 2.0")
        self.rejects(envelope(control=GZIP), "Compressed member is too short")
        for bad_control in (
            b"\x1f\x8b\x09" + CONTROL[3:],
            GZIP[:3] + b"\x80" + CONTROL[4:],
            b"XZ!" + CONTROL[3:],
        ):
            with self.subTest():
                self.rejects(envelope(control=bad_control), "gzip marker")

    def test_pin_input_and_same_length_drift_never_return_evidence(self):
        raw = envelope()
        pinned = pin(raw)
        other = envelope(data=DATA[:-1] + b"!")
        self.assertEqual(len(other), len(raw))
        self.rejects(other, "SHA-256 mismatch", expected=pinned)
        for bad_pin in (
            replace(pinned, sha256="0" * 63), replace(pinned, size=True),
            replace(pinned, size=M["MAX_PACKAGE_BYTES"] + 1),
        ):
            with self.subTest(bad_pin=bad_pin):
                self.rejects(raw, "independently reviewed", expected=bad_pin)


if __name__ == "__main__":
    unittest.main()
