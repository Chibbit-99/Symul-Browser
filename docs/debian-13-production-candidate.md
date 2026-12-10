# Debian 13 x86-64 production candidate

The Debian producer has its own workflow and artifact name
`debian13-x86-64-production-candidate`. The workflow for multi-platform
publication keeps its existing input and platform requirements. The Debian
bootstrap checks Debian 13 on x86-64 before installing. Ubuntu, Windows
and AppImage are outside this artifact. [Debian workflow][workflow]

## Build and acceptance

The manual workflow requires an exact 40-character commit at the current
`main` tip and an explicitly requested stable version. After validating
those inputs it requires independent review through the
`symul-debian13-candidate` GitHub environment. Configure that environment
with required reviewers, prevent self-review, and restrict it to
protected `main`. The workflow rejects absent reviewer protection before
requesting deployment approval. The producer has read-only repository
permissions. It uploads Actions artifacts after testing and has no
GitHub Releases step.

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
source SHA, target, toolchain and CEF pin. Its approval window is at most
seven days. PR runs exercise the same path and upload
`debian13-x86-64-rehearsal`; the signing scripts reject rehearsal receipts.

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

After a protected build passes, download its artifact to
`WORK_DIRECTORY/candidate/assets` and check the run ID, source commit,
version and receipt against the approved workflow run. The owner runs one
command on the machine that already controls the approved OpenPGP identity:

```sh
bash scripts/sign-debian-candidate-handoff.sh \
  /absolute/WORK_DIRECTORY APPROVED_PRIMARY_FINGERPRINT /absolute/new-handoff
```

Return the four generated files from `new-handoff`: the detached
signatures for `install.sh` and `SHA256SUMS`, the armored public key,
and its primary fingerprint. The private key stays on the signing
machine. Establish the approved fingerprint through the owner's
authenticated approval, independently of the public key file supplied to
verification. The signed manifest covers the browser payload and its
VM receipt. First-install users can verify the detached bootstrap
signature with the independently obtained release public key.

## Publisher dry run

The unsigned rehearsal verifies the exact inventory and VM receipt and
leaves the signer gate closed. The signed dry run requires the exact
protected artifact and both signatures:

```sh
bash scripts/debian-publisher-dry-run.sh /absolute/WORK_DIRECTORY --unsigned
bash scripts/debian-publisher-dry-run.sh /absolute/WORK_DIRECTORY --signed \
  /absolute/debian-release-public.asc APPROVED_PRIMARY_FINGERPRINT
```

For the signed run put the detached signatures alongside their files in
`candidate/assets`. The verifier checks the independent primary key pin,
both detached signatures, the artifact hashes, receipt scope and
expiration. The dry run creates no tag, release or deployment. A future
Debian-only publisher still needs its own approval and publication
authorization. Automatic update downloads remain disabled. [Dry-run script][dry-run]

[workflow]: ../.github/workflows/debian-installer-candidate.yml
[build]: ../scripts/build-debian-candidate.sh
[vm]: ../scripts/test-debian-candidate-vm.sh
[notices]: ../scripts/debian-candidate-notices.py
[cef-rs]: https://github.com/tauri-apps/cef-rs/tree/32107920c9e9a4ffcd30a8a9bd7243f40d875122
[dry-run]: ../scripts/debian-publisher-dry-run.sh
