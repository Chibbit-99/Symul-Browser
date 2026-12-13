# Graphical launcher verification

This development candidate keeps the same checksum-pinned launcher setup command and the same distro packages. The default AppImage entry opens a GTK window, not a terminal. Ubuntu uses the system PackageKit service and desktop authorization agent. It waits for a confirmed result and checks the exact installed package before requesting normal-user browser startup. An already-installed browser does not contact GitHub or PackageKit when opening. Debian remains a per-user install. All supported systems need Python 3.11+, working AppImage/FUSE, and a graphical session with GTK 3; Ubuntu also needs system Python Gio and the native package service.

Stable is the default. Prerelease requires deliberately typing `PRERELEASE`. A previously staged Ubuntu package is reused only if its current published release receipts, digest, size and package metadata still pass. No second large asset download is needed on that path. A late Cancel does not terminate an authorized system package operation.

In Applications, use the Symul Launcher's **Uninstall Symul** action to open the removal review. The launcher can be removed even if the browser is absent. A confirmed browser removal also removes the launcher and saved installer but preserves browsing profiles. Ubuntu's package may retain its active AppArmor policy until reboot; wait until reboot before reinstalling. Existing launchers from 0.0.2 are not silently overwritten.

## Required desktop proof before shipping

- Build the exact launcher and record its SHA-256. Use an ordinary disposable account and a normally mounted AppImage with no sandbox or AppArmor changes.
- Run the no-stdin GTK witness from `scripts/test-native-launcher-gtk.py` in a disposable graphical guest. It verifies the real window, stable selection, safe prerelease refusal and nondestructive uninstall review. The existing explicit PTY diagnostic is not proof of the graphical entry.
- Separately, on clean graphical Ubuntu 24.04 and 26.04 sessions with stock system policy, confirm the real PackageKit prompt, decline it once, retry with the same cached verified package, approve, observe exact package completion and an ordinary-user browser window. Verify package and browser identity and confinement; a signup prompt, archive viewer, subprocess return or Xvfb GTK window alone is not proof.
- Confirm removal from the graphical review completes before the shortcut and launcher disappear, the disposable profile bytes are retained, and no system sandbox setting changed. Run equivalent ordinary-user Debian installed and uninstall checks. Do not release a graphical path based on synthetic tests alone.
