#!/usr/bin/env python3
"""Prepare and inspect an inert, private Windows delay-link diagnostic overlay."""

import argparse
import hashlib
from pathlib import Path
import sys

CLIENT_BLOBS = {
    "Cargo.toml": "7bb5a87b2cbe89241f620aa11abe6ff26c141aff",
    "Cargo.lock": "3f52e7b8ad76b6f0ef94df7336e552fc7bd24857",
    "src/lib.rs": "e1479e1e569dc22a6a11f2f981a484b611f40d9e",
}
AUDIT_BLOB = "6f14d1d6014c39c7a8be0acb4cae829b17c2ef12"
SOURCE_LIMIT = 1024 * 1024
DLL_LIMIT = 64 * 1024 * 1024

ORIGINAL = """    #[unsafe(export_name = "RunWinMain")]
    pub unsafe extern "C" fn run_win_main("""
DIAGNOSTIC = """    // This disposable linker witness is not a Windows launch candidate.
    // The ONLY published entry point returns before calling CEF or a loader.
    #[unsafe(export_name = "RunWinMain")]
    pub extern "C" fn blocked_delay_link_probe(
        _instance: sys::HINSTANCE,
        _command_line: *mut u16,
        _command_show: i32,
        _sandbox_info: *mut c_void,
        _version_info: *mut CefVersionInfo,
    ) -> i32 {
        // Keep the original call graph reachable to the linker as data, not
        // executable from this entry point. Do not call this address.
        let _ = std::hint::black_box(delay_link_fixture_body as *const ());
        74
    }

    // Intentionally private: the original implementation serves only as the
    // source of CEF import references. Nothing calls it.
    unsafe extern "C" fn delay_link_fixture_body("""


def read_bounded(path, limit):
    with path.open("rb") as file:
        data = file.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"input exceeds its inspection size limit: {path.name}")
    return data


def read_source(path, expected):
    # Git's checked-in objects use LF even when a Windows checkout uses CRLF.
    data = read_bounded(path, SOURCE_LIMIT).replace(b"\r\n", b"\n")
    blob = b"blob %d\0" % len(data) + data
    if hashlib.sha1(blob).hexdigest() != expected:
        raise ValueError(f"reviewed source blob mismatch: {path.name}")
    return data


def inert_client(source):
    text = source.decode("utf-8")
    if text.count(ORIGINAL) != 1 or "delay_link_fixture_body" in text:
        raise ValueError("exact #19 RunWinMain entry point not found exactly once")
    return text.replace(ORIGINAL, DIAGNOSTIC, 1).encode("utf-8")


def stage(source, output):
    # The caller passes an ordinary isolated runner-temp output parent.
    # Validate all inputs before creating the leaf, and never overwrite.
    files = {name: read_source(source / name, pin) for name, pin in CLIENT_BLOBS.items()}
    files["src/lib.rs"] = inert_client(files["src/lib.rs"])
    try:
        output.mkdir()
    except FileExistsError as exc:
        raise ValueError("diagnostic output already exists") from exc
    for name, data in files.items():
        path = output / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as file:
            file.write(data)
    print("Prepared inert diagnostic sources. The exported RunWinMain refuses launch.")


def check(audit_script, dll):
    audit_source = read_source(audit_script, AUDIT_BLOB)
    scope = {"__name__": "_reviewed_symul_pe_audit", "__file__": str(audit_script)}
    # Execute only the digest-pinned Python parser, never its DLL data input.
    exec(compile(audit_source, str(audit_script), "exec"), scope)
    data = read_bounded(dll, DLL_LIMIT)
    state, ordinary, delay = scope["audit"](data)
    image = scope["PE"](data)
    if state != "delay-imported" or b"libcef.dll" not in image.imports(delay=True):
        raise ValueError("no demonstrated delayed libcef.dll descriptor")
    _, _, exports = image.directory(scope["EXPORTS"])
    if image.unpack("<II", exports + 20) != (1, 1):
        raise ValueError("diagnostic DLL must expose only the inert RunWinMain export")
    print(f"Required delayed libcef.dll and no eager direct import ({ordinary} ordinary, "
          f"{delay} delay modules); DLL SHA-256 {hashlib.sha256(data).hexdigest()}.")
    print("Inert compile/link diagnostic only. No loader, signer, launch, or sandbox proof.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="mode", required=True)
    prepare = commands.add_parser("stage")
    prepare.add_argument("client_crate", type=Path)
    prepare.add_argument("new_runner_temp_directory", type=Path)
    inspect = commands.add_parser("check")
    inspect.add_argument("reviewed_auditor", type=Path)
    inspect.add_argument("release_dll", type=Path)
    args = parser.parse_args()
    try:
        if args.mode == "stage":
            stage(args.client_crate, args.new_runner_temp_directory)
        else:
            check(args.reviewed_auditor, args.release_dll)
    except (OSError, ValueError) as exc:
        print(f"Windows delay-link diagnostic rejected: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
