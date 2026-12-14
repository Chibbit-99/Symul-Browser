# Fedora per-user CEF qualification pilot

This is a **nonpublishing experiment**, not a Fedora support claim. It targets
stock Fedora Xfce x86-64 in an actual local X11 session. It does not qualify
Fedora GNOME/KDE Wayland, Atomic Fedora, other architectures, updates, or the
launcher AppImage. It does not use the Ubuntu managed .deb.

## Prepare a disposable VM

1. Pin and record a supported x86-64 [Fedora Xfce Spin image](https://fedoraproject.org/spins/xfce/download/)
   using its official checksum. Install through its normal installer. Leave
   SELinux enforcing and the stock namespace, seccomp and display settings
   unchanged. Use the VM's graphical console, not SSH/Xvfb/nested X.
2. Before the witness, provision the distro's prerequisites from the normal
   Fedora repositories if absent: Python 3 and `python3-gobject`, `xdotool`,
   `xprop`, and the browser's normal shared libraries. Record any additions.
   This VM preparation is not part of the Symul transaction. Missing host
   prerequisites must not trigger automatic package operations in Symul.
3. Copy in a trusted checkout with this witness and its sibling
   `scripts/test-linux-user-install.py`. Also copy an existing exact
   `linux-x64-installer-test` **CI: Installer** artifact from a trusted run, or
   build the same generic artifact with `scripts/stage-linux-user.py` from a
   reviewed browser commit, pinned CEF runtime and its exact built launcher.
   Do **not** pass `--debian13`. The published Debian-only install script
   isn't this candidate. Record the full original browser source commit, the
   build run, and `sha256sum SHA256SUMS` at the trusted build side; don't
   derive the expected checksum from the copy being tested.
4. Disconnect the VM's external network after provisioning and staging,
   keeping loopback. Sign in locally as a freshly created **non-wheel**
   user with no existing Symul data or default XDG overrides. Open a
   terminal in that Xfce session and run (substitute independently recorded
   values):

   ```bash
   /usr/bin/python3 -BI scripts/test-fedora-user-install.py \
     --disposable-guest --fedora-release "$FEDORA_VERSION_ID" \
     --assets "$GENERIC_ARTIFACT_DIRECTORY" --commit "$REVIEWED_BROWSER_SHA" \
     --sums-sha256 "$TRUSTED_SHA256SUMS_DIGEST"
   ```

The test resolves the generated Applications desktop ID through GIO in the
ordinary graphical session and launches that entry twice; it never calls
the browser directly. Each window must load a local fixture and execute
its JavaScript. A restricted CEF child must be observed both times. The
second launch must send the saved cookie. After ordinary close and uninstall
the app, versions and Applications entry must be gone, the cookie database
must be unchanged, and RPM inventory, SELinux enforcement and recorded
namespace settings must match before/after.

Keep the final receipt plus pinned image and build evidence. A failure is
diagnostic, not permission to disable sandboxing or tune host policy. Revert
the disposable VM snapshot after failure. The test does not claim that
before/after inventory independently detects an ephemeral root action; the
separate clean non-administrator account and absence of any setup or policy
changes during the witness are part of the protocol.

Current status: witness syntax, CLI, non-Fedora rejection and mocked manifest
guards checked. No Fedora desktop run or support claim yet.
