# Debian 13 releases: maintainer quickstart

> Historical Debian-only release workflow. For new releases, use the [Linux universal guide](github-linux-universal-release.md). Existing Debian-only downloads remain available.

This workflow handles only the **Debian 13 x86-64** per-user installer. The separate all-platform release workflow, Windows, and automatic updates are unchanged.

## Build and test without publishing

1. Review `main`, then open **Actions → [Publish Release](https://github.com/Chibbit-99/Symul-Browser/actions/workflows/debian-installer-candidate.yml) → Run workflow** from the repository owner’s account.
2. Select `main`, enter a version such as `0.1.0` (at most nine digits per number, no leading zeros), leave **mode** on **test**, and click **Run workflow**. The workflow pins the exact commit at dispatch, checks it out, and records it in the run summary. You do not enter a commit SHA, run ID or tag.
3. After the run passes, download **debian13-x86-64-production-candidate** (an attempt number may be appended on a rerun) from **Artifacts**. Unzip it and follow the [README install quickstart](../README.md#install-an-unpublished-test-artifact). Test mode never creates a tag, draft, or release.

## Publish a Debian release or prerelease

1. Review the current `main` and run the **same workflow** with the desired version and mode **release** or **prerelease**. Selecting either publishing mode and clicking **Run workflow** is your approval to publish if all checks pass. Both modes are public on success; use **test** for an internal build.
2. The run builds and verifies the exact pinned revision on Debian, then compares the uploaded draft against the tested bytes. It publishes only that verified draft. It refuses a conflicting tag or release without replacing it. Do not edit the release, draft assets, or tag while the run is active.
3. Confirm the green run and release link in its summary. There is no second **Publish release** click. A draft or error alone is not proof either way: if the workflow fails or is interrupted near publication, inspect the exact release in [GitHub Releases](https://github.com/Chibbit-99/Symul-Browser/releases) before retrying. Never publish an unverified draft or retarget an existing tag manually.

A prerelease is not marked as Latest, and this Debian-specific workflow does not change the repository’s other release channels. See the [full Debian candidate runbook](debian-13-production-candidate.md) for the exact VM and byte checks.

The automated pull-request check, when these files change, is read-only and never publishes. The manual **Publish Release** run is the only path that can publish.
