#!/usr/bin/python3 -I
"""Bind a verified AppImage to its matching runtime source kit. No publishing."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import shutil
import tarfile

APP = "Symul-Launcher-x86_64.AppImage"
SOURCE = "AppImage-Runtime-Source.tar.gz"
NOTICES = "AppImage-Runtime-Notices.txt"
APP_PROOF = "launcher-appimage.json"
KIT_PROOF = "runtime-rebuild.json"
UPSTREAM = "dd6cebedcbddde9c82f89b011e8e1d40b6e43868"
HEX = re.compile("[a-f0-9]{64}")
VERSION = re.compile(r"(0|[1-9][0-9]{0,8})(\.(0|[1-9][0-9]{0,8})){2}")
SOURCE_ROOT = "Symul-AppImage-Runtime-Source"


def need(condition, message):
    if not condition:
        raise ValueError(message)


def no_dupes(pairs):
    d = {}
    for k, v in pairs:
        need(k not in d, "Duplicate proof key.")
        d[k] = v
    return d


def read_proof(path):
    need(path.is_file() and not path.is_symlink() and path.stat().st_size <= 16384,
         f"Missing or unsafe proof: {path.name}.")
    return json.loads(path.read_bytes(), object_pairs_hook=no_dupes)


def joined_proof(launcher, kit, app_size, app_sha, prefix_sha, source_sha, notices_sha):
    need(isinstance(launcher, dict) and set(launcher) == {
        "schema", "commit", "version", "architecture", "filename", "sha256", "size",
        "launcher_only", "native_fuse_launch",
    }, "Unexpected launcher proof fields.")
    need(type(launcher["schema"]) is int and launcher["schema"] == 1
         and launcher["launcher_only"] is True and launcher["native_fuse_launch"] is True
         and launcher["architecture"] == "x86_64" and launcher["filename"] == APP
         and type(launcher["size"]) is int and launcher["size"] == app_size
         and launcher["sha256"] == app_sha
         and isinstance(launcher["commit"], str) and re.fullmatch("[a-f0-9]{40}", launcher["commit"])
         and isinstance(launcher["version"], str) and VERSION.fullmatch(launcher["version"]),
         "Launcher bytes or native FUSE acceptance do not match the proof.")
    need(isinstance(kit, dict) and set(kit) == {
        "schema", "upstream_commit", "runtime_sha256", "runtime_size", "runtime_source_sha256",
        "runtime_notices_sha256", "same_inputs_relink_byte_identical", "native_fuse_launch",
    }, "Unexpected candidate runtime kit fields.")
    need(type(kit["schema"]) is int and kit["schema"] == 1 and kit["upstream_commit"] == UPSTREAM
         and kit["same_inputs_relink_byte_identical"] is True and kit["native_fuse_launch"] is False
         and type(kit["runtime_size"]) is int and 0 < kit["runtime_size"] < app_size
         and kit["runtime_sha256"] == prefix_sha
         and kit["runtime_source_sha256"] == source_sha
         and kit["runtime_notices_sha256"] == notices_sha
         and all(HEX.fullmatch(value) for value in
                 (app_sha, prefix_sha, source_sha, notices_sha)),
         "Runtime prefix and source/notices handoff DO NOT match this tested AppImage.")
    return {**launcher, "runtime_source_sha256": source_sha, "runtime_notices_sha256": notices_sha}


def hash_file(path, limit):
    need(path.is_file() and not path.is_symlink() and 0 < path.stat().st_size <= limit,
         f"Missing or oversized file: {path.name}.")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def source_layout(path):
    expected = {
        "README.txt", "rebuild-runtime.sh", "source/type2-runtime.tar",
        "source/fuse-3.15.0.tar.xz", "source/squashfuse-0.5.2.tar.gz", "source/source-SHA256SUMS",
        "toolchain-packages.tsv", "relink-SHA256SUMS", "relink-inputs/runtime.o",
        "relink-inputs/libfuse3.a", "relink-inputs/libsquashfuse.a",
        "relink-inputs/libsquashfuse_ll.a", "relink-inputs/data_sections.ld",
        "patches/libfuse-mount.diff", "patches/squashfuse-gzip-only.diff",
        "notices/AppImage-runtime-MIT", "notices/squashfuse-BSD", "notices/libfuse-LICENSE",
        "notices/libfuse-LGPL-2.1", "notices/libfuse-GPL-2",
    }
    found = set()
    total = 0
    with tarfile.open(path, mode="r|gz") as archive:
        for count, member in enumerate(archive, start=1):
            p = PurePosixPath(member.name)
            need(count <= 48 and not p.is_absolute() and p.parts and p.parts[0] == SOURCE_ROOT
                 and ".." not in p.parts and (member.isdir() or member.isfile()),
                 "Runtime source archive layout is unsafe or unexpected.")
            if member.isfile():
                key = "/".join(p.parts[1:])
                need(key in expected and key not in found and member.size > 0,
                     "Unexpected, empty or duplicate runtime source/relink input.")
                total += member.size
                need(total <= 64 * 1024**2, "Runtime source handoff uncompressed size too large.")
                found.add(key)
    need(found == expected, "Incomplete runtime source, patch, notice or relink handoff.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("launcher-dir", "runtime-kit", "output"):
        parser.add_argument("--" + option, required=True, type=Path)
    args = parser.parse_args()
    supplied = args.launcher_dir
    kit_path = args.runtime_kit
    out = args.output
    need(out.is_absolute() and not out.exists() and not out.is_symlink(), "Use a new output directory.")
    launcher, kit = (read_proof(p) for p in (supplied / APP_PROOF, kit_path / KIT_PROOF))
    size = kit.get("runtime_size") if isinstance(kit, dict) else None
    need(type(size) is int and 0 < size <= 8 * 1024**2, "Invalid runtime prefix size.")
    app, source, notices = supplied / APP, kit_path / SOURCE, kit_path / NOTICES
    appsha = hash_file(app, 20 * 1024**2)
    srcsha = hash_file(source, 32 * 1024**2)
    notesha = hash_file(notices, 4 * 1024**2)
    with app.open("rb") as stream:
        prefix = stream.read(size)
        need(stream.read(4) == b"hsqs", "Exact rebuilt runtime prefix must precede SquashFS.")
    assert len(prefix) == size
    prefixsha = hashlib.sha256(prefix).hexdigest()
    need(hash_file(kit_path / "runtime-x86_64", 8 * 1024**2) == prefixsha,
         "Standalone runtime differs from the tested AppImage prefix.")
    m = joined_proof(launcher, kit, app.stat().st_size, appsha, prefixsha, srcsha, notesha)
    source_layout(source)
    note = notices.read_text(encoding="utf-8")
    need(f"SHA-256 of bundled runtime prefix: {prefixsha}" in note, "Runtime notice identifies another build.")
    out.mkdir(mode=0o700)
    for p, digest in ((app, appsha), (source, srcsha), (notices, notesha)):
        shutil.copyfile(p, out / p.name)
        (out / p.name).chmod(0o755 if p.name == APP else 0o644)
        need(hash_file(out / p.name, 32 * 1024**2) == digest, f"Unexpected copy change in {p.name}.")
    (out / APP_PROOF).write_text(json.dumps(m, sort_keys=True) + "\n", encoding="ascii")
    print("Exact tested AppImage prefix, runtime sources, notices and relink files are bound.")


if __name__ == "__main__":
    main()
