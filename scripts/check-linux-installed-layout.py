#!/usr/bin/python3 -I
"""Check an owned synthetic stage against intended Linux .deb payload metadata.

Pass --fixture-root /absolute/symul-install-layout-<label>. That private folder
must live under /home, /tmp or /workspace and contain layout-receipt.json
and a staged/ directory. Paths inside the receipt are relative to staged/,
e.g. usr/bin/symul, never /usr. No desktop entry is in this first schema.
This verifies a disposable stage, not a .deb, an installed filesystem or
launcher behavior. In particular, root ownership is DECLARED, not observed.

The receipt object has schema=1, package="symul", architecture="amd64", a full
source_commit, cef_archive, cef_catalog_sha1, and an exact members map. Each
member provides kind ("file" or "directory"), mode ("0755" or "0644"), uid=0
and gid=0. Files also provide actual byte count ("bytes") and sha256. Staging
uses the same modes but the ordinary user's ownership. No host owner, mode
or state is altered. This checker never installs or executes its inputs.
"""

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
import re
import stat

CEF = "cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_linux64_minimal.tar.bz2"
CEF_SHA1 = "ec558d6b418d5e31c8ee630f53c3983128d1cbe0"
ROOT_NAME = re.compile(r"symul-install-layout-[A-Za-z0-9][A-Za-z0-9._-]{0,47}", re.ASCII)
COMMIT = re.compile(r"[0-9a-f]{40}", re.ASCII)
SHA256 = re.compile(r"[0-9a-f]{64}", re.ASCII)
CEF_DIR = "usr/lib/symul/cef"
DOC_DIR = "usr/share/doc/symul"
EXECUTABLES = {"usr/bin/symul", "usr/lib/symul/symul", f"{CEF_DIR}/chrome-sandbox"}
REQUIRED = EXECUTABLES | {f"{CEF_DIR}/{name}" for name in (
    "archive.json", "libcef.so", "libvk_swiftshader.so", "libvulkan.so.1",
    "vk_swiftshader_icd.json", "v8_context_snapshot.bin", "chrome_100_percent.pak",
    "chrome_200_percent.pak", "resources.pak", "icudtl.dat", "locales/en-US.pak",
    "CREDITS.html",
)} | {f"{DOC_DIR}/{name}" for name in (
    "copyright", "Symul-LICENSE.txt", "CEF-LICENSE.txt", "RUST-DEPENDENCIES.txt",
)}
OPTIONAL = {f"{CEF_DIR}/libminigbm.so"}
LOCALE = re.compile(rf"{CEF_DIR}/locales/[A-Za-z0-9][A-Za-z0-9-]{{0,39}}\.pak", re.ASCII)
MAX_FILE = 2 * 1024**3
MAX_PAYLOAD = 3 * 1024**3
MAX_RECEIPT = 128 * 1024
BLOCK = 1 << 20
UID = os.getuid()
DIR = os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC | os.O_NOFOLLOW
FILE = os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_NONBLOCK


def require(check, message):
    if not check:
        raise ValueError(message)


def unique_keys(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "Duplicate JSON member.")
        result[key] = value
    return result


def json_data(raw):
    return json.loads(raw.decode("utf-8"), object_pairs_hook=unique_keys)


def ancestors(paths):
    return {"/".join(parts[:extent]) for path in paths for parts in (path.split("/"),)
            for extent in range(1, len(parts))}


DIR_PATHS = ancestors(REQUIRED)


def checked_members(raw):
    receipt = json_data(raw)
    require(isinstance(receipt, dict) and set(receipt) == {
        "schema", "package", "architecture", "source_commit", "cef_archive",
        "cef_catalog_sha1", "members",
    }, "Unexpected installed-layout receipt format.")
    require(type(receipt["schema"]) is int and receipt["schema"] == 1
            and receipt["package"] == "symul" and receipt["architecture"] == "amd64"
            and isinstance(receipt["source_commit"], str)
            and COMMIT.fullmatch(receipt["source_commit"])
            and receipt["cef_archive"] == CEF and receipt["cef_catalog_sha1"] == CEF_SHA1,
            "Unexpected package identity, source or pinned CEF catalog metadata.")
    members = receipt["members"]
    require(isinstance(members, dict) and len(members) <= 272
            and (REQUIRED | DIR_PATHS) <= members.keys(), "Missing required layout member.")
    total = 0
    for path, meta in members.items():
        is_dir = path in DIR_PATHS
        require(is_dir or path in REQUIRED or path in OPTIONAL or LOCALE.fullmatch(path),
                "Unapproved installed-layout path.")
        kind = "directory" if is_dir else "file"
        mode = "0755" if is_dir or path in EXECUTABLES else "0644"
        keys = {"kind", "mode", "uid", "gid"}
        if not is_dir:
            keys |= {"sha256", "bytes"}
        require(isinstance(meta, dict) and set(meta) == keys and meta["kind"] == kind
                and meta["mode"] == mode and type(meta["uid"]) is int and meta["uid"] == 0
                and type(meta["gid"]) is int and meta["gid"] == 0,
                "Package metadata must declare exact root:root normal modes and member kinds.")
        if not is_dir:
            require(type(meta["bytes"]) is int and 0 < meta["bytes"] <= MAX_FILE
                    and isinstance(meta["sha256"], str) and SHA256.fullmatch(meta["sha256"]),
                    "Invalid file byte count or SHA-256.")
            total += meta["bytes"]
    require(total <= MAX_PAYLOAD, "Planned staged payload exceeds the size limit.")
    return receipt


