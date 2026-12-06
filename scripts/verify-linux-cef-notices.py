#!/usr/bin/python3 -I
"""Offline comparison of notices in a previously reviewed CEF archive.

No extraction, browser execution or network. The caller must supply independent
SHA-256 pins for the exact archive and already reviewed raw CREDITS.html bytes.
Matching the known SHA-1 catalog metadata is extra consistency, not approval.
With an additional independent digest, compare the one exact archive member
Release/libcef.so to the expected flattened component. The helper does not open
a flattened library or determine whether a runtime may be distributed.
Ordinary GNU/USTAR layouts are supported; the actual vendor dialect is untested.
"""

import argparse
import bz2
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import tarfile

ARCHIVE = "cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_linux64_minimal.tar.bz2"
ROOT = ARCHIVE.removesuffix(".tar.bz2")
SHA256 = re.compile(r"[0-9a-f]{64}", re.ASCII)
COMPONENT = re.compile(r"[A-Za-z0-9_.+-]+", re.ASCII)
CHUNK = 64 * 1024
BLOCK = 512
MAX_LONG = 1024
MAX_CREDITS = 32 * 1024**2
LIBCEF_NAME = "libcef.so"
LIBCEF_MEMBER = f"Release/{LIBCEF_NAME}"
MAX_TAR_TAIL = 2 * tarfile.RECORDSIZE
SAMPLE_MARKER = b"this is sample credits page"
SAMPLE_SHA256 = "c2a338c4f1f5f5e19d3020a25f8dc47e394ba4fed1ec2d8dc5b2a915170e02bc"


@dataclass(frozen=True)
class Policy:
    archive_bytes: int = 339_902_305
    catalog_sha1: str = "ec558d6b418d5e31c8ee630f53c3983128d1cbe0"
    license_bytes: int = 1662
    license_sha256: str = "058c3827ffb827ff3edda471ae7e1bb1d1aa5931985f0126043ccd33409e792f"
    max_tar_bytes: int = 3 * 1024**3
    max_members: int = 8192


VENDOR = Policy()


def require(condition, message):
    if not condition:
        raise ValueError(message)


class Decoder:
    """Bound input/output of one BZip2 member and hash the exact parsed bytes."""

    def __init__(self, stream, policy):
        self.stream, self.policy = stream, policy
        self.codec = bz2.BZ2Decompressor()
        self.compressed, self.expanded = 0, 0
        self.digest = hashlib.sha256()

    def take(self, size):
        require(0 < size <= CHUNK, "Internal bounded-read violation.")
        while not self.codec.eof:
            data = b""
            if self.codec.needs_input:
                budget = self.policy.archive_bytes - self.compressed
                data = self.stream.read(min(CHUNK, budget + 1))
                require(data, "Truncated BZip2 stream.")
                self.compressed += len(data)
                require(self.compressed <= self.policy.archive_bytes, "Oversized compressed stream.")
                self.digest.update(data)
            budget = self.policy.max_tar_bytes - self.expanded
            plain = self.codec.decompress(data, max_length=min(size, budget + 1))
            self.expanded += len(plain)
            require(self.expanded <= self.policy.max_tar_bytes, "Oversized decompressed tar.")
            if self.codec.eof:
                require(not self.codec.unused_data and not self.stream.read(1),
                        "Unexpected trailing compressed data or BZip2 member.")
            if plain:
                return plain
        return b""

    def exact(self, size):
        pieces = bytearray()
        while len(pieces) < size:
            data = self.take(size - len(pieces))
            require(data, "Truncated tar record or member.")
            pieces.extend(data)
        return bytes(pieces)


def ascii_field(raw):
    field, null, tail = raw.partition(b"\0")
    require(not null or not any(tail), "Non-canonical NUL padding in tar name.")
    return field.decode("ascii", errors="strict")


def exact_path(path, directory):
    if directory:
        path = path.removesuffix("/")
    parts = path.split("/")
    require(parts[0] == ROOT and all(COMPONENT.fullmatch(part) and part not in {".", ".."}
                                    for part in parts),
            "Unexpected archive root or non-canonical tar path.")
    require(directory or len(parts) > 1, "The archive root must be an explicit directory.")
    return path


