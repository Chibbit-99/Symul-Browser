#requires -Version 7.4
<#
Standalone, scratch-only file witness for PowerShell Core on Windows.
No fixture code executes or maps. Do not point this at application or user files.
This records ordinary sharing behavior on this one local NTFS scratch directory.
#>
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or $PSVersionTable.PSEdition -ne 'Core') {
    throw 'Requires PowerShell Core on Windows. No file witness ran.'
}

function Require-OrdinaryDirectory([IO.DirectoryInfo] $directory) {
    $directory.Refresh()
    if (-not $directory.Exists -or ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Expected an existing non-reparse scratch directory or ancestor.'
    }
}

$temp = [IO.DirectoryInfo]::new([IO.Path]::GetFullPath([IO.Path]::GetTempPath()))
$root = [IO.Path]::GetPathRoot($temp.FullName)
if ($root -notmatch '^[A-Za-z]:\\$' -or $temp.FullName -ieq $root) {
    throw 'Requires a normal OS temp directory on a local drive, not a volume root.'
}
$drive = [IO.DriveInfo]::new($root)
if ($drive.DriveType -ne [IO.DriveType]::Fixed -or $drive.DriveFormat -cne 'NTFS') {
    throw 'Requires fixed local NTFS scratch. No file witness ran.'
}
for ($ancestor = $temp; $null -ne $ancestor; $ancestor = $ancestor.Parent) {
    Require-OrdinaryDirectory $ancestor
}

# PowerShell Core compiles this narrowly typed interop shim in process, with no
# output assembly file. No native loader or file-mapping API is invoked here.
if ('SymulDiagnostics.ScratchFileLeaseNative' -as [type]) {
    throw 'Run in a fresh PowerShell process; refusing to reuse a preexisting interop type.'
}
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Globalization;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace SymulDiagnostics
{
    public static class ScratchFileLeaseNative
    {
        private const uint GenericRead = 0x80000000;
        private const uint GenericWrite = 0x40000000;
        private const uint ShareRead = 1;
        private const uint ShareWrite = 2;
        private const uint ShareDelete = 4;
        private const uint OpenExisting = 3;
        private const uint NormalFile = 0x80;
        private const int FileIdInfoClass = 18;
        private const uint OrdinaryReplaceExisting = 1;

        [StructLayout(LayoutKind.Sequential)]
        private struct FileIdInfo
        {
            public ulong Volume;
            public ulong IdWord0;
            public ulong IdWord1;
        }

        public sealed class OpenResult
        {
            public readonly SafeFileHandle Handle;
            public readonly int Error;

            internal OpenResult(SafeFileHandle handle, int error)
            {
                Handle = handle;
                Error = error;
            }
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true,
            SetLastError = true)]
        private static extern SafeFileHandle CreateFileW(string name, uint access, uint share,
            IntPtr security, uint disposition, uint flags, IntPtr templateFile);

        [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool GetFileInformationByHandleEx(SafeFileHandle handle,
            int informationClass, out FileIdInfo info, uint size);

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true,
            SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool MoveFileExW(string source, string destination, uint flags);

        private static OpenResult Open(string path, uint access, uint share)
        {
            var handle = CreateFileW(path, access, share, IntPtr.Zero, OpenExisting,
                NormalFile, IntPtr.Zero);
            int error = Marshal.GetLastWin32Error();
            return new OpenResult(handle, handle.IsInvalid ? error : 0);
        }

        public static OpenResult OpenReadLease(string path)
        {
            // Denies subsequent opens requesting write or delete/rename access.
            return Open(path, GenericRead, ShareRead);
        }

        public static OpenResult OpenWriterWithoutTruncation(string path)
        {
            // Give the attempted writer generous share flags so it is not
            // independently refusing the retained reader's access.
            return Open(path, GenericWrite, ShareRead | ShareWrite | ShareDelete);
        }

        public static string ExactIdentity(SafeFileHandle handle)
        {
            // FILE_ID_INFO -> 64-bit volume serial + uninterpreted FILE_ID_128.
            // Two little-endian ulong words preserve all 128 identity bits.
            if (Marshal.SizeOf<FileIdInfo>() != 24)
                throw new InvalidOperationException("Unexpected FILE_ID_INFO size.");
            bool ok = GetFileInformationByHandleEx(handle, FileIdInfoClass,
                out FileIdInfo info, 24);
            int error = Marshal.GetLastWin32Error();
            if (!ok)
                throw new Win32Exception(error, "GetFileInformationByHandleEx(FileIdInfo) failed.");
            if (info.IdWord0 == 0 && info.IdWord1 == 0)
                throw new InvalidOperationException("No usable 128-bit file ID.");
            return string.Format(CultureInfo.InvariantCulture,
                "{0:X16}:{1:X16}{2:X16}", info.Volume, info.IdWord0, info.IdWord1);
        }

        public static int OrdinaryReplace(string source, string destination)
        {
            // Same-volume fixtures; no copy, reboot, POSIX rename or extra flags.
            bool ok = MoveFileExW(source, destination, OrdinaryReplaceExisting);
            int error = Marshal.GetLastWin32Error();
            if (ok)
                return 0;
            if (error == 0)
                throw new InvalidOperationException("Replacement failed without a Win32 error.");
            return error;
        }
    }
}
'@

