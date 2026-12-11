#!/usr/bin/python3 -I
"""Derive Ubuntu package runtime dependencies from verified Symul/CEF ELFs."""
import argparse
import json
from pathlib import Path
import re
import runpy
import shlex
import subprocess

HERE = Path(__file__).resolve().parent
PACKAGE = "symul-ubuntu-managed"
BASE_ENV = {"PATH": "/usr/bin:/bin", "LC_ALL": "C"}
DEPENDENCY = re.compile(r"[a-z0-9][a-z0-9+.-]+(?: \(>= [0-9][A-Za-z0-9+.~:-]*\))?", re.ASCII)


def target_release(path=Path("/etc/os-release")):
    fields = {}
    for line in path.read_text().splitlines():
        match = re.fullmatch(r"(ID|VERSION_ID)=(.+)", line)
        if match:
            parts = shlex.split(match[2])
            if match[1] in fields or len(parts) != 1:
                raise ValueError("Ambiguous operating system release")
            fields[match[1]] = parts[0]
    if fields.get("ID") != "ubuntu" or fields.get("VERSION_ID") not in ("24.04", "26.04"):
        raise ValueError("Dependency audit must run inside its supported Ubuntu target")
    return fields["VERSION_ID"]


def elf_inputs(bundle):
    libs = []
    for path in sorted((bundle / "cef").iterdir()):
        if path.is_file() and re.fullmatch(r"lib[A-Za-z0-9_.+-]+\.so(?:\.[0-9.]+)?", path.name):
            libs.append(path)
    if not {x.name for x in libs}.issuperset({"libcef.so", "libvulkan.so.1"}):
        raise ValueError("Missing fixed CEF library inputs")
    return [bundle / "symul", *libs], libs


def private_shlibs(libs):
    records = {}
    for path in libs:
        dynamic = subprocess.run(["/usr/bin/readelf", "-dW", str(path)], check=True,
                                 capture_output=True, text=True, env=BASE_ENV, timeout=15).stdout
        sonames = re.findall(r"\(SONAME\)[^\n]+\[([^\]]+)\]", dynamic)
        if len(sonames) > 1 or (sonames and sonames[0] != path.name):
            raise ValueError(f"CEF private SONAME does not match its verified file: {path.name}")
        if not sonames:
            continue
        # Unversioned CEF libraries have no public package version to declare.
        match = re.fullmatch(r"(lib[A-Za-z0-9_.+-]+)\.so\.([0-9]+(?:\.[0-9]+)*)", sonames[0])
        if match:
            records[match[0]] = f"{match[1]} {match[2]} {PACKAGE}\n"
    return "".join(records[key] for key in sorted(records))


def parse_deps(stdout):
    assignments = stdout.strip().splitlines()
    if len(assignments) != 1 or not assignments[0].startswith("shlibs:Depends="):
        raise ValueError("Missing or unexpected dpkg dependency audit output")
    depends = sorted(set(assignments[0].split("=", 1)[1].split(", ")))
    if (not depends or any(not DEPENDENCY.fullmatch(value) for value in depends)
            or not any(value.split()[0] == "libc6" for value in depends)
            or any(value.split()[0] == PACKAGE for value in depends)):
        raise ValueError("Unsupported or incomplete Ubuntu runtime dependency set")
    return depends


def audit(args):
    if target_release() != args.ubuntu:
        raise ValueError("Dependency audit runner and requested Ubuntu release differ")
    verify = runpy.run_path(str(HERE / "verify-linux-preview.py"))["verified_archive"]
    with verify(args) as (bundle, work):
        inputs, libs = elf_inputs(bundle)
        directory = work / "dependency-audit"
        debian = directory / "debian"
        debian.mkdir(parents=True)
        (debian / "control").write_text(
            "Source: symul-ubuntu-managed\nSection: web\nPriority: optional\n"
            "Maintainer: Symul contributors <noreply@example.invalid>\n\n"
            "Package: symul-ubuntu-managed\nArchitecture: amd64\n"
            "Description: Local dependency audit input only\n", encoding="ascii")
        (debian / "shlibs.local").write_text(private_shlibs(libs), encoding="ascii")
        command = ["/usr/bin/dpkg-shlibdeps", "-O", "-x" + PACKAGE, "-l" + str(bundle / "cef")]
        # No --ignore-missing-info: missing distro libraries must fail the audit.
        stdout = subprocess.run(command + ["-e" + str(p) for p in inputs], cwd=directory,
                                check=True, env=BASE_ENV, text=True, stdout=subprocess.PIPE,
                                timeout=90).stdout
        depends = parse_deps(stdout)
    receipt = {"schema": 1, "ubuntu": args.ubuntu, "archive_sha256": args.sha256, "depends": depends}
    with Path(args.output).open("x", encoding="ascii") as f:
        json.dump(receipt, f, sort_keys=True)
        f.write("\n")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("archive", "sha256", "source-commit", "scratch-parent", "output"):
        p.add_argument("--" + name, required=True)
    p.add_argument("--ubuntu", required=True, choices=("24.04", "26.04"))
    try:
        audit(p.parse_args())
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        p.exit(1, f"Symul Ubuntu dependency audit: {error}\n")


if __name__ == "__main__":
    main()
