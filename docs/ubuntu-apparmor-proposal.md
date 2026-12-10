# Ubuntu per-user launcher compatibility proposal

Ubuntu 24.04 and 26.04 both installed the per-user candidate. Both runners
reported `kernel.apparmor_restrict_unprivileged_userns = 1`. CEF fell back to
its SUID sandbox and refused to launch with the ordinary-user-owned helper
under the version directory. The diagnostic requested a root-owned helper
with mode `4755`. [Ubuntu 24.04 job][noble24] · [Ubuntu 26.04 job][ubuntu26]

## Proposed namespace sandbox path

Give Symul a **distribution-managed native browser on Ubuntu 24.04 and
26.04**. Keep the desktop entry, launcher state and browsing profile per user.
The launcher would select an approved, package-owned native browser and pinned
CEF cohort under `/usr/lib/symul/versions/<approved-commit>/`. All executable
files, executable library
mappings, the resolved executable pathname and its parent directories must
be immutable to ordinary users. Use the existing system package design for
the ownership and environment boundary. [Installed launcher contract][contract]

Ship a reviewed **enforced** AppArmor profile through the Ubuntu package.
Attach it to the exact immutable browser executable path. Authorize
`userns,` for the browser domain, and review the profile's executable
mappings and subprocess execution rules for the pinned CEF cohort. The launcher
should still set CEF's sandbox-enabled configuration and construct the exact CEF
paths and child environment. Keep the profile, downloads and desktop integration
writable where the ordinary user needs them. The sandbox and AppArmor policy
must apply to the actual browser and its descendants, so a profile attached
only to the desktop launcher is insufficient. [Ubuntu user namespace policy][ubuntu-policy] · [Pinned Chromium AppArmor notes][chromium-policy]

This needs separate approval for a reviewed root-owned package and its
AppArmor profile. Preserve the previous approved cohort alongside the new
one until it can no longer be used for rollback. Browser and CEF updates on
this Ubuntu path would go through
the package manager. Launch, profile use and normal browsing would run as
the ordinary user. This is a packaging tradeoff for Ubuntu. The current
versioned per-user executable path cannot receive the same trusted attachment
because an ordinary user can replace its bytes. Keep the existing per-user
installation unsupported on these two releases until the managed path passes.

The current release verifier binds all four Linux receipts to one per-user
installer and archive. Before publishing a managed Ubuntu package, extend
the release contract with explicit installation variants and their exact
installer and bundle hashes. Keep separate receipts for the managed Ubuntu
package and the per-user Debian and Ubuntu candidates. A pass on one path
cannot qualify another path.

The CEF SUID fallback would require a separately reviewed privileged helper,
a root-owned immutable install location, and runtime-specific verification
of helper selection and its sandbox API. The pinned Chromium implementation
gives an adjacent helper priority and treats developer-path selection as a
separate case. A helper copied into the per-user bundle, a blanket home
directory profile, or a host-wide namespace exception would broaden the trust
boundary. The proposal leaves the global AppArmor policy and the current
helper permissions intact. [Pinned Chromium sandbox selection][suid-selection]

## Acceptance before offering the Ubuntu build

1. Use separate clean Ubuntu 24.04 and 26.04 VMs. Record the kernel,
   AppArmor enabled state, the unchanged global namespace restriction, the
   installed package bytes and the loaded policy version.
2. Launch from `org.symul.BrowserUser.desktop` as a standard account.
   Verify the browser's executable and actual CEF mapping against the
   package-owned cohort. Verify the actual AppArmor labels in the browser
   and its relevant child processes, and record namespace and seccomp
   observations for the renderer. A displayed window alone cannot establish
   that the namespace path succeeded.
3. Navigate to a loopback fixture, witness JavaScript execution, close
   normally, and reopen with the same profile. Verify an unrelated
   executable and a Symul copy in a user-writable directory remain subject
   to the default namespace restriction.
4. Exercise the package update path with two approved cohorts. Check that
   the per-user selection and profiles survive, and that a failed
   initialization leaves the previous usable selection and recoverable
   profile intact.

[noble24]: https://github.com/Chibbit-99/Symul-Browser/actions/runs/48482645437/job/148934915445
[ubuntu26]: https://github.com/Chibbit-99/Symul-Browser/actions/runs/48482645437/job/148934915367
[contract]: linux-installed-launcher-contract.md
[ubuntu-policy]: https://documentation.ubuntu.com/release-notes/24.04/
[chromium-policy]: https://chromium.googlesource.com/chromium/src/+/refs/tags/158.0.8127.89/docs/security/apparmor-userns-restrictions.md
[suid-selection]: https://chromium.googlesource.com/chromium/src/+/refs/tags/158.0.8127.89/sandbox/linux/suid/client/setuid_sandbox_host.cc
