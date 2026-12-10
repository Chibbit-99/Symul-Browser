#!/usr/bin/python3 -I
"""Recheck and stage the exact Linux candidate files for a non-publishing dry run."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil


def sha(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for content in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(content)
    return digest.hexdigest()


def stage(source, output, commit, version):
    if not re.fullmatch(r"[0-9a-f]{40}", commit) or not re.fullmatch(
        r"[0-9]+\.[0-9]+\.[0-9]+(?:-[a-z0-9][a-z0-9.-]*)?", version
    ):
        raise ValueError("Expected an exact commit and version")
    archive = f"symul-{version}-linux-x86_64-{commit[:12]}.tar.gz"
    names = {
        "install.sh", "symul-launcher", archive, "notices/Symul-LICENSE.txt",
        "notices/CEF-LICENSE.txt", "notices/RUST-DEPENDENCIES.txt",
    }
    sums = {}
    for line in (source / "SHA256SUMS").read_text().splitlines():
        digest, name = line.split("  ", 1)
        if name in sums or name not in names or not re.fullmatch(r"[0-9a-f]{64}", digest):
            raise ValueError("Unexpected checksum entry")
        sums[name] = digest
    if sums.keys() != names:
        raise ValueError("Missing required asset or notice")
    output.mkdir(mode=0o700)
    for name, digest in sorted(sums.items()):
        path = source / name
        if not path.is_file() or path.is_symlink():
            raise ValueError(f"Missing or invalid asset: {name}")
        target = output / name
        target.parent.mkdir(exist_ok=True)
        shutil.copyfile(path, target)
        if sha(target) != digest:
            raise ValueError(f"Checksum mismatch: {name}")
    (output / "SHA256SUMS").write_text("".join(f"{sums[name]}  {name}\n" for name in sorted(sums)))
    (output / "STAGING.json").write_text(json.dumps({
        "mode": "test-artifact-only", "source_commit": commit, "version": version,
        "platform": "linux", "architecture": "x86_64", "assets": sums,
        "publishable": False,
    }, sort_keys=True, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    stage(args.input, args.output, args.commit, args.version)
