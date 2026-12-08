# Desktop CI parity

Equivalent CI means comparable evidence on both OSes, not identical commands,
and not just two green badges. A Windows job that builds the Linux-only
entry-point stub or runs the shared Rust models does not meet this bar.

| Required evidence | Linux harness | Windows work before equivalence |
| --- | --- | --- |
| Locked core build, formatting, strict lint, and standalone tests | Native and portable CI | Core and portable CI |
| Real, sandboxed desktop client starts without elevation | Ubuntu 22.04, isolated Xvfb and disposable profile | A functional Windows client and an approved, pinned CEF launch path; prove the actual renderer's restricted Windows policy |
| Edit address, navigate and follow a redirect | Real browser, synthetic loopback responses | Drive the owned native Windows window and verify the same responses and visible result |
| Two real tabs, switch without remounting, reload and explicit failure/recovery | Native browser, owned tab and request witnesses | Same scenarios with Windows OS input and window ownership, not a stub or DevTools-only substitute |
| Close normally and leave no spawned renderer or profile state behind | Owned client/renderer and disposable profile | Exact PID and process-tree ownership, ordinary account, isolated profile and observed shutdown |

The [shared loopback server](../scripts/native-browser-smoke-server.py) uses only
synthetic local pages. Both platform suites can check its navigation and failure
inputs, but that self-test does not launch CEF. The Linux smoke harness uses it
for real browser tests. New Windows fixtures should use the same inputs,
explicitly verify the owned Win32 client before input, and gate progress on
observable readiness rather than fixed sleeps.

Default [GitHub-hosted Windows jobs run as administrators with UAC
disabled](https://docs.github.com/en/actions/reference/runners/github-hosted-runners#administrative-privileges).
That shell can test a build or a deliberately labeled elevated smoke, but
cannot prove an ordinary-account first boot or install. Independently validate
the launched process token, interactive desktop/session, and ownership of the
native window. A separate inert owned-window preflight can check the harness
without loading CEF; it is not a renderer sandbox witness.

The Windows native suite stays unverified until
[Windows first boot](windows-first-boot-acceptance.md) passes. The signed
managed CEF runtime, bootstrap, matching app-local elf, and functional client
are separate things. Do not use an unsigned replacement, skip the sandbox,
add signing secrets to CI, or trigger a public release to obtain a green job.
A native CI job becomes required only once it runs the real client and proves
the reviewed startup, navigation, tab, recovery, and shutdown cases.
