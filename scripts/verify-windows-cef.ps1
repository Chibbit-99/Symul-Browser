#Requires -Version 7.4
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
if (-not $IsWindows -or [System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'This inspection requires Windows x64 PowerShell.'
}
if (-not $env:RUNNER_TEMP -or -not [IO.Path]::IsPathFullyQualified($env:RUNNER_TEMP)) {
    throw 'Provide an absolute RUNNER_TEMP on the disposable CI host.'
}

$python = (Get-Command -Name 'python.exe' -CommandType Application -ErrorAction Stop |
    Select-Object -First 1).Source
$signTool = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\bin\10.0.26100.0\x64\signtool.exe'
if (-not (Test-Path -LiteralPath $signTool -PathType Leaf)) {
    throw 'Windows SDK 10.0.26100.0 x64 SignTool must already be installed on the runner.'
}
$catalogThumbprint = '3906F72B1D5FA45A6334A8590495FAEB93347E5B'

# CPython stages allowlisted regular member bytes, not tar metadata or permissions.
$stageArchive = @'
import bz2
import hashlib
import json
from pathlib import Path
import re
import struct
import sys
import sysconfig
import tarfile
import urllib.request

if (
    sys.implementation.name != "cpython" or sys.version_info[:3] != (3, 14, 10)
    or sys.version_info.releaselevel != "final" or sysconfig.get_platform() != "win-amd64"
):
    raise SystemExit("Use the pinned Windows x64 CPython 3.14.10 runtime.")

VERSION = "158.0.6+g23f1736+chromium-158.0.8127.89"
ROOT = f"cef_binary_{VERSION}_windows64_minimal"
URL = f"https://cef-builds.spotifycdn.com/{ROOT}.tar.bz2"
SHA1 = "2abb78fcd3b07ea0fb2014e3867a0902f19f1731"
COMMIT = "23f1736e2d5e65155607a588e09ab3efd254dd38"
ABI = "289b33a8be8a12a3"
MIB = 1024 * 1024
PES = ("Release/bootstrap.exe", "Release/chrome_elf.dll", "Release/libcef.dll")
REQUIRED = {
    *PES,
    "Release/d3dcompiler_47.dll",
    "Release/v8_context_snapshot.bin",
    "Release/vk_swiftshader.dll",
    "Release/vk_swiftshader_icd.json",
    "Release/vulkan-1.dll",
    "Resources/chrome_100_percent.pak",
    "Resources/chrome_200_percent.pak",
    "Resources/icudtl.dat",
    "Resources/resources.pak",
    "Resources/locales/en-US.pak",
    "include/cef_version.h",
}
EXTRA = {
    "Release/bootstrapc.exe",
    "Release/dxcompiler.dll",
    "catalog.cat",
    "cef_version.json",
}
BUILD_ONLY = {"Release/libcef.lib"}
RESERVED = {"CON", "PRN", "AUX", "NUL"} | {
    f"{prefix}{digit}" for prefix in ("COM", "LPT") for digit in range(10)
}


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        raise ValueError("Redirect refused for the pinned archive")


class LimitedReader:
    def __init__(self, source):
        self.source = source
        self.total = 0

    def read(self, size):
        data = self.source.read(size)
        self.total += len(data)
        if self.total > 1024 * MIB:
            raise ValueError("Archive exceeded decompressed byte limit")
        return data


def acquire(path):
    # Pin both origin and filename. Do not load proxy overrides or accept redirects.
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    sha1 = hashlib.sha1()
    sha256 = hashlib.sha256()
    with opener.open(URL, timeout=60) as response, path.open("xb") as target:
        size = int(response.headers["Content-Length"])
        if response.status != 200 or not 0 < size <= 256 * MIB:
            raise ValueError("Missing or out-of-range pinned archive length")
        seen = 0
        while chunk := response.read(MIB):
            seen += len(chunk)
            if seen > size:
                raise ValueError("Archive exceeded advertised size")
            sha1.update(chunk)
            sha256.update(chunk)
            target.write(chunk)
    if seen != size or sha1.hexdigest() != SHA1:
        raise ValueError("Pinned archive SHA-1 or response length mismatch")
    return sha256.hexdigest()


def check_name(item):
    parts = item.name.split("/")
    if not parts or parts[0] != ROOT or any(
        not re.fullmatch(r"[A-Za-z0-9_+.-]{1,240}", part, re.ASCII)
        or part.endswith(".")
        or part.split(".")[0].upper() in RESERVED
        for part in parts
    ):
        raise ValueError(f"Unexpected archive path: {item.name!r}")
    if item.type not in (tarfile.REGTYPE, tarfile.AREGTYPE, tarfile.DIRTYPE):
        raise ValueError(f"Refusing non-regular tar entry: {item.name!r}")
    if item.sparse is not None or item.linkname or item.size < 0:
        raise ValueError(f"Refusing sparse, linked or malformed entry: {item.name!r}")
    if not item.isdir() and len(parts) == 1:
        raise ValueError("SDK root is not a directory")
    if item.isdir() and item.size != 0:
        raise ValueError("Malformed archive directory")
    return "/".join(parts[1:])


def audit_and_stage(path, target):
    seen = {}
    prefixes = {}
    staged = set()
    with bz2.BZ2File(path, "rb") as decoded:
        limited = LimitedReader(decoded)
        with tarfile.open(fileobj=limited, mode="r|", encoding="ascii", errors="strict") as tar:
            for item in tar:
                name = check_name(item)
                lower = name.lower()
                if len(seen) >= 5000 or lower in seen:
                    raise ValueError("Archive contains too many entries or a duplicate path")
                seen[lower] = item.isdir()
                parts = name.split("/")
                for end in range(1, len(parts) + 1):
                    prefix = "/".join(parts[:end])
                    if prefixes.setdefault(prefix.lower(), prefix) != prefix:
                        raise ValueError(f"Conflicting case in archive path: {name!r}")
                if item.isdir():
                    continue
                # Exact gender suffixes from Chromium 158.0.8127.89 build/config/locales.gni.
                selected = (
                    name in REQUIRED or name in EXTRA
                    or re.fullmatch(
                        r"Resources/locales/[A-Za-z0-9-]+(?:_(?:MASCULINE|FEMININE|NEUTER))?[.]pak",
                        name,
                    )
                )
                if not selected:
                    if name.startswith(("Release/", "Resources/")) and name not in BUILD_ONLY:
                        raise ValueError(f"Unreviewed runtime package member: {name!r}")
                    continue
                limit = 512 * MIB if name == "Release/libcef.dll" else 32 * MIB
                if not 0 < item.size <= limit:
                    raise ValueError(f"Unexpected staged file size: {name!r}")
                destination = target.joinpath(*parts)
                destination.parent.mkdir(parents=True, exist_ok=True)
                with tar.extractfile(item) as source, destination.open("xb") as output:
                    remaining = item.size
                    while remaining > 0:
                        chunk = source.read(min(remaining, MIB))
                        if not chunk:
                            raise ValueError(f"Truncated archive member: {name!r}")
                        output.write(chunk)
                        remaining -= len(chunk)
                staged.add(name)

        # Consume trailing compressed data as well (applies decompressor checks and cap).
        while limited.read(MIB):
            pass

    for name in seen:
        parts = name.split("/")
        for end in range(1, len(parts)):
            if seen.get("/".join(parts[:end])) is False:
                raise ValueError(f"File used as archive directory: {name!r}")
    missing = REQUIRED - staged
    if missing:
        raise ValueError(f"Missing expected runtime files: {', '.join(sorted(missing))}")
    return sorted(staged)


def embedded_pe_status(path):
    # IMAGE_DIRECTORY_ENTRY_SECURITY stores a file offset, not an RVA.
    # Distinguish no table from a malformed/untrusted embedded signature.
    end = path.stat().st_size
    with path.open("rb") as data:
        def get(offset, count):
            if not 0 <= offset <= end - count:
                raise ValueError(f"Truncated PE headers: {path.name}")
            data.seek(offset)
            chunk = data.read(count)
            if len(chunk) != count:
                raise ValueError(f"Truncated PE data: {path.name}")
            return chunk

        def u16(offset):
            return struct.unpack("<H", get(offset, 2))[0]

        def u32(offset):
            return struct.unpack("<I", get(offset, 4))[0]

        if get(0, 2) != b"MZ":
            raise ValueError(f"Bad DOS signature: {path.name}")
        pe = u32(0x3C)
        if pe < 64 or get(pe, 4) != b"PE\0\0" or u16(pe + 4) != 0x8664:
            raise ValueError(f"Not a Windows x64 PE: {path.name}")
        optional = pe + 24
        optional_size = u16(pe + 20)
        if (
            optional_size < 152 or u16(optional) != 0x20B
            or u32(optional + 108) < 5 or optional + optional_size > end
        ):
            raise ValueError(f"Invalid PE32+ optional header: {path.name}")
        offset = u32(optional + 144)
        size = u32(optional + 148)
        if offset == 0 and size == 0:
            return "absent"
        if offset < optional + optional_size or offset % 8 or size < 8 or size > end - offset:
            raise ValueError(f"Invalid embedded certificate table: {path.name}")
        return "present"


def check_metadata(target):
    header = (target / "include/cef_version.h").read_text(encoding="ascii")
    for name, expected in (
        ("CEF_VERSION", VERSION),
        ("CEF_COMMIT_HASH", COMMIT),
        ("CEF_SANDBOX_COMPAT_HASH", ABI),
    ):
        actual = re.findall(rf'^#define[ \t]+{name}[ \t]+"([^"\r\n]+)"[ \t]*$', header, re.M)
        if len(actual) != 1 or actual[0].lower() != expected.lower():
            raise ValueError(f"Archive header mismatch: {name}")

    def unique_keys(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError("Duplicate CEF metadata key")
            result[key] = value
        return result

    path = target / "cef_version.json"
    if path.is_file():
        if path.stat().st_size > 64 * 1024:
            raise ValueError("CEF version metadata too large")
        meta = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_keys)
        if (
            not isinstance(meta, dict) or meta.get("version") != "158.0.6"
            or meta.get("version_full") != VERSION or meta.get("platform") != "windows64"
            or not isinstance(meta.get("abi_hash"), str) or meta["abi_hash"].lower() != ABI
        ):
            raise ValueError("CEF version metadata mismatch")


if __name__ == "__main__":
    work = Path(sys.argv[1])
    archive = work / "download.tar.bz2"
    target = work / "stage"
    target.mkdir(exist_ok=False)
    sha256 = acquire(archive)
    members = audit_and_stage(archive, target)
    check_metadata(target)
    print(json.dumps({
        "archive_sha256": sha256,
        "members": members,
        "embedded": {name: embedded_pe_status(target / name) for name in PES},
    }))
'@

function Invoke-SignToolVerify {
    param([string[]] $Arguments)
    & $signTool @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "SignTool verification failed (exit $LASTEXITCODE)."
    }
}

