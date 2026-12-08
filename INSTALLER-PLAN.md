# Symul per-user installer and updater plan

Ship a signed **`Symul-Setup.exe`** for Windows and a verified **`install.sh`** for Debian and Ubuntu. Both install the same launcher product, built for each platform. The launcher installs the first browser bundle, opens Symul, checks for updates, and handles rollback. Routine updates run with the current user’s permissions.

## What needs to be implemented before work on the installer can begin

Installer scaffolding can start now with local test bundles. Before wiring either installer to the actual browser, agree on how the shared launcher selects the browser and its bundled CEF runtime, passes the profile location, confirms that the exact browser instance is ready with the expected runtime and profile, and knows when the browser and its subprocesses have fully exited. Each platform needs a real bundle that supports that handoff:

- **Windows x64:** Implement a runnable native desktop client and connect it to the approved signed CEF bootstrap and runtime. Verify that a standard user can open the browser, navigate with a sandboxed renderer, and shut it down normally. The current desktop entry point is Linux-only. [Windows first-boot acceptance](docs/windows-first-boot-acceptance.md)
- **Debian and Ubuntu:** Stage the real browser and pinned CEF runtime as a relocatable tarball. Verify that the extracted bundle starts and shuts down as an ordinary user with the sandbox enabled on each initial target. Record the system libraries each target actually needs. [Linux packaging](docs/linux-distribution.md) · [Linux target acceptance](docs/linux-target-acceptance.md)

Before testing updates or rollback against real profiles, implement persistent per-user profiles in the browser. Make the profile location independent of the installed version, enforce exclusive access to each profile, and provide a reliable point after shutdown when the launcher can take a consistent snapshot. Keep disposable profiles available for tests. [Current Linux profile initialization](src/linux.rs)

The setup wizard, Linux bootstrap, launcher update flow, and release workflow can be developed in parallel with these browser changes. Public release still depends on production signature verification, the signing setup, and the end-to-end checks below. [Existing update policy prototype](crates/symul-update-policy/README.md)

## 1. First install and shortcuts

| Platform | First install | Where it lives |
| --- | --- | --- |
| Windows | `Symul-Setup.exe` runs the launcher in setup mode with a standard install wizard. It runs as the signed-in user and creates a Start menu shortcut. | Launcher and versioned bundles under `%LOCALAPPDATA%\Symul` |
| Debian and Ubuntu | Download `install.sh` from GitHub Releases, verify it, then run it. It installs the precompiled launcher and registers `org.symul.BrowserUser.desktop` for the current user. Use the existing relocatable tarball format for the first browser payload. | Launcher and versioned bundles under `${XDG_DATA_HOME:-$HOME/.local/share}/symul` |

The shortcut always targets the launcher’s fixed path. On Windows, the shortcut and browser window share an application identity. On Linux, the per-user browser window matches `org.symul.BrowserUser.desktop`, whose `Exec` points to the per-user launcher. Give the per-user install its own desktop identity, install directories, and profile so it can coexist with the system `.deb`. The OS package manager owns updates to the `.deb`. The acceptance test is to pin **the running browser**, close it completely, and click the pin. The launcher should run on both platforms. While Symul is open, the pin can focus the existing window.

## 2. Publish and verify GitHub Releases

- A GitHub Actions workflow builds and tests the assets, stages them in a draft release, and publishes after the final assets pass the platform checks. Publish first-install assets (`Symul-Setup.exe` and the Linux bootstrap) separately from versioned browser update bundles and any launcher self-update payloads. Routine browser updates fetch the browser bundle directly.
- Sign the Windows setup and required app binaries before hashing the final downloads. GitHub Releases provides asset discovery and downloads. Eligibility comes from signed, expiring metadata verified against the launcher’s trusted release key and the installed platform, architecture, and channel. The metadata binds each eligible payload to its version, purpose, byte size, and SHA-256. A GitHub tag or release label alone cannot authorize an update.
- For Linux first install, publish the bootstrap signature and provide a trusted way to obtain the verification key before running the script. Document downloading and verifying the script before executing it.
- Keep the highest accepted release metadata in a durable anti-downgrade record for the installed platform, architecture, and channel. An explicit local rollback can select the previous verified bundle while keeping that record intact.

## 3. Update from the launcher

On launch, check for updates with a short timeout and reuse accepted metadata while it is still valid. Recheck eligibility before starting a trial. If a verified update is available, offer **Update and open** or **Open current version**. If the check fails or the user is offline, open the installed version.

When the user accepts, download and verify the bundle in a staging directory. Once Symul and its subprocesses have exited and the profile snapshot is ready, start the new bundle as a trial. Keep the last known-good bundle and its active-version record throughout the trial.

Commit the new version as active in one operation only after the exact browser instance started for the trial reports ready and confirms the expected browser build, loaded CEF runtime, and opened profile. Tie the report to that launch so a stale report or one from an existing browser cannot commit the version. A crash, timeout, or mismatched report leaves the last known-good bundle available, with profile recovery handled as described below. An interrupted trial without a confirmed commit is treated as failed on the next launch.

Update the launcher itself separately when needed, with the Windows replacement happening after the launcher exits.

## 4. Preserve the profile during rollback

Every normal installed launch uses a persistent profile by default, starting with the first launch. The launcher supplies the same dedicated per-user profile directory across restarts and bundle updates. Keep it outside the launcher and version directories. If the profile cannot be opened, report the failure and keep the user’s data in place. Disposable profiles remain available for developer previews and test fixtures. Uninstall should keep the persistent profile by default.

Before the trial opens the profile, take a recoverable snapshot after the old browser has fully shut down. If the trial fails before it opens the profile, the last known-good bundle can reopen the current profile. After the trial opens the profile, reuse it with the older build only when compatibility is known. Treat an uncertain write or compatibility state as requiring recovery.

If the newer build has written an incompatible profile, offer recovery explicitly before opening the older browser. Explain that using the pre-update snapshot shows data as of the snapshot, and wait for the user to choose it before opening a restored copy. Retain the newer profile and all changes made there separately. Apply the same rule to a user-requested rollback after a successful update.

## 5. Verify before shipping

- **Windows:** Prove the real browser launches sandboxed under a standard account with the signed CEF components. Test setup, pinning, updating, and rollback without an elevation prompt.
- **Debian and Ubuntu:** Test the installed bundle on Ubuntu 22.04 and Debian 13 as an ordinary user. Verify Ubuntu 24.04 separately under its default sandbox policy. Test the per-user install alongside the system `.deb`, including pinning the per-user browser and updating through each install’s own update path. If system dependencies are missing, report them without invoking `sudo` or `apt`.
- **Both:** Test offline launch, rejected or interrupted downloads, and updates requested while Symul is open. Exercise successful, interrupted, and failed trials, including a readiness report from the wrong instance or with the wrong runtime or profile. Verify explicit recovery after an incompatible profile write and default profile retention on uninstall. Reject expired metadata and mismatched platform, architecture, channel, or payload purpose, and verify that rollback preserves the anti-downgrade record.

This document describes the proposed design.
