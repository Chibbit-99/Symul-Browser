# Per-user installer candidates

The existing portable preview, system package design, and parked AppImage are
separate delivery paths. The test installer copies a verified x64 Linux archive
under `${XDG_DATA_HOME:-$HOME/.local/share}/symul/versions/<commit>` and installs
the fixed shared launcher binary. The desktop entry is
`org.symul.BrowserUser.desktop`. The installed launcher opens with
`--installed` and requires readiness from the launched process before its
first selection or any later activation. It checks the compiled commit, loaded
CEF identity and actual persistent CEF cache path. The browser sends a
separate receipt after CEF shutdown. A post-activation failure leaves the
selection in place.

## Install a reviewed Linux candidate

Use an ordinary account with the target distribution's runtime dependencies.
The bootstrap, launcher and archive bytes each need an independently approved
digest. For a Debian 13 release, obtain the digests from the manifest on
the project's GitHub release. For the multi-platform release path, verify
the bootstrap signature using an independently obtained key.

```sh
printf '%s  %s\n' "$approved_bootstrap_sha256" /absolute/path/install.sh | sha256sum -c
sh /absolute/path/install.sh install \
  --archive /absolute/path/symul-version-linux-x86_64-commitprefix.tar.gz \
  --sha256 "$approved_archive_sha256" --source-commit "$approved_source_commit" \
  --launcher /absolute/path/symul-launcher --launcher-sha256 "$approved_launcher_sha256"
```

Open **Symul Browser** from the applications menu. Installing a newer approved
bundle stages it for `symul-launcher --installed trial FULL_COMMIT`. Profiles
live alongside the version store, in the private `profiles` directory. A trial
uses a copy. A failure leaves the active build and its profile in place. If you
choose rollback, `symul-launcher --installed rollback` explains the recovery
option, and `--restore-profile-copy` explicitly selects it. This opens a copy
of the earlier profile and preserves all newer data separately.
`sh /absolute/path/install.sh uninstall` removes the browser, launcher and
desktop entry while retaining profile generations and the selected build
record. To resume directly after uninstall, reinstall the same selected build.
A different known bundle can be staged for an explicit trial.

The installer needs Python 3.10 or later, an ordinary x64 Linux account and a
trusted scratch directory under the user's home by default. An incompatible
default kernel or AppArmor setup is a platform acceptance blocker. Provision
browser and test libraries on disposable systems and preserve the default
security policy. See the [Linux target checklist](linux-target-acceptance.md).

The [clean Debian 13 VM record](debian-13-vm-install-evidence.md) identifies
the exact test candidate, guest policy and installed-browser observations.

## Windows and publication

The x64 client and [per-user setup recipe](../packaging/windows/Symul-Setup.iss)
need the pinned CEF SDK, the separately authenticated vendor-signed managed
runtime, and app-local binaries signed by the independently approved Symul
publisher. Build the setup with
[Build-Setup.ps1](../packaging/windows/Build-Setup.ps1) only after verifying the
signed runtime and app-local files. Final setup signing, the precise
standard-account acceptance sequence, and a qualified production candidate
remain release gates. See [Windows first-boot acceptance](windows-first-boot-acceptance.md).

[Installer candidate CI](../.github/workflows/installer-candidate.yml) publishes
only test artifacts and performs a checksum-and-notice staging dry run.
Pushes to `main` and relevant pull requests test the Ubuntu 22.04 install as an
ordinary user, plus the Windows compile-only candidate. To retest stock Ubuntu
24.04 or 26.04, manually run **Installer candidates** with
**probe_unsupported_ubuntu** enabled. Both are currently unsupported for this
no-admin installer: the install can finish, but Chromium fails before opening
because it cannot start its sandbox under default AppArmor settings. Probe
failures stay visible. The separate multi-platform publication gates are unchanged.
[Manual publication](../.github/workflows/installer-publish.yml) requires a
protected `symul-release` environment with independent reviewers, the
owner-approved key and fingerprint in repository settings, a successful
exact-commit production artifact run, signed approval and installed-platform
receipts, exact reviewed notices, signature checks and an existing tag at the
approved commit. Its verification gates recheck the selected artifact before
staging under GitHub Releases. Automatic updates remain disabled. Future
updates must authenticate expiring metadata for the installed channel,
platform, architecture, version and artifact before any download or trial.

See the [Ubuntu AppArmor proposal](ubuntu-apparmor-proposal.md) for the
managed Ubuntu compatibility path and the
[production artifact build and approval runbook](production-installer-artifact.md)
for the exact producer handoff.

The [Debian 13 production candidate runbook](debian-13-production-candidate.md)
covers the separate Debian-only builder, exact installed test, and
owner-only **Publish Release** workflow.