function New-Fixture([string] $path, [byte[]] $payload) {
    $file = [IO.FileStream]::new($path, [IO.FileMode]::CreateNew,
        [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $file.Write($payload, 0, $payload.Length) }
    finally { $file.Dispose() }
}

function Open-ReadLease([string] $path) {
    $opened = [SymulDiagnostics.ScratchFileLeaseNative]::OpenReadLease($path)
    if ($opened.Handle.IsInvalid) {
        $opened.Handle.Dispose()
        throw "Could not open the scratch reader (Win32 $($opened.Error))."
    }
    try {
        [IO.FileStream]::new($opened.Handle, [IO.FileAccess]::Read, 4096, $false)
    } catch {
        $opened.Handle.Dispose()
        throw
    }
}

function Snapshot-Handle([IO.FileStream] $stream, [int] $length) {
    if ($stream.Length -ne $length) { throw 'Unexpected scratch fixture byte length.' }
    $stream.Position = 0
    $bytes = [byte[]]::new($length)
    $stream.ReadExactly($bytes, 0, $length)
    if ($stream.ReadByte() -ne -1) { throw 'Scratch fixture length changed.' }
    [pscustomobject]@{
        Id = [SymulDiagnostics.ScratchFileLeaseNative]::ExactIdentity($stream.SafeFileHandle)
        Sha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
    }
}

function Snapshot-Path([string] $path, [int] $length) {
    $stream = Open-ReadLease $path
    try { Snapshot-Handle $stream $length }
    finally { $stream.Dispose() }
}

$scratch = $null
$held = $null
$original = $null
$alternate = $null
$result = $null
try {
    $scratch = [IO.Directory]::CreateTempSubdirectory('symul-file-lease-')
    Require-OrdinaryDirectory $scratch
    if ($scratch.Parent.FullName.TrimEnd([char]92) -ine $temp.FullName.TrimEnd([char]92)) {
        throw 'OS selected a different temp parent; refusing to operate on it.'
    }

    $original = Join-Path $scratch.FullName 'original.txt'
    $alternate = Join-Path $scratch.FullName 'replacement.txt'
    $bytes = [Text.Encoding]::UTF8.GetBytes("identical inert fixture contents")
    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
    New-Fixture $original $bytes
    New-Fixture $alternate $bytes
    $expectedReplacement = Snapshot-Path $alternate $bytes.Length

    $held = Open-ReadLease $original
    $initial = Snapshot-Handle $held $bytes.Length
    if ($initial.Id.Substring(0, 17) -cne $expectedReplacement.Id.Substring(0, 17) -or
        $initial.Id -ceq $expectedReplacement.Id -or $initial.Sha256 -cne $digest -or
        $expectedReplacement.Sha256 -cne $digest) {
        throw 'Control fixtures must begin as different file IDs on the same volume with the same bytes.'
    }

    $writeProbe = [SymulDiagnostics.ScratchFileLeaseNative]::OpenWriterWithoutTruncation($original)
    try {
        if (-not $writeProbe.Handle.IsInvalid -or $writeProbe.Error -ne 32) {
            throw "Expected write sharing violation while retained; observed Win32 $($writeProbe.Error)."
        }
        $writeDenied = $writeProbe.Error
    } finally { $writeProbe.Handle.Dispose() }

    $replaceDenied = [SymulDiagnostics.ScratchFileLeaseNative]::OrdinaryReplace($alternate, $original)
    # The later successful identical operation distinguishes a sharing refusal
    # from a fixed permissions or fixture problem. Unknown errors are not a pass.
    if ($replaceDenied -notin @(5, 32)) {
        throw "Expected ordinary move/replace refusal while retained; observed Win32 $replaceDenied."
    }
    $leaseAgain = Snapshot-Handle $held $bytes.Length
    $sameNameNow = Snapshot-Path $original $bytes.Length
    $sourceNow = Snapshot-Path $alternate $bytes.Length
    foreach ($observed in @($leaseAgain, $sameNameNow)) {
        if ($observed.Id -cne $initial.Id -or $observed.Sha256 -cne $initial.Sha256) {
            throw 'The retained handle and the fresh same-name handle must still identify the initial file.'
        }
    }
    if ($sourceNow.Id -cne $expectedReplacement.Id -or $sourceNow.Sha256 -cne $digest) {
        throw 'The failed replacement unexpectedly changed the replacement fixture.'
    }

    $held.Dispose()
    $held = $null

    $writeControl = [SymulDiagnostics.ScratchFileLeaseNative]::OpenWriterWithoutTruncation($original)
    try {
        if ($writeControl.Handle.IsInvalid) {
            throw "Same writer did not open after releasing the lease (Win32 $($writeControl.Error))."
        }
        $writer = [IO.FileStream]::new($writeControl.Handle, [IO.FileAccess]::Write, 4096, $false)
        try {
            $writer.Position = 0
            $writer.Write($bytes, 0, $bytes.Length)
            $writer.Flush()
        } finally { $writer.Dispose() }
    } finally { $writeControl.Handle.Dispose() }
    $sameAfterWrite = Snapshot-Path $original $bytes.Length
    if ($sameAfterWrite.Id -cne $initial.Id -or $sameAfterWrite.Sha256 -cne $digest) {
        throw 'Same-content write control did not preserve the initial identity and bytes.'
    }

    $replaceControl = [SymulDiagnostics.ScratchFileLeaseNative]::OrdinaryReplace($alternate, $original)
    if ($replaceControl -ne 0) {
        throw "Identical ordinary replacement did not succeed after closing handles (Win32 $replaceControl)."
    }
    $fresh = Snapshot-Path $original $bytes.Length
    if ($fresh.Id -cne $expectedReplacement.Id -or $fresh.Id -ceq $initial.Id -or
        $fresh.Sha256 -cne $digest -or [IO.File]::Exists($alternate)) {
        throw 'The same-name reopen did not reveal the expected different-ID/same-hash replacement.'
    }

    $result = [pscustomobject]@{
        Result = 'observed-on-this-scratch-volume-only'
        Windows = [Environment]::OSVersion.Version.ToString()
        FileSystem = $drive.DriveFormat
        WriteWhileRetainedWin32 = $writeDenied
        ReplaceWhileRetainedWin32 = $replaceDenied
        RetainedAndReopenedIdentityMatched = $true
        WriteAfterCloseSucceeded = $true
        ReplaceAfterCloseSucceeded = $true
        SamePathAndSha256ReferToDifferentId = $true
    }
} finally {
    if ($null -ne $held) { $held.Dispose() }
    if ($null -ne $scratch) {
        # Only known children of the new ordinary directory; never recurse.
        Require-OrdinaryDirectory $scratch
        if ($scratch.Parent.FullName.TrimEnd([char]92) -ine $temp.FullName.TrimEnd([char]92)) {
            throw 'Scratch parent changed; leaving it untouched.'
        }
        foreach ($known in @($original, $alternate)) {
            if ($known -and [IO.File]::Exists($known)) {
                if ([IO.File]::GetAttributes($known) -band [IO.FileAttributes]::ReparsePoint) {
                    throw 'Unexpected reparse point; leaving scratch untouched.'
                }
                [IO.File]::Delete($known)
            }
        }
        [IO.Directory]::Delete($scratch.FullName, $false)
    }
}

# Do not print raw volume serials, file identifiers, or private local paths.
$result
