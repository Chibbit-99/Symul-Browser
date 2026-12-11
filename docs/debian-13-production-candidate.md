# Debian 13 x86-64 production candidate

The Debian producer has its own workflow and artifact name
`debian13-x86-64-production-candidate`. The workflow for multi-platform
publication keeps its existing input and platform requirements. The Debian
bootstrap checks Debian 13 on x86-64 before installing. Ubuntu, Windows
and AppImage are outside this artifact. [Debian workflow][workflow]

## Build and acceptance

The repository owner starts the only Debian workflow manually from `main`.
Enter the stable-form version `X.Y.Z` (at most nine digits per number, no leading zeros) and select `test` (the default),
`release`, or `prerelease`. The workflow verifies the checked-out commit
against the dispatch SHA and records it on the run. No SHA, run ID or tag
is a workflow input. The build job has read-only repository permission
and uploads an Actions artifact after the checks pass. Test mode never runs
the release job. [Maintainer quickstart][quickstart]

The **Publish Release** workflow checks out the exact commit, builds with Rust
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

## Owner-only release

The owner authorizes publication by choosing `release` or `prerelease`
in the same workflow and clicking **Run workflow**. The write job
depends on the successful build/VM job and applies both original-actor
and triggering-actor owner checks. It downloads the artifact by the ID
emitted in that run, checks its API-recorded SHA-256 and exact commit,
and verifies all candidate files and the installed VM receipt again.

The workflow checks for a conflicting Debian tag or release. It stages a
draft named `v<version>-debian13-x64` at the exact tested commit, uploads
to that draft’s release ID, and verifies the complete remote list of
uploaded names, sizes and SHA-256 digests, the target commit, and the
selected prerelease status. Only then does it publish the same draft ID
and verify the remote tag and published release. The workflow never
pushes a tag separately and does not mark the Debian release as Latest.
GitHub's separate reads and write are not a transaction against another
administrator; do not edit or publish the draft, alter its assets, or
create the tag during the run. If a job fails after creating a draft or
the publish response is uncertain, inspect the exact release before
retrying. Do not publish an unverified draft.

To check downloaded release assets with `sha256sum --strict --check SHA256SUMS`,
place the three notice files in `notices/` as listed in the manifest.
Use this repository’s GitHub release as the source of the Debian assets
and their checksums. Automatic update downloads remain disabled.

[workflow]: ../.github/workflows/debian-installer-candidate.yml
[build]: ../scripts/build-debian-candidate.sh
[vm]: ../scripts/test-debian-candidate-vm.sh
[notices]: ../scripts/debian-candidate-notices.py
[cef-rs]: https://github.com/tauri-apps/cef-rs/tree/32107920c9e9a4ffcd30a8a9bd7243f40d875122
[quickstart]: github-debian-release-quickstart.md
