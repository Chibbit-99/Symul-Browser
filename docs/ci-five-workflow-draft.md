# Draft: five GitHub Actions entry points

This is an isolated review branch, based on `641357e628b08d57f35a2fea5024f28d0fce6897`.
Its first commit removes all 22 old Actions definitions on this branch only.
The next commit proposes five manual entry points and two call-only helpers.
There are no push, PR, tag, schedule, workflow-run, or repository-dispatch
triggers. The reusable files cannot be started directly. This is not an
instruction to merge, run a workflow, or publish.

## Where the existing checks went

| New entry point | Old definitions and retained checks |
| --- | --- |
| **CI: Linux** (`ci-linux.yml`) | `foundation.yml` keeps one exact Rust/CEF build, all eight independent native browser shards, positive per-shard receipts, aggregate, pinned CEF and existing sandbox. `chrome.yml` and `portable.yml` keep their independent MSRV jobs. Linux halves of `layout-content.yml`, `library-model.yml`, `local-query.yml`, `bookmark-store.yml`, `history-journal.yml`, `update-policy.yml` and `windows-pe-audit.yml` retain their checked commands and pinned toolchains. `linux-desktop-cargo-inventory.yml` is a main-only, explicitly opted-in diagnostic. |
| **CI: Windows** (`ci-windows.yml`) | `windows-core.yml` and the Windows halves of the same seven dual-platform suites, including the inert PE tests. `windows-release-pe-audit.yml`, `windows-delay-link-audit.yml` and `windows-loader-abi-audit.yml` retain exact reviewed revisions, official CEF SDK inputs, and import/ABI/CRT checks as main-only opt-in diagnostics; the old Release input can legitimately fail the eager-import guard. |
| **CI: Installer** (`ci-installer.yml`) | `installer-candidate.yml`: Linux staged build, native installation checks for Ubuntu 22.04 / 24.04 / 26.04, managed package lifecycle and confinement on the latter two, guarded Windows x64 client compile/link and release staging dry run. `launcher-fixture.yml`: Linux isolated/offline launch, rollback, filesystem-sync fault, graphical desktop entry, plus the Windows asInvoker/manifest and actual disposable standard-account launcher fixtures. `appimage-inspection.yml` remains a distinct, explicitly opted-in main-only whole-browser inspection; it is not the launcher-only release image, and its optional extended-test setting cannot skip basic launch. |
| **CI: Release** (`ci-release.yml`) | `distribution-staging.yml` retains Ubuntu and Windows staging. The shared qualification from `debian-installer-candidate.yml` and `linux-universal-ubuntu.yml` builds a Debian test candidate, runs both managed Ubuntu package guests, qualifies the exact launcher-only FUSE-mounted AppImage in all three target guests, and checks source/notices and exact artifact/receipt assembly without publication. Its default full path requires an owner manual run on main; `staging_only` explicitly selects just the cross-platform staging checks. |
| **Publish release** (`publish-release.yml`) | On an owner manual run on main only, calls the same Linux qualification, then invokes the existing exact-input publisher; there is no Test mode here. The Test equivalent is **CI: Release**. Publication remains Linux-only. |

`release-qualify-linux.yml` and `release-ubuntu-managed.yml` are reusable
workflows, not additional entry points. The same-run, same-commit artifact identities and receipt verifiers remain
in place. Debian is bound to the exact producer output; the Ubuntu and
launcher artifacts are selected for the current attempt.
The Ubuntu helper stages test-channel packages for the read-only complete
manifest check, with the existing `~test` version and the same exact producer
and native witness constraints as prerelease. No draft, ref, tag, or release
write permission is available to either helper or to **CI: Release**.

### Parked: old signed installer publication

