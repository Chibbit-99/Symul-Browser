# Debian 13 x86-64 production candidate

The Debian producer has its own workflow and artifact name
`debian13-x86-64-production-candidate`. The workflow for multi-platform
publication keeps its existing input and platform requirements. The Debian
bootstrap checks Debian 13 on x86-64 before installing. Ubuntu, Windows
and AppImage are outside this artifact. [Debian workflow][workflow]

## Build and acceptance

The owner manually starts the candidate build from the exact `main` tip.
Record its full SHA independently of the artifact and enter it with the
stable version. The workflow fails if the dispatch ref or actual SHA
differs. The producer has read-only repository permissions and uploads
only an Actions artifact after the checks pass. Its only trigger
is manual dispatch.

For version `0.1.0`, run this from a shell authenticated to GitHub:

```sh
REPO=Chibbit-99/Symul-Browser
VERSION=0.1.0
APPROVED_MAIN_SHA=$(gh api "repos/$REPO/branches/main" --jq .commit.sha)
git fetch origin main
git show "$APPROVED_MAIN_SHA"
# After reviewing the change and recording the full SHA, dispatch the candidate.
gh workflow run debian-installer-candidate.yml --repo "$REPO" --ref main \
  -f source_commit="$APPROVED_MAIN_SHA" -f version="$VERSION"
gh run list --repo "$REPO" --workflow debian-installer-candidate.yml --branch main --event workflow_dispatch
```

The workflow checks out the exact commit, builds with Rust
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

Record `APPROVED_RUN_ID` from the successful manual Actions run page and
confirm that its commit matches the SHA recorded before dispatch. Use a
fresh absolute `WORK_DIRECTORY` if you want to inspect the artifact
locally.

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

The owner manually dispatches the draft staging workflow from `main`.
It checks the GitHub account, the successful Debian candidate workflow run,
and the recorded commit, run ID and version. It downloads the artifact by ID
from that run, verifies the ZIP against GitHub's recorded SHA-256, and
checks every manifest entry and the VM receipt. It requires an existing
Debian-specific tag pointing to the recorded commit. Only the owner creates
the tag. Creating a tag alone starts no Debian workflow.

```sh
TAG="v$VERSION-debian13-x64"
git tag "$TAG" "$APPROVED_MAIN_SHA"
git push origin "refs/tags/$TAG"

gh workflow run debian-installer-release.yml --repo "$REPO" --ref main \
  -f source_commit="$APPROVED_MAIN_SHA" -f candidate_run="$APPROVED_RUN_ID" -f version="$VERSION"
```

Wait for the draft staging job to report that all uploaded asset digests
match. If it fails after creating a draft, leave the draft unpublished.
Once the job passes, open the draft at the Debian-specific tag in GitHub
Releases, review the assets, and click **Publish release** yourself. To
check downloaded release assets with `sha256sum --strict --check SHA256SUMS`,
place the three notice files in `notices/` as listed in the manifest.
Use this repository's GitHub release as the source of the Debian assets
and their checksums.
Automatic update downloads remain disabled. [Draft staging workflow][release]

[workflow]: ../.github/workflows/debian-installer-candidate.yml
[build]: ../scripts/build-debian-candidate.sh
[vm]: ../scripts/test-debian-candidate-vm.sh
[notices]: ../scripts/debian-candidate-notices.py
[cef-rs]: https://github.com/tauri-apps/cef-rs/tree/32107920c9e9a4ffcd30a8a9bd7243f40d875122
[release]: ../.github/workflows/debian-installer-release.yml
