#!/usr/bin/env python3
"""Stage an inert Windows layout fixture; never package executable inputs."""

import argparse
import json
import os
from pathlib import Path
import stat
import sys

CEF_ARCHIVE = (
    "cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_windows64_signed.tar.xz"
)
CEF_SHA256 = "af0b2771a4e119a477047e5c920eb858ce0cc691dd75b8020a9ce1ff5159a40a"
SLOTS = (
    "app/Symul.exe",
    "app/Symul.dll",
    "app/chrome_elf.dll",
    "app/LICENSE",
    "cef/cef_version.json",
    "cef/catalog.cat",
    "cef/LICENSE.txt",
    "cef/CREDITS.html",
    "cef/Release/libcef.dll",
    "cef/Release/chrome_elf.dll",
    "cef/Release/resources.pak",
    "cef/Release/locales/en-US.pak",
)


def checked_destination(path):
    if not path.is_absolute() or ".." in path.parts:
        raise ValueError("Output must be an absolute path without parent traversal.")
    if os.name == "nt":
        # Exclude UNC, device namespaces, and drive-relative paths. CI supplies
        # a private local runner scratch directory, not a mapped drive.
        if len(path.drive) != 2 or path.drive[1] != ":":
            raise ValueError("Output must use an ordinary Windows drive path.")
        if any(":" in part or part.endswith((" ", ".")) for part in path.parts[1:]):
            raise ValueError("Output cannot use streams or ambiguous Windows names.")
    for parent in reversed(path.parents):
        info = parent.lstat()
        attrs = getattr(info, "st_file_attributes", 0)
        if not stat.S_ISDIR(info.st_mode) or attrs & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise ValueError("Output ancestors must be real directories, not links.")
    return path


def stage(path):
    # Exclusive creation: never reuse, overwrite or remove an existing directory.
    # No user-supplied payload. A partial result has no final receipt.
    checked_destination(path).mkdir()
    for slot in SLOTS:
        dummy = path / (slot + ".fixture.txt")
        dummy.parent.mkdir(parents=True, exist_ok=True)
        dummy.write_text(f"SYNTHETIC ONLY: {slot}\n", encoding="utf-8", newline="\n")

    receipt = {
        "schema": 1,
        "kind": "windows-layout-fixture",
        "architecture": "x64",
        "distributable": False,
        "native_launch_verified": False,
        "cef_archive_reference": {
            "name": CEF_ARCHIVE,
            "sha256": CEF_SHA256,
            "checked_by_this_tool": False,
        },
        "synthetic_slots": list(SLOTS),
    }
    (path / "layout-receipt.json").write_text(
        json.dumps(receipt, indent=2) + "\n", encoding="utf-8", newline="\n"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("synthetic", "installer"), default="synthetic")
    parser.add_argument("--output", type=Path, help="new directory under existing runner scratch")
    args = parser.parse_args()
    if args.mode == "installer":
        parser.error(
            "Windows installer is blocked: exact trusted launcher, bootstrap, runtime, "
            "and a real sandboxed Windows launch have not been established."
        )
    if args.output is None:
        parser.error("synthetic mode requires --output")
    try:
        stage(args.output)
    except (OSError, ValueError) as error:
        print(f"Windows staging refused: {error}", file=sys.stderr)
        return 1
    print("Synthetic Windows layout only. No executable, installer, or runtime verified.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
