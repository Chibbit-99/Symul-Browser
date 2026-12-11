#!/usr/bin/python3 -I
"""Assemble an Ubuntu managed candidate from independently pinned inputs; never install it."""

import argparse
import hashlib
import json
from pathlib import Path
import os
import re
import runpy
import shutil
import stat
import subprocess
import sys
import tempfile

PACKAGE = "symul-ubuntu-managed"
ENTRY = "symul-managed"
DESKTOP_ID = "org.symul.ManagedBrowser"
PROFILE = "symul-ubuntu-managed"
SOURCE = Path(__file__).resolve().parent
SMALL = 128 * 1024
HASH = re.compile(r"[a-f0-9]{64}")
COMMIT = re.compile(r"[a-f0-9]{40}")
DEPEND = re.compile(r"[a-z0-9][a-z0-9+.-]+(?: \(>= [0-9][a-zA-Z0-9.+:~\-]*\))?")
DEDICATED = "usr/share/" + PACKAGE
CEF_EXECUTABLES = {"cef/chrome-sandbox"}
DESKTOP = f"""[Desktop Entry]
Type=Application
Name=Symul Browser (Ubuntu managed)
Exec=/usr/bin/{ENTRY}
TryExec=/usr/bin/{ENTRY}
Icon=web-browser
Terminal=false
Categories=Network;WebBrowser;
"""


def need(value, message):
    if not value:
        raise ValueError(message)


