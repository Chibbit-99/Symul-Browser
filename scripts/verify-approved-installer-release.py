#!/usr/bin/python3 -I
"""Validate immutable publication inputs after detached-signature verification."""

import argparse
import json
from pathlib import Path
import re
import time
from importlib.util import module_from_spec, spec_from_file_location

spec = spec_from_file_location("stage_installer", Path(__file__).with_name("stage-installer-release.py"))
stage = module_from_spec(spec)
spec.loader.exec_module(stage)

PLATFORMS = {"debian-13", "ubuntu-22.04", "ubuntu-24.04", "ubuntu-26.04", "windows-x64"}


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("Duplicate signed metadata key")
        result[key] = value
    return result


def load(path):
    if path.stat().st_size > 128 * 1024:
        raise ValueError("Oversized signed metadata")
    return json.loads(path.read_text(), object_pairs_hook=unique_object)


def require(value, message):
    if not value:
        raise ValueError(message)


def verify(source, commit, version, artifact_run, now):
    require(re.fullmatch(r"[0-9a-f]{40}", commit) and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version)
            and re.fullmatch(r"[1-9][0-9]{0,19}", artifact_run), "Malformed publication identity")
    linux = f"symul-{version}-linux-x86_64-{commit[:12]}.tar.gz"
    windows = f"symul-{version}-windows-x86_64-{commit[:12]}.zip"
    paths = {"install.sh", "install.sh.asc", "symul-launcher", linux, windows, "Symul-Setup.exe",
             "NOTICE.txt", "SHA256SUMS", "targets.json", "targets.json.asc"}
    manifest = load(source / "release-approval.json")
    require(set(manifest) == {"schema", "commit", "version", "artifact_run", "issued", "expires",
                             "assets", "installed_tests", "windows_publisher_sha1", "notices_reviewed"},
            "Approval fields differ from the expected schema")
    require(manifest["schema"] == 1 and manifest["commit"] == commit
            and manifest["version"] == version and str(manifest["artifact_run"]) == artifact_run,
            "Approval does not bind this request")
    require(type(manifest["issued"]) is int and type(manifest["expires"]) is int
            and manifest["issued"] <= now < manifest["expires"] <= manifest["issued"] + 7 * 86400,
            "Missing, future or expired approval")
    require(manifest["notices_reviewed"] is True
            and re.fullmatch("[0-9A-F]{40}", manifest["windows_publisher_sha1"]),
            "Notice review and the approved Windows publisher pin are required")
    assets = manifest["assets"]
    require(set(assets) == paths, "Missing or unexpected production asset")
    require({path.name for path in source.iterdir()} == paths | {"release-approval.json", "release-approval.json.asc"},
            "Unexpected staged files")
    for name, digest in assets.items():
        path = source / name
        require(path.is_file() and not path.is_symlink() and path.stat().st_size > 0
                and re.fullmatch("[0-9a-f]{64}", digest) and stage.sha(path) == digest,
                f"Missing or mismatched production asset: {name}")
    checksums = "".join(f"{assets[name]}  {name}\n" for name in sorted(paths - {"SHA256SUMS"}))
    require((source / "SHA256SUMS").read_text() == checksums, "Incorrect public SHA-256 inventory")

    receipts = manifest["installed_tests"]
    require(set(receipts) == PLATFORMS, "One or more installed-platform receipts are missing")
    for platform, receipt in receipts.items():
        windows_test = platform == "windows-x64"
        expected = {"bundle": assets[windows if windows_test else linux],
                    "installer": assets["Symul-Setup.exe" if windows_test else "install.sh"]}
        require(set(receipt) == {"kind", "result", "bundle", "installer", "evidence"}
                and receipt["kind"] == "installed-sandboxed-browser" and receipt["result"] == "pass"
                and all(receipt[key] == value for key, value in expected.items())
                and re.fullmatch(r"https://[^\s]{1,500}", receipt["evidence"]),
                f"Platform receipt does not qualify the exact installer and bundle: {platform}")

    targets = load(source / "targets.json")
    require(set(targets) == {"schema", "issued", "expires", "targets"} and targets["schema"] == 1
            and type(targets["issued"]) is int and type(targets["expires"]) is int
            and targets["issued"] <= now < targets["expires"] <= targets["issued"] + 7 * 86400,
            "Update metadata is missing or expired")
    expected_targets = [
        {"version": version, "channel": "stable", "platform": os, "architecture": "x86_64",
         "purpose": "browser", "path": name, "bytes": (source / name).stat().st_size, "sha256": assets[name]}
        for os, name in (("linux", linux), ("windows", windows))
    ]
    require(targets["targets"] == expected_targets, "Signed browser targets do not bind exact payloads")
    return manifest["windows_publisher_sha1"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    for option in ("commit", "version", "artifact-run"):
        parser.add_argument("--" + option, required=True)
    args = parser.parse_args()
    print(verify(args.input, args.commit, args.version, args.artifact_run, int(time.time())))
