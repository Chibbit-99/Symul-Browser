#!/usr/bin/python3 -I
"""Verify a trusted Symul staged archive; optionally run its bundled Linux preview."""

import argparse
from contextlib import contextmanager
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import stat
import subprocess
import tarfile
import tempfile

CEF = "cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_linux64_minimal.tar.bz2"
CEF_SHA1 = "ec558d6b418d5e31c8ee630f53c3983128d1cbe0"
SHA256 = re.compile(r"[0-9a-f]{64}", re.ASCII)
COMMIT = re.compile(r"[0-9a-f]{40}", re.ASCII)
STEM = re.compile(
    r"symul-([0-9]+\.[0-9]+\.[0-9]+(?:-[a-z0-9][a-z0-9.-]*)?)-linux-x86_64-([0-9a-f]{12})",
    re.ASCII,
)
LOCALE = re.compile(r"cef/locales/[A-Za-z0-9][A-Za-z0-9-]{0,39}\.pak", re.ASCII)
DIRECTORIES = {"", "cef", "cef/locales", "notices"}
EXECUTABLES = {"symul", "run-linux-preview.sh", "cef/chrome-sandbox"}
REQUIRED_FILES = EXECUTABLES | {
    "cef/archive.json", "cef/libcef.so", "cef/libvk_swiftshader.so",
    "cef/libvulkan.so.1", "cef/vk_swiftshader_icd.json", "cef/v8_context_snapshot.bin",
    "cef/chrome_100_percent.pak", "cef/chrome_200_percent.pak", "cef/resources.pak",
    "cef/icudtl.dat", "cef/locales/en-US.pak", "cef/CREDITS.html",
    "notices/Symul-LICENSE.txt", "notices/CEF-LICENSE.txt", "notices/RUST-DEPENDENCIES.txt",
}
OPTIONAL = {"cef/libminigbm.so"}
ARCHIVED_LAUNCHER = "run-linux-preview.sh"
# Exact native harness source for the other helpers: 6f9bf01644e7c69aebf6e64cd3c9a5170eb85948.
# Launcher exception: reviewed closed-allowlist Git blob 030964a14fd80232282485d37480f12cca0550f7.
# Stock smoke and its Start helper were reviewed together at source 5b29001f8616884de01fb04998da2411c3948456.
# After a harness change, review the whole dependency set at the new source
# commit, recompute these hashes from that checkout, and rerun structural and
# native target checks. Do not learn or accept hashes from a candidate archive.
HARNESS_SHA256 = {
    "linux-smoke.sh": "7d65accdd48f44a6e3e5211037fac95909ff52f0a81ae393a1a59c9d79232d2b",
    "linux-start-guide-fixture.sh": "3b895fb0c319b6f2e04d5cb4e8ccb51bc6304bca0b0b9b4526d11d3233b0da38",
    "run-linux-preview.sh": "d777cd766e27419f156c8d4ea16cb58e644715d5f0c5bee7b23ccc8cc7065e11",
    "linux-chrome-colors.py": "34ac6938e62a4867e150ed7fe07ba7e7265e05821a64f8f28a26f6f53065dc1a",
    # Exact synthetic Session Links caption crop, reviewed Git blob 6ba3aa64c2a7247e44cf4043016eee52f07c0a28.
    "linux-session-links-text.py": "dbff68ed00176dbb270c8862a8b51a51358b5a17577e7cb0cd91e7f762998364",
    # Bound-port fixture only, reviewed Git blob 4108ef4f3ab7e10855588eeb45dea669c7c83ea9.
    "linux-session-bulk-smoke.sh": "07a4918b34b64841ed38d54e16790cd582bf5194dfe866a289cb416aeebc3e29",
    "linux-deck-paint.py": "caf32bbefb4870e7033b3c9e22858a551836b165298503017299694b7128b462",
    "linux-history-text.py": "658bb1d341b10f794c78a6ac2f502c09a8d3616bbae9748bbdb453bec9f2f7c1",
}
MAX_HARNESS_SCRIPT = 128 * 1024
MAX_FILE = 2 * 1024**3
MAX_PACKAGE = 3 * 1024**3
MAX_META = 128 * 1024
MAX_MEMBERS = 4 + 2 + 256 + 3 + 1
BLOCK = 1 << 20
UID = os.getuid()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique_pairs(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "Duplicate JSON key.")
        result[key] = value
    return result


