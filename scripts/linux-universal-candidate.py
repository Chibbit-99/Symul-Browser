#!/usr/bin/env python3
"""Verify same-run Ubuntu/launcher artifacts before building the public Linux manifest."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import zipfile

DISTROS = ("24.04", "26.04")
APPIMAGE = "Symul-Launcher-x86_64.AppImage"
APP_PROOF = "launcher-appimage.json"
RUNTIME_SOURCE = "AppImage-Runtime-Source.tar.gz"
RUNTIME_NOTICES = "AppImage-Runtime-Notices.txt"
VERSION = r"(?:0|[1-9][0-9]{0,8})\.(?:0|[1-9][0-9]{0,8})\.(?:0|[1-9][0-9]{0,8})"
SHA = r"[a-f0-9]{64}"
APPIMAGE_GUESTS = {
    "debian-13": ("57c43b80ddfa1d097bbc97d4cade1b13e6804bbd292e529354a5abe492e43a4f9b215f38ec6229cd517621caa2970fba7905a3df5b7869de26faa42e5ad77795", None, None),
    "ubuntu-24.04": (None, "04e8f2461a16a44e78a370284471f29616cdd9baf1893df25807b71f985b6c94", "D2EB44626FDDC30B513D5BB71A5D6C4C7DB87C81"),
    "ubuntu-26.04": (None, "28e6cfe70a195c262710462f8047639f7948b48adcb4a3f1417fe1a53850ab6d", "D2EB44626FDDC30B513D5BB71A5D6C4C7DB87C81"),
}
LIFECYCLE = (
    "unpacked_cohort_root_only", "live_removal_refused_same_browser_responsive",
    "same_boot_policy_retained", "same_boot_reinstall_refused",
    "reboot_managed_policy_absent_stock_policy_preserved",
)


def require(ok, why):
    if not ok:
        raise ValueError(why)


def digest(path):
    require(path.is_file() and not path.is_symlink(), f"Not a regular asset: {path.name}")
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "Duplicate JSON key")
        result[key] = value
    return result


def read_json(path):
    require(path.is_file() and not path.is_symlink()
            and 0 < path.stat().st_size <= 128 * 1024, "Missing or oversized evidence")
    result = json.loads(path.read_bytes(), object_pairs_hook=unique)
    require(isinstance(result, dict), "Expected a JSON evidence object")
    return result


def unpack(blob, expected_digest, output, caps):
    require(re.fullmatch(SHA, expected_digest) and digest(blob) == expected_digest,
            "Wrong Actions ZIP digest")
    output.mkdir(mode=0o700)
    with zipfile.ZipFile(blob) as archive:
        members = archive.infolist()
        require(len(members) == len(caps) and {e.filename for e in members} == set(caps),
                "Wrong or duplicate Actions ZIP members")
        for entry in members:
            typ = stat.S_IFMT(entry.external_attr >> 16)
            require(typ in (0, stat.S_IFREG) and not entry.is_dir()
                    and 0 < entry.file_size <= caps[entry.filename],
                    "Disallowed archive member type or size")
            with archive.open(entry) as source, (output / entry.filename).open("xb") as target:
                shutil.copyfileobj(source, target)


def package_name(version, distro):
    return f"symul-{version}-ubuntu-{distro}-amd64.deb"


def ubuntu_evidence(folder, version, distro, commit, mode):
    package = folder / package_name(version, distro)
    producer_path = folder / f"ubuntu-{distro}-producer.json"
    producer = read_json(producer_path)
    native = read_json(folder / f"ubuntu-{distro}-acceptance.json")
    preview = "" if mode == "release" else "~test"
    label = f"symul-managed-{commit}"
    expected_size, expected_hash = package.stat().st_size, digest(package)
    with package.open("rb") as stream:
        require(stream.read(8) == b"!<arch>\n", "Invalid Debian archive")
    require(producer.get("schema") == 1 and producer.get("status") == "candidate-unverified-install"
            and producer.get("package") == "symul-ubuntu-managed"
            and producer.get("ubuntu") == distro and producer.get("architecture") == "amd64"
            and producer.get("dpkg_version") == f"{version}{preview}-1~ubuntu{distro}"
            and producer.get("source_commit") == commit and producer.get("package_sha256") == expected_hash
            and producer.get("package_size") == expected_size and producer.get("apparmor_label") == label
            and producer.get("desktop_id") == "org.symul.ManagedBrowser.desktop",
            "Ubuntu producer does not match the exact package and version")
    require(native.get("schema") == "symul-ubuntu-managed/1" and native.get("commit") == commit
            and native.get("candidate_sha256") == expected_hash
            and native.get("candidate_receipt_sha256") == digest(producer_path)
            and native.get("clean_ubuntu_server_vm", {}).get("distro") == distro
            and native.get("shared_ordinary_profile") is True and native.get("cookie_reopen") is True
            and native.get("package_removed_profile_preserved") is True
            and all(native.get("package_lifecycle", {}).get(k) is True for k in LIFECYCLE),
            "Ubuntu install, reopen or removal evidence was not bound to this package")
    # The current Server fixture is sufficient for a preview, not for publishing as stable.
    if mode == "release":
        require(native.get("graphical_install_authentication_tested") is True
                and native.get("installed_reboot_verified") is True,
                f"Stable Ubuntu {distro} requires graphical install and installed reboot qualification; choose test or prerelease")
    launches = native.get("launches", [])
    require(isinstance(launches, list) and len(launches) == 2, "Expected both ordinary-user launches")
    for phase, launch in zip(("first", "reopen"), launches):
        witness = launch.get("witness", {})
        renderer = witness.get("renderer", {})
        browser = witness.get("browser", {})
        require(launch.get("launch") == phase and launch.get("real_js") is True
                and launch.get("shutdown") is True
                and launch.get("actual_desktop_entry") == producer["desktop_id"]
                and launch.get("live_removal_refused_same_browser_responsive") is (phase == "reopen")
                and witness.get("profile") == label
                and witness.get("kernel_policy") == {
                    "apparmor_enabled": "Y", "restricted_userns": "1", "kernel_userns": "1"}
                and witness.get("renderer_role_proof") == {
                    "scope": "owned-loopback-dedicated-worker", "stages": [0, 1, 3, 0]}
                and type(renderer.get("uid")) is int and renderer["uid"] > 0
                and renderer.get("label") == label + " (enforce)"
                and renderer.get("seccomp") == 2 and renderer.get("no_new_privs") == 1
                and type(renderer.get("filters")) is int and type(browser.get("filters")) is int
                and renderer["filters"] > browser["filters"]
                and all(isinstance(renderer.get(k), str) and isinstance(browser.get(k), str)
                        and renderer[k] != browser[k] for k in ("user_ns", "pid_ns")),
                f"Incomplete Ubuntu sandbox evidence for {phase}")


def launcher_evidence(folder, version, commit):
    app, meta = folder / APPIMAGE, read_json(folder / APP_PROOF)
    with app.open("rb") as f:
        prefix = f.read(20)
    require(prefix[:6] == b"\x7fELF\x02\x01" and prefix[8:11] == b"AI\x02"
            and prefix[18:20] == b"\x3e\x00", "Not a type 2 x86-64 AppImage")
    require(meta.get("schema") == 1 and meta.get("commit") == commit
            and meta.get("version") == version and meta.get("architecture") == "x86_64"
            and meta.get("filename") == APPIMAGE and meta.get("sha256") == digest(app)
            and meta.get("size") == app.stat().st_size and meta.get("launcher_only") is True
            and meta.get("native_fuse_launch") is True,
            "AppImage launcher-only and ordinary native FUSE proof is missing")
    require(meta.get("runtime_source_sha256") == digest(folder / RUNTIME_SOURCE)
            and meta.get("runtime_notices_sha256") == digest(folder / RUNTIME_NOTICES),
            "AppImage runtime source/relink kit or notices are not bound to this release")
    witnesses = meta.get("target_witnesses")
    require(isinstance(witnesses, dict) and set(witnesses) == set(APPIMAGE_GUESTS),
            "AppImage does not have all three exact native launcher receipts")
    for target, image in APPIMAGE_GUESTS.items():
        row = witnesses[target]
        fuse3 = row.get("fuse3")
        namespace = row.get("namespace_sysctls", {})
        require(type(row.get("schema")) is int and row["schema"] == 1
                and (row.get("target"), row.get("filename"), row.get("architecture"))
                    == (target, APPIMAGE, "x86_64")
                and (row.get("guest_image_sha512"), row.get("guest_image_sha256"),
                     row.get("guest_image_signer")) == image
                and row.get("sha256") == meta["sha256"] and row.get("size") == meta["size"]
                and type(row.get("ordinary_uid")) is int and row["ordinary_uid"] > 0
                and all(row.get(k) is True for k in
                        ("apparmor", "fuse_device_unchanged", "native_fuse_launch", "pty_cancel"))
                and row.get("prerequisites") in ("stock", "apt-fuse3")
                and (row["prerequisites"] == "stock"
                     or (isinstance(fuse3, dict) and fuse3.get("name") == "fuse3"
                         and fuse3.get("architecture") == "amd64"
                         and isinstance(fuse3.get("version"), str) and fuse3["version"]))
                and (target == "debian-13" or
                     namespace == {"apparmor_restrict_unprivileged_userns": "1",
                                   "unprivileged_userns_clone": "1"}),
                f"AppImage launch evidence does not match {target}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--debian-assets", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--mode", choices=("test", "prerelease", "release"), required=True)
    parser.add_argument("--ubuntu24-digest", required=True)
    parser.add_argument("--ubuntu26-digest", required=True)
    parser.add_argument("--launcher-digest", required=True)
    args = parser.parse_args()
    require(re.fullmatch(VERSION, args.version) and re.fullmatch("[a-f0-9]{40}", args.commit),
            "Invalid release version or commit")
    sources = []
    for distro, pin in zip(DISTROS, (args.ubuntu24_digest, args.ubuntu26_digest)):
        directory = args.work / f"checked-ubuntu-{distro}"
        unpack(args.work / f"ubuntu-{distro}.zip", pin, directory, {
            package_name(args.version, distro): 1024**3,
            f"ubuntu-{distro}-producer.json": 128 * 1024,
            f"ubuntu-{distro}-acceptance.json": 128 * 1024,
        })
        ubuntu_evidence(directory, args.version, distro, args.commit, args.mode)
        sources.extend(directory.iterdir())
    launcher = args.work / "checked-launcher"
    unpack(args.work / "launcher.zip", args.launcher_digest, launcher, {
        APPIMAGE: 256 * 1024**2, APP_PROOF: 128 * 1024,
        RUNTIME_SOURCE: 256 * 1024**2, RUNTIME_NOTICES: 512 * 1024,
    })
    launcher_evidence(launcher, args.version, args.commit)
    sources.extend(launcher.iterdir())
    selected = args.debian_assets
    require(selected.is_dir() and not selected.is_symlink(), "Missing verified Debian assets")
    destinations = {p.name for p in selected.rglob("*") if p.is_file()}
    require("install.sh" in destinations and "linux-universal.json" not in destinations
            and len({p.name for p in sources}) == len(sources)
            and not destinations.intersection(p.name for p in sources),
            "Colliding Linux release asset names")
    for source in sources:
        with source.open("rb") as src, (selected / source.name).open("xb") as dst:
            shutil.copyfileobj(src, dst)
    assets = {}
    for p in selected.rglob("*"):
        if p.is_dir() and not p.is_symlink():
            continue
        require(p.name not in assets and re.fullmatch("[A-Za-z0-9._-]+", p.name)
                and len(PurePosixPath(p.name).parts) == 1, "Unsafe or duplicate name")
        assets[p.name] = {"sha256": digest(p), "size": p.stat().st_size}
    manifest = {
        "schema": 1, "tag": f"v{args.version}-linux-universal", "version": args.version,
        "commit": args.commit, "architecture": "x86_64", "prerelease": args.mode != "release",
        "assets": assets, "platforms": {
            "debian-13": {"kind": "debian-per-user", "package": "install.sh"},
            **{f"ubuntu-{d}": {"kind": "ubuntu-managed-deb", "package": package_name(args.version, d)}
               for d in DISTROS},
        },
    }
    with (selected / "linux-universal.json").open("x", encoding="ascii") as out:
        json.dump(manifest, out, indent=2, sort_keys=True)
        out.write("\n")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, KeyError, TypeError, AttributeError, zipfile.BadZipFile) as error:
        raise SystemExit(f"Linux release evidence rejected: {error}") from None
