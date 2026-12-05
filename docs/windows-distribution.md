# Windows distribution gate

**Status: synthetic layout only. No Windows installer or supported native Windows launch.**

The Windows core workflow runs portable Rust tests. [PR #19 and its Windows
CI](https://github.com/Chibbit-99/Symul-Browser/pull/19) cover an isolated MSVC
x64 preview DLL and the exported five-argument RunWinMain entry point. PE
inspection did not load the DLL. Main's normal desktop entry point is Linux
only. An export, the authenticated managed CEF distribution and a usable
sandboxed Windows browser are three different things.

## Run the layout fixture

From the repository root, use Python 3.10+ and a new output directory under
private runner scratch. For example, in PowerShell:

    python scripts/test-package-windows-preview.py
    python scripts/package-windows-preview.py --output "$env:RUNNER_TEMP/symul-windows-layout"

The script creates only explicitly named .fixture.txt slots and a
layout-receipt.json. The paths describe a proposed app-local payload and
separate, bundled CEF tree. They are examples, not an exhaustive CEF file
list. There is no binary input, download, signing, extraction, installer
backend, privilege request or executable output. It never overwrites a
previous result. A partial output without the receipt is not valid. In CI
retain, at most, the synthetic receipt as an internal job artifact, not a
distribution or a GitHub Release asset. Supplying --mode installer exits
nonzero before touching the requested output. There is intentionally no CI
flag, environment variable, or editable receipt that can enable it.

## Pinned runtime and separate app-local identity

The previous Windows managed-runtime inspection used the official x64 signed
CEF Release distribution cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_windows64_signed.tar.xz
with SHA-256 af0b2771a4e119a477047e5c920eb858ce0cc691dd75b8020a9ce1ff5159a40a.
The pin in this fixture is a reference, **not** a fresh hash/signature check.
This managed runtime was authenticated separately; the inspected archive did
not supply a bootstrap accepted for the app-local launch. Do not substitute the
minimal SDK archive used for the isolated compile job.

Use the [pinned CEF sandbox setup](https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/docs/sandbox_setup.md),
[installer integration](https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/libcef_dll/bootstrap/installer/README.md)
and [code-signing guidance](https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/docs/code_signing.md)
for the matching Release bootstrap and client configuration. In particular,
the bootstrap and its adjacent app-local chrome_elf.dll must have the same
approved primary certificate. The managed archive's catalog does not prove
that pairing or authenticate the Symul client. A bundled catalog's presence is
not a substitute for cryptographically verifying the catalog and every
shipped, covered member before distribution.

## Before enabling a real installer job

All items must have evidence for the **same** target, source SHA, CEF pin,
application bytes and installer candidate:

1. Build a functional Windows x64 native client in a locked Release build.
   Pin the compiler/toolchain, exact compatible CEF/Chromium versions, sandbox
   ABI, bootstrap provenance, and expected signing identities. Verify PE
   architecture, supported app-local layout and needed exports without loading
   the files in the packaging job. Do not treat the current preview DLL as the
   production client.
2. Verify the archive byte hash, the Windows-valid catalog with its expected
   publisher identity, and all covered shipping files from an independently
   approved offline input. Verify the embedded signatures and intended
   certificate identity of the exact separate app-local bootstrap and
   chrome_elf.dll, verify their signer equality, and authenticate the exact
   client DLL. Consult [Microsoft SignTool verification](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool).
   Do not modify covered runtime files or use test roots, unchecked runtime
   paths, different unsigned bootstraps or disabled sandbox flags to pass.
3. Prove ordinary non-admin Windows launch with the approved files while
   sandboxed. On a clean host, use a disposable profile and a synthetic
   loopback page. Observe a native window, a genuine renderer/subprocess with
   the expected sandbox policy, navigation and normal shutdown. A process
   exit code, compile-only inspection or successful UI paint alone does not
   prove renderer isolation. Keep proof tied to the exact binary hashes.
4. Verify complete payload and license inventory, including CEF license and
   Chromium/third-party credits; keep app and third-party notices distinct.
   Build from approved already-staged inputs (no surprise download during
   packaging), sign the enclosing installer, and verify install, launch and
   uninstall on a clean ordinary Windows account. Test that it neither
   overwrites other installations nor silently removes the user's profile.
   Verify final installer SHA-256 after signing and again before any upload.
5. Reserve dist/windows/Symul-<version>-windows-x64-setup.exe for that future,
   signed installer only. Keep input hashes, source SHA, CEF version, signer
   identity, test run and notice inventory in a release receipt; store key
   material outside the build, repository and logs. Use an explicitly
   approved release step only after the receipts pass. Nothing in the preview
   publishes, deploys, tags, or creates a Release.