def load_json(path):
    with path.open("rb") as stream:
        raw = stream.read(MAX_META + 1)
    require(len(raw) <= MAX_META, "Metadata exceeds size limit.")
    return json.loads(raw, object_pairs_hook=unique_pairs)


def copy_hashed(source, destination, maximum, *, exact=False):
    digest = hashlib.sha256()
    size = 0
    while not exact or size < maximum:
        data = source.read(min(BLOCK, maximum - size) if exact else BLOCK)
        if not data:
            break
        size += len(data)
        require(size <= maximum, "Input exceeds size limit.")
        digest.update(data)
        destination.write(data)
    return digest.hexdigest(), size


def ordinary_member(header):
    # Check the raw type before the stdlib sees it; in particular it never
    # interprets PAX/GNU extension fields or accepts link/device/sparse entries.
    require(len(header) == tarfile.BLOCKSIZE and header[257:265] == tarfile.POSIX_MAGIC
            and header[156:157] in {tarfile.REGTYPE, tarfile.DIRTYPE},
            "Only ordinary USTAR file/directory headers are permitted.")
    return tarfile.TarInfo.frombuf(header, "ascii", "strict")


def unpack(snapshot, root, stem, source_commit):
    paths = set()
    extracted = {}
    times = set()
    total = 0
    # Read bounded headers and payloads in a single pass. Never use extractall.
    with gzip.open(snapshot, mode="rb") as stream:
        while (header := stream.read(tarfile.BLOCKSIZE)) != bytes(tarfile.BLOCKSIZE):
            item = ordinary_member(header)
            require(len(paths) < MAX_MEMBERS and item.name not in paths,
                    "Too many archive members or duplicate path.")
            paths.add(item.name)
            require(item.name == stem or item.name.startswith(stem + "/"),
                    "Unexpected archive root.")
            name = item.name[len(stem) + 1:] if item.name != stem else ""
            require(not item.linkname and not item.pax_headers and not item.sparse
                    and item.uid == item.gid == 0 and item.uname == item.gname == "",
                    "Unexpected member link, ownership or extended metadata.")
            times.add(item.mtime)
            output = root / item.name
            if item.isdir():
                require(name in DIRECTORIES and item.mode == 0o755 and item.size == 0,
                        "Unexpected directory path, mode or size.")
                output.mkdir(mode=0o700)
                continue
            require(item.isreg() and (name in REQUIRED_FILES or name in OPTIONAL
                                     or name == "MANIFEST.json" or LOCALE.fullmatch(name)),
                    "Unexpected payload member.")
            limit = MAX_META if name == "MANIFEST.json" else MAX_FILE
            mode = 0o755 if name in EXECUTABLES else 0o644
            require(item.mode == mode and 0 < item.size <= limit, "Unexpected mode or file size.")
            total += item.size
            require(total <= MAX_PACKAGE, "Unpacked payload exceeds size limit.")
            require(output.parent.is_dir(), "Archive must declare each directory ahead of use.")
            with output.open("xb") as destination:
                digest, size = copy_hashed(stream, destination, item.size, exact=True)
            require(size == item.size, "Short payload member.")
            padding = -item.size % tarfile.BLOCKSIZE
            require(stream.read(padding) == bytes(padding), "Invalid USTAR member padding.")
            output.chmod(0o700 if mode & 0o111 else 0o600)
            if name != "MANIFEST.json":
                extracted[name] = {"sha256": digest, "bytes": size, "mode": f"{mode:o}"}
        # The packager uses an ordinary USTAR end marker and zero record padding.
        # Force the gzip stream to EOF so its integrity check actually runs.
        remaining = stream.read(2 * tarfile.RECORDSIZE + 1)
        require(tarfile.BLOCKSIZE <= len(remaining) <= 2 * tarfile.RECORDSIZE
                and len(remaining) % tarfile.BLOCKSIZE == 0 and not any(remaining)
                and not stream.read(1), "Missing USTAR end markers or unexpected trailing data.")

    resolved = root / stem
    require({f"{stem}/{p}" if p else stem for p in DIRECTORIES} <= paths,
            "Missing required archive directory.")
    require(REQUIRED_FILES <= extracted.keys() and "MANIFEST.json" not in extracted,
            "Missing mandatory payload member.")
    manifest = load_json(resolved / "MANIFEST.json")
    require(isinstance(manifest, dict) and set(manifest) == {
        "schema", "platform", "version", "source_commit", "source_date_epoch",
        "cef_archive", "cef_catalog_sha1", "files",
    }, "Unexpected internal manifest schema.")
    match = STEM.fullmatch(stem)
    require(type(manifest["schema"]) is int and manifest["schema"] == 1
            and manifest["platform"] == "linux-x86_64"
            and manifest["version"] == match[1] and manifest["source_commit"] == source_commit
            and type(manifest["source_date_epoch"]) is int
            and 0 < manifest["source_date_epoch"] <= 0xFFFFFFFF
            and times == {manifest["source_date_epoch"]},
            "Manifest contradicts the requested source identity or member metadata.")
    require(manifest["cef_archive"] == CEF and manifest["cef_catalog_sha1"] == CEF_SHA1,
            "Manifest names a different CEF runtime.")
    files = manifest["files"]
    require(isinstance(files, dict) and all(
        isinstance(value, dict) and set(value) == {"sha256", "bytes", "mode"}
        and type(value["bytes"]) is int for value in files.values()
    ) and files == extracted, "Payload does not match the internal file manifest.")
    archive = load_json(resolved / "cef/archive.json")
    require(isinstance(archive, dict) and archive.get("type") == "minimal"
            and archive.get("name") == CEF and archive.get("sha1") == CEF_SHA1,
            "CEF receipt does not match the expected catalog metadata.")
    return resolved


