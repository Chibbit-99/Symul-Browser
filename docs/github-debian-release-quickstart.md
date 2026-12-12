# Debian 13 releases: historical maintainer quickstart

The [old Debian-only publisher](https://github.com/Chibbit-99/Symul-Browser/blob/9017aa8472742b70275e3ae57e198462016cbe65/.github/workflows/debian-installer-candidate.yml) produced
`vX.Y.Z-debian13-x64` releases. It is not an active publishing workflow.
[Existing Debian-only releases](https://github.com/Chibbit-99/Symul-Browser/releases)
remain available for Debian 13 x86-64; they do not install on Ubuntu.

For new test candidates or publication, follow the
[Linux universal guide](github-linux-universal-release.md#maintainers-verify-then-publish).
A full **CI: Release** run produces the Debian candidate alongside the other
Linux targets. Download **debian13-x86-64-production-candidate** (the artifact
name may have an attempt suffix) from that run and use the
[README test-artifact instructions](../README.md#install-an-unpublished-test-artifact).
A test run never creates a tag, draft, or release.

The [Debian candidate runbook](debian-13-production-candidate.md) describes the
VM and byte checks and records the old Debian-only publication contract.
