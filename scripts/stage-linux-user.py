#!/usr/bin/python3 -I
"""Stage exact Linux installer test artifacts from a reviewed CEF input."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys

source = Path(__file__).resolve().parent
sys.path.insert(0, str(source))
from importlib import import_module

packager = import_module("package-linux-preview")


def sha(path):
    digest = hashlib.sha256()
    with path.open("rb") as data:
        for block in iter(lambda: data.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def runtime_notices(target):
    report = subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1",
        "--filter-platform", "x86_64-unknown-linux-gnu",
    ])
    for package in sorted(json.loads(report)["packages"], key=lambda p: (p["name"], p["version"])):
        print(f'{package["name"]} {package["version"]} | {package["license"] or "review source license"}', file=target)
        root = Path(package["manifest_path"]).parent
        for path in sorted(root.iterdir()):
            if path.is_file() and re.match(r"^(LICENSE|COPYING|NOTICE|UNLICENSE)(?:$|[-._])", path.name, re.I):
                print(f"\n--- {path.name} ---\n{path.read_text(errors='replace')}", file=target)
        if package["license_file"]:
            path = root / package["license_file"]
            print(f"\n--- declared license ---\n{path.read_text(errors='replace')}", file=target)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("binary", "launcher", "runtime", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--reviewed-rust-notices", type=Path)
    parser.add_argument("--debian13", action="store_true")
    parser.add_argument("--commit", required=True)
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    args.output.mkdir(mode=0o700)
    stage = args.output.parent / "inputs"
    stage.mkdir(mode=0o700)
    notices = stage / "notices"
    notices.mkdir(mode=0o700)
    shutil.copyfile(source.parent / "LICENSE", notices / "Symul-LICENSE.txt")
    shutil.copyfile(args.runtime / "LICENSE.txt", notices / "CEF-LICENSE.txt")
    dependency_notices = notices / "RUST-DEPENDENCIES.txt"
    if args.reviewed_rust_notices:
        shutil.copyfile(args.reviewed_rust_notices, dependency_notices)
    else:
        with dependency_notices.open("w") as output:
            print("Test artifact notice inventory. Release notice review pending.\n", file=output)
            runtime_notices(output)
    cef_paths = packager.REQUIRED | {
        name for name in packager.OPTIONAL if (args.runtime / name).is_file()
    } | {
        "locales/" + path.name for path in (args.runtime / "locales").iterdir()
        if packager.LOCALE.fullmatch("locales/" + path.name)
    }
    binary = stage / "symul"
    shutil.copy2(args.binary, binary)
    preview = source / "run-linux-preview.sh"
    receipt = {
        "schema": 1, "version": args.version, "source_commit": args.commit,
        "source_date_epoch": int(subprocess.check_output(["git", "show", "-s", "--format=%ct", args.commit])),
        "app_sha256": sha(binary), "launcher_sha256": sha(preview),
        "runtime": {name: sha(args.runtime / name) for name in sorted(cef_paths)},
        "notices": {path.name: sha(path) for path in notices.iterdir()},
    }
    receipt_path = stage / "receipt.json"
    receipt_path.write_text(json.dumps(receipt))
    subprocess.run([
        sys.executable, "-I", str(source / "package-linux-preview.py"),
        "--binary", str(binary), "--launcher", str(preview),
        "--runtime", str(args.runtime), "--output-dir", str(args.output),
        "--notices", str(notices), "--receipt", str(receipt_path),
    ], check=True)
    shutil.copy2(args.launcher, args.output / "symul-launcher")
    bootstrap = [sys.executable, "-I", str(source / "build-linux-installer.py"), str(args.output / "install.sh")]
    if args.debian13:
        bootstrap.append("--debian13")
    subprocess.run(bootstrap, check=True)
    shutil.copytree(notices, args.output / "notices")
    with (args.output / "SHA256SUMS").open("w") as sums:
        for path in sorted(args.output.rglob("*")):
            if path.is_file() and path != args.output / "SHA256SUMS":
                print(f"{sha(path)}  {path.relative_to(args.output)}", file=sums)


if __name__ == "__main__":
    main()