def scratch_parent(raw):
    path = Path(raw)
    require(path.is_absolute() and path.resolve(strict=True) == path
            and not any(c.isspace() or c in ":;$" or ord(c) < 32 or ord(c) == 127 for c in str(path)),
            "Choose a real absolute scratch directory with a loader-safe path.")
    for current in (path, *path.parents):
        info = current.lstat()
        require(stat.S_ISDIR(info.st_mode) and info.st_uid in {0, UID}
                and not info.st_mode & 0o022, "Scratch directory ancestry must be trusted.")
    require(path.stat().st_uid == UID, "Scratch directory must be owned by this user.")
    return path


def vetted_script(folder, name):
    """Return exactly the bounded no-follow bytes whose digest was reviewed."""
    file_flags = os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_NONBLOCK
    dir_flags = os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_DIRECTORY
    try:
        dir_fd = os.open(folder, dir_flags)
        try:
            fd = os.open(name, file_flags, dir_fd=dir_fd)
        finally:
            os.close(dir_fd)
        with os.fdopen(fd, "rb") as stream:
            info = os.fstat(stream.fileno())
            require(stat.S_ISREG(info.st_mode) and info.st_uid in {0, UID}
                    and info.st_nlink == 1 and not info.st_mode & (0o022 | 0o6000)
                    and 0 < info.st_size <= MAX_HARNESS_SCRIPT,
                    f"Unsafe or oversized native smoke script: {name}.")
            raw = stream.read(MAX_HARNESS_SCRIPT + 1)
    except OSError as error:
        raise ValueError(f"Missing or unsafe native smoke input: {name}.") from error
    require(len(raw) == info.st_size and hashlib.sha256(raw).hexdigest() == HARNESS_SHA256[name],
            f"Native smoke script digest mismatch: {name}; check the reviewed harness pin.")
    return raw


def prepare_trusted_harness(source, bundle, work):
    # A checked-out helper is read once, with that exact verified data written
    # to private scratch. No helper is copied or launched after a failed pin.
    verified = {
        name: vetted_script(source, name)
        for name in HARNESS_SHA256 if name != ARCHIVED_LAUNCHER
    }
    vetted_script(bundle, ARCHIVED_LAUNCHER)
    harness = work / "scripts"
    harness.mkdir(mode=0o700)
    for name, raw in verified.items():
        with (harness / name).open("xb") as stream:
            stream.write(raw)
    # The staged launcher and the smoke scratch root are owned by this run.
    # Test the actual staged launcher; none of the archive's links is accepted.
    (harness / ARCHIVED_LAUNCHER).symlink_to(bundle / ARCHIVED_LAUNCHER)
    return harness


