# Offline per-user Linux update candidate

The generated Linux `install.sh` supports an explicit `update` command for
an existing per-user installation. It does not update an Ubuntu system
package, change AppArmor, discover a release, or download anything.

With the browser closed, use a reviewed archive and the matching installed
launcher. Supply independently obtained checksums and the full source commit:

```sh
./install.sh update \
  --archive "$ARCHIVE" --sha256 "$ARCHIVE_SHA256" \
  --source-commit "$SOURCE_COMMIT" \
  --launcher "$LAUNCHER" --launcher-sha256 "$LAUNCHER_SHA256"
```

Run as the account that installed Symul, not with sudo. The installer checks
the archive and caller-supplied launcher before staging anything. It refuses
a missing active installation, a live browser lock, or a different installed
launcher. If a failed trial left staged files behind, retry only reuses them
when the complete tree exactly matches the verified archive.

The native launcher opens the new build with a copy of the existing profile.
It alone decides when to activate the build after browser readiness, and it
keeps the previous profile. To roll back explicitly using a separate copy:

```sh
"${XDG_DATA_HOME:-$HOME/.local/share}/symul/symul-launcher" \
  --installed rollback --restore-profile-copy
```

The update command does not change the shortcut, overwrite the launcher,
remove old builds, or delete profiles. Closed-browser uninstall remains the
existing per-user uninstall command and retains browsing profiles.

The offline regression exercises the generated script and real archive
verification with an inert trial launcher. It does not establish graphical
startup on any new Linux distribution or password-free installation of the
managed Ubuntu package. Native launch and install/uninstall on each supported
desktop remain separate qualification gates.
