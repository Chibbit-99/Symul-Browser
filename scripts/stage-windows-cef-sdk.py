#!/usr/bin/env python3
"""Stage the pinned official Windows CEF SDK for compile-only CI; never launch it."""
import hashlib
import json
import re
import shutil
import sys
import tarfile
import urllib.request
from pathlib import Path

ARCHIVE = "cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_windows64_minimal.tar.bz2"
URL = "https://cef-builds.spotifycdn.com/" + ARCHIVE
SHA256 = "1da0b9fe0e915bd41448939f944003d848f8d9e4d15c7d85d7a17cce656b1a9a"
SHA1 = "2abb78fcd3b07ea0fb2014e3867a0902f19f1731"
ARCHIVE_BYTES = 180_965_986
ROOT = ARCHIVE.removesuffix(".tar.bz2")
MAX_MEMBER_BYTES = 420 * 1024 * 1024
MAX_TOTAL_BYTES = 850 * 1024 * 1024
MAX_MEMBERS = 12_000
COMPONENT = re.compile(r"[A-Za-z0-9_.+-]+\Z", re.ASCII)
RESERVED = re.compile(r"(?i)(?:con|prn|aux|nul|com[0-9]|lpt[0-9])(?:\..*)?\Z")
DIRECTORIES = {"cmake", "include", "libcef_dll"}
FILES = {"CMakeLists.txt", "CREDITS.html"}


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise RuntimeError(f"CEF archive endpoint returned an unexpected redirect ({code})")


def download(destination):
    digest = hashlib.sha256()
    legacy = hashlib.sha1()
    size = 0
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    with client.open(URL, timeout=40) as response, destination.open("xb") as output:
        if response.status != 200 or response.geturl() != URL:
            raise RuntimeError("unexpected response for the pinned official SDK")
        advertised = response.headers.get("Content-Length")
        if advertised is not None and int(advertised) != ARCHIVE_BYTES:
            raise RuntimeError("unexpected SDK archive size")
        while chunk := response.read(1024 * 1024):
            size += len(chunk)
            if size > ARCHIVE_BYTES:
                raise RuntimeError("SDK archive exceeds its pinned size")
            digest.update(chunk)
            legacy.update(chunk)
            output.write(chunk)
    if size != ARCHIVE_BYTES or digest.hexdigest() != SHA256 or legacy.hexdigest() != SHA1:
        raise RuntimeError("CEF SDK digest or size does not match the first-party pin")


def components(name):
    pieces = name.rstrip("/").split("/")
    if not pieces or pieces[0] != ROOT or any(
        not COMPONENT.fullmatch(part) or part in {".", ".."} or part.endswith(".")
        or RESERVED.fullmatch(part)
        for part in pieces
    ):
        raise RuntimeError(f"unreviewed or unsafe SDK member name: {name!r}")
    return pieces[1:]


def stage(archive, sdk):
    seen, output_seen = set(), set()
    total = 0
    sdk.mkdir()
    with tarfile.open(archive, "r|bz2") as source:
        for index, member in enumerate(source, 1):
            if index > MAX_MEMBERS:
                raise RuntimeError("too many SDK members")
            if not (member.isdir() or member.isfile()) or member.issparse():
                raise RuntimeError(f"unreviewed SDK member type: {member.name!r}")
            parts = components(member.name)
            key = "/".join(parts).lower()
            if key in seen:
                raise RuntimeError(f"duplicate SDK member name: {member.name!r}")
            seen.add(key)
            if not member.isfile():
                continue
            if not parts or not 0 <= member.size <= MAX_MEMBER_BYTES:
                raise RuntimeError(f"SDK member size is unreviewed: {member.name!r}")
            total += member.size
            if total > MAX_TOTAL_BYTES:
                raise RuntimeError("expanded SDK exceeds the verified byte cap")
            if len(parts) >= 2 and parts[0] in {"Release", "Resources"}:
                dest = parts[1:]
            elif parts[0] in DIRECTORIES or len(parts) == 1 and parts[0] in FILES:
                dest = parts
            else:
                continue
            projected = "/".join(dest).lower()
            if projected in output_seen:
                raise RuntimeError(f"flattened SDK has a conflicting path: {member.name!r}")
            output_seen.add(projected)
            target = sdk.joinpath(*dest)
            target.parent.mkdir(parents=True, exist_ok=True)
            with source.extractfile(member) as inp, target.open("xb") as out:
                shutil.copyfileobj(inp, out, length=1024 * 1024)
            if target.stat().st_size != member.size:
                raise RuntimeError(f"truncated SDK member: {member.name!r}")
    for required in ["CMakeLists.txt", "libcef.lib", "libcef.dll", "include/cef_sandbox_win.h"]:
        if not (sdk / required).is_file():
            raise RuntimeError(f"pinned SDK is missing {required}")
    (sdk / "archive.json").write_text(
        json.dumps({"type": "minimal", "name": ARCHIVE, "sha1": SHA1}) + "\n", encoding="utf-8"
    )


def main():
    if len(sys.argv) != 2:
        raise SystemExit("supply a new runner-local SDK directory")
    sdk = Path(sys.argv[1])
    if not sdk.is_absolute() or sdk.exists() or not sdk.parent.is_dir():
        raise SystemExit("the SDK path must be fresh, absolute and runner-local")
    import tempfile
    with tempfile.TemporaryDirectory(prefix="symul-download-", dir=sdk.parent) as scratch:
        archive = Path(scratch) / ARCHIVE
        download(archive)
        stage(archive, sdk)
    print("Verified official SDK SHA-256 and staged the fixed build inputs. No CEF runtime was launched.")


if __name__ == "__main__":
    main()