def native_smoke(bundle, work):
    require((os.uname().sysname, os.uname().machine) == ("Linux", "x86_64"),
            "Native smoke requires Linux x86-64.")
    release = platform.freedesktop_os_release()
    distro, version = release.get("ID", ""), release.get("VERSION_ID", "")
    require(distro in {"ubuntu", "debian"} and re.fullmatch(r"[0-9.]{1,20}", version),
            "Run native smoke on the target Ubuntu or Debian userspace.")
    source = Path(__file__).resolve().parent
    harness = prepare_trusted_harness(source, bundle, work)
    dirs = {key: work / name for key, name in {
        "HOME": "home", "XDG_CONFIG_HOME": "config", "XDG_DATA_HOME": "data",
        "XDG_CACHE_HOME": "cache", "XDG_STATE_HOME": "state", "XDG_RUNTIME_DIR": "xdg-run",
        "TMPDIR": "tmp", "RUNNER_TEMP": "runner",
    }.items()}
    for path in dirs.values():
        path.mkdir(mode=0o700)
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8",
           **{key: str(value) for key, value in dirs.items()}}
    for executable in ("xvfb-run", "Xvfb", "xauth", "openbox", "xdotool", "tesseract"):
        require(shutil.which(executable, path=env["PATH"]), f"Missing native tool: {executable}")
    args = [
        "xvfb-run", "-a", "-s", "-screen 0 1024x768x24 -nolisten tcp", "/bin/bash",
        str(harness / "linux-smoke.sh"), str(bundle / "symul"), str(bundle / "cef/libcef.so"),
    ]
    # Native smoke uses only local test fixtures through the real CEF startup;
    # the host may still have network access. This is not a sandbox self-audit.
    for name in ("SYMUL_CEF_RESOURCES", "LD_LIBRARY_PATH"):
        env[name] = str(bundle / "cef")
    print(f"Running extracted preview smoke on {distro} {version} ({os.uname().machine}).",
          flush=True)
    with subprocess.Popen(args, env=env, cwd=work, start_new_session=True) as process:
        try:
            status = process.wait(timeout=720)
        finally:
            # Tear down only the process group created for this test; leave
            # the caller's session, display and actual browser untouched.
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        require(status == 0, f"Extracted preview native smoke failed with status {status}.")


@contextmanager
def verified_archive(args):
    require(UID != 0 and UID == os.geteuid() and os.getgid() == os.getegid(),
            "Verification requires an ordinary user; do not use sudo.")
    require(SHA256.fullmatch(args.sha256) and COMMIT.fullmatch(args.source_commit),
            "Pass an independently trusted lowercase SHA-256 and full Git source commit.")
    archive = Path(args.archive)
    require(archive.is_absolute(), "Supply an absolute staged archive path.")
    stem = archive.name.removesuffix(".tar.gz")
    match = STEM.fullmatch(stem)
    require(archive.name == stem + ".tar.gz" and match and match[2] == args.source_commit[:12]
            and 5 <= len(match[1]) <= 40, "Unexpected staged archive filename or source prefix.")
    parent = scratch_parent(args.scratch_parent)
    with tempfile.TemporaryDirectory(prefix="symul-portable-smoke-", dir=parent) as temporary:
        work = Path(temporary)
        snapshot = work / "verified.tar.gz"
        fd = os.open(archive, os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_NONBLOCK)
        with os.fdopen(fd, "rb") as source, snapshot.open("xb") as destination:
            require(stat.S_ISREG(os.fstat(source.fileno()).st_mode),
                    "Expected a regular archive input.")
            digest, size = copy_hashed(source, destination, MAX_PACKAGE)
        require(size > 0 and digest == args.sha256, "Outer archive SHA-256 mismatch.")
        bundle = unpack(snapshot, work, stem, args.source_commit)
        snapshot.unlink()
        yield bundle, work


def run(args):
    with verified_archive(args) as (bundle, work):
        print(f"Verified archive and all manifest members at source {args.source_commit}.", flush=True)
        if args.native_smoke:
            native_smoke(bundle, work)
            print("PASS: real extracted preview passed the existing native loopback smoke.")
        else:
            print("Archive verified without running any bundled code.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("archive", "sha256", "source-commit", "scratch-parent"):
        parser.add_argument("--" + arg, required=True)
    parser.add_argument("--native-smoke", action="store_true")
    try:
        run(parser.parse_args())
    except (OSError, ValueError, tarfile.TarError, EOFError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"Symul staged preview: {error}\n")


if __name__ == "__main__":
    main()
