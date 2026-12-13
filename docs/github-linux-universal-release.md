# Linux universal release quickstart

One manual **Publish release** run on `main` builds the Linux x86-64 release for Debian 13, Ubuntu 24.04, and Ubuntu 26.04. The release tag is `vX.Y.Z-linux-universal`. It is one release and launcher, not one identical browser package for every distro.

## Install the launcher

Open a published Linux-universal release and copy its one-line Bash command. It downloads the launcher-only AppImage, verifies its SHA-256, and registers **Symul Launcher** in Applications as your normal user. It does not install Chromium or a browser package. This path requires x86-64, Python 3.11+, a graphical desktop terminal, and an AppImage-capable FUSE setup. Do not change operating-system security settings to make it work.

For releases with automatic folder preparation, setup can remove group-write permission from the standard per-user folders when they use a private group. No sudo is needed. Shared folders, symlinks and custom access rules are left alone. The already-published 0.0.2 launcher does not prepare those folders; if setup refuses a folder, check its ownership and permissions before retrying.

Open **Symul Launcher** from Applications. Choose **Stable** or deliberately opt in to **Prerelease** after its warning. The launcher verifies the release and downloads only the matching browser package.

- Debian 13 uses the per-user package without sudo.
- Ubuntu 24.04 and 26.04 use a managed `.deb`. Approve its installation in the system package manager; subsequent browser launches are as your ordinary user. Once installation finishes, open the launcher again. If the file handler only lists the archive, use your desktop’s package installer to open the exact downloaded file the launcher identifies.
- The Ubuntu builds are for fresh installation. In-place upgrades are not yet supported. Use a disposable VM/profile for evaluation of a prerelease. Standard-user launch and profile-preserving removal are tested in Ubuntu Server VMs; graphical administrator approval and reboot while installed are separate checks.
- Existing `-debian13-x64` releases and the legacy Debian launcher still work as before. They are not Ubuntu packages or universal launchers.

## Maintainers: verify, then publish

1. Confirm **CI: Linux**, **CI: Windows**, **CI: Installer**, and **CI: Release** for the intended commit on `main`. A Windows check pass is not a Windows browser or installer release.
2. For a complete dry run, the repository owner opens [**CI: Release**](https://github.com/Chibbit-99/Symul-Browser/actions/workflows/ci-release.yml) on `main`, enters the exact numeric version `X.Y.Z`, and leaves **staging_only** off. It builds and checks the Debian and Ubuntu packages and launcher without creating a tag, draft, or release. A staging-only result checks the staging scripts, not a complete release candidate.
3. The owner then opens [**Publish release**](https://github.com/Chibbit-99/Symul-Browser/actions/workflows/publish-release.yml) on `main`, enters that version and selects **prerelease** or **release**. **Prerelease** is a public preview; **release** is stable and requires the Ubuntu Desktop and installed-reboot checks. Server-VM results do not qualify stable. Publication also requires the launcher runtime’s checked redistribution source and notices.
4. Clicking **Run workflow** in the publisher authorizes publication only if its checks pass. It re-verifies candidates from that dispatch, binds their bytes to the exact commit, and publishes only a fully uploaded, verified draft. No second click or manual SHA input is needed. If publication may have started before a failure, inspect the exact tag and draft before starting another run.
5. For a full read-only run, test artifacts are on that run’s page and do not enter the launcher's public release list. If the launcher runtime source and notices are not qualified, it must not be distributed. To retry the same source, rerun **all jobs** so artifacts share the attempt; use a fresh dispatch for a corrected commit.


There is no Windows or ARM installer in this release, and no automatic updates. The workflow does not publish an Ubuntu package from an earlier inspection run.