function Get-VerifiedEmbeddedThumbprint {
    param([string] $Path)
    # No catalog source options: verify the object's own Authenticode signature.
    Invoke-SignToolVerify -Arguments @('verify', '/pa', '/all', '/v', $Path) | Out-Host
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    if ($signature.Status -ne 'Valid' -or $signature.SignatureType -ne 'Authenticode' -or
        $null -eq $signature.SignerCertificate) {
        throw "Trusted embedded signer unavailable for $([IO.Path]::GetFileName($Path))."
    }
    $thumbprint = $signature.SignerCertificate.Thumbprint
    if ($thumbprint -notmatch '\A[0-9A-Fa-f]{40}\z') {
        throw "Invalid signer thumbprint for $([IO.Path]::GetFileName($Path))."
    }
    return $thumbprint.ToUpperInvariant()
}

$temp = Get-Item -LiteralPath $env:RUNNER_TEMP
if (-not $temp.PSIsContainer -or ($temp.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'RUNNER_TEMP must be an ordinary directory on the disposable runner.'
}
$workPath = Join-Path $temp.FullName ('symul-cef-' + [Guid]::NewGuid().ToString('N'))
$work = New-Item -Path $workPath -ItemType Directory
# The archive remains outside the inspection stage; use explicit paths.
try {
    Push-Location -LiteralPath $temp.FullName
    try {
        $recordJson = $stageArchive | & $python '-I' '-S' '-' $work.FullName
        if ($LASTEXITCODE -ne 0) {
            throw 'Pinned archive acquisition, staging, or metadata inspection failed.'
        }
        $record = $recordJson | ConvertFrom-Json -AsHashtable
        if ($record['archive_sha256'] -notmatch '\A[0-9a-f]{64}\z') {
            throw 'Archive staging did not report a SHA-256 digest.'
        }
        Write-Host "Pinned archive observed SHA-256: $($record['archive_sha256'])"
        $stage = Join-Path $work.FullName 'stage'
        $members = @($record['members'])
        foreach ($name in @('catalog.cat', 'cef_version.json')) {
            if ($name -cnotin $members) {
                throw "Official pinned minimal archive does not supply $name. Provenance gate blocked."
            }
        }
        $entries = @(Get-Item -LiteralPath $stage) + @(Get-ChildItem -LiteralPath $stage -Recurse -Force)
        foreach ($entry in $entries) {
            if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw 'Unexpected reparse point in inspection staging.'
            }
        }
        $catalog = Join-Path $stage 'catalog.cat'
        $verifiedSigner = Get-VerifiedEmbeddedThumbprint -Path $catalog
        if ($verifiedSigner -cne $catalogThumbprint) {
            throw "Pinned CEF catalog signer mismatch: observed $verifiedSigner."
        }
        Write-Host "Verified CEF catalog publisher: $verifiedSigner"
        $catalogMembers = @($members | Where-Object { $_ -cne 'catalog.cat' -and $_ -cne 'include/cef_version.h' })
        foreach ($name in $catalogMembers) {
            Invoke-SignToolVerify -Arguments @('verify', '/pa', '/c', $catalog, (Join-Path $stage $name)) |
                Out-Null
        }
        Write-Host "Verified $($catalogMembers.Count) staged runtime and metadata catalog members."

        $states = @{}
        foreach ($name in @('Release/bootstrap.exe', 'Release/chrome_elf.dll', 'Release/libcef.dll')) {
            $path = Join-Path $stage $name
            switch -CaseSensitive ($record['embedded'][$name]) {
                'absent' { $states[$name] = 'absent' }
                'present' { $states[$name] = Get-VerifiedEmbeddedThumbprint -Path $path }
                default { throw "Unknown embedded-signature state for $name." }
            }
            Write-Host "Embedded signature $name : $($states[$name])"
        }
        if ($states['Release/bootstrap.exe'] -cne $states['Release/chrome_elf.dll']) {
            throw 'Pinned bootstrap and chrome_elf embedded signature identity or presence differs.'
        }
        if ($states['Release/bootstrap.exe'] -ceq 'absent') {
            Write-Host 'Result: catalog-authenticated unsigned pair; candidate for future isolated testing only.'
        } else {
            Write-Host 'Result: catalog-authenticated matching signed pair; unsigned Symul DLL is not compatible.'
        }
        Write-Host 'Inspection only. No CEF code ran and sandboxed launch remains unverified.'
    } finally {
        Pop-Location
    }
} finally {
    Remove-Item -LiteralPath $work.FullName -Recurse -Force
}
