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
only an unsigned Actions artifact after the checks pass. Its only trigger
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
source SHA, target, toolchain and CEF pin. Its signing window is at most
seven days. The signing scripts reject rehearsal receipts.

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

## Owner signing handoff

Record `APPROVED_RUN_ID` from the successful manual Actions run page and
confirm that its commit matches the SHA recorded before dispatch. Use a
fresh absolute `WORK_DIRECTORY`. Download the artifact and sign from a
checkout of the recorded commit on the machine that holds the owner's
OpenPGP key. Set `APPROVED_PRIMARY_FINGERPRINT` from the owner's key and
choose an absolute `NEW_HANDOFF_DIRECTORY` that does not exist yet.

```sh
gh run watch "$APPROVED_RUN_ID" --repo "$REPO" --exit-status
gh run download "$APPROVED_RUN_ID" --repo "$REPO" \
  --name debian13-x86-64-production-candidate \
  --dir "$WORK_DIRECTORY/candidate/assets"
bash scripts/sign-debian-candidate-handoff.sh \
  "$WORK_DIRECTORY" "$APPROVED_MAIN_SHA" "$APPROVED_RUN_ID" "$VERSION" \
  "$APPROVED_PRIMARY_FINGERPRINT" "$NEW_HANDOFF_DIRECTORY"
```

The handoff contains two detached signatures, the armored public key
and its primary fingerprint. The private key stays on the signing machine.
The signed manifest covers the browser payload and its VM receipt.
First-install users can verify the detached bootstrap signature with the
independently obtained release public key.

## Publisher dry run

The signed dry run requires the exact manual candidate, the independently
recorded commit, run ID and version, both signatures, and the pinned
primary fingerprint.

```sh
cp "$NEW_HANDOFF_DIRECTORY/install.sh.asc" "$NEW_HANDOFF_DIRECTORY/SHA256SUMS.asc" \
  "$WORK_DIRECTORY/candidate/assets/"
bash scripts/debian-publisher-dry-run.sh "$WORK_DIRECTORY" --signed \
  "$APPROVED_MAIN_SHA" "$APPROVED_RUN_ID" "$VERSION" \
  "$NEW_HANDOFF_DIRECTORY/debian-release-public.asc" "$APPROVED_PRIMARY_FINGERPRINT"
```

The dry run verifies the signatures, manifest hashes, VM receipt, and
expiry. [Dry-run script][dry-run]

## Owner-only release

When ready to release, the owner pins the independently checked public
fingerprint as a repository Actions variable. The owner creates the
Debian-specific tag at the recorded commit and manually dispatches the
draft staging workflow. The workflow checks the GitHub account on the
dispatch, the successful Debian candidate run and source SHA, both
signatures, and the tag target. It never publishes the draft. Creating a
tag alone starts no Debian workflow.

```sh
gh variable set SYMUL_DEBIAN_RELEASE_FINGERPRINT --repo "$REPO" \
  --body "$APPROVED_PRIMARY_FINGERPRINT"
TAG="v$VERSION-debian13-x64"
git tag "$TAG" "$APPROVED_MAIN_SHA"
git push origin "refs/tags/$TAG"

gh workflow run debian-installer-release.yml --repo "$REPO" --ref main \
  -f source_commit="$APPROVED_MAIN_SHA" -f candidate_run="$APPROVED_RUN_ID" -f version="$VERSION" \
  -f "public_key=$(base64 -w0 "$NEW_HANDOFF_DIRECTORY/debian-release-public.asc")" \
  -f "installer_signature=$(base64 -w0 "$NEW_HANDOFF_DIRECTORY/install.sh.asc")" \
  -f "manifest_signature=$(base64 -w0 "$NEW_HANDOFF_DIRECTORY/SHA256SUMS.asc")"
```

Wait for the draft staging job to report that all uploaded asset digests
match. If it fails after creating a draft, leave the draft unpublished.
Once the job passes, open the draft at the Debian-specific tag in GitHub
Releases, review the assets, and click **Publish release** yourself. To
check downloaded release assets with `sha256sum --strict --check SHA256SUMS`,
place the three notice files in `notices/` as listed in the manifest.
Automatic update downloads remain disabled. [Draft staging workflow][release]

[workflow]: ../.github/workflows/debian-installer-candidate.yml
[build]: ../scripts/build-debian-candidate.sh
[vm]: ../scripts/test-debian-candidate-vm.sh
[notices]: ../scripts/debian-candidate-notices.py
[cef-rs]: https://github.com/tauri-apps/cef-rs/tree/32107920c9e9a4ffcd30a8a9bd7243f40d875122
[dry-run]: ../scripts/debian-publisher-dry-run.sh
[release]: ../.github/workflows/debian-installer-release.yml
