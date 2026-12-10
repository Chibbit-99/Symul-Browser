#!/usr/bin/env python3
"""Private Windows first-boot fixture. Use only on the approved offline test VM."""

import argparse
import base64
from contextlib import ExitStack
import ctypes as c
from ctypes import wintypes as w
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
from queue import Queue
from runpy import run_path
import subprocess
import stat
import tarfile
from tempfile import TemporaryDirectory
from threading import Thread
import xml.etree.ElementTree as ET

ARCHIVE_SHA256 = "af0b2771a4e119a477047e5c920eb858ce0cc691dd75b8020a9ce1ff5159a40a"
CEF_PUBLISHER = "3906F72B1D5FA45A6334A8590495FAEB93347E5B"
APP_BINS = ("SymulBrowser.exe", "SymulBrowser.dll", "chrome_elf.dll")


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def digest(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_manifest(exe, scratch):
    manifest = scratch / "bootstrap.manifest"
    subprocess.run(["mt.exe", "-nologo", f"-inputresource:{exe};#1", f"-out:{manifest}"], check=True)
    levels = [element for element in ET.parse(manifest).iter()
              if element.tag.rsplit("}", 1)[-1] == "requestedExecutionLevel"]
    require(len(levels) == 1 and levels[0].get("level") == "asInvoker"
            and levels[0].get("uiAccess") == "false", "wrong embedded bootstrap manifest")


def powershell(script, *args):
    source = "$fixtureArgs=@(ConvertFrom-Json -InputObject $env:SYMUL_SMOKE_ARGUMENTS); " + script
    return subprocess.check_output([
        "powershell.exe", "-NoProfile", "-NonInteractive", "-EncodedCommand",
        base64.b64encode(source.encode("utf-16-le")).decode("ascii"),
    ], env=dict(os.environ, SYMUL_SMOKE_ARGUMENTS=json.dumps(list(map(str, args)))),
       text=True, timeout=30).strip()


def verify_bundle(root, archive, publisher, scratch):
    verify_manifest(root / APP_BINS[0], scratch)
    auditor = run_path(str(Path(__file__).with_name("windows-pe-import-audit.py")))
    with (root / "SymulBrowser.dll").open("rb") as stream:
        client = stream.read(64 * 1024 * 1024 + 1)
    require(len(client) <= 64 * 1024 * 1024 and auditor["audit"](client)[0] == "delay-imported",
            "client did not prove delayed-only libcef imports")
    image = auditor["PE"](client)
    _, _, exports = image.directory(auditor["EXPORTS"])
    require(image.unpack("<II", exports + 20) == (1, 1), "unexpected client export")
    for leaf in APP_BINS:
        file = root / leaf
        subprocess.run(["signtool.exe", "verify", "/pa", "/all", str(file)], check=True)
        result = powershell(
            "$ErrorActionPreference='Stop'; $s=Get-AuthenticodeSignature -LiteralPath $fixtureArgs[0]; "
            "if ($s.Status -ne 'Valid' -or $s.SignatureType -ne 'Authenticode') { exit 1 }; "
            "$s.SignerCertificate.Thumbprint", file,
        )
        require(result == publisher, f"wrong app-local embedded signer for {leaf}")
        print(f"Verified {leaf} SHA256={digest(file)}")

    require(digest(archive) == ARCHIVE_SHA256, "managed archive digest mismatch")
    runtime = root / "cef"
    expected = {}
    for directory, subdirectories, files in os.walk(runtime, followlinks=False):
        for name in [*subdirectories, *files]:
            path = Path(directory) / name
            require(not path.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT,
                    "runtime contains a reparse point")
    with tarfile.open(archive, "r|xz") as members:
        for member in members:
            if member.isdir():
                continue
            name = member.name.removeprefix("./")
            parts = name.split("/")
            require(member.isfile() and all(part and part not in {".", ".."}
                    and ":" not in part and "\\" not in part for part in parts), "unsafe runtime member")
            require(name.casefold() not in expected, "duplicate runtime member")
            expected[name.casefold()] = name
            with members.extractfile(member) as stream:
                source = hashlib.file_digest(stream, "sha256").hexdigest()
            staged = runtime.joinpath(*parts)
            require(staged.is_file() and not staged.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT
                    and digest(staged) == source,
                    f"staged runtime bytes differ for {name}")
    observed = {file.relative_to(runtime).as_posix().casefold() for file in runtime.rglob("*") if file.is_file()}
    require(expected.keys() == observed and {"cef_version.json", "catalog.cat", "release/libcef.dll"} <= observed,
            "unexpected bundled CEF inventory")
    catalog = runtime / "catalog.cat"
    subprocess.run(["signtool.exe", "verify", "/pa", "/all", str(catalog)], check=True)
    thumbprint = powershell(
        "$ErrorActionPreference='Stop'; $s=Get-AuthenticodeSignature -LiteralPath $fixtureArgs[0]; "
        "if ($s.Status -ne 'Valid') { exit 1 }; $s.SignerCertificate.Thumbprint", catalog,
    )
    require(thumbprint == CEF_PUBLISHER, "wrong CEF catalog publisher")
    for name in sorted(expected.keys() - {"catalog.cat"}):
        subprocess.run(["signtool.exe", "verify", "/pa", "/c", str(catalog), str(runtime / expected[name])],
                       stdout=subprocess.DEVNULL, check=True)
    print(f"Verified {len(expected) - 1} vendor catalog members.")


class Windows:
    def __init__(self):
        kernel = c.WinDLL("kernel32", use_last_error=True)
        security = c.WinDLL("advapi32", use_last_error=True)
        user = c.WinDLL("user32", use_last_error=True)
        self.enum_callback = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        for dll, name, result, args in (
            (kernel, "OpenProcess", w.HANDLE, [w.DWORD, w.BOOL, w.DWORD]),
            (kernel, "CloseHandle", w.BOOL, [w.HANDLE]),
            (kernel, "WaitForSingleObject", w.DWORD, [w.HANDLE, w.DWORD]),
            (kernel, "IsProcessInJob", w.BOOL, [w.HANDLE, w.HANDLE, c.POINTER(w.BOOL)]),
            (security, "OpenProcessToken", w.BOOL, [w.HANDLE, w.DWORD, c.POINTER(w.HANDLE)]),
            (security, "GetTokenInformation", w.BOOL, [w.HANDLE, c.c_int, w.LPVOID, w.DWORD, c.POINTER(w.DWORD)]),
            (security, "IsTokenRestricted", w.BOOL, [w.HANDLE]),
            (security, "GetSidSubAuthorityCount", c.POINTER(c.c_ubyte), [w.LPVOID]),
            (security, "GetSidSubAuthority", c.POINTER(w.DWORD), [w.LPVOID, w.DWORD]),
            (user, "EnumWindows", w.BOOL, [self.enum_callback, w.LPARAM]),
            (user, "IsWindowVisible", w.BOOL, [w.HWND]),
            (user, "GetWindowThreadProcessId", w.DWORD, [w.HWND, c.POINTER(w.DWORD)]),
            (user, "PostMessageW", w.BOOL, [w.HWND, w.UINT, w.WPARAM, w.LPARAM]),
        ):
            function = getattr(dll, name)
            function.restype, function.argtypes = result, args
            setattr(self, name, function)

    def process(self, pid, stack):
        handle = self.OpenProcess(0x101000, False, pid)  # SYNCHRONIZE | QUERY_LIMITED_INFORMATION
        require(handle, f"could not observe live process {pid}")
        stack.callback(self.CloseHandle, handle)
        return handle

    def claims(self, process, stack):
        token = w.HANDLE()
        require(self.OpenProcessToken(process, 8, c.byref(token)), "could not query process token")
        stack.callback(self.CloseHandle, token)

        def read(token_class, buffer):
            size = w.DWORD()
            require(self.GetTokenInformation(token, token_class, c.byref(buffer), c.sizeof(buffer), c.byref(size)),
                    f"could not read token class {token_class}")
            return buffer

        elevated = read(20, w.DWORD()).value  # TokenElevation
        elevation_type = read(18, w.DWORD()).value
        boxed = read(29, w.DWORD()).value  # TokenIsAppContainer
        integrity = read(25, c.create_string_buffer(256))  # TokenIntegrityLevel
        sid = c.cast(integrity, c.POINTER(w.LPVOID))[0]
        count = self.GetSidSubAuthorityCount(sid)[0]
        rid = self.GetSidSubAuthority(sid, count - 1)[0]
        job = w.BOOL()
        require(self.IsProcessInJob(process, None, c.byref(job)), "could not observe renderer job")
        return elevated, elevation_type, bool(boxed or self.IsTokenRestricted(token)), rid, bool(job.value)

    def close_window(self, pid):
        windows = []

        @self.enum_callback
        def collect(window, _):
            owner = w.DWORD()
            self.GetWindowThreadProcessId(window, c.byref(owner))
            if owner.value == pid and self.IsWindowVisible(window):
                windows.append(window)
            return True

        self.EnumWindows(collect, 0)
        require(len(windows) == 1 and self.PostMessageW(windows[0], 0x0010, 0, 0), "could not close the owned browser window")


def run_browser(root, windows, port, receipts):
    exe = root / APP_BINS[0]
    runtime = root / "cef" / "Release" / "libcef.dll"
    with subprocess.Popen([exe, f"--symul-fixture-port={port}"], cwd=root) as browser, ExitStack() as handles:
        try:
            process = windows.process(browser.pid, handles)
            require(windows.claims(process, handles)[:2] == (0, 1), "browser was not a standard-user process")
            require(receipts.get(timeout=45) == "/receipt", "loopback page did not execute")
            result = powershell(
                "$ErrorActionPreference='Stop'; "
                "$rows=@(Get-CimInstance Win32_Process -Filter ('ParentProcessId=' + $fixtureArgs[0]) "
                "| Where-Object { $_.CommandLine -match ' --type=renderer(?: |$)' } | ForEach-Object { "
                "$module=@((Get-Process -Id $_.ProcessId -Module) | Where-Object ModuleName -eq 'libcef.dll'); "
                "[pscustomobject]@{ pid=$_.ProcessId; image=$_.ExecutablePath; cef=$module.FileName } }); "
                "ConvertTo-Json -Compress -InputObject $rows", browser.pid,
            )
            renderers = json.loads(result)
            require(renderers, "no checked renderer process observed")
            watched = []
            for row in renderers:
                require(os.path.samefile(row["image"], exe) and os.path.samefile(row["cef"], runtime),
                        "renderer image or loaded CEF file differs")
                handle = windows.process(row["pid"], handles)
                elevated, _, restricted, integrity, in_job = windows.claims(handle, handles)
                require(elevated == 0 and restricted and integrity < 0x2000 and in_job,
                        "renderer had no independently observed restricted profile")
                print(f"Renderer {row['pid']}: exact CEF, elevated=0, restricted token, integrity=0x{integrity:x}, job=yes")
                watched.append(handle)
            windows.close_window(browser.pid)
            require(browser.wait(timeout=25) == 0, "browser did not close cleanly")
            require(all(windows.WaitForSingleObject(handle, 5000) == 0 for handle in watched),
                    "a witnessed renderer survived browser shutdown")
        finally:
            if browser.poll() is None:
                subprocess.run(["taskkill.exe", "/PID", str(browser.pid), "/T", "/F"], timeout=10, check=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--approved-isolated-vm", action="store_true", required=True)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--managed-archive", type=Path, required=True)
    parser.add_argument("--publisher-thumbprint", required=True)
    args = parser.parse_args()
    require(os.name == "nt", "Windows x64 is required")
    require(len(args.publisher_thumbprint) == 40 and all(c in "0123456789ABCDEF" for c in args.publisher_thumbprint),
            "provide the independently known uppercase test publisher thumbprint")
    windows = Windows()
    receipts = Queue()

    class FixturePage(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == "/symul-windows-preview":
                body = b"<!doctype html><title>Symul loopback</title><script>fetch('/receipt')</script>"
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            elif self.path == "/receipt":
                receipts.put(self.path)
                self.send_response(204)
                self.end_headers()
            else:
                self.send_error(404)

    with ExitStack() as stack:
        current = windows.process(os.getpid(), stack)
        require(windows.claims(current, stack)[:2] == (0, 1), "fixture requires a standard user")
        root = args.bundle.resolve(strict=True)
        scratch = Path(stack.enter_context(TemporaryDirectory(prefix="symul-windows-test-")))
        verify_bundle(root, args.managed_archive, args.publisher_thumbprint, scratch)
        server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), FixturePage))
        thread = Thread(target=server.serve_forever)
        thread.start()
        try:
            run_browser(root, windows, server.server_port, receipts)
        finally:
            server.shutdown()
            thread.join()
    print("Windows standard-user sandboxed launch, loopback receipt and clean shutdown verified.")


if __name__ == "__main__":
    main()
