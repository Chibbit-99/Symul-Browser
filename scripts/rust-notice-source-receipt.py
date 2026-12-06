#!/usr/bin/env python3
"""Review-aid evidence for one exact notice in a supplied locked Rust source archive.

No input discovery, extraction, publishing, or decision about notice obligations.
"""

from dataclasses import dataclass
import hashlib
import re
import zlib

REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
MAX_COMPRESSED = 8 * 1024 * 1024
MAX_EXPANDED = 32 * 1024 * 1024
MAX_NOTICE = 1024 * 1024
MAX_MEMBERS = 4096
BLOCK = 512
ZERO = bytes(BLOCK)
USTAR = b"ustar\0" + b"00"
GNU = b"ustar  \0"
DIGEST = re.compile(r"[0-9a-f]{64}", re.ASCII)
COMPONENT = re.compile(r"[A-Za-z0-9._+-]{1,100}", re.ASCII)
PACKAGE = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", re.ASCII)
VERSION = re.compile(
    r"(?:0|[1-9][0-9]{0,9})(?:\.(?:0|[1-9][0-9]{0,9})){2}"
    r"(?:-[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*)?"
    r"(?:\+[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*)?", re.ASCII
)
OCTAL = re.compile(rb" *([0-7]+)[\0 ]*")


class InvalidArchive(ValueError):
    """Source identity, structure, or exact selection failed."""


@dataclass(frozen=True)
class SourcePin:
    package: str
    version: str
    source: str
    archive_sha256: str
    notice_path: str


@dataclass(frozen=True)
class NoticeReceipt:
    pin: SourcePin
    notice_bytes: int
    notice_sha256: str


def require(ok, reason):
    if not ok:
        raise InvalidArchive(reason)


def parts(path):
    require(type(path) is str and 0 < len(path) <= 255, "invalid member path length")
    segments = path.split("/")
    require(all(s not in (".", "..") and COMPONENT.fullmatch(s) for s in segments),
            "unsafe member path")
    return segments


def root_for(pin):
    require(type(pin) is SourcePin, "expected independent source pin")
    require(
        type(pin.package) is str and len(pin.package) <= 64 and PACKAGE.fullmatch(pin.package)
        and type(pin.version) is str and len(pin.version) <= 64 and VERSION.fullmatch(pin.version)
        and type(pin.source) is str and pin.source == REGISTRY
        and type(pin.archive_sha256) is str and DIGEST.fullmatch(pin.archive_sha256),
        "invalid registry package pin",
    )
    root = f"{pin.package}-{pin.version}"
    parts(pin.notice_path)
    parts(f"{root}/{pin.notice_path}")
    return root


def expand(archive):
    try:
        decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)
        raw = decoder.decompress(archive, MAX_EXPANDED + 1)
    except zlib.error as error:
        raise InvalidArchive("invalid gzip stream") from error
    require(len(raw) <= MAX_EXPANDED and not decoder.unconsumed_tail, "expanded budget exceeded")
    require(decoder.eof, "incomplete gzip stream")
    require(not decoder.unused_data, "trailing gzip data")
    return raw


def octal(field):
    match = OCTAL.fullmatch(field)
    require(match is not None, "unsupported tar numeric field")
    return int(match[1], 8)


def string(field):
    prefix, sep, tail = field.partition(b"\0")
    require(not sep or not any(tail), "invalid tar name padding")
    try:
        return prefix.decode("ascii")
    except UnicodeDecodeError as error:
        raise InvalidArchive("non-ASCII member path") from error


def member(header):
    # Cargo's package writer uses ordinary GNU headers. This supports only
    # the short name field, never GNU extension records or sparse metadata.
    dialect = header[257:265]
    require(dialect in (USTAR, GNU), "unsupported tar header")
    checksum = sum(header[:148]) + 8 * ord(" ") + sum(header[156:])
    require(octal(header[148:156]) == checksum, "invalid tar checksum")
    require(octal(header[100:108]) <= 0o7777, "unsupported tar mode")
    size = octal(header[124:136])
    kind = header[156:157]
    require(kind in (b"0", b"\0", b"5") and not any(header[157:257]),
            "unsupported tar member type or link target")
    name = string(header[:100])
    require(bool(name), "missing tar member name")
    if dialect == USTAR:
        prefix = string(header[345:500])
        path = f"{prefix}/{name}" if prefix else name
    else:
        # GNU offsets 345..368 are optional atime and ctime, not a USTAR
        # path prefix. The remainder must carry no extension semantics.
        for start in (345, 357):
            time = header[start:start + 12]
            if any(time):
                octal(time)
        require(not any(header[369:]), "unsupported GNU extension metadata")
        for start in (329, 337):
            device = header[start:start + 8]
            require(not any(device) or octal(device) == 0, "unsupported GNU device metadata")
        path = name
    directory = kind == b"5"
    if directory:
        require(size == 0, "nonempty directory")
        path = path.removesuffix("/")
    return dialect, path, directory, size


def collect_notice(pin, archive):
    """Bind one unique regular notice to the exact supplied immutable archive."""
    root = root_for(pin)
    require(type(archive) is bytes and 0 < len(archive) <= MAX_COMPRESSED,
            "compressed budget exceeded")
    require(hashlib.sha256(archive).hexdigest() == pin.archive_sha256,
            "locked archive checksum mismatch")
    raw = expand(archive)
    end = len(raw)
    require(end % BLOCK == 0, "truncated tar block")
    wanted = f"{root}/{pin.notice_path}"
    seen = set()
    selected = None
    archive_dialect = None
    offset = 0
    while offset + BLOCK <= end:
        header = raw[offset:offset + BLOCK]
        offset += BLOCK
        if header == ZERO:
            require(offset + BLOCK <= end and raw.count(0, offset) == end - offset,
                    "incomplete tar ending or nonzero trailing tar data")
            require(selected is not None, "exact notice missing")
            start, size = selected
            body = memoryview(raw)[start:start + size]
            return NoticeReceipt(pin, size, hashlib.sha256(body).hexdigest())
        dialect, path, directory, size = member(header)
        if archive_dialect is None:
            archive_dialect = dialect
        require(dialect == archive_dialect, "mixed tar header dialects")
        segments = parts(path)
        require(segments[0] == root and (len(segments) > 1 or directory), "wrong package root")
        folded = path.lower()  # ASCII only; selection itself remains case-sensitive.
        require(folded not in seen, "duplicate or case-colliding member")
        seen.add(folded)
        require(len(seen) <= MAX_MEMBERS, "member budget exceeded")
        body_end = offset + size
        next_offset = offset + ((size + BLOCK - 1) // BLOCK) * BLOCK
        require(next_offset <= end, "truncated tar member")
        require(not any(raw[body_end:next_offset]), "nonzero member padding")
        if path == wanted:
            require(not directory and 0 < size <= MAX_NOTICE, "invalid selected regular notice")
            selected = (offset, size)
        offset = next_offset
    raise InvalidArchive("missing tar end marker")
