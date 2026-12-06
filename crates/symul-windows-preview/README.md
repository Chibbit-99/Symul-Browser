# Symul Windows compile-only preview

This standalone crate proposes only a Windows x64 MSVC client DLL. It is not the
Symul desktop application and does not clear Windows launch, installation, signing
or publishing. Do not load the DLL in CI or use it as a browser.

The [CEF 158.0.6 header](https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/include/cef_sandbox_win.h#L98-L107)
specifies the five-argument `RunWinMain` ABI, including mutable UTF-16 command
line and an opaque version-info pointer. The crate rejects a null sandbox pointer
and uses the same pointer for helper dispatch and browser initialization. It
does not initialize CEF as the browser process after helper dispatch returns a
helper exit code. No sandbox bypass or alternate subprocess executable is wired.
The [matching cef-rs sources](https://github.com/tauri-apps/cef-rs/tree/32107920c9e9a4ffcd30a8a9bd7243f40d875122)
are the reference for Rust types, not the obsolete four-parameter example ABI.

An explicitly approved, isolated future smoke test could pass only
`--symul-fixture-port=<1024–65535>`, serving static HTML from
`127.0.0.1:<port>/symul-windows-preview` without redirects, external resources
or user data. The code creates an ephemeral profile, requests one native preview
window, disables page JavaScript and pop-ups, and limits client-handled requests
to the literal loopback fixture. These request callbacks are not a Chromium
network sandbox; any future smoke must enforce its own egress isolation. A real
smoke would need verified app-local identities, the expected loopback request,
observable window/renderer sandbox evidence and a clean native close. It is not
part of this compile check.

For a future compile-only job: resolve and lock the standalone dependencies,
require the exact `cef` and `cef-dll-sys` package version
`158.0.0+158.0.6`, and use only the independently pinned matching Windows x64
SDK. The pinned `cef-dll-sys` build script can download on an invalid SDK path;
verify the pre-staged SDK and its metadata first and block unplanned network
fallback. The managed runtime catalog does not attest the SDK import library
or the app-local launcher. Build the cdylib for `x86_64-pc-windows-msvc` without
running it, then inspect the PE machine type and export table for the exact
`RunWinMain` symbol with a trusted tool such as `dumpbin`.
Artifact publishing and any actual CEF process are excluded.
