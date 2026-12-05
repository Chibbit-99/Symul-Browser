# Linux preview packaging

This is staging infrastructure, not a release or a system installer. It makes
a relocatable `.tar.gz` for the x86-64 Linux CEF developer preview, using one
already-built Symul executable and one already-reviewed CEF runtime. It does
not fetch files, strip or modify the runtime, run any bundled executable,
install dependencies, change permissions on the host, or upload anything.
Only the supplied release inputs are packed; no browser profile, SDK, Git
history, or recursively copied directory is included. System libraries and a
working Linux graphical session are still required.

## Prepare reviewed local inputs

Use a locked release build of the exact Symul source commit, the
`scripts/run-linux-preview.sh` from that checkout, and the flattened Linux
runtime from the pinned CEF minimal archive
`cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_linux64_minimal.tar.bz2`.
The pinned [cef-rs download job](https://github.com/tauri-apps/cef-rs/actions/runs/45964142721/job/140388680820)
and [CEF package source](https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/tools/make_distrib.py#L1486-L1545)
identify this distribution and its runtime layout. `archive.json` must
match the pinned name/type/catalog SHA-1; those labels alone do not bind the
extracted bytes or establish trust. Verify provenance before creating the
per-file SHA-256 receipt. Do not generate a fresh matching receipt for an
unreviewed bundle just to make this check pass.

Prepare a directory with the checkout's `LICENSE` as `Symul-LICENSE.txt`,
the official archive-root `LICENSE.txt` as `CEF-LICENSE.txt`, and reviewed
third-party Rust notices as `RUST-DEPENDENCIES.txt`. Include any additional
applicable upstream notices in that reviewed notice material. The packager
also carries the byte-exact runtime `CREDITS.html`. The
[cef-rs extraction code](https://github.com/tauri-apps/cef-rs/blob/32107920c9e9a4ffcd30a8a9bd7243f40d875122/download-cef/src/lib.rs#L525-L562)
keeps `CREDITS.html` but discards the unpacked archive root; obtain the
matching untouched CEF license during controlled intake, not from a different
runtime. The presence of files with these names does not certify licensing.

The small, reviewed receipt is a JSON object with exactly these keys:

| Key | Value |
| --- | --- |
| `schema` | `1` |
| `version` | Short preview version, e.g. `0.1.0-preview.1` |
| `source_commit` | Full 40-character lowercase Git commit |
| `source_date_epoch` | Integer Unix timestamp of the source commit |
| `app_sha256`, `launcher_sha256` | SHA-256 of the locked build and verified launcher |
| `runtime` | Relative path to SHA-256 map for the reviewed CEF files below |
| `notices` | Map of the three exact notice filenames above to their SHA-256 digests |

Required runtime keys: `archive.json`, `CREDITS.html`, `libcef.so`,
`chrome-sandbox`, `libvk_swiftshader.so`, `libvulkan.so.1`,
`vk_swiftshader_icd.json`, `v8_context_snapshot.bin`,
`chrome_100_percent.pak`, `chrome_200_percent.pak`, `resources.pak`,
`icudtl.dat`, and `locales/en-US.pak`. Include the other reviewed
`locales/<locale>.pak` entries intended for the target and `libminigbm.so` only
if the verified pinned package contains it. Extra input files are never
copied. Source links, hard links, shared writable paths and special modes
are rejected for selected inputs. The exact trusted receipt must be kept
with candidate build evidence; it is not a signature.

## Stage and check

From an ordinary non-root Linux x86-64 account using Python 3.10+, make one
separate private, existing directory for output. Use explicit absolute paths
with no traversal or symlink components. Pass files owned by the build user.

```sh
/usr/bin/python3 -I scripts/package-linux-preview.py \
  --receipt /absolute/reviewed/receipt.json \
  --binary /absolute/target/release/symul \
  --launcher /absolute/checkout/scripts/run-linux-preview.sh \
  --runtime /absolute/flattened/cef-runtime \
  --notices /absolute/reviewed/notices \
  --output-dir /absolute/output
```

The script prints a standard `sha256sum` line for the finished archive.
Existing output is never replaced. The internal `MANIFEST.json` records the
source commit, CEF catalog ID, normalized modes and per-file byte counts and
SHA-256 values. For the same input bytes, receipt and Python/zlib toolchain,
sorted members, fixed uid/gid/modes and the recorded source timestamp produce
repeatable outputs. This is not a reproducible-build or signed-origin claim.

The staged payload's `chrome-sandbox` is not setuid; no wrapper disables the
sandbox or substitutes another runtime. A successful host must support the
current preview's sandbox and system requirements. Once the candidate's
checksum and origin are independently trusted, extract without preserving
archive ownership into an ordinary user's own trusted path, then use the
same staged `run-linux-preview.sh --check /absolute/extracted/symul
/absolute/extracted/cef`. That preflight does not run the browser. Remove
`--check` only for a separately approved test or manual launch. See
[Linux development](linux-development.md) for the current host constraints.

Test the packager itself with inert synthetic ELF headers and fixtures:

```sh
/usr/bin/python3 -I scripts/test-package-linux-preview.py -v
```

## Evidence before distribution

- Run the real packaging step with the already-reviewed pinned inputs,
  verify the archive checksum and every manifest entry after extraction,
  and run the full sandboxed Ubuntu Xvfb loopback smoke from the extracted
  path, not a build tree. Verify the destination Ubuntu and Debian versions
  separately as an ordinary user; report explicit system dependencies and
  archive size. No such compatibility or install claim comes from the fake
  structural fixture.
- A `.deb` is a separate deliverable. Use reviewed offline package staging,
  distro-specific shared-library dependency analysis (see
  [Debian policy](https://www.debian.org/doc/debian-policy/ch-sharedlibs.html)),
  package copyright/metadata and a launcher intentionally verified for
  root-owned installed resources while running the browser as the user. The
  current portable launcher intentionally expects user-owned files. Verify
  real install, menu launch, normal close, and clean removal on disposable
  target systems before calling a `.deb` usable.
- An AppImage requires a reviewed AppDir/toolchain and exact X11/CEF sandbox
  behavior on both the older supported host and target Debian/Ubuntu. The
  [AppImage portability guidance](https://docs.appimage.org/introduction/concepts.html)
  and [FUSE requirements](https://docs.appimage.org/user-guide/troubleshooting/fuse.html)
  apply; extraction-only success is not mounted AppImage success. Do not
  weaken CEF sandbox settings to make an image launch.
- Release requires completed licensing and trust review and explicit approval.
  CI artifacts, a checksum and this documentation are not publication.