def read_pinned(path, digest, limit):
    need(HASH.fullmatch(digest), "Expected independently approved lowercase SHA-256.")
    fd = os.open(path, os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        need(stat.S_ISREG(info.st_mode) and 0 < info.st_size <= limit, "Invalid size or input type.")
        result = stream.read(limit + 1)
    need(len(result) <= limit and hashlib.sha256(result).hexdigest() == digest,
         f"Pinned input does not match: {Path(path).name}")
    return result


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def unique(pairs):
    result = {}
    for key, value in pairs:
        need(key not in result, "Duplicate input metadata key.")
        result[key] = value
    return result


def decode(data):
    return json.loads(data, object_pairs_hook=unique)


def dependency_fields(data, ubuntu, archive_digest):
    review = decode(data)
    need(isinstance(review, dict) and set(review) == {"schema", "ubuntu", "archive_sha256", "depends"}
         and type(review["schema"]) is int and review["schema"] == 1
         and review["ubuntu"] == ubuntu and review["archive_sha256"] == archive_digest,
         "Dependency audit does not bind this target and source archive.")
    depends = review["depends"]
    need(isinstance(depends, list) and 1 <= len(depends) <= 128
         and all(isinstance(item, str) and len(item) <= 120 and DEPEND.fullmatch(item)
                 for item in depends), "Invalid audited Debian dependency fields.")
    names = [item.partition(" ")[0] for item in depends]
    need(len(names) == len(set(names)) and "libc6" in names and PACKAGE not in names,
         "Dependency audit must include the actual C library and no duplicates or self-dependency.")
    return ", ".join(sorted(depends + ([] if "apparmor" in names else ["apparmor"])))


def elf(path, kinds):
    with Path(path).open("rb") as stream:
        header = stream.read(24)
    need(len(header) == 24 and header[:7] == b"\x7fELF\x02\x01\x01"
         and int.from_bytes(header[16:18], "little") in kinds
         and header[18:24] == b"\x3e\x00\x01\x00\x00\x00",
         f"Unexpected x86-64 ELF identity: {Path(path).name}")


def checked_launcher(path, binary, cef):
    elf(path, (2, 3))
    with path.open("rb") as stream:
        data = stream.read()
    need(binary.encode() + b"\0" in data and (cef + "/libcef.so").encode() + b"\0" in data,
         "Static launcher does not contain both exact managed paths.")
    report = subprocess.run(
        ["/usr/bin/readelf", "-lWdW", str(path)], check=True,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env={"LC_ALL": "C"},
    ).stdout
    need(not re.search(r"\bINTERP\b|\(NEEDED\)|Requesting program interpreter", report),
         "The managed launcher must not contain an ELF interpreter or shared-library dependency.")


def policy_attachment(data, label, binary):
    content = data.decode("utf-8")
    headers = re.findall(r"^profile\b[^\n]*", content, flags=re.M)
    need(len(headers) == 1 and re.fullmatch(
        rf'profile\s+{re.escape(label)}\s+"?{re.escape(binary)}"?\s*'
        r'(?:flags=\([a-zA-Z0-9_, -]+\)\s*)?\{\s*', headers[0]
    ), "Expected one exact literal profile name and immutable browser attachment.")
    need(not re.search(r"\b(?:unconfined|complain)\b", headers[0]) and re.search(r"^\s*userns,\s*$", content, flags=re.M),
         "Expected enforced namespace support in the approved managed policy.")


def put(stage, relative, data, mode=0o644):
    dest = stage / relative
    dest.parent.mkdir(parents=True, exist_ok=True)
    with dest.open("xb") as handle:
        handle.write(data)
    dest.chmod(mode)
    return dest


def transfer(stage, relative, source, mode):
    dest = stage / relative
    dest.parent.mkdir(parents=True, exist_ok=True)
    need(source.is_file() and not source.is_symlink(), "Unexpected verified input member type.")
    with source.open("rb") as src, dest.open("xb") as dst:
        shutil.copyfileobj(src, dst, 1024 * 1024)
    dest.chmod(mode)


def final_copy(source, output, mode):
    output = Path(output).absolute()
    with tempfile.NamedTemporaryFile(dir=output.parent) as tmp, source.open("rb") as stream:
        shutil.copyfileobj(stream, tmp, 1024 * 1024)
        tmp.flush()
        os.fchmod(tmp.fileno(), mode)
        os.fsync(tmp.fileno())
        os.link(tmp.name, output, follow_symlinks=False)


def activation_hooks(label, digest, ubuntu):
    # Never unload or replace registered AppArmor policy: doing so can change
    # confinement of a still-running browser. Disk policy and in-kernel
    # attachment deliberately retire on different boundaries.
    commit = label.removeprefix("symul-managed-")
    need(COMMIT.fullmatch(commit) and label == f"symul-managed-{commit}",
         "Invalid managed AppArmor label.")
    browser = f"/usr/lib/symul/versions/{commit}/symul"
    preflight = f"""#!/bin/sh
set -eu
[ "$1" = install ] || exit 0
if ! grep -xq '^ID=ubuntu$' /etc/os-release ||
    ! grep -xq '^VERSION_ID="{ubuntu}"$' /etc/os-release ||
    [ "$(/usr/bin/dpkg --print-architecture)" != amd64 ]; then
    echo "{PACKAGE}: this candidate requires Ubuntu {ubuntu} x86-64." >&2
    exit 1
fi
cohort={browser.rsplit("/", 1)[0]}
if [ -e "$cohort" ] || [ -L "$cohort" ]; then
    echo "{PACKAGE}: refusing a pre-existing managed cohort directory." >&2
    exit 1
fi
profiles=/sys/kernel/security/apparmor/profiles
[ -r "$profiles" ] || {{
    echo "{PACKAGE}: AppArmor is not available; nothing was installed." >&2
    exit 1
}}
if grep -Eq '^{label} \\([a-z]+\\)$' "$profiles"; then
    echo "{PACKAGE}: a registered policy is still retained; reboot before reinstall." >&2
    exit 1
fi
"""
    fixed = f"""#!/bin/sh
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
conf=/etc/apparmor.d/{PROFILE}
state=/var/lib/{PACKAGE}
marker="$state/policy.sha256"
src=/{DEDICATED}/apparmor.policy
digest={digest}
label={label}
browser={browser}
cohort={browser.rsplit("/", 1)[0]}
entry=/usr/bin/{ENTRY}
profiles=/sys/kernel/security/apparmor/profiles
die() {{ echo "{PACKAGE}: $*" >&2; exit 1; }}
hash_ok() {{ [ -f "$1" ] && [ ! -L "$1" ] &&
    [ "$(stat -c '%u:%g:%a:%h' -- "$1")" = '0:0:644:1' ] &&
    printf '%s  %s\\n' "$digest" "$1" | sha256sum --strict --status --check; }}
marked() {{ [ -d "$state" ] && [ ! -L "$state" ] &&
    [ "$(stat -c '%u:%g:%a' -- "$state")" = '0:0:700' ] &&
    [ -f "$marker" ] && [ ! -L "$marker" ] &&
    [ "$(stat -c '%u:%g:%a:%h' -- "$marker")" = '0:0:600:1' ] &&
    [ "$(cat -- "$marker")" = "$digest" ]; }}
loaded() {{ grep -Fq -x -- "$label (enforce)" "$profiles"; }}
registered() {{ grep -Eq "^$label \\([a-z]+\\)$" "$profiles"; }}
cohort_mode() {{ [ -d "$cohort" ] && [ ! -L "$cohort" ] &&
    stat -c '%u:%g:%a' -- "$cohort"; }}
open_cohort() {{
    mode=$(cohort_mode) || die "managed cohort directory is unavailable"
    case "$mode" in
        0:0:700) chmod 0755 -- "$cohort";;
        0:0:755) ;;
        *) die "unexpected managed cohort ownership or mode";;
    esac
}}
"""
    post = fixed + r'''[ "$1" = configure ] || exit 0
hash_ok "$src" || die "packaged AppArmor policy digest changed"
[ -r "$profiles" ] || die "AppArmor is not available; policy was not changed"
if registered; then
    marked && hash_ok "$conf" && loaded ||
        die "a registered policy is still retained; reboot before reinstall"
    open_cohort
    exit 0
fi
[ "$(cohort_mode)" = '0:0:700' ] || die "unconfigured cohort is not sealed"
if [ ! -e "$state" ] && [ ! -L "$state" ]; then
    mkdir -m 0700 -- "$state"
fi
[ ! -L "$state" ] && [ "$(stat -c '%u:%g:%a' -- "$state")" = '0:0:700' ] ||
    die "unowned policy receipt directory"
if [ -e "$conf" ] || [ -L "$conf" ]; then
    marked && hash_ok "$conf" || die "refusing to replace a pre-existing or edited policy"
else
    if [ -e "$marker" ] || [ -L "$marker" ]; then
        marked || die "unexpected policy receipt"
    else
        marktmp=$(mktemp "$state/.receipt.XXXXXX")
        trap 'rm -f -- "$marktmp"' EXIT HUP INT TERM
        printf '%s\n' "$digest" > "$marktmp"
        ln -- "$marktmp" "$marker"
        rm -- "$marktmp"
        trap - EXIT HUP INT TERM
    fi
    tmp=$(mktemp /etc/apparmor.d/.symul-managed.XXXXXX)
    trap 'rm -f -- "$tmp"' EXIT HUP INT TERM
    /usr/bin/install -m 0644 -- "$src" "$tmp"
    ln -- "$tmp" "$conf"
    rm -- "$tmp"
    trap - EXIT HUP INT TERM
fi
# Add only: the kernel must refuse an unexpectedly concurrent same-label load.
hash_ok "$conf" || die "generated AppArmor policy digest changed"
if ! /usr/sbin/apparmor_parser --add --skip-cache "$conf" || ! loaded; then
    if marked && hash_ok "$conf"; then
        rm -- "$conf"
    fi
    die "the managed profile could not be loaded in enforce mode; reboot if still registered"
fi
open_cohort
'''
    pre = fixed + r'''case "$1" in
    upgrade|failed-upgrade|deconfigure)
        die "managed cohort upgrade is not qualified; remove this package first";;
    remove) ;;
    *) exit 0;;
esac
die_if_managed_active() {
    [ -r /proc/self/status ] || die "cannot inspect managed browser processes"
    for task in /proc/[0-9]*; do
        exe=$(readlink -- "$task/exe" 2>/dev/null) || exe=
        case "$exe" in
            "$browser"|"$browser (deleted)"|"$entry"|"$entry (deleted)")
                die "close all managed Symul Browser windows before removal";;
        esac
        mode=$(cat "$task/attr/apparmor/current" 2>/dev/null) ||
            mode=$(cat "$task/attr/current" 2>/dev/null) || mode=
        case "$mode" in
            "$label ("*|"$label//"*)
                die "close all managed Symul Browser windows before removal";;
        esac
    done
}
# Existing windows are normally refused before even sealing the cohort.
die_if_managed_active
restore=0
restore_on_failure() {
    if [ "$restore" -eq 1 ] && [ -r "$profiles" ] && loaded; then
        open_cohort
    fi
}
trap restore_on_failure EXIT
trap 'exit 1' HUP INT TERM
if [ -e "$cohort" ] || [ -L "$cohort" ]; then
    mode=$(cohort_mode) || die "managed cohort directory is not trusted"
    case "$mode" in
        0:0:755) restore=1; chmod 0700 -- "$cohort";;
        0:0:700) ;;
        *) die "unexpected managed cohort ownership or mode";;
    esac
fi
# Catch an already observed instance from the first scan/permission window.
# This is not a proof against an independently held executable file descriptor.
die_if_managed_active
if marked && { [ -e "$conf" ] || [ -L "$conf" ]; }; then
    hash_ok "$conf" || die "not removing an edited managed policy"
fi
restore=0
'''
    after = fixed + r'''case "$1" in
    remove|purge) ;;
    *) exit 0;;
esac
[ ! -e "$browser" ] && [ ! -L "$browser" ] &&
    [ ! -e "$entry" ] && [ ! -L "$entry" ] || die "managed executable remains on disk"
if marked; then
    if [ -e "$conf" ] || [ -L "$conf" ]; then
        hash_ok "$conf" || die "not removing an edited managed policy"
        rm -- "$conf"
    fi
    rm -- "$marker"
    rmdir -- "$state" 2>/dev/null || :
fi
if [ -r "$profiles" ] && registered; then
    echo "symul-ubuntu-managed: the in-kernel policy is retained for safety until reboot; reboot before reinstall."
fi
'''
    return preflight.encode(), post.encode(), pre.encode(), after.encode()


def managed_version(version, ubuntu):
    match = re.fullmatch(
        r"((?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*))(-test)?", version)
    need(match, "Expected X.Y.Z or the shared archive's exact X.Y.Z-test candidate version.")
    test = "~test" if match[2] else ""
    return f"{match[1]}{test}-1~ubuntu{ubuntu}"


def assemble(args, bundle, work):
    stage = work / "deb-root"
    stage.mkdir()
    manifest = decode((bundle / "MANIFEST.json").read_bytes())
    base = f"usr/lib/symul/versions/{args.source_commit}"
    binary, cef = f"/{base}/symul", f"/{base}/cef"
    label = f"symul-managed-{args.source_commit}"
    version = manifest["version"]
    dpkg_version = managed_version(version, args.ubuntu)
    depends = dependency_fields(read_pinned(
        args.depends_audited, args.depends_sha256, SMALL), args.ubuntu, args.sha256)
    policy = read_pinned(args.apparmor_profile, args.apparmor_sha256, SMALL)
    policy_attachment(policy, label, binary)
    launcher = put(stage, "usr/bin/" + ENTRY,
                   read_pinned(args.launcher, args.launcher_sha256, 32 * 1024**2), 0o755)
    checked_launcher(launcher, binary, cef)
    elf(bundle / "symul", (2, 3))
    elf(bundle / "cef/libcef.so", (3,))
    for path in sorted(bundle.rglob("*")):
        relative = path.relative_to(bundle).as_posix()
        if relative.startswith("cef/") and path.is_file():
            if relative in CEF_EXECUTABLES:
                elf(path, (2, 3))
            elif re.search(r"\.so(?:\.\d+)*$", path.name):
                elf(path, (3,))
        if relative == "symul" or relative.startswith("cef/") and path.is_file():
            transfer(stage, f"{base}/{relative}", path,
                     0o755 if relative == "symul" or relative in CEF_EXECUTABLES else 0o644)
    doc = f"usr/share/doc/{PACKAGE}"
    for note in ("Symul-LICENSE.txt", "CEF-LICENSE.txt", "RUST-DEPENDENCIES.txt"):
        transfer(stage, f"{doc}/{'copyright' if note == 'Symul-LICENSE.txt' else note}",
                 bundle / "notices" / note, 0o644)
    transfer(stage, f"{doc}/source-manifest.json", bundle / "MANIFEST.json", 0o644)
    put(stage, f"{DEDICATED}/apparmor.policy", policy)
    put(stage, f"usr/share/applications/{DESKTOP_ID}.desktop", DESKTOP.encode())
    put(stage, "DEBIAN/control", f"""Package: {PACKAGE}
Version: {dpkg_version}
Architecture: amd64
Maintainer: Symul Browser maintainers <symul-maintainers@users.noreply.github.com>
Section: web
Priority: optional
Depends: {depends}
Description: Symul Browser (Ubuntu managed candidate)
 Ubuntu x86-64 browser with a package-owned CEF cohort and exact AppArmor attachment.
""".encode())
    preinst, postinst, prerm, postrm = activation_hooks(label, args.apparmor_sha256, args.ubuntu)
    put(stage, "DEBIAN/preinst", preinst, 0o755)
    put(stage, "DEBIAN/postinst", postinst, 0o755)
    put(stage, "DEBIAN/prerm", prerm, 0o755)
    put(stage, "DEBIAN/postrm", postrm, 0o755)
    for path in [stage, *stage.rglob("*")]:
        if path.is_dir():
            path.chmod(0o755)
    # dpkg leaves this package-owned ancestor sealed until postinst observes
    # the exact enforcing policy. No ordinary direct exec by staged pathname.
    (stage / base).chmod(0o700)
    out = work / "package.deb"
    subprocess.run(
        ["/usr/bin/dpkg-deb", "--root-owner-group", "-Zgzip", "-z6", "--uniform-compression",
         "--build", str(stage), str(out)],
        check=True, env={"PATH": "/usr/bin:/bin", "LC_ALL": "C",
                         "SOURCE_DATE_EPOCH": str(manifest["source_date_epoch"])},
    )
    receipt = {
        "schema": 1, "status": "candidate-unverified-install", "package": PACKAGE,
        "ubuntu": args.ubuntu, "architecture": "amd64", "dpkg_version": dpkg_version,
        "source_commit": args.source_commit, "source_archive_sha256": args.sha256,
        "depends_audit_sha256": args.depends_sha256, "package_sha256": sha(out),
        "package_size": out.stat().st_size, "managed_launcher": f"/usr/bin/{ENTRY}",
        "managed_launcher_sha256": args.launcher_sha256, "browser": binary,
        "browser_sha256": sha(bundle / "symul"), "cef_library": f"{cef}/libcef.so",
        "cef_library_sha256": sha(bundle / "cef/libcef.so"),
        "deb_policy": f"/{DEDICATED}/apparmor.policy", "active_policy": f"/etc/apparmor.d/{PROFILE}",
        "apparmor_label": label, "apparmor_sha256": args.apparmor_sha256,
        "desktop_id": f"{DESKTOP_ID}.desktop",
    }
    receipt_path = work / "receipt.json"
    receipt_path.write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return out, receipt_path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("archive", "sha256", "source-commit", "scratch-parent", "launcher",
                 "launcher-sha256", "apparmor-profile", "apparmor-sha256",
                 "depends-audited", "depends-sha256", "output"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--ubuntu", choices=("24.04", "26.04"), required=True)
    args = parser.parse_args()
    os.umask(0o077)
    need(os.getuid() != 0 and os.getuid() == os.geteuid() and os.getgid() == os.getegid(),
         "Build the package as an ordinary user, never sudo.")
    need(COMMIT.fullmatch(args.source_commit) and HASH.fullmatch(args.sha256),
         "Supply the exact independently trusted commit and archive SHA-256.")
    output = Path(args.output).absolute()
    report = output.with_suffix(".receipt.json")
    need(output.suffix == ".deb" and not any(os.path.lexists(p) for p in (output, report)),
         "Choose a new .deb path and matching new .receipt.json path.")
    verifier = runpy.run_path(str(SOURCE / "verify-linux-preview.py"))
    with verifier["verified_archive"](args) as (bundle, work):
        package, metadata = assemble(args, bundle, work)
        final_copy(package, output, 0o644)
        final_copy(metadata, report, 0o644)
    print(f"Built {output} and {report}; no package was installed or policy loaded.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, KeyError, TypeError, ValueError, subprocess.SubprocessError) as error:
        sys.exit(f"Ubuntu managed candidate: {error}")
