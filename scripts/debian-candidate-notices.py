#!/usr/bin/python3 -I
"""Emit the reviewed Debian x64 browser and launcher notices from locked source."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-unknown-linux-gnu"
MANIFESTS = [ROOT / "Cargo.toml", ROOT / "crates/symul-launcher/Cargo.toml"]
REVIEWED = {
    "Apache-2.0 OR MIT", "MIT OR Apache-2.0", "MIT", "Unicode-3.0",
    "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT",
    "Unlicense OR MIT", "(MIT OR Apache-2.0) AND Unicode-3.0",
}
LOCAL = {
    "symul", "symul-bookmark-store", "symul-chrome", "symul-launcher",
    "symul-library-model", "symul-portable",
}
LICENSE = re.compile(r"^(COPYRIGHT|LICENSE|LICENCE|COPYING|NOTICE|UNLICENSE)(?:$|[-._])", re.I)
CEF_RS = {
    "LICENSE-APACHE": "a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2",
    "LICENSE-MIT": "968a067d2458015543add393bbde51ef3f330ea122cf7b3380ea62e5a8945aee",
}


def capture(cargo, manifest, command, *args):
    return subprocess.check_output(
        [cargo, command, "--manifest-path", str(manifest), "--locked", *args],
        cwd=ROOT, text=True,
    )


def packages(cargo):
    result = {}
    for manifest in MANIFESTS:
        graph = capture(cargo, manifest, "tree", "--no-dedupe", "--edges", "normal",
                        "--prefix", "none", "--format", "{p}", "--target", TARGET)
        selected = {(fields[0], fields[1].removeprefix("v"))
                    for line in graph.splitlines() if (fields := line.split())}
        metadata = capture(cargo, manifest, "metadata", "--format-version", "1",
                           "--filter-platform", TARGET)
        for package in json.loads(metadata)["packages"]:
            item = (package["name"], package["version"])
            if item in selected:
                existing = result.setdefault(item, package)
                if existing["id"] != package["id"]:
                    raise ValueError(f"Conflicting package source for {item}")
        if selected - result.keys():
            raise ValueError(f"Missing normal-graph packages: {selected - result.keys()}")
    return result


def write(cargo, rustc, output):
    print("Symul Debian 13 x86-64 dependency notices", file=output)
    print("Scope: normal locked Cargo graphs of the browser and launcher, including macros. "
          "CEF and Chromium notices are in CEF-LICENSE.txt and cef/CREDITS.html. "
          "Debian supplies the separately installed system libraries.", file=output)
    for (name, version), package in sorted(packages(cargo).items()):
        parent = Path(package["manifest_path"]).parent
        license = package["license"]
        if package["source"] is None:
            if name not in LOCAL or not parent.is_relative_to(ROOT):
                raise ValueError(f"Unreviewed local package {name}")
            print(f"\n{name} {version} | Symul repository LICENSE (Apache-2.0)", file=output)
            continue
        if package["source"] != "registry+https://github.com/rust-lang/crates.io-index" or license not in REVIEWED:
            raise ValueError(f"Unreviewed source or license for {name} {version}: {license}")
        print(f"\n{name} {version} | {license}", file=output)
        paths = {path for path in parent.iterdir() if path.is_file() and LICENSE.match(path.name)}
        if package["license_file"]:
            paths.add(parent / package["license_file"])
        if name in {"cef", "cef-dll-sys"} and version == "158.0.0+158.0.6":
            source = json.loads((parent / ".cargo_vcs_info.json").read_text())
            if source["git"]["sha1"] != "32107920c9e9a4ffcd30a8a9bd7243f40d875122":
                raise ValueError("The CEF Rust source differs from the license pin")
            for leaf, digest in CEF_RS.items():
                path = ROOT / "packaging/debian/cef-rs" / leaf
                if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
                    raise ValueError(f"CEF Rust license pin changed: {leaf}")
                print(f"\n--- pinned cef-rs {leaf} ---\n{path.read_text(encoding='utf-8')}", file=output)
        else:
            if not paths:
                raise ValueError(f"Missing published license text for {name} {version}")
            for path in sorted(paths):
                print(f"\n--- {path.relative_to(parent)} ---\n{path.read_text(encoding='utf-8')}", file=output)

    sysroot = Path(subprocess.check_output([rustc, "--print", "sysroot"], text=True).strip())
    rust = sysroot / "share/doc/rust"
    print("\nRust standard library distribution", file=output)
    for path in [rust / "COPYRIGHT-library.html", *sorted((rust / "licenses").glob("*.txt"))]:
        print(f"\n--- {path.relative_to(rust)} ---\n{path.read_text(encoding='utf-8')}", file=output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cargo", default="cargo")
    parser.add_argument("--rustc", default="rustc")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with args.output.open("x", encoding="utf-8") as output:
        write(args.cargo, args.rustc, output)
