# Linux universal release quickstart

One manual **Publish Release** run on `main` builds the Linux x86-64 release for Debian 13, Ubuntu 24.04, and Ubuntu 26.04. The release tag is `vX.Y.Z-linux-universal`. It is one release and launcher, not one identical browser package for every distro.

## Install the launcher

Open a published Linux-universal release and copy its one-line Bash command. It downloads the launcher-only AppImage, verifies its SHA-256, and registers **Symul Launcher** in Applications as your normal user. It does not install Chromium or a browser package. This path requires x86-64, Python 3.11+, a graphical desktop terminal, and an AppImage-capable FUSE setup. Do not change operating-system security settings to make it work.

Open **Symul Launcher** from Applications. Choose **Stable** or deliberately opt in to **Prerelease** after its warning. The launcher verifies the release and downloads only the matching browser package.

- Debian 13 uses the per-user package without sudo.
- Ubuntu 24.04 and 26.04 use a managed `.deb`. Approve its installation in the system package manager; subsequent browser launches are as your ordinary user. Once installation finishes, open the launcher again. If the file handler only lists the archive, use your desktop’s package installer to open the exact downloaded file the launcher identifies.
- The Ubuntu builds are for fresh installation. In-place upgrades are not yet supported. Use a disposable VM/profile for evaluation of a prerelease. Standard-user launch and profile-preserving removal are tested in Ubuntu Server VMs; graphical administrator approval and reboot while installed are separate checks.
- Existing `-debian13-x64` releases and the legacy Debian launcher still work as before. They are not Ubuntu packages or universal launchers.

## Maintainers: test or publish

1. In **Actions → Publish Release**, select `main`, then enter a numeric version such as `0.1.0`.
2. Select **test** to build and verify assets without a tag or release, or **prerelease** to automatically publish a public preview after verification. Publication also requires the launcher runtime’s checked redistribution source and notices. **release** is stable; it fails until the Ubuntu Desktop and installed-reboot checks are qualified. Do not infer a Desktop pass from the server VM results.
3. Only the repository owner can trigger a publishing run. The run binds each candidate to one commit, verifies package and AppImage bytes, and publishes only a fully uploaded and verified draft. No second approval or manual SHA input is needed.
4. In **test** mode, use the launcher and platform-specific test artifacts on that run page. If the AppImage runtime source and notices are not yet qualified, CI can exercise the image but cannot attach a downloadable copy. Test artifacts do not enter the launcher's public stable or prerelease list. To repeat a failed build, rerun all jobs so the artifacts come from the same attempt.

There is no Windows or ARM installer in this release, and no automatic updates. The workflow does not publish an Ubuntu package from an earlier inspection run.