@contextmanager
def fixture_root(path):
    require(path.startswith("/") and path != "/", "Supply an absolute disposable fixture path.")
    parts = path[1:].split("/")
    require(len(parts) >= 2 and parts[0] in {"home", "tmp", "workspace"}
            and ROOT_NAME.fullmatch(parts[-1])
            and all(part not in {"", ".", ".."} and all(32 <= ord(c) < 127 for c in part)
                    for part in parts), "Invalid disposable fixture root.")
    fd = os.open("/", DIR)
    try:
        for index, part in enumerate(parts):
            new_fd = os.open(part, DIR, dir_fd=fd)
            os.close(fd)
            fd = new_fd
            info = os.fstat(fd)
            require(info.st_uid in {0, UID} and (
                not info.st_mode & 0o022
                or (index < len(parts) - 1 and info.st_uid == 0
                    and stat.S_IMODE(info.st_mode) == 0o1777)
            ), "Fixture path traverses an unsafe shared directory.")
        require(info.st_uid == UID and stat.S_IMODE(info.st_mode) == 0o700,
                "Fixture must be owned by this user and private (0700).")
        yield fd
    finally:
        os.close(fd)


@contextmanager
def regular(parent_fd, name):
    fd = os.open(name, FILE, dir_fd=parent_fd)
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_uid == UID and info.st_nlink == 1
                and not info.st_mode & (0o022 | stat.S_ISUID | stat.S_ISGID),
                "Expected a regular, single-link file owned by the staging user.")
        yield stream, info


def expect_entries(fd, expected):
    remaining = set(expected)
    with os.scandir(fd) as entries:
        for entry in entries:
            require(entry.name in remaining, "Synthetic tree contains an unexpected member.")
            remaining.remove(entry.name)
    require(not remaining, "Synthetic tree is missing a required member.")


def no_extra_permissions(fd):
    require(not {"security.capability", "system.posix_acl_access",
                 "system.posix_acl_default"}.intersection(os.listxattr(fd)),
            "Staged inputs must not have Linux file capabilities or extended ACLs.")


def file_match(parent, name, full_path, member):
    archive_metadata = full_path == f"{CEF_DIR}/archive.json"
    with regular(parent, name) as (stream, info):
        require(stat.S_IMODE(info.st_mode) == int(member["mode"], 8)
                and info.st_size == member["bytes"], f"Wrong staged mode or size: {full_path}.")
        no_extra_permissions(stream.fileno())
        digest = hashlib.sha256()
        if archive_metadata:
            require(info.st_size <= MAX_RECEIPT, "CEF archive metadata exceeds the size limit.")
            raw = stream.read(info.st_size)
            require(len(raw) == info.st_size, "CEF archive metadata was truncated.")
            digest.update(raw)
            meta = json_data(raw)
            require(isinstance(meta, dict) and meta.get("type") == "minimal"
                    and meta.get("name") == CEF and meta.get("sha1") == CEF_SHA1,
                    "Staged runtime catalog metadata differs from the pinned values.")
        else:
            remaining = info.st_size
            while remaining:
                block = stream.read(min(BLOCK, remaining))
                require(block, f"Staged file was truncated: {full_path}.")
                remaining -= len(block)
                digest.update(block)
        require(digest.hexdigest() == member["sha256"] and not stream.read(1),
                f"Staged file digest or byte count differs: {full_path}.")


def check_tree(parent_fd, members, path=""):
    prefix = path + "/" if path else ""
    children = {key[len(prefix):]: meta for key, meta in members.items()
                if key.startswith(prefix) and "/" not in key[len(prefix):]}
    expect_entries(parent_fd, children)
    for name, meta in sorted(children.items()):
        full_path = prefix + name
        if meta["kind"] == "directory":
            fd = os.open(name, DIR, dir_fd=parent_fd)
            try:
                info = os.fstat(fd)
                require(info.st_uid == UID and stat.S_IMODE(info.st_mode) == 0o755,
                        f"Wrong staged directory owner or mode: {full_path}.")
                no_extra_permissions(fd)
                check_tree(fd, members, full_path)
            finally:
                os.close(fd)
        else:
            file_match(parent_fd, name, full_path, meta)


def check(path):
    require(UID != 0 and UID == os.geteuid() and os.getgid() == os.getegid(),
            "Use an ordinary staging user; do not run this checker with sudo.")
    with fixture_root(path) as fd:
        expect_entries(fd, {"layout-receipt.json", "staged"})
        with regular(fd, "layout-receipt.json") as (stream, info):
            require(0 < info.st_size <= MAX_RECEIPT, "Invalid layout receipt size.")
            raw = stream.read(info.st_size + 1)
            require(len(raw) == info.st_size, "Layout receipt changed during read.")
        receipt = checked_members(raw)
        stage = os.open("staged", DIR, dir_fd=fd)
        try:
            info = os.fstat(stage)
            require(info.st_uid == UID and stat.S_IMODE(info.st_mode) == 0o700,
                    "Staged envelope directory must be owned by this user and private (0700).")
            no_extra_permissions(stage)
            check_tree(stage, receipt["members"])
        finally:
            os.close(stage)
    return {
        "result": "synthetic_installed_layout_consistent",
        "fixture_only": True,
        "source_commit": receipt["source_commit"],
        "layout_receipt_sha256": hashlib.sha256(raw).hexdigest(),
        "members_checked": len(receipt["members"]),
        "declared_package_ownership": {"uid": 0, "gid": 0},
        "observed_staging_ownership_uid": UID,
        "observed_staging_modes_match_layout": True,
        "installed_filesystem_verified": False,
        "deb_data_tar_ownership_verified": False,
        "package_authenticity_verified": False,
        "launcher_execution_verified": False,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixture-root", required=True)
    try:
        print(json.dumps(check(parser.parse_args().fixture_root), indent=2, sort_keys=True))
    except (OSError, ValueError) as error:
        parser.exit(1, f"Symul synthetic installed layout: {error}\n")


if __name__ == "__main__":
    main()