def data_digest(decoder, size, *, credits=False):
    digest = hashlib.sha256()
    suffix = b""
    remaining = size
    while remaining:
        data = decoder.exact(min(remaining, CHUNK))
        remaining -= len(data)
        digest.update(data)
        if credits:
            scanned = suffix + data.lower()
            require(SAMPLE_MARKER not in scanned, "Chromium sample credits are not accepted.")
            suffix = scanned[-(len(SAMPLE_MARKER) - 1):]
    return digest.hexdigest()


def scan_tar(decoder, *, bind_libcef=False):
    dialect = None
    pending_long = None
    seen = set()
    results = {}
    libcef = None
    root_seen = False
    count = 0
    while (header := decoder.exact(BLOCK)) != bytes(BLOCK):
        count += 1
        require(count <= decoder.policy.max_members, "Too many tar records.")
        magic = header[257:265]
        require(magic in {tarfile.POSIX_MAGIC, tarfile.GNU_MAGIC},
                "Unsupported tar dialect.")
        if dialect is None:
            dialect = magic
        require(dialect == magic, "Mixed tar dialects are not supported.")
        kind = header[156:157]
        require(kind in {tarfile.REGTYPE, tarfile.DIRTYPE, tarfile.GNUTYPE_LONGNAME},
                "Unsupported tar record type (links, PAX and sparse are denied).")
        member = tarfile.TarInfo.frombuf(header, "ascii", "strict")
        require(0 <= member.size <= decoder.policy.max_tar_bytes and not member.linkname,
                "Invalid tar member size or link field.")
        raw_name = ascii_field(header[:100])

        if kind == tarfile.GNUTYPE_LONGNAME:
            # The standard GNU encoder needs this for long SDK names. It may
            # not provide, shadow or shorten either notice path.
            require(magic == tarfile.GNU_MAGIC and root_seen and pending_long is None
                    and raw_name == "././@LongLink" and 102 <= member.size <= MAX_LONG,
                    "Unsupported or ambiguous GNU long-name record.")
            payload = decoder.exact(member.size)
            require(payload.endswith(b"\0") and b"\0" not in payload[:-1],
                    "Invalid GNU long-name payload.")
            pending_long = payload[:-1].decode("ascii", errors="strict")
            exact_path(pending_long, pending_long.endswith("/"))
        else:
            prefix = ascii_field(header[345:500]) if magic == tarfile.POSIX_MAGIC else ""
            logical = f"{prefix}/{raw_name}" if prefix else raw_name
            extended = pending_long is not None
            if extended:
                require(raw_name == pending_long[:100], "Ambiguous GNU long-name short header.")
                logical, pending_long = pending_long, None
            path = exact_path(logical, kind == tarfile.DIRTYPE)
            require(path not in seen, "Duplicate archive member.")
            seen.add(path)
            if not root_seen:
                require(path == ROOT and kind == tarfile.DIRTYPE, "Missing leading archive root.")
                root_seen = True
            name = path.removeprefix(ROOT + "/")
            if name in {"LICENSE.txt", "CREDITS.html"}:
                require(not extended and kind == tarfile.REGTYPE, "Notice must be a direct regular member.")
                if name == "LICENSE.txt":
                    require(member.size == decoder.policy.license_bytes,
                            "CEF license length differs from pinned source.")
                else:
                    require(0 < member.size <= MAX_CREDITS, "Invalid or oversized credits member.")
                digest = data_digest(decoder, member.size, credits=name == "CREDITS.html")
                results[name] = {"bytes": member.size, "sha256": digest}
            elif bind_libcef and name.rsplit("/", 1)[-1].lower() == LIBCEF_NAME:
                require(name == LIBCEF_MEMBER, "Unexpected libcef.so path or case alias.")
                require(not extended and not prefix and raw_name == path
                        and kind == tarfile.REGTYPE and not any(header[157:257])
                        and member.size > 0,
                        "libcef.so must be one nonempty short regular archive member.")
                require(magic != tarfile.GNU_MAGIC or not any(header[369:]),
                        "Unsupported GNU metadata on libcef.so.")
                libcef = {"bytes": member.size, "sha256": data_digest(decoder, member.size)}
            elif kind == tarfile.DIRTYPE:
                require(member.size == 0, "Unexpected data in tar directory.")
            else:
                left = member.size
                while left:
                    left -= len(decoder.exact(min(left, CHUNK)))
        padding = -member.size % BLOCK
        require(decoder.exact(padding) == bytes(padding), "Nonzero tar member padding.")
    require(pending_long is None and decoder.exact(BLOCK) == bytes(BLOCK),
            "Missing clean USTAR/GNU end markers.")
    tail = 2 * BLOCK
    while extra := decoder.take(BLOCK):
        tail += len(extra)
        require(tail <= MAX_TAR_TAIL and not any(extra), "Unexpected trailing tar data.")
    require(tail % BLOCK == 0 and set(results) == {"LICENSE.txt", "CREDITS.html"},
            "Incomplete archive envelope or missing notice member.")
    return ("gnu" if dialect == tarfile.GNU_MAGIC else "ustar"), results, libcef


