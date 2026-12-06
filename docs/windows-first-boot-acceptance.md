# Windows first-boot acceptance

**Not ready.** This checklist does not authorize signing, installation, runtime
execution, or a release. The normal desktop entry point is Linux-only. The
[Windows distribution gate](windows-distribution.md), the [inert MSVC link
audit](https://github.com/Chibbit-99/Symul-Browser/pull/133), and the
[synthetic receipt fixture](release-candidate-receipt-fixture.md) do not prove
a Windows first boot.

## 1. Agree to verify one exact candidate

- The owner approves a publicly trusted Symul publisher identity and verification
  of one candidate privately. Record the expected primary certificate
  fingerprint from an independent source, not from supplied files. Key custody
  stays with the owner or their authorized signing operator, outside this
  repository, CI, and logs. Do not assume a new certificate must be purchased.
- Record the source commit, locked toolchain, SDK and signed runtime archive
  identities, Windows build and x64 Release target, API and sandbox ABI pins,
  and post-signing SHA-256 of the actual app bootstrap, client DLL, and adjacent
  SDK `chrome_elf.dll`. The inert preview DLL is not the functional client.
- On a clean Windows verifier under the normal Authenticode policy, verify
  the actual **embedded** signatures on all three app-local binaries, their
  independently approved primary signer, chain, and timestamp. An expected
  certificate fingerprint is not a file hash, and a matching fingerprint is
  not proof of a valid chain. Missing evidence, warnings, or unresolved trust fail
  the gate. Do not install test roots or import a supplied private key.
  [Microsoft SignTool verification][signtool] supports embedded verification;
  do not use catalog search for this check. [Get-AuthenticodeSignature][ps-signature]
  prefers a catalog when both types exist and is not sufficient to identify the
  embedded primary signer. The pinned [CEF signing guide][cef-signing] requires
  the bootstrap and adjacent elf to share a certificate and calls for signing
  the client under the application identity as well.

## 2. Verify the separate managed runtime and its selection

- Authenticate the exact pinned managed Windows x64 Release archive separately
  from the SDK. Verify the expected vendor catalog signer and every shipped
  covered member before staging. Independently verify the actual embedded
  `libcef.dll` signature and expected signer under the selected loader policy.
  Neither the app-local certificate nor the managed catalog is authority for
  the other.
- Before launch is considered, review the protected deployment layout, runtime
  path and identity, dependency resolution, and how the browser and renderer
  reject missing or unproven selections. Require positive evidence for the
  expected runtime path and bytes in both processes. Do not permit unchecked
  paths, an ambient installation or search fallback, or an unproven child path.
- The [pinned CEF installer rules][cef-selection] only check that a bundled
  catalog file exists at runtime; they do not verify its signature or members
  there. An eligible installed runtime can win a same-version tie, and if no
  primary candidate qualifies the installer can try the CDN. A bundled path,
  matching version, or disabled explicit installer commands does not by itself
  prove exact selection or offline behavior. An unexpected path, stale
  selection, or unverifiable dependency is a stop, not a reason to turn off
  the bootstrap or sandbox checks.

## 3. Observe one ordinary sandboxed first boot

- Separately approve execution on a clean, disposable Windows x64 environment
  using a standard account and fresh profile. Deny non-loopback egress in the
  test environment before launch; use only a synthetic loopback page. No
  shared CEF store, browser account, external URLs, custom test roots, downloads,
  updates, elevation, or sandbox-disabling flags. Authenticode and
  revocation evidence belongs to the earlier verification, not an attempted
  network exception during first boot.
- Record the exact app and runtime hashes and host build. Observe the native
  window, expected synthetic page and navigation, the actual renderer spawned
  by this launch, and orderly shutdown of that process tree. Correlate the
  renderer process with the reviewed bootstrap and runtime, and capture
  independent OS evidence that the renderer has the expected restricted
  policy for this build. Document the expected policy and observation method
  before running. Window paint, a process name, a sandbox-info pointer, a
  single token field, or an exit code alone does not establish isolation.
  The [pinned CEF sandbox contract][cef-sandbox] describes the shared executable
  and sandbox-info requirements.
- If any signer, runtime, renderer, test isolation, or shutdown witness is
  missing or ambiguous, record the first unmet gate. Do not mark first boot
  verified.

A passing first boot covers only the observed candidate and host. Installer
signing and ordinary-account install, launch, uninstall, profile preservation,
complete notices, and owner-approved publication remain separate gates in
[Windows distribution](windows-distribution.md).

[signtool]: https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool
[ps-signature]: https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.security/get-authenticodesignature
[cef-signing]: https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/docs/code_signing.md#windows
[cef-selection]: https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/libcef_dll/bootstrap/installer/README.md#version-selection
[cef-sandbox]: https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/docs/sandbox_setup.md#windows
