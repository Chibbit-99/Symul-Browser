#!/usr/bin/python3 -I
"""Seal and verify the Debian-only candidate and its clean VM evidence."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import stat
import time
import zipfile

PLATFORM = "debian-13"
ARCH = "x86_64"
RUST = "1.100.1 (20ddd0171 2026-11-25)"
CEF = "c0bac72cf0bc15e49940d5e59768c6c83f5a0b883e7ae01b025bf3bb6963db07"
VM_IMAGE = ("57c43b80ddfa1d097bbc97d4cade1b13e6804bbd292e529354a5abe492e43a4f9b215f38ec6229cd517621caa2970fba7905a3df5b7869de26faa42e5ad77795")
NOTICES = {"notices/CEF-LICENSE.txt", "notices/RUST-DEPENDENCIES.txt", "notices/Symul-LICENSE.txt"}
PASS_LINES = (
    "/initial reached loopback from the installed browser, with a JavaScript receipt and a restricted CEF descendant.",
    "/reopen reached loopback from the installed browser, with a JavaScript receipt and a restricted CEF descendant. Cookie: 'symul_installed=retained'",
    "Real upgrade activated, a failed subsequent update kept it selected, and explicit rollback preserved both profiles.",
    "Removed Symul binaries and shortcut. Profiles kept",
)
HEX = re.compile("[0-9a-f]{64}")
COMMIT = re.compile("[0-9a-f]{40}")
VERSION = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")


def need(value, message):
    if not value:
        raise ValueError(message)


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_json(path, value):
    with path.open("x", encoding="utf-8") as stream:
        json.dump(value, stream, sort_keys=True, indent=2)
        stream.write("\n")


def read_json(path):
    def unique(pairs):
        result = {}
        for key, value in pairs:
            need(key not in result, f"Duplicate JSON key: {key}")
            result[key] = value
        return result
    need(path.stat().st_size <= 128 * 1024, "Oversized receipt")
    return json.loads(path.read_bytes(), object_pairs_hook=unique)


def archive(build):
    return f"symul-{build['version']}-linux-x86_64-{build['commit'][:12]}.tar.gz"


def asset_names(build):
    return {"install.sh", "symul-launcher", archive(build)} | NOTICES


def candidate_names(build):
    return asset_names(build) | {"build.json", "debian13-vm.json", "debian13-vm.log", "SHA256SUMS"}


def unpack_artifact(root, archive_path, digest, commit, version):
    need(digest.startswith("sha256:") and HEX.fullmatch(digest[7:]), "Invalid Actions artifact digest")
    need(digest == "sha256:" + sha(archive_path), "Actions artifact SHA-256 does not match")
    expected = candidate_names({"commit": commit, "version": version})
    with zipfile.ZipFile(archive_path) as artifact:
        names = artifact.namelist()
        need(len(names) == len(set(names)) and set(names) - {"notices/"} == expected,
             "Unexpected Actions artifact archive contents")
        for member in artifact.infolist():
            mode = stat.S_IFMT(member.external_attr >> 16)
            file_type = stat.S_IFDIR if member.is_dir() else stat.S_IFREG
            need(member.orig_filename == member.filename and mode in (0, file_type),
                 f"Invalid Actions artifact member: {member.filename}")
        root.mkdir(parents=True)
        artifact.extractall(root)


def expected_assets(root, build):
    return {name: sha(root / name) for name in sorted(asset_names(build))}


def sums(assets):
    return "".join(f"{digest}  {name}\n" for name, digest in sorted(assets.items()))


def validate_build(build):
    need(set(build) == {"schema", "platform", "architecture", "commit", "version", "baseline",
                        "mode", "rust", "cef_sha256", "built_at", "expires_at", "producer_run"},
         "Unexpected build receipt fields")
    need(type(build["schema"]) is int and build["schema"] == 1 and build["platform"] == PLATFORM
         and build["architecture"] == ARCH and build["rust"] == RUST and build["cef_sha256"] == CEF,
         "Unexpected target, toolchain or runtime")
    need(COMMIT.fullmatch(build["commit"]) and COMMIT.fullmatch(build["baseline"])
         and build["commit"] != build["baseline"] and VERSION.fullmatch(build["version"]),
         "Invalid candidate or baseline source identity")
    now = int(time.time())
    need(type(build["built_at"]) is int and type(build["expires_at"]) is int
         and build["built_at"] <= now < build["expires_at"] <= build["built_at"] + 7 * 86400,
         "Expired or invalid candidate lifetime")
    need(build["mode"] in {"rehearsal", "manual"} and type(build["producer_run"]) is str
         and (build["mode"] != "manual" or re.fullmatch(r"[1-9][0-9]{0,19}", build["producer_run"])),
         "Invalid producer identity")


def validate_log(log, build, assets):
    need(log.count("AppArmor=Y") == 1 and "Debian GNU/Linux 13" in log
         and "Linux " in log and "x86_64" in log
         and "vm-image-sha512=" + VM_IMAGE in log and "guest-ordinary-account=1000" in log,
         "Missing clean Debian VM, architecture, AppArmor or standard-account evidence")
    _, fresh_marker, after_fresh_start = log.partition("\nfresh-candidate-start\n")
    fresh, fresh_pass, after_fresh = after_fresh_start.partition("\nfresh-candidate-pass\n")
    _, upgrade_marker, after_upgrade_start = after_fresh.partition("upgrade-start\n")
    upgrade, upgrade_pass, trailing = after_upgrade_start.partition("\nupgrade-pass\n")
    need(all((fresh_marker, fresh_pass, upgrade_marker, upgrade_pass)) and not trailing.strip(),
         "Missing independent fresh installation or upgrade witness")
    need(f"Installed {build['commit']} " in fresh
         and all(PASS_LINES[index] in fresh for index in (0, 1, 3)),
         "Fresh candidate did not pass installed-browser acceptance")
    need(f"Installed {build['baseline']} " in upgrade and f"Installed {build['commit']} " in upgrade
         and all(line in upgrade for line in PASS_LINES),
         "Installed upgrade did not exercise both exact builds")
    for name, digest in assets.items():
        need(f"{digest}  {name}\n" in log, f"Guest did not witness the exact {name} SHA-256")


def record(root):
    build = read_json(root / "build.json")
    validate_build(build)
    assets = expected_assets(root, build)
    log = (root / "debian13-vm.log").read_text(encoding="utf-8")
    validate_log(log, build, assets)
    write_json(root / "debian13-vm.json", {
        "schema": 1, "kind": "installed-sandboxed-browser", "result": "pass",
        "platform": PLATFORM, "architecture": ARCH, "image_sha512": VM_IMAGE,
        "commit": build["commit"], "baseline": build["baseline"], "assets": assets,
    })
    inventory = assets | {
        name: sha(root / name) for name in ("build.json", "debian13-vm.json", "debian13-vm.log")
    }
    (root / "SHA256SUMS").write_text(sums(inventory), encoding="ascii")


def check(root, approved_commit="", approved_run="", approved_version=""):
    build = read_json(root / "build.json")
    validate_build(build)
    if approved_commit or approved_run or approved_version:
        need(COMMIT.fullmatch(approved_commit) and re.fullmatch(r"[1-9][0-9]{0,19}", approved_run)
             and VERSION.fullmatch(approved_version), "Supply the approved commit, run ID and version")
        need(build["mode"] == "manual", "Draft staging requires a manually built candidate")
        need(build["commit"] == approved_commit, "Candidate does not match the approved main commit")
        need(build["producer_run"] == approved_run, "Candidate does not match the approved Actions run")
        need(build["version"] == approved_version, "Candidate does not match the approved version")
    names = candidate_names(build)
    for name in names:
        path = root / name
        need(path.is_file() and not path.is_symlink() and path.stat().st_size > 0,
             f"Missing or invalid candidate member: {name}")
        need(all(not (root / ancestor).is_symlink() for ancestor in path.relative_to(root).parents
                 if ancestor != Path(".")), f"Redirected candidate member: {name}")
    observed = {path.relative_to(root).as_posix() for path in root.rglob("*") if not path.is_dir()}
    need(observed == names, "Unexpected candidate directory contents")
    inventory = {name: sha(root / name) for name in names - {"SHA256SUMS"}}
    need((root / "SHA256SUMS").read_bytes() == sums(inventory).encode("ascii"),
         "Candidate SHA-256 manifest does not match")
    assets = {name: inventory[name] for name in asset_names(build)}
    vm = read_json(root / "debian13-vm.json")
    need(vm == {"schema": 1, "kind": "installed-sandboxed-browser", "result": "pass",
                "platform": PLATFORM, "architecture": ARCH, "image_sha512": VM_IMAGE,
                "commit": build["commit"], "baseline": build["baseline"], "assets": assets},
         "VM receipt does not identify the exact candidate")
    validate_log((root / "debian13-vm.log").read_text(encoding="utf-8"), build, assets)
    return build


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("build", "record", "check"))
    parser.add_argument("--work", type=Path, required=True)
    for arg in ("commit", "version", "baseline", "mode", "producer-run"):
        parser.add_argument("--" + arg, default="")
    parser.add_argument("--require-approved", action="store_true")
    parser.add_argument("--artifact-zip", type=Path)
    parser.add_argument("--artifact-digest", default="")
    args = parser.parse_args()
    root = args.work / "candidate/assets"
    if args.operation == "build":
        now = int(time.time())
        build = {
            "schema": 1, "platform": PLATFORM, "architecture": ARCH, "rust": RUST, "cef_sha256": CEF,
            "commit": args.commit, "version": args.version, "baseline": args.baseline,
            "mode": args.mode, "producer_run": args.producer_run,
            "built_at": now, "expires_at": now + 7 * 86400,
        }
        validate_build(build)
        write_json(root / "build.json", build)
    elif args.operation == "record":
        record(root)
    else:
        if args.require_approved and not all((args.commit, args.producer_run, args.version)):
            parser.error("--require-approved needs --commit, --producer-run and --version")
        if args.artifact_zip or args.artifact_digest:
            if not (args.require_approved and args.artifact_zip and args.artifact_digest
                    and COMMIT.fullmatch(args.commit) and VERSION.fullmatch(args.version)):
                parser.error("Archive verification needs an artifact path and digest and the approved inputs")
            unpack_artifact(root, args.artifact_zip, args.artifact_digest, args.commit, args.version)
        print(json.dumps(check(root, args.commit, args.producer_run, args.version), sort_keys=True))


if __name__ == "__main__":
    main()
