# Debian 13 x86-64 production candidate

The Debian producer runs inside [CI: Release][ci-release] or [Publish release][publish]
and retains the artifact name `debian13-x86-64-production-candidate`.
The Debian bootstrap checks Debian 13 on x86-64 before installing. Ubuntu,
Windows and the launcher-only AppImage are not part of this Debian artifact.

## Build and acceptance

For a read-only candidate, the repository owner runs **CI: Release** on `main`,
enters `X.Y.Z` (at most nine digits per number, no leading zeros), and leaves
`staging_only` off. Only the owner uses **Publish release** on `main` for
the separate `release` or `prerelease` modes. Both paths bind the build to the
dispatch SHA; neither requires a SHA, run ID or tag as an input. The
Debian producer has read-only repository permission. [Universal guide][quickstart]

The shared workflow checks out the exact commit, builds with Rust
`1.100.1 (20ddd0171 2026-11-25)`, and requires the checked-in SHA-256 of
the CEF archive and independently pinned CEF license and credits.
The historical browser baseline is
`d7ad0685dc3f55275d23abb78ad4909765c69ecb`. The baseline and candidate
use the same launcher bytes. A clean QEMU guest boots the pinned Debian
13 image and makes a fresh ordinary account with no supplementary groups.
Only guest dependency provisioning uses the separate administrator.
The test records AppArmor and user namespace state and performs a fresh
installation of the exact candidate in one disposable profile. It checks
the desktop entry, JavaScript execution, seccomp restrictions, cookie
persistence, and uninstall. In another disposable profile it installs the
baseline and tests successful upgrade, rejected and interrupted trials,
retention after an activated browser crashes, explicit rollback into a
profile copy, and profile-preserving uninstall. [Build script][build] · [VM script][vm]

Each artifact contains `install.sh`, `symul-launcher`, the versioned
browser archive, external copies of the reviewed notices, `build.json`,
`debian13-vm.log`, `debian13-vm.json`, and `SHA256SUMS`. The VM
receipt binds the installer, bundle, launcher and notices to the same
hashes verified inside the guest. The final manifest also covers the
build and VM records. The artifact includes its producer run, version,
source SHA, target, toolchain and CEF pin. Draft staging requires a candidate
from a manual build within the seven-day receipt window.

## Notice review

The Linux archive carries the repository Apache 2.0 license, the pinned
CEF license, the exact `cef/CREDITS.html`, and a generated
`RUST-DEPENDENCIES.txt`. The Rust notice generator joins the locked normal
Cargo graphs for the browser and launcher, including macros. The reviewed
license expressions cover MIT, Apache 2.0, Unlicense, Unicode 3.0 and
the LLVM exception where specified. It copies the distributed license
and notice text and fails on a new expression or missing text.

The two CEF Rust crates omit their license files from their registry
archives. Their crate source records point to cef-rs revision
`32107920c9e9a4ffcd30a8a9bd7243f40d875122`. The generator checks that
revision and includes the upstream MIT and Apache 2.0 texts copied from
it. It also includes the pinned Rust standard library copyright report and
license texts. Debian supplies the system libraries separately. [CEF Rust source][cef-rs] · [Notice generator][notices]

## Verify the candidate

Use the successful Actions run’s ID, tested SHA, and version only if
you want to verify a download independently. These are not inputs to
the workflow. Use a fresh absolute `WORK_DIRECTORY`. On a rebuilt
attempt, download the artifact name shown on that run (it may carry an
attempt suffix).

```sh
gh run watch "$APPROVED_RUN_ID" --repo "$REPO" --exit-status
gh run download "$APPROVED_RUN_ID" --repo "$REPO" \
  --name debian13-x86-64-production-candidate \
  --dir "$WORK_DIRECTORY/candidate/assets"
python3 -BI scripts/debian-candidate-receipt.py check --work "$WORK_DIRECTORY" \
  --require-approved --commit "$APPROVED_MAIN_SHA" --producer-run "$APPROVED_RUN_ID" \
  --version "$VERSION"
```

## Historical Debian-only publication

The [historical Debian-only workflow][historical] is no longer active. It
verified the exact Debian candidate and installed guest receipt before
staging `v<version>-debian13-x64`. It checked the uploaded names, sizes,
digests, commit and prerelease status before publishing the same draft.
It never pushed a tag separately or marked a Debian release as Latest.

For future Linux releases, use [Publish release][publish] and the
[universal guide][quickstart]. Do not retarget or publish an unverified
historical draft.

To check downloaded release assets with `sha256sum --strict --check SHA256SUMS`,
place the three notice files in `notices/` as listed in the manifest.
Use this repository’s GitHub release as the source of the Debian assets
and their checksums. Automatic update downloads remain disabled.

[ci-release]: ../.github/workflows/ci-release.yml
[publish]: ../.github/workflows/publish-release.yml
[historical]: https://github.com/Chibbit-99/Symul-Browser/blob/9017aa8472742b70275e3ae57e198462016cbe65/.github/workflows/debian-installer-candidate.yml
[build]: ../scripts/build-debian-candidate.sh
[vm]: ../scripts/test-debian-candidate-vm.sh
[notices]: ../scripts/debian-candidate-notices.py
[cef-rs]: https://github.com/tauri-apps/cef-rs/tree/32107920c9e9a4ffcd30a8a9bd7243f40d875122
[quickstart]: github-linux-universal-release.md#maintainers-verify-then-publish
