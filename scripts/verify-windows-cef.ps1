#Requires -Version 7.4
[CmdletBinding()]
param(
    [switch] $SignedRuntime,
    [switch] $AppLocalCompatibility
)
if ($SignedRuntime -and $AppLocalCompatibility) {
    throw 'Choose one optional inspection mode; do not combine them.'
}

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
import lzma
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
MINIMAL_SIZE = 180_965_986
MINIMAL_SHA256 = "1da0b9fe0e915bd41448939f944003d848f8d9e4d15c7d85d7a17cce656b1a9a"
SIGNED_URL = f"https://cef-builds.spotifycdn.com/cef_binary_{VERSION}_windows64_signed.tar.xz"
SIGNED_SIZE = 145_221_464
SIGNED_SHA1 = "78ab6a0c0301fa049b1cb080459031687f86b5c0"
SIGNED_SHA256 = "af0b2771a4e119a477047e5c920eb858ce0cc691dd75b8020a9ce1ff5159a40a"
COMMIT = "23f1736e2d5e65155607a588e09ab3efd254dd38"
ABI = "289b33a8be8a12a3"
MIB = 1024 * 1024
APP_LOCAL_PES = ("Release/bootstrap.exe", "Release/chrome_elf.dll")
APP_LOCAL_REQUIRED = {*APP_LOCAL_PES, "include/cef_version.h"}
PES = (*APP_LOCAL_PES, "Release/libcef.dll")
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
SIGNED_PES = ("Release/libcef.dll", "Release/chrome_elf.dll")
SIGNED_REQUIRED = {
    *SIGNED_PES,
    "catalog.cat",
    "cef_version.json",
    "Release/chrome_100_percent.pak",
    "Release/chrome_200_percent.pak",
    "Release/icudtl.dat",
    "Release/resources.pak",
    "Release/locales/en-US.pak",
}
SIGNED_OPTIONAL = {
    "CREDITS.html", "LICENSE.txt", "README.txt",
    "Release/d3dcompiler_47.dll", "Release/dxcompiler.dll", "Release/v8_context_snapshot.bin",
    "Release/vk_swiftshader.dll", "Release/vk_swiftshader_icd.json", "Release/vulkan-1.dll",
}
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


class SignedXZReader:
    """Bound decompressor memory, output, and trailing padding; accept one XZ stream."""

    def __init__(self, source):
        self.source = source
        self.decoder = lzma.LZMADecompressor(format=lzma.FORMAT_XZ, memlimit=128 * MIB)
        self.total = 0
        self.finished = False

    def read(self, size):
        if not 0 < size <= MIB:
            raise ValueError("XZ read exceeded chunk bound")
        result = bytearray()
        while len(result) < size and not self.finished:
            if self.decoder.eof:
                padding = self.decoder.unused_data or self.source.read(64 * 1024)
                count = 0
                while padding:
                    count += len(padding)
                    if count > MIB or padding.strip(b"\0"):
                        raise ValueError("Unexpected trailing XZ data")
                    padding = self.source.read(64 * 1024)
                if count % 4:
                    raise ValueError("Malformed XZ stream padding")
                self.finished = True
                break
            incoming = self.source.read(64 * 1024) if self.decoder.needs_input else b""
            if not incoming and self.decoder.needs_input:
                raise ValueError("Truncated XZ stream")
            decoded = self.decoder.decompress(incoming, max_length=size - len(result))
            if not decoded and not self.decoder.eof and not self.decoder.needs_input:
                raise ValueError("XZ decoder made no progress")
            self.total += len(decoded)
            if self.total > 512 * MIB:
                raise ValueError("Signed archive exceeded decompressed byte limit")
            result.extend(decoded)
        return bytes(result)


