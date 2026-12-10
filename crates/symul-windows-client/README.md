# Windows x64 client candidate

The candidate client DLL reuses the Windows Views diagnostic and the shared
Symul window ownership and CEF shutdown logic. `RunWinMain` is the entry
from the pinned CEF Release bootstrap. It admits the fixed app-local layout
and pinned bundled runtime before calling CEF. It forwards the bootstrap's
sandbox object to both dispatch and initialization. The installed launcher selects a profile generation under
`%LOCALAPPDATA%\Symul\profiles` and authenticates the browser's readiness
over its per-launch named pipe. A direct diagnostic launch has a separate
default profile and the loopback first-boot fixture uses a fresh profile. This candidate still requires native Windows verification.

## Build and stage privately

Use a disposable Windows 11 x64 VM, an x64 Visual Studio developer shell,
MSVC and the Windows SDK (`rc`, `mt`, `signtool`), LLVM `clang-cl`, CMake,
Ninja, Rust 1.100.1, and Python 3.14. Use a clean snapshot, an interactive
standard account with UAC enabled, and a private way to copy the source and
read back logs. The VM operator must allow temporary test certificate trust
and be able to revert the snapshot. Block non-loopback traffic during the
browser launch, after tool and artifact intake and signature verification.

From the repository root, stage the SDK with
`python scripts/stage-windows-cef-sdk.py <fresh-absolute-directory>`. Set
`CEF_PATH` to that directory and `SYMUL_BUILD_COMMIT` to the exact source commit. Set `SYMUL_WINDOWS_PUBLISHER_SHA1` to the
independently recorded uppercase fingerprint of the approved test certificate
and `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS` to
`-C target-feature=+crt-static`. Build from the developer shell:

```powershell
cargo +1.100.1 build --locked --release --target x86_64-pc-windows-msvc `
  --manifest-path crates/symul-windows-client/Cargo.toml
```

A `typecheck` feature is available for `cargo check` from Linux. It omits the
Windows bridge, resource compilation, and final linking from that check.

Use a fresh ordinary per-user directory for one build. Copy the verified SDK
`bootstrap.exe` as `SymulBrowser.exe`, the adjacent SDK `chrome_elf.dll`, and
the newly linked `symul_windows_client.dll` as `SymulBrowser.dll`. Extract the
separate official signed CEF managed archive into `cef/` with its
`cef_version.json`, `catalog.cat`, and `Release/` directory at that level.
The archive SHA-256 is
`af0b2771a4e119a477047e5c920eb858ce0cc691dd75b8020a9ce1ff5159a40a`.
Check the exact client DLL with
`python scripts/windows-pe-import-audit.py <dll>` and require a delayed
`libcef.dll` descriptor with no eager import before staging. Check the
bootstrap's embedded executable manifest with `mt.exe` before signing. If
its requested execution level differs, preserve the other manifest entries
when setting `level="asInvoker"` and `uiAccess="false"`.

A test operator may generate a free, nonexportable self-signed code-signing
certificate inside the approved VM. Provision trust only in that VM, and
sign the final app-local bootstrap, DLL and `chrome_elf.dll` with that one
certificate. Preserve the vendor-signed managed runtime bytes and catalog.
Once all builds and verification inputs are present, run from the standard
account:

```powershell
python scripts/test-windows-sandboxed-client.py --approved-isolated-vm `
  --bundle <staged-directory> --managed-archive <signed-runtime.tar.xz> `
  --publisher-thumbprint <test-certificate-thumbprint>
```

The test checks embedded Authenticode, the exact managed archive, the
bootstrap manifest, local page execution, process ownership, loaded CEF
identity and renderer token/job observations. It also checks normal window
close. Restore the VM snapshot after testing. Public signing and distribution
use the separate [Windows first-boot acceptance](../../docs/windows-first-boot-acceptance.md)
and [distribution](../../docs/windows-distribution.md) requirements.
