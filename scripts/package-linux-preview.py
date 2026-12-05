#!/usr/bin/python3 -I
"""Assemble a review-only Symul Linux x86-64 archive from explicit local inputs."""

import argparse
from contextlib import contextmanager
import gzip
import hashlib
import json
import os
import re
import secrets
import stat
import sys
import tarfile

ARCHIVE = "cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_linux64_minimal.tar.bz2"
ARCHIVE_SHA1 = "ec558d6b418d5e31c8ee630f53c3983128d1cbe0"
META_LIMIT = 128 * 1024
MAX_FILE = 2 * 1024**3
MAX_PAYLOAD = 3 * 1024**3
BLOCK = 1 << 20
UID = os.getuid()
DIR = os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_DIRECTORY
FILE = os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_NONBLOCK

# Pinned CEF distributable data (not SDK, debug/standard alternatives or profiles).
REQUIRED = {
    "archive.json", "libcef.so", "chrome-sandbox", "libvk_swiftshader.so",
    "libvulkan.so.1", "vk_swiftshader_icd.json", "v8_context_snapshot.bin",
    "chrome_100_percent.pak", "chrome_200_percent.pak", "resources.pak", "icudtl.dat",
    "locales/en-US.pak", "CREDITS.html",
}
OPTIONAL = {"libminigbm.so"}
NOTICES = {"Symul-LICENSE.txt", "CEF-LICENSE.txt", "RUST-DEPENDENCIES.txt"}
LOCALE = re.compile(r"locales/[A-Za-z0-9][A-Za-z0-9-]{0,39}\.pak", re.ASCII)
SHA256 = re.compile(r"[0-9a-f]{64}", re.ASCII)
COMMIT = re.compile(r"[0-9a-f]{40}", re.ASCII)
VERSION = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[a-z0-9][a-z0-9.-]*)?", re.ASCII)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "Duplicate key in JSON metadata.")
        result[key] = value
    return result


def json_load(raw):
    return json.loads(raw.decode("utf-8"), object_pairs_hook=unique_object)


def root_parts(path):
    require(path.startswith("/") and path != "/", "Pass explicit absolute input/output paths.")
    parts = path[1:].split("/")
    require(
        all(p not in {"", ".", ".."} and not any(ord(c) < 32 or ord(c) == 127 for c in p)
            for p in parts),
        "Path has empty, dot, parent or control components.",
    )
    return parts


def trusted_dir(fd, *, leaf=False):
    info = os.fstat(fd)
    require(
        stat.S_ISDIR(info.st_mode)
        and info.st_uid in ({UID} if leaf else {0, UID})
        and (not info.st_mode & 0o022
             or (not leaf and info.st_uid == 0 and bool(info.st_mode & stat.S_ISVTX))),
        "Use a privately owned input/output directory, not a shared writable directory.",
    )


@contextmanager
def directory(path):
    """Open every path component without symlink traversal, then use its dirfd."""
    parts = root_parts(path)
    fd = os.open("/", DIR)
    try:
        for index, part in enumerate(parts):
            current = os.open(part, DIR, dir_fd=fd)
            os.close(fd)
            fd = current
            trusted_dir(fd, leaf=index == len(parts) - 1)
        yield fd
    finally:
        os.close(fd)