def acquire(path, *, signed=False, app_local=False):
    # Pin both origin and filename. Do not load proxy overrides or accept redirects.
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    sha1 = hashlib.sha1()
    sha256 = hashlib.sha256()
    expected_size = SIGNED_SIZE if signed else MINIMAL_SIZE if app_local else None
    expected_sha256 = SIGNED_SHA256 if signed else MINIMAL_SHA256 if app_local else None
    with opener.open(SIGNED_URL if signed else URL, timeout=60) as response, path.open("xb") as target:
        size = int(response.headers["Content-Length"])
        if response.status != 200 or not 0 < size <= 256 * MIB or (
            expected_size is not None and size != expected_size
        ):
            raise ValueError("Missing or incorrect pinned archive length")
        seen = 0
        while chunk := response.read(MIB):
            seen += len(chunk)
            if seen > size:
                raise ValueError("Archive exceeded advertised size")
            sha1.update(chunk)
            sha256.update(chunk)
            target.write(chunk)
    digest = sha256.hexdigest()
    if seen != size or sha1.hexdigest() != (SIGNED_SHA1 if signed else SHA1):
        raise ValueError("Pinned archive SHA-1 or response length mismatch")
    if expected_sha256 is not None and digest != expected_sha256:
        raise ValueError("Pinned archive SHA-256 mismatch")
    return digest