The only old definition not copied into a runnable or optional job is
[`installer-publish.yml`](https://github.com/Chibbit-99/Symul-Browser/blob/641357e628b08d57f35a2fea5024f28d0fce6897/.github/workflows/installer-publish.yml),
named **Publish approved installers**. It is a separate owner-approved,
signed-candidate route with Windows Authenticode validation and an
independent production artifact/review contract, not equivalent to Linux
universal publication. Do not restore it as a silent second publisher or
replace its signature checks with the unsigned candidate pipeline. Restore
it only after a separately reviewed Windows release design, approval and
signed normal-user browser evidence. The old automatic
`debian-installer-candidate.yml` pull-request lane is intentionally not
installed; the full owner/manual test path above is separate.

## Proposed later trigger and branch-protection changes (not implemented)

- **CI: Linux**: once authorized, restore Foundation’s every-PR-to-main and
  push-to-main coverage without a restrictive filter. Keep the inventory
  opt-in, or give its imported Cargo/lock/toolchain paths a separate main
  change condition. Do not cancel manual release work.
- **CI: Windows**: proposed PR/push on main for `Cargo.*`, `src/**`,
  `tests/**`, affected `crates/**`, Windows/PE scripts and packaging, and
  `ci-windows.yml`; preserve the original single-level source/test paths as
  a subset. Keep the three historical audits opt-in and main-only.
- **CI: Installer**: proposed PR/push on main for prior installer and
  launcher paths: `Cargo.*`, `src/linux.rs`, `src/linux/**`,
  `crates/symul-launcher/**`, `crates/symul-windows-client/**`,
  `scripts/*linux*`, `scripts/*windows*`, `scripts/*release*`,
  `scripts/*ubuntu-managed*`, `scripts/symul_managed_ubuntu_witness.py`,
  `packaging/linux/symul-ubuntu-*`, `packaging/windows/**`, and
  `ci-installer.yml`. Keep full-browser inspection manual opt-in.
- **CI: Release**: proposed automatic, read-only staging on release
  scripts/packaging, smoke harness, distribution docs, and these release
  workflow/helper changes. A future same-repository PR qualification must
  have a deliberate PR-only read-only guard and must never activate the
  owner/manual artifact assembler or writer. This draft adds neither PR
  path; prefer the manual path on main until explicitly approved.
- **Publish release**: stay owner-dispatched on main. Never trigger it by
  push, PR, tag, schedule, completion of another workflow, or a callback.

Before integrating, inspect existing required check contexts and GitHub
App identities with repository-admin access; the current branch protection
was not visible here. Do not drop a required security check or make a
workflow with a path filter a blanket required check that remains pending
on skipped changes. Keep old names until equivalent new statuses are
observed and map them deliberately: e.g. native
`Ubuntu Rust and CEF launch` retains its job label, old Windows `core`
becomes `windows-core`, and the signed installer publisher has no new
required publishing status. Migrating branch protection and switching
to automatic triggers are separate operator actions. Update the published
entry-point names and URLs in `docs/github-debian-release-quickstart.md`,
`docs/debian-13-production-candidate.md`, `docs/linux-development.md`,
`docs/linux-target-acceptance.md`, `docs/feature-claims.md`,
`docs/per-user-installer.md`, and `docs/production-installer-artifact.md`
when the manual draft is accepted. Do not rewrite historical workflow/run
citations into claims that the replacement jobs have already run.

The default token for each read-only entry point is either read-only or
empty; no workflow inherits secrets. Only the final `publish` job has
`contents: write`, after the separate owner/main guard and completed
qualifier, and it preserves the original publisher script and existing
stable/prerelease integrity checks. Action references remain pinned.

## Evidence and open gates

- This draft does not run Actions. Static validation checked strict YAML and
  trigger sets, local reusable calls and outputs, job DAGs and permissions,
  referenced checkout paths, transferred step bodies, and Bash/Python
  syntax. PowerShell was inspected as YAML but not compiled. These checks
  are not native Linux/Windows results, a qualified installer or a release.
  GitHub also requires a manually dispatched workflow to exist on the
  default branch before dispatch is available; do not merge just to run it.
- Windows guarded compile/link, inert diagnostics, and standard-account
  launcher fixture success do not establish a real Windows browser first
  boot, confinement, signing or release. Linux Server VM proof does not
  guarantee the stock graphical package-handler/authorization route or a
  post-install graphical reboot. No stable proof gate was relaxed.
- Before taking this branch toward main, bring in [#351's Debian FUSE guest
  timeout correction](https://github.com/Chibbit-99/Symul-Browser/pull/351)
  if it has landed. The known v0.0.2 owner run stopped in a normal Debian
  initramfs package trigger before AppImage launch. Never accept an
  extract-and-run surrogate, skip a target, or reuse another attempt's
  artifact to get around it. Run an expressly authorized clean verification
  before any real publish. GitHub reruns retain the original SHA; a
  corrected commit requires a new dispatch.
