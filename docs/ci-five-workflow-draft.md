# GitHub Actions workflow migration

The migration started on a review branch at
`641357e628b08d57f35a2fea5024f28d0fce6897`. Its first commit removed all 22 old
definitions on the branch only. The next added five manual entry points and two
call-only helpers. This rollout enables automatic validation while keeping
publication owner-dispatched. The reusable files cannot be started directly.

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
signed normal-user browser evidence. The old `debian-installer-candidate.yml`
PR jobs are no longer directly runnable. Read-only release checks and the full
owner/manual run belong to **CI: Release**; neither can publish.

## Triggers and branch protection

- **CI: Linux** runs on every ordinary pull request targeting `main` and every
  push to `main` as before. The pinned dependency inventory remains manual
  opt-in on `main`.
- **CI: Windows** runs on pull requests to and pushes to `main` when its
  workflow, Cargo/toolchain inputs, core Rust source/tests, model crates,
  Windows/PE scripts, or Windows packaging change. Its historical CEF audit
  jobs remain manual opt-ins on `main`.
- **CI: Installer** runs on pull requests to and pushes to `main` when its
  workflow, browser/launcher/client source and build inputs, packaging, or
  installer/release test scripts change. The full-browser AppImage inspection
  remains manual opt-in on `main`.
- **CI: Release** is read-only. Automatic event jobs cannot enter the
  full owner/manual release-candidate assembly path; see the
  [release runbook](github-linux-universal-release.md#maintainers-verify-then-publish).
- **Publish release** stays owner-dispatched on `main`. Nothing in the PR or
  push workflows can invoke publication.

The migration alters the Linux, Windows, and Installer workflow files so each
of those checks is selected on the migration PR and the resulting main
push. The full release verification remains distinct from its staging jobs:
a staging-only result is not a complete owner dry run or permission to publish.

Confirm required check contexts and GitHub App identities with repository-admin
access; branch protection was not visible during preparation. A path-filtered
workflow must not be a blanket required check that remains pending when skipped.
The Linux aggregate `Ubuntu Rust and CEF launch` and the Windows `core` job
retain their old labels; Installer keeps its original job identifiers. Check
the new app/workflow context before retiring an existing required status.
Historical test/run links keep their original targets.

The default token for each read-only entry point is either read-only or
empty; no workflow inherits secrets. Only the final `publish` job has
`contents: write`, after the separate owner/main guard and completed
qualifier, and it preserves the original publisher script and existing
stable/prerelease integrity checks. Action references remain pinned.

## Evidence and open gates

- Static validation is not a native Linux/Windows result, a qualified installer
  or a release. Confirm exact migration PR jobs and the resulting main jobs,
  not older branch runs. A manual Workflow button becomes available only once
  its definition exists on the default branch.
- Windows guarded compile/link, inert diagnostics, and standard-account
  launcher fixture success do not establish a real Windows browser first
  boot, confinement, signing or release. Linux Server VM proof does not
  guarantee the stock graphical package-handler/authorization route or a
  post-install graphical reboot. No stable proof gate was relaxed.
- Integrate only over the landed [#351 Debian FUSE guest timeout correction](https://github.com/Chibbit-99/Symul-Browser/pull/351).
  Keep that script change intact. The known v0.0.2 owner run stopped in a normal Debian
  initramfs package trigger before AppImage launch. Never accept an
  extract-and-run surrogate, skip a target, or reuse another attempt's
  artifact to get around it. Run an expressly authorized clean verification
  before any real publish. GitHub reruns retain the original SHA; a
  corrected commit requires a new dispatch.