def check_name(item, *, sdk_root=True):
    parts = item.name.split("/")
    if (sdk_root and parts[0] != ROOT) or any(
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
    if sdk_root and not item.isdir() and len(parts) == 1:
        raise ValueError("SDK root is not a directory")
    if item.isdir() and item.size != 0:
        raise ValueError("Malformed archive directory")
    return "/".join(parts[1:] if sdk_root else parts)


def audit_and_stage(path, target, *, app_local=False):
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
                if app_local and name not in APP_LOCAL_REQUIRED:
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
    missing = (APP_LOCAL_REQUIRED if app_local else REQUIRED) - staged
    if missing:
        raise ValueError(f"Missing expected runtime files: {', '.join(sorted(missing))}")
    return sorted(staged)


def audit_and_stage_signed(path, target):
    # Use the layout expected by the official installer: a flat tar whose root
    # holds the signed catalog and JSON. Do not apply SDK layout rules or TAR metadata.
    seen = set()
    staged = set()
    with path.open("rb") as source:
        reader = SignedXZReader(source)

        def take(size):
            data = reader.read(size)
            if len(data) != size:
                raise ValueError("Truncated signed TAR data")
            return data

        while True:
            header = take(tarfile.BLOCKSIZE)
            if not header.strip(b"\0"):
                if take(tarfile.BLOCKSIZE).strip(b"\0"):
                    raise ValueError("Invalid signed TAR terminator")
                while tail := reader.read(MIB):
                    if tail.strip(b"\0"):
                        raise ValueError("Unexpected data after signed TAR terminator")
                break
            # Parsing one 512-byte header validates its checksum without processing
            # links, sparse maps, GNU long names or PAX path/type overrides.
            item = tarfile.TarInfo.frombuf(header, "ascii", "strict")
            if len(seen) >= 5000:
                raise ValueError("Too many signed TAR entries")
            if item.name.startswith("./"):
                item.name = item.name[2:]
            if item.name == "." and item.type == tarfile.DIRTYPE and item.size == 0 and not item.linkname:
                name = "."
            else:
                name = check_name(item, sdk_root=False)
            lower = name.lower()
            if lower in seen:
                raise ValueError(f"Duplicate signed TAR entry: {name!r}")
            seen.add(lower)
            if item.isdir():
                if name not in {".", "Release", "Release/locales"}:
                    raise ValueError(f"Unreviewed signed TAR directory: {name!r}")
                continue
            if name not in SIGNED_REQUIRED and name not in SIGNED_OPTIONAL and not re.fullmatch(
                r"Release/locales/[A-Za-z0-9-]+(?:_(?:MASCULINE|FEMININE|NEUTER))?[.]pak", name,
            ):
                raise ValueError(f"Unreviewed signed TAR member: {name!r}")
            limit = 512 * MIB if name == "Release/libcef.dll" else 32 * MIB
            if name == "cef_version.json":
                limit = 64 * 1024
            if not 0 < item.size <= limit:
                raise ValueError(f"Unexpected signed TAR member size: {name!r}")
            destination = target.joinpath(*name.split("/"))
            destination.parent.mkdir(parents=True, exist_ok=True)
            with destination.open("xb") as target_file:
                remaining = item.size
                while remaining:
                    chunk = take(min(remaining, MIB))
                    target_file.write(chunk)
                    remaining -= len(chunk)
            padding = -item.size % tarfile.BLOCKSIZE
            if padding and take(padding).strip(b"\0"):
                raise ValueError(f"Nonzero signed TAR member padding: {name!r}")
            staged.add(name)
    if missing := SIGNED_REQUIRED - staged:
        raise ValueError(f"Missing expected signed runtime files: {', '.join(sorted(missing))}")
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

    check_runtime_metadata(target)


def check_runtime_metadata(target, *, required=False):
    def unique_keys(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError("Duplicate CEF metadata key")
            result[key] = value
        return result

    path = target / "cef_version.json"
    if required and not path.is_file():
        raise ValueError("Missing catalog-authenticated CEF version metadata")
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
    target = work / "stage"
    mode = sys.argv[2]
    if mode == "signed-metadata":
        check_runtime_metadata(target, required=True)
    elif mode in {"minimal", "signed-runtime", "app-local-minimal"}:
        signed = mode == "signed-runtime"
        app_local = mode == "app-local-minimal"
        target.mkdir(exist_ok=False)
        archive = work / ("download.tar.xz" if signed else "download.tar.bz2")
        sha256 = acquire(archive, signed=signed, app_local=app_local)
        if signed:
            members = audit_and_stage_signed(archive, target)
            for name in SIGNED_PES:
                embedded_pe_status(target / name)  # Structural x64 PE check only.
            embedded = {}
        else:
            members = audit_and_stage(archive, target, app_local=app_local)
            check_metadata(target)
            pe_files = APP_LOCAL_PES if app_local else PES
            embedded = {name: embedded_pe_status(target / name) for name in pe_files}
        print(json.dumps({"archive_sha256": sha256, "members": members, "embedded": embedded}))
    else:
        raise ValueError("Unknown inspection mode")
'@

function Invoke-SignToolVerify {
    param([string[]] $Arguments)
    & $signTool @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "SignTool verification failed (exit $LASTEXITCODE)."
    }
}

function Get-VerifiedEmbeddedThumbprint {
    param([string] $Path, [switch] $SummaryOnly)
    # No catalog source options: verify the object's own Authenticode signature.
    if ($SummaryOnly) {
        Invoke-SignToolVerify -Arguments @('verify', '/pa', '/all', $Path) | Out-Null
    } else {
        Invoke-SignToolVerify -Arguments @('verify', '/pa', '/all', '/v', $Path) | Out-Host
    }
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

function Get-AppLocalEmbeddedFact {
    param([string] $Path, [string] $TableState)
    switch -CaseSensitive ($TableState) {
        'absent' {
            return @{ status = 'absent'; signer = '' }
        }
        'present' {
            try {
                $signer = Get-VerifiedEmbeddedThumbprint -Path $Path -SummaryOnly
                return @{ status = 'valid embedded signer'; signer = $signer }
            } catch {
                return @{ status = 'embedded signer unverified'; signer = '' }
            }
        }
        default { throw "Unexpected PE certificate-table state for $([IO.Path]::GetFileName($Path))." }
    }
}

function Write-AppLocalCompatibility {
    param([object] $Work, [string] $AuthenticatedRuntime)

    $appWork = New-Item -Path (Join-Path $Work.FullName 'app-local') -ItemType Directory
    $localJson = $stageArchive | & $python '-I' '-S' '-' $appWork.FullName 'app-local-minimal'
    if ($LASTEXITCODE -ne 0) {
        throw 'Exact minimal archive digest, staging, or app-local PE inspection failed.'
    }
    $local = $localJson | ConvertFrom-Json -AsHashtable
    if ($local['archive_sha256'] -notmatch '\A[0-9a-f]{64}\z') {
        throw 'The app-local inspection did not report a minimal archive SHA-256 digest.'
    }
    $localStage = Join-Path $appWork.FullName 'stage'
    $localPaths = @('Release/bootstrap.exe', 'Release/chrome_elf.dll', 'include/cef_version.h')
    foreach ($name in $localPaths) {
        if ($name -cnotin @($local['members'])) {
            throw "Expected app-local diagnostic member not found: $name."
        }
    }

    $entries = @(Get-Item -LiteralPath $localStage) + @(Get-ChildItem -LiteralPath $localStage -Recurse -Force)
    foreach ($entry in $entries) {
        if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'Unexpected reparse point in app-local inspection staging.'
        }
    }

    $elf = 'Release/chrome_elf.dll'
    $bootstrap = 'Release/bootstrap.exe'
    $appElfPath = Join-Path $localStage $elf
    $appBootstrapPath = Join-Path $localStage $bootstrap
    $managedElf = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $AuthenticatedRuntime $elf)).Hash
    $appElf = (Get-FileHash -Algorithm SHA256 -LiteralPath $appElfPath).Hash
    $elfMatches = $appElf -ceq $managedElf
    if ($elfMatches) {
        Write-Host 'chrome_elf.dll full-file SHA-256: app-local and catalog-authenticated managed copies match.'
    } else {
        Write-Host 'Blocker: chrome_elf.dll copies differ; managed catalog evidence does not identify the app-local file.'
    }
    $identities = @{}
    $identities[$bootstrap] = Get-AppLocalEmbeddedFact -Path $appBootstrapPath -TableState ($local['embedded'][$bootstrap])
    $identities[$elf] = Get-AppLocalEmbeddedFact -Path $appElfPath -TableState ($local['embedded'][$elf])
    foreach ($name in @($bootstrap, $elf)) {
        $fact = $identities[$name]
        $extra = if ($fact['signer']) { " ($($fact['signer']))" } else { '' }
        Write-Host "$name embedded signature: $($fact['status'])$extra"
    }

    $exe = $identities[$bootstrap]
    $dll = $identities[$elf]
    if ($exe['status'] -ceq 'absent' -and $dll['status'] -ceq 'absent') {
        Write-Host 'Both PE certificate tables are absent. This does not provide embedded publisher authentication.'
    } elseif ($exe['status'] -ceq 'embedded signer unverified' -or $dll['status'] -ceq 'embedded signer unverified') {
        Write-Host 'Blocker: at least one present embedded signature could not be verified.'
    } elseif ($exe['signer'] -and $exe['signer'] -ceq $dll['signer']) {
        Write-Host 'Both files report the same valid primary embedded signer. This diagnostic does not approve that signer as a Symul identity.'
    } else {
        Write-Host 'Blocker: the bootstrap and adjacent DLL have different embedded signature identities or presence.'
    }

    Write-Host 'Launch remains blocked: the managed catalog does not authenticate the app-local launcher, and no Symul client DLL was inspected.'
    Write-Host 'Diagnostic completed only. No binary ran, no catalog was registered, and nothing was installed or signed.'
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
        $managedMode = $SignedRuntime -or $AppLocalCompatibility
        $mode = if ($managedMode) { 'signed-runtime' } else { 'minimal' }
        $diagnostic = if ($AppLocalCompatibility) { 'app-local compatibility' } else { $mode }
        Write-Host "CEF provenance inspection mode: $diagnostic"
        $recordJson = $stageArchive | & $python '-I' '-S' '-' $work.FullName $mode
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
        $catalogMembers = @($members | Where-Object {
            $_ -cne 'catalog.cat' -and ($managedMode -or $_ -cne 'include/cef_version.h')
        })
        foreach ($name in $catalogMembers) {
            try {
                Invoke-SignToolVerify -Arguments @('verify', '/pa', '/c', $catalog, (Join-Path $stage $name)) |
                    Out-Null
            } catch {
                throw "Catalog verification failed for staged member $name. $($_.Exception.Message)"
            }
        }
        Write-Host "Verified $($catalogMembers.Count) staged runtime and metadata catalog members."

        if ($managedMode) {
            $stageArchive | & $python '-I' '-S' '-' $work.FullName 'signed-metadata'
            if ($LASTEXITCODE -ne 0) {
                throw 'Catalog-authenticated CEF version metadata did not match the pin.'
            }
            if ($AppLocalCompatibility) {
                Write-AppLocalCompatibility -Work $work -AuthenticatedRuntime $stage
            } else {
                Write-Host 'Result: exact Windows x64 managed CEF runtime authenticated for inspection only.'
                Write-Host 'No installer or library ran. This does not authenticate a Symul launcher or prove sandboxed launch.'
            }
            return
        }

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