@contextmanager
def regular(fd, filename, max_bytes=MAX_FILE):
    info_fd = os.open(filename, FILE, dir_fd=fd)
    with os.fdopen(info_fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        require(
            stat.S_ISREG(info.st_mode) and info.st_uid == UID and info.st_nlink == 1
            and 0 < info.st_size <= max_bytes
            and not info.st_mode & (0o022 | stat.S_ISUID | stat.S_ISGID),
            "Expected a bounded, regular, singly linked owned file without unsafe modes.",
        )
        yield stream, info


@contextmanager
def named_file(path, max_bytes=MAX_FILE):
    parts = root_parts(path)
    require(len(parts) > 1, "Input files must have a private parent directory.")
    with directory("/" + "/".join(parts[:-1])) as fd, regular(fd, parts[-1], max_bytes) as opened:
        yield opened


def read_small(opened):
    stream, info = opened
    data = stream.read(info.st_size + 1)
    require(len(data) == info.st_size, "Metadata changed while it was read.")
    return data


def is_digest(value):
    return isinstance(value, str) and SHA256.fullmatch(value) is not None


def checked_receipt(raw):
    data = json_load(raw)
    require(isinstance(data, dict) and set(data) == {
        "schema", "version", "source_commit", "source_date_epoch", "app_sha256",
        "launcher_sha256", "runtime", "notices",
    }, "Unexpected packaging receipt schema.")
    require(type(data["schema"]) is int and data["schema"] == 1, "Unsupported receipt schema.")
    version, commit, epoch = data["version"], data["source_commit"], data["source_date_epoch"]
    require(isinstance(version, str) and 5 <= len(version) <= 40 and VERSION.fullmatch(version),
            "Invalid preview version.")
    require(isinstance(commit, str) and COMMIT.fullmatch(commit), "Expected a full source commit.")
    require(type(epoch) is int and 0 < epoch <= 0xFFFFFFFF, "Invalid source timestamp.")
    require(is_digest(data["app_sha256"]) and is_digest(data["launcher_sha256"]),
            "Expected SHA-256 for the app and launcher.")
    runtime, notices = data["runtime"], data["notices"]
    require(isinstance(runtime, dict) and 1 <= len(runtime) <= 256
            and REQUIRED <= runtime.keys(), "Receipt is missing mandatory CEF inputs.")
    for key, digest in runtime.items():
        require((key in REQUIRED or key in OPTIONAL or LOCALE.fullmatch(key))
                and is_digest(digest), "Receipt contains an unapproved runtime path or digest.")
    require(isinstance(notices, dict) and set(notices) == NOTICES
            and all(is_digest(digest) for digest in notices.values()),
            "Receipt must identify the reviewed Symul, CEF and Rust notices.")
    return data


def elf(stream, kinds):
    header = stream.read(24)
    stream.seek(0)
    require(
        len(header) == 24 and header[:7] == b"\x7fELF\x02\x01\x01"
        and int.from_bytes(header[16:18], "little") in kinds
        and header[18:24] == b"\x3e\x00\x01\x00\x00\x00",
        "Expected the declared x86-64 Linux ELF input.",
    )


class HashReader:
    def __init__(self, source):
        self.source = source
        self.digest = hashlib.sha256()

    def read(self, count):
        raw = self.source.read(count)
        self.digest.update(raw)
        return raw


class Payload:
    def __init__(self, archive, stem, epoch):
        self.archive, self.stem, self.epoch = archive, stem, epoch
        self.total = 0
        self.files = {}

    def member(self, path, mode, *, size=0, directory=False):
        item = tarfile.TarInfo(f"{self.stem}/{path}" if path else self.stem)
        item.size, item.mode, item.mtime = size, mode, self.epoch
        item.type = tarfile.DIRTYPE if directory else tarfile.REGTYPE
        # No input UID/GID, file modes, paths, extended attributes or creation dates.
        return item

    def file(self, path, opened, expected, mode=0o644, elf_kinds=None):
        stream, info = opened
        if elf_kinds:
            elf(stream, elf_kinds)
        if mode & 0o111:
            require(bool(info.st_mode & stat.S_IXUSR), "Reviewed executable input is not executable.")
        self.total += info.st_size
        require(self.total <= MAX_PAYLOAD, "Portable payload exceeds the size limit.")
        reader = HashReader(stream)
        self.archive.addfile(self.member(path, mode, size=info.st_size), reader)
        require(reader.digest.hexdigest() == expected and not stream.read(1),
                f"SHA-256 or file size mismatch for {path}.")
        self.files[path] = {"sha256": expected, "bytes": info.st_size, "mode": f"{mode:o}"}

    def data(self, path, raw):
        from io import BytesIO
        self.archive.addfile(self.member(path, 0o644, size=len(raw)), BytesIO(raw))


def write_archive(output, stem, receipt, binary, launcher, cef, locales, notices):
    with gzip.GzipFile(fileobj=output, filename="", mode="wb", mtime=receipt["source_date_epoch"],
                       compresslevel=6) as compressed:
        with tarfile.open(fileobj=compressed, mode="w|", format=tarfile.USTAR_FORMAT) as tar:
            bundle = Payload(tar, stem, receipt["source_date_epoch"])
            for folder in ("", "cef", "cef/locales", "notices"):
                tar.addfile(bundle.member(folder, 0o755, directory=True))
            with named_file(binary) as opened:
                bundle.file("symul", opened, receipt["app_sha256"], 0o755, (2, 3))
            with named_file(launcher, META_LIMIT) as opened:
                bundle.file("run-linux-preview.sh", opened, receipt["launcher_sha256"], 0o755)
            for name, sha in sorted(receipt["runtime"].items()):
                in_locale = name.startswith("locales/")
                with regular(locales if in_locale else cef, name.split("/")[-1]) as opened:
                    if name == "archive.json":
                        require(opened[1].st_size <= META_LIMIT, "CEF archive receipt is too large.")
                        metadata = json_load(read_small(opened))
                        require(isinstance(metadata, dict) and metadata.get("type") == "minimal"
                                and metadata.get("name") == ARCHIVE
                                and metadata.get("sha1") == ARCHIVE_SHA1,
                                "Wrong pinned CEF archive receipt.")
                        opened[0].seek(0)
                    elf_kinds = (2, 3) if name == "chrome-sandbox" else (
                        (3,) if ".so" in name else None
                    )
                    bundle.file(f"cef/{name}", opened, sha,
                                0o755 if name == "chrome-sandbox" else 0o644, elf_kinds)
            for name, sha in sorted(receipt["notices"].items()):
                with regular(notices, name, 16 * 1024**2) as opened:
                    bundle.file(f"notices/{name}", opened, sha)
            manifest = {
                "schema": 1, "platform": "linux-x86_64", "version": receipt["version"],
                "source_commit": receipt["source_commit"],
                "source_date_epoch": receipt["source_date_epoch"],
                "cef_archive": ARCHIVE, "cef_catalog_sha1": ARCHIVE_SHA1,
                "files": bundle.files,
            }
            bundle.data("MANIFEST.json", (json.dumps(manifest, indent=2, sort_keys=True) + "\n")
                        .encode("ascii"))


def package(args):
    require((os.uname().sysname, os.uname().machine) == ("Linux", "x86_64")
            and UID != 0 and UID == os.geteuid() and os.getgid() == os.getegid(),
            "Packaging requires an ordinary Linux x86-64 user.")
    with named_file(args.receipt, META_LIMIT) as opened:
        receipt = checked_receipt(read_small(opened))
    require(args.binary.rsplit("/", 1)[-1] == "symul"
            and args.launcher.rsplit("/", 1)[-1] == "run-linux-preview.sh",
            "Select the built symul and reviewed run-linux-preview.sh.")
    stem = f"symul-{receipt['version']}-linux-x86_64-{receipt['source_commit'][:12]}"
    final = stem + ".tar.gz"
    with directory(args.output_dir) as out, directory(args.runtime) as cef, \
            directory(args.notices) as notices:
        require(os.fstat(out).st_ino != os.fstat(cef).st_ino
                or os.fstat(out).st_dev != os.fstat(cef).st_dev,
                "Use an output directory separate from the CEF inputs.")
        locales = os.open("locales", DIR, dir_fd=cef)
        try:
            trusted_dir(locales, leaf=True)
            try:
                os.stat(final, dir_fd=out, follow_symlinks=False)
            except FileNotFoundError:
                pass
            else:
                raise FileExistsError("Archive destination already exists.")
            temporary = ".symul-package-" + secrets.token_hex(16)
            fd = os.open(temporary, os.O_RDWR | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC,
                         0o600, dir_fd=out)
            try:
                with os.fdopen(fd, "w+b") as stream:
                    write_archive(stream, stem, receipt, args.binary, args.launcher,
                                  cef, locales, notices)
                    stream.flush()
                    os.fsync(stream.fileno())
                    stream.seek(0)
                    digest = hashlib.sha256()
                    for block in iter(lambda: stream.read(BLOCK), b""):
                        digest.update(block)
                # Publish only the completed file, atomically and without overwriting.
                os.link(temporary, final, src_dir_fd=out, dst_dir_fd=out, follow_symlinks=False)
            finally:
                os.unlink(temporary, dir_fd=out)
        finally:
            os.close(locales)
    print(f"{digest.hexdigest()}  {final}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("receipt", "binary", "launcher", "runtime", "notices", "output-dir"):
        parser.add_argument("--" + flag, required=True)
    args = parser.parse_args()
    try:
        package(args)
    except (OSError, ValueError, RuntimeError, EOFError) as error:
        parser.exit(1, f"Symul packaging: {error}\n")


if __name__ == "__main__":
    main()
