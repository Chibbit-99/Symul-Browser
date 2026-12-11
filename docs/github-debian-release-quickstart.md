# Debian 13 releases: maintainer quickstart

Use this guide for the **Debian 13 x86-64** per-user installer only. GitHub Actions builds and tests it; the repository owner decides what to publish and clicks **Publish release** personally. No signing key, second reviewer, or automatic update is needed for this manual route. Do not use the separate all-platform publishing workflow for this Debian release.

## Build and test without publishing

1. In [Symul’s repository](https://github.com/Chibbit-99/Symul-Browser), select `main` on the **Code** tab. Open its latest commit and copy the **full 40-character SHA**. Record the version you intend to test, for example `0.1.0`.
2. Open **Actions → [Debian 13 installer candidate](https://github.com/Chibbit-99/Symul-Browser/actions/workflows/debian-installer-candidate.yml) → Run workflow**. Select `main`; enter that SHA for `source_commit` and the version for `version`. If `main` moved before the run started, review the new SHA and start a new candidate only if that is the revision you intend to test.
3. Wait for the run to pass. On the run’s summary, confirm the commit, record the number at the end of `/actions/runs/…`, and download **`debian13-x86-64-production-candidate`** from **Artifacts**. Use the exact successful manual run, not an older rehearsal or an artifact from another branch.
4. Unzip it and follow the [README install quickstart](../README.md#installation-quickstart-debian-13-x86-64) on Debian 13 x86-64. For an internal test, stop here. You do not need a Git tag, a draft, or a GitHub Release.

## Stage a public release or prerelease

1. Keep the successful run ID, exact source SHA, and version from the previous section. The draft workflow requires an **existing** version tag at that exact tested SHA. The workflow does not create this tag. Do not publish an empty release just to create one.
2. If the tag does not already exist, the owner creates it with Git from a clone of Symul. This is the one terminal step; the build, draft staging, and final publication are in the GitHub UI. In Git Bash or a Bash shell:

   ```bash
   SHA=PASTE_THE_FULL_TESTED_COMMIT_SHA
   VERSION=0.1.0 # Use the same version as the candidate.
   TAG="v$VERSION-debian13-x64"
   git fetch origin main &&
     git merge-base --is-ancestor "$SHA" origin/main &&
     git tag "$TAG" "$SHA" &&
     git push origin "refs/tags/$TAG"
   ```

   If the version tag already exists, check that it points to the tested commit. If it points elsewhere, stop; do not move or force-push it. Use a new version and build a matching candidate instead.
3. Open **Actions → [Stage owner-approved Debian installer release](https://github.com/Chibbit-99/Symul-Browser/actions/workflows/debian-installer-release.yml) → Run workflow**. Select `main`. Enter the tested SHA in `source_commit`, the successful run number in `candidate_run`, and the same `version`. Start it yourself from the repository owner’s account.
4. Wait for a **green** run and the log message **“Verified all draft asset digests.”** A draft may appear before its files have been verified. If staging fails, leave it unpublished and inspect the failed step; a draft alone is not a pass.
5. Open **[Releases](https://github.com/Chibbit-99/Symul-Browser/releases)** from the owner account. Edit the staged draft for the exact tag, check the Debian-only label and the verified assets, and review the notes. For a public test release, select **This is a pre-release** and do not set it as latest. A published prerelease is still public. For a private test, leave the draft unpublished or use the Actions artifact instead.
6. When satisfied, the owner clicks **Publish release**. Do not replace or add files after their verified staging run; if you need different build bytes, build and stage a new candidate/version.

See the [full Debian candidate runbook](debian-13-production-candidate.md) for VM receipts, packaging details, and verification. GitHub documents [manual workflows](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/manually-run-a-workflow), [artifact downloads](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/download-workflow-artifacts), and [drafts and prereleases](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository).