def verify(stream, archive_pin, credits_pin, *, libcef_pin=None, policy=VENDOR):
    require(SHA256.fullmatch(archive_pin) and SHA256.fullmatch(credits_pin),
            "Supply independent lowercase SHA-256 pins for the archive and reviewed credits.")
    if libcef_pin is not None:
        require(type(libcef_pin) is str and SHA256.fullmatch(libcef_pin),
                "Supply an independent lowercase SHA-256 pin for the flattened libcef.so.")
    outer = hashlib.sha256()
    catalog = hashlib.sha1(usedforsecurity=False)  # Legacy consistency only.
    count = 0
    while data := stream.read(min(CHUNK, policy.archive_bytes - count + 1)):
        count += len(data)
        require(count <= policy.archive_bytes, "Wrong compressed archive size.")
        outer.update(data)
        catalog.update(data)
    require(count == policy.archive_bytes, "Wrong compressed archive size.")
    require(outer.hexdigest() == archive_pin, "Archive SHA-256 differs from the independent pin.")
    require(catalog.hexdigest() == policy.catalog_sha1, "Archive disagrees with the legacy catalog SHA-1.")
    # Reuse this already-open descriptor; independently hash the bytes the
    # decoder sees, in case the source inode changes between passes.
    stream.seek(0)
    decoder = Decoder(stream, policy)
    dialect, notices, libcef = scan_tar(decoder, bind_libcef=libcef_pin is not None)
    require(decoder.compressed == count and decoder.digest.hexdigest() == archive_pin,
            "Archive bytes changed during verification.")
    require(notices["LICENSE.txt"]["sha256"] == policy.license_sha256,
            "CEF license bytes differ from pinned source.")
    observed = notices["CREDITS.html"]["sha256"]
    require(observed != SAMPLE_SHA256 and observed == credits_pin,
            "Chromium credits differ from the reviewed pin or are a known sample.")
    evidence = {
        "format": "linux-cef-notice-preflight-v1",
        "archive_sha256": archive_pin,
        "archive_compressed_bytes": count,
        "catalog_sha1_consistency_only": True,
        "tar_dialect": dialect,
        "notice_members": notices,
        "archive_origin_or_redistribution_approved_here": False,
    }
    if libcef_pin is not None:
        require(libcef is not None, "Missing exact Release/libcef.so archive member.")
        require(libcef["sha256"] == libcef_pin,
                "Archive libcef.so differs from the independent flattened SHA-256 pin.")
        evidence["runtime_member"] = {
            "source_member": LIBCEF_MEMBER,
            "flattened_name": LIBCEF_NAME,
            **libcef,
        }
    return evidence


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--archive-sha256", required=True)
    parser.add_argument("--credits-sha256", required=True)
    parser.add_argument("--libcef-sha256", help="Independent optional flattened libcef.so pin")
    args = parser.parse_args()
    try:
        require(args.archive.is_absolute() and args.archive.name == ARCHIVE,
                "Select the exact local pinned archive by absolute path and filename.")
        flags = os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_NONBLOCK
        with os.fdopen(os.open(args.archive, flags), "rb") as stream:
            info = os.fstat(stream.fileno())
            require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1
                    and info.st_size == VENDOR.archive_bytes,
                    "Expected the pinned size and a regular, single-link archive input.")
            evidence = verify(stream, args.archive_sha256, args.credits_sha256,
                              libcef_pin=args.libcef_sha256)
        print(json.dumps(evidence, indent=2, sort_keys=True))
    except (OSError, ValueError, EOFError, tarfile.TarError) as error:
        parser.exit(1, f"CEF notice preflight: {error}\n")


if __name__ == "__main__":
    main()
