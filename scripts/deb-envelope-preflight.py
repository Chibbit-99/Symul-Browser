#!/usr/bin/env python3
"""Read-only envelope preflight for one narrow unsigned gzip .deb profile.

Not a generic Debian package reader. An allowed envelope proves only the
outer byte identity and three members' framing, gzip markers and measured
bounds. It says nothing about compressed contents, signatures, package
metadata, installation, or permission to distribute. No extraction.
"""

from dataclasses import dataclass
import hashlib
import re
from typing import BinaryIO

AR_MAGIC = b"!<arch>\n"
HEADER_BYTES = 60
CHUNK = 64 * 1024
MAX_PACKAGE_BYTES = 1024**3
GZIP_HEADER_BYTES = 10
MEMBERS = (b"debian-binary", b"control.tar.gz", b"data.tar.gz")
DIGEST = re.compile(r"[0-9a-f]{64}", re.ASCII)
DECIMAL_FIELD = re.compile(rb"(0|[1-9][0-9]*) *")


class InvalidEnvelope(ValueError):
    """Exact package identity or the restricted outer envelope did not match."""


@dataclass(frozen=True)
class OuterPin:
    size: int
    sha256: str


@dataclass(frozen=True)
class MemberEvidence:
    name: str
    offset: int
    size: int
    sha256: str


@dataclass(frozen=True)
class EnvelopeEvidence:
    outer: OuterPin
    members: tuple[MemberEvidence, ...]


def require(condition, reason):
    if not condition:
        raise InvalidEnvelope(reason)


def decimal_field(field):
    match = DECIMAL_FIELD.fullmatch(field)
    require(match is not None, "Noncanonical ar decimal field.")
    return int(match[1])


class Reader:
    """Single pass over one explicitly supplied synchronous byte stream."""

    def __init__(self, stream, size):
        self.stream = stream
        self.size = size
        self.count = 0
        self.digest = hashlib.sha256()

    def exact(self, size):
        require(0 < size <= CHUNK and self.count + size <= self.size,
                "Ar member extends beyond independently pinned size.")
        parts = bytearray()
        while len(parts) < size:
            remaining = size - len(parts)
            data = self.stream.read(remaining)
            require(type(data) is bytes and 0 < len(data) <= remaining,
                    "Truncated or invalid ar byte stream.")
            parts.extend(data)
            self.digest.update(data)
            self.count += len(data)
        return bytes(parts)

    def finish(self, pin):
        require(self.count == self.size, "Extra data or outer byte-count mismatch.")
        after = self.stream.read(1)
        require(type(after) is bytes and after == b"", "Extra ar member or trailing bytes.")
        require(self.digest.hexdigest() == pin.sha256, "Independent outer SHA-256 mismatch.")


def member_length(header, name):
    # Common short ar names only, optionally slash-terminated. The rest is
    # the narrow dpkg producer metadata we expect: a nonnegative timestamp,
    # zero UID/GID and an ordinary 0644 file. Broader legitimate ar layouts
    # are deliberately unsupported by this unsigned envelope check.
    field = header[:16]
    require(field in (name.ljust(16), (name + b"/").ljust(16)),
            "Unexpected ar member name or order.")
    require(header[58:60] == b"`\n", "Invalid ar member header trailer.")
    decimal_field(header[16:28])
    require(decimal_field(header[28:34]) == 0 and decimal_field(header[34:40]) == 0
            and header[40:48] == b"100644  ", "Unsupported ar owner or mode.")
    length = decimal_field(header[48:58])
    require(length > 0, "An ar member must be nonempty.")
    return length


def verify_envelope(stream: BinaryIO, pin: OuterPin) -> EnvelopeEvidence:
    """Compare independent outer facts and return only exact framing evidence."""
    require(type(pin) is OuterPin and type(pin.size) is int
            and len(AR_MAGIC) < pin.size <= MAX_PACKAGE_BYTES
            and type(pin.sha256) is str and DIGEST.fullmatch(pin.sha256),
            "Supply independently reviewed size and lowercase SHA-256 pins.")
    reader = Reader(stream, pin.size)
    require(reader.exact(len(AR_MAGIC)) == AR_MAGIC, "Unsupported ar envelope magic.")
    evidence = []
    for name in MEMBERS:
        length = member_length(reader.exact(HEADER_BYTES), name)
        offset = reader.count
        require(length + (length & 1) <= pin.size - offset,
                "Ar member extends beyond independently pinned size.")
        digest = hashlib.sha256()
        if name == b"debian-binary":
            require(length == 4, "Expected exact Debian format 2.0.")
            version = reader.exact(length)
            require(version == b"2.0\n", "Expected exact Debian format 2.0.")
            digest.update(version)
        else:
            require(length >= GZIP_HEADER_BYTES + 8, "Compressed member is too short.")
            header = reader.exact(GZIP_HEADER_BYTES)
            require(header[:3] == b"\x1f\x8b\x08" and not header[3] & 0xE0,
                    "Compressed member lacks a supported gzip marker.")
            digest.update(header)
            rest = length - len(header)
            while rest:
                data = reader.exact(min(rest, CHUNK))
                digest.update(data)
                rest -= len(data)
        if length & 1:
            require(reader.exact(1) == b"\n", "Noncanonical odd ar member padding.")
        evidence.append(MemberEvidence(name.decode("ascii"), offset, length, digest.hexdigest()))
    reader.finish(pin)
    return EnvelopeEvidence(pin, tuple(evidence))
