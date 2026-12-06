#!/usr/bin/env python3
"""Bounded, in-memory witness for synthetic distribution receipts only."""

from dataclasses import dataclass
import hashlib
import json
import re

MAX_STATEMENT_BYTES = 8 * 1024
MAX_ARTIFACT_BYTES = 4 * 1024
MAX_FIXTURES = 16
SYNTHETIC_MATCH = "synthetic-consistency"

HEX40 = re.compile(r"[0-9a-f]{40}", re.ASCII)
HEX64 = re.compile(r"[0-9a-f]{64}", re.ASCII)
TOKEN = re.compile(r"[A-Za-z0-9][A-Za-z0-9._+-]{0,119}", re.ASCII)
# Bound each capture before converting it to a number. These are the offline
# update policy's u16 base components and nonzero u32 preview ordinal.
NUMBER = r"(0|[1-9][0-9]{0,4})"
BASE = rf"{NUMBER}\.{NUMBER}\.{NUMBER}"
VERSIONS = {
    "stable": re.compile(BASE, re.ASCII),
    "preview": re.compile(rf"{BASE}-preview\.([1-9][0-9]{{0,9}})", re.ASCII),
}


class FixtureMismatch(ValueError):
    """The inert receipt and independent expectations did not agree."""


@dataclass(frozen=True)
class SyntheticPin:
    channel: str
    version: str
    platform: str
    architecture: str
    kind: str
    source_commit: str
    cef_archive: str
    cef_provenance: str
    cef_sha256: str
    artifact_size: int
    artifact_sha256: str


@dataclass(frozen=True)
class Fixture:
    statement: bytes
    artifact: bytes
    pin: SyntheticPin


def _require(condition, reason):
    if not condition:
        raise FixtureMismatch(reason)


def _match(pattern, value):
    return isinstance(value, str) and pattern.fullmatch(value) is not None


def _basename(pin):
    _require(pin.architecture == "x86_64", "unsupported fixture architecture")
    pattern = VERSIONS.get(pin.channel) if isinstance(pin.channel, str) else None
    match = (
        pattern.fullmatch(pin.version)
        if pattern is not None and isinstance(pin.version, str) and len(pin.version) <= 36
        else None
    )
    _require(match is not None, "invalid fixture version for channel")
    components = match.groups()
    _require(
        all(int(part) <= 0xFFFF for part in components[:3])
        and (len(components) == 3 or int(components[3]) <= 0xFFFFFFFF),
        "fixture version component exceeds its numeric bound",
    )
    _require(_match(HEX40, pin.source_commit), "invalid source commit")
    if (pin.platform, pin.kind) == ("linux", "preview-tar") and pin.channel == "preview":
        return f"symul-{pin.version}-linux-x86_64-{pin.source_commit[:12]}.tar.gz"
    if (pin.platform, pin.kind) == ("linux", "deb"):
        return f"symul-{pin.version}-linux-amd64.deb"
    if (pin.platform, pin.kind) == ("linux", "appimage"):
        return f"Symul-{pin.version}-linux-x86_64.AppImage"
    if (pin.platform, pin.kind) == ("windows", "exe"):
        return f"Symul-{pin.version}-windows-x64-setup.exe"
    raise FixtureMismatch("unsupported fixture platform and kind")


def _pinned_fields(pin):
    name = _basename(pin)
    _require(
        _match(TOKEN, pin.cef_archive)
        and _match(TOKEN, pin.cef_provenance)
        and _match(HEX64, pin.cef_sha256),
        "invalid CEF fixture pin",
    )
    _require(
        type(pin.artifact_size) is int
        and 0 < pin.artifact_size <= MAX_ARTIFACT_BYTES
        and _match(HEX64, pin.artifact_sha256),
        "invalid outer artifact pin",
    )
    return {
        "schema": 1,
        "product": "symul",
        "channel": pin.channel,
        "version": pin.version,
        "platform": pin.platform,
        "architecture": pin.architecture,
        "kind": pin.kind,
        "basename": name,
        "source_commit": pin.source_commit,
        "cef_archive": pin.cef_archive,
        "cef_provenance": pin.cef_provenance,
        "cef_sha256": pin.cef_sha256,
        "bytes": pin.artifact_size,
        "sha256": pin.artifact_sha256,
    }


def _unique_pairs(pairs):
    values = {}
    for key, value in pairs:
        _require(key not in values, "duplicate fixture field")
        values[key] = value
    return values


def _invalid_constant(_name):
    raise FixtureMismatch("non-finite fixture value")


def _statement(raw):
    _require(
        type(raw) is bytes and 0 < len(raw) <= MAX_STATEMENT_BYTES,
        "invalid fixture statement length",
    )
    try:
        parsed = json.loads(
            raw.decode("utf-8"),
            object_pairs_hook=_unique_pairs,
            parse_constant=_invalid_constant,
        )
    except FixtureMismatch:
        raise
    except (ValueError, RecursionError) as error:
        raise FixtureMismatch("invalid fixture JSON") from error
    _require(type(parsed) is dict, "expected fixture object")
    return parsed


def verify_inventory(fixtures):
    """Return only a synthetic match; never trust, authority, or a usable path."""
    _require(
        type(fixtures) is tuple and 0 < len(fixtures) <= MAX_FIXTURES,
        "invalid fixture inventory length",
    )
    seen_names = set()
    seen_scopes = set()
    for fixture in fixtures:
        expected = _pinned_fields(fixture.pin)
        received = _statement(fixture.statement)
        _require(received.keys() == expected.keys(), "unexpected fixture fields")
        _require(
            all(type(received[key]) is type(value) for key, value in expected.items()),
            "unexpected fixture field types",
        )
        folded = received["basename"].casefold()
        scope = tuple(
            expected[key] for key in ("channel", "version", "platform", "architecture", "kind")
        )
        _require(
            folded not in seen_names and scope not in seen_scopes,
            "duplicate fixture inventory identity",
        )
        _require(received == expected, "fixture fields differ from independent pins")
        seen_names.add(folded)
        seen_scopes.add(scope)

    # Only the separately supplied bytes are ever measured; no receipt path is opened.
    for fixture in fixtures:
        artifact = fixture.artifact
        pin = fixture.pin
        _require(
            type(artifact) is bytes and len(artifact) == pin.artifact_size,
            "fixture artifact length mismatch",
        )
        _require(
            hashlib.sha256(artifact).hexdigest() == pin.artifact_sha256,
            "fixture artifact digest mismatch",
        )
    return SYNTHETIC_MATCH
