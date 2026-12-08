# Symul per-user installer and updater plan

Ship a signed **`Symul-Setup.exe`** for Windows and a verified **`install.sh`** for Debian and Ubuntu. Both install the same launcher product, built for each platform. The launcher installs the first browser bundle, opens Symul, checks for updates, and handles rollback. Routine updates run with the current user’s permissions.

## 1. First install and shortcuts

| Platform | First install | Where it lives |
| --- | --- | --- |
| Windows | `Symul-Setup.exe` runs the launcher in setup mode with a standard install wizard. It runs as the signed-in user and creates a Start menu shortcut. | Launcher and versioned bundles under `%LOCALAPPDATA%\Symul` |
| Debian and Ubuntu | Download `install.sh` from GitHub Releases, verify it, then run it. It installs the precompiled launcher and registers `symul.desktop` for the current user. Use the existing relocatable tarball format for the first browser payload. | Launcher and versioned bundles under `${XDG_DATA_HOME:-$HOME/.local/share}/symul` |

The shortcut always targets the launcher’s fixed path. On Windows, the shortcut and browser window share an application identity. On Linux, the browser window matches `symul.desktop`. The acceptance test is to pin **the running browser**, close it completely, and click the pin. The launcher should run on both platforms. While Symul is open, the pin can focus the existing window.

## 2. Publish and verify GitHub Releases

- A GitHub Actions workflow builds and tests the platform assets, then stages them in a draft release. Publish after the final assets pass the platform checks.
- Sign the Windows setup and required app binaries before hashing the final downloads. Publish a signed release manifest that binds each asset to its version, platform, architecture, byte size, and SHA-256.
- Embed the trusted release verification key in the launcher. For Linux first install, publish the bootstrap signature and provide a trusted way to obtain the verification key before running the script. Document downloading and verifying the script before executing it.
- Persist the highest accepted release metadata so an older signed manifest can’t silently trigger a downgrade. An explicit local rollback keeps that record intact.

## 3. Update from the launcher

On launch, check for updates with a short timeout and reuse recent check results. If a verified update is available, offer **Update and open** or **Open current version**. If the check fails or the user is offline, open the installed version.

When the user accepts, download and verify the bundle in a staging directory. Keep the active bundle available throughout. Once Symul and its browser subprocesses have exited, switch the active version in one operation and keep the previous verified bundle. If the download fails or the install is interrupted, the current version remains launchable. Update the launcher itself separately when needed, with the Windows replacement happening after the launcher exits.

## 4. Preserve the profile during rollback

Symul’s current preview uses a temporary profile. Persistent profiles are a prerequisite for this plan. Put the profile in a dedicated per-user data directory outside the launcher and version directories. Uninstall should keep it by default.

Before the new build first opens the profile, take a recoverable snapshot after the old browser has fully shut down. If the newer build fails before opening the profile, switch back to the previous bundle. If it has already written to the profile, only reuse that profile when the older build is known to support it. Otherwise, offer to roll back using a copy of the pre-update snapshot and retain the newer profile separately. Changes made after the update stay in that newer copy, so the rollback prompt should tell the user which profile they’ll see.

## 5. Verify before shipping

- **Windows:** Prove the real browser launches sandboxed under a standard account with the signed CEF components. Test setup, pinning, updating, and rollback without an elevation prompt.
- **Debian and Ubuntu:** Test the installed bundle on Ubuntu 22.04 and Debian 13 as an ordinary user. Verify Ubuntu 24.04 separately under its default sandbox policy. If system dependencies are missing, report them without invoking `sudo` or `apt`.
- **Both:** Test offline launch, rejected or interrupted downloads, an update while Symul is open, and rollback after the newer build has written to the profile. Confirm that uninstall preserves the profile by default.

This document describes the proposed design.
