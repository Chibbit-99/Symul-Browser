#!/bin/bash -p
# Launch an already-built, trusted developer preview; do not acquire CEF.
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: run-linux-preview.sh [--check] /absolute/path/to/symul /absolute/path/to/cef-runtime [--start-url=HTTP(S)_URL] [--home-url=HTTP(S)_URL]'
}

if [[ ${1-} == --help && $# == 1 ]]; then
  usage
  exit 0
fi

if (( UID == 0 || EUID != UID )); then
  echo 'Run the preview from your own non-root user session, never with sudo.' >&2
  exit 1
fi

# The process starting this script must itself already be trusted. Prevent
# carrying inherited loader or alternate sandbox settings into this launch.
for var in "${!LD_@}" GLIBC_TUNABLES GCONV_PATH CHROME_DEVEL_SANDBOX CHROMIUM_FLAGS; do
  if [[ -n ${!var-} ]]; then
    printf 'Unset %s in your shell before using this developer helper.\n' "$var" >&2
    exit 1
  fi
done

if [[ ! -x /usr/bin/python3 ]]; then
  echo 'The developer helper needs the system /usr/bin/python3; it installs nothing.' >&2
  exit 1
fi

exec /usr/bin/python3 -I -S - "$@" <<'PY'
import json
import os
from pathlib import Path
import stat
import sys

ARCHIVE = "cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_linux64_minimal.tar.bz2"
# Exact official cef-rs download receipt. Only compare the small local
# metadata: this is not an independent digest check of local artifacts.
ARCHIVE_SHA1 = "ec558d6b418d5e31c8ee630f53c3983128d1cbe0"
MAX_METADATA = 4096
UID = os.getuid()


def reject(message):
    raise ValueError(message)


def checked_path(raw):
    value = Path(raw)
    if not value.is_absolute():
        reject("Supply explicit absolute paths for the binary and runtime directory.")
    resolved = value.resolve(strict=True)
    # The selected lib path is passed through glibc's loader variables,
    # where whitespace/separators/token expansion would change its meaning.
    shown = os.fspath(resolved)
    shown.encode("utf-8", errors="strict")
    if any(ch.isspace() or ch in ":;$" or ord(ch) < 32 or ord(ch) == 127 for ch in shown):
        reject("Use UTF-8 paths without whitespace, : ; $ or control characters.")
    return resolved


def check_directory(path, own=False):
    info = path.lstat()
    owners = (UID,) if own else (0, UID)
    if not stat.S_ISDIR(info.st_mode) or info.st_uid not in owners or info.st_mode & 0o022:
        reject(f"Use a private, trusted build path; unsafe directory: {path}")


def check_file(path):
    info = path.lstat()
    if (
        not stat.S_ISREG(info.st_mode)
        or info.st_uid != UID
        or info.st_mode & (0o022 | stat.S_ISUID | stat.S_ISGID)
        or info.st_size == 0
        or not os.access(path, os.R_OK)
    ):
        reject(f"Expected a readable regular file you own without unsafe modes: {path}")


def check_elf(path, kinds):
    check_file(path)
    with path.open("rb") as stream:
        header = stream.read(24)
    if (
        len(header) != 24
        or header[:7] != b"\x7fELF\x02\x01\x01"
        or int.from_bytes(header[16:18], "little") not in kinds
        or header[18:24] != b"\x3e\x00\x01\x00\x00\x00"
    ):
        reject(f"Expected an x86-64 Linux ELF file of the expected kind: {path}")


def validate_archive(runtime):
    manifest = runtime / "archive.json"
    check_file(manifest)
    with manifest.open("rb") as stream:
        raw = stream.read(MAX_METADATA + 1)
    if len(raw) > MAX_METADATA:
        reject("CEF archive metadata exceeds the preflight limit.")
    meta = json.loads(raw)
    if (
        not isinstance(meta, dict)
        or meta.get("type") != "minimal"
        or meta.get("name") != ARCHIVE
        or meta.get("sha1") != ARCHIVE_SHA1
    ):
        reject("Use the runtime directory from this Symul checkout's pinned CEF build.")


def check_browser_args(args):
    error = "Expected two absolute paths and at most one --start-url and one --home-url with http(s):// addresses."
    if not 2 <= len(args) <= 4:
        reject(error)
    seen = set()
    for option in args[2:]:
        flag, separator, value = option.partition("=")
        if (not separator or flag not in {"--start-url", "--home-url"} or flag in seen
                or not value.startswith(("http://", "https://"))):
            reject(error)
        seen.add(flag)


def check_profile_scratch(runtime):
    # This is a preflight of a named location, not a race-free pin or a
    # persistent profile policy. Keep default temporary-directory behavior.
    raw = os.environ.get("TMPDIR")
    if not raw:
        return
    path = Path(raw)
    error = "Use an absolute existing directory for TMPDIR."
    if not path.is_absolute():
        reject(error)
    try:
        resolved = path.resolve(strict=True)
        is_directory = resolved.is_dir()
    except (OSError, ValueError, RuntimeError):
        reject(error)
    if not is_directory:
        reject(error)
    if resolved.is_relative_to(runtime):
        reject("Keep TMPDIR outside the selected CEF runtime directory.")


def main():
    args = sys.argv[1:]
    check_only = bool(args and args[0] == "--check")
    if check_only:
        args = args[1:]
    check_browser_args(args)
    if (
        os.geteuid() != UID
        or UID == 0
        or os.getgid() != os.getegid()
        or (os.uname().sysname, os.uname().machine) != ("Linux", "x86_64")
    ):
        reject("The developer preview helper requires a non-root Linux x86-64 session.")
    binary = checked_path(args[0])
    runtime = checked_path(args[1])
    if binary.name != "symul":
        reject("Choose the existing symul binary from your trusted locked build.")
    for parent in set(binary.parents) | set(runtime.parents):
        check_directory(parent)
    check_directory(runtime, own=True)
    check_directory(runtime / "locales", own=True)
    check_elf(binary, (2, 3))
    if not os.access(binary, os.X_OK):
        reject("The selected symul file is not executable.")
    library = runtime / "libcef.so"
    check_elf(library, (3,))
    for sibling in runtime.glob("*.so*"):
        check_file(sibling)
    for resource in ("resources.pak", "icudtl.dat", "locales/en-US.pak"):
        check_file(runtime / resource)
    validate_archive(runtime)
    check_profile_scratch(runtime)
    if check_only:
        print("Preflight passed; nothing was launched. This is not a signature or compatibility check.")
        print(f"Symul: {binary}")
        print(f"CEF:   {runtime}")
        return
    if not os.environ.get("DISPLAY"):
        reject("An X11 display is required for the current preview launch (or use --check).")
    env = {k: v for k, v in os.environ.items() if not k.startswith("LD_")}
    env.pop("SYMUL_PROFILE_DIR", None)
    env.pop("SYMUL_TRIAL_SOCKET", None)
    env["SYMUL_CEF_RESOURCES"] = os.fspath(runtime)
    env["LD_LIBRARY_PATH"] = os.fspath(runtime)
    env["LD_PRELOAD"] = os.fspath(library)
    # Exactly one launch; no shell expansion, provider override, extra
    # browser flags, or changes to the application-owned CEF sandbox.
    os.execve(binary, [os.fspath(binary), *args[2:]], env)


try:
    main()
except (OSError, ValueError, RuntimeError) as error:
    print(f"Symul preview: {error}", file=sys.stderr)
    sys.exit(1)
PY
