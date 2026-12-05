# Contract for the installed Linux launcher

**Design only:** no installed launcher, package, installer test or release is
provided here. The current portable launcher and synthetic package witnesses
stay separate. A useful installed launcher must pass the platform gates below
before we say a `.deb` is usable.

## Supported first launch

- An ordinary x86-64 Linux user invokes the package-owned, non-set-id
  `/usr/bin/symul`. On v1 it accepts **no arguments**. It opens the normal
  offline Start view; navigate to sites in the browser itself. No `.desktop`
  entry, external URL/file handler, portable path parameters, `--check`
  bypass or argument passthrough is needed for the first installed trial.
- The only target is `/usr/lib/symul/symul`; the only resource root is
  `/usr/lib/symul/cef`. Verify the package directories and required files
  through literal no-follow paths. Code, library, CEF resource and license
  inputs must be root:root package files, not writable by ordinary users,
  without symlinks, set-id bits, file capabilities or unexpected ACLs.
  User-writable path ancestors, including a staging directory, are not
  permitted. This assumes the host administrator and package state
  are trusted, not immunity to a malicious administrator.
- Leave CEF configuration unchanged. After preflight, replace the launcher
  process with the exact absolute browser path and no user-supplied options.
  For that process and its normal CEF children, set exactly these paths:

      SYMUL_CEF_RESOURCES=/usr/lib/symul/cef
      LD_LIBRARY_PATH=/usr/lib/symul/cef
      LD_PRELOAD=/usr/lib/symul/cef/libcef.so

  This preserves the current tested CEF-before-libc load order. No launcher
  reads override inputs for these keys, searches fallback directories, runs
  an arbitrary loader helper or rewrites global loader settings. Packaged
  CEF subprocess dispatch still runs in the browser executable before its
  own UI arguments. The existing application owns the temporary profile,
  `no_sandbox = 0` and `command_line_args_disabled = 1`.

## Trust boundary and environment

Prefer a tiny **fully static** launcher instead of wrapping the installed
app in dynamically linked Bash or Python. The
[dynamic loader](https://man7.org/linux/man-pages/man8/ld.so.8.html) can act
on inherited `LD_PRELOAD` before a shell wrapper gets to unset it. Verify
the final launcher ELF lacks a dynamic interpreter and shared dependencies,
and do not load plugins or invoke other programs during preflight. A static
build setting or executable filename alone is not evidence. Do not
make the launcher privileged to get a different loader behavior. Its guard
should also refuse effective/real ID mismatch and nonordinary launch.

Construct the browser child environment rather than forwarding arbitrary
caller environment. Preserve only reviewed session inputs required for
the verified desktop workflow, then add the three literal CEF bindings
above. Candidate classes include display authentication, user/session
directories and locale, but **the exact key/value policy is not yet known**.
Determine and test it on both named target systems, and explicitly
negative-test inherited loader/CEF overrides, browser sandbox flags and missing
display authorization. No silent fallback to a relaxed allowlist. This is a
supported-launch contract, not a claim to sanitize a hostile user session,
neutralize host `/etc/ld.so.preload`, or prevent a user deliberately invoking
the internal executable outside the package launcher.

Keep release authenticity and startup cost separate. Release intake
verifies the package and the exact approved CEF/application file digests
before install. Launch is supported only after the package manager finishes;
concurrent install/upgrade/removal is not covered, and a mixed package cohort
is a separate rejection test. Startup checks fixed safe paths, expected package file
metadata and CEF identity consistency without rehashing the full runtime
on every launch. The catalog `archive.json` is not a signature. Follow
[CEF intake evidence](linux-cef-intake-evidence.md) before accepting any
downloadable candidate.

## Package metadata and acceptance

Build packages separately where the target ABI requires it. Generate
the `Depends` field from the actual staged native objects against the
target distribution using
[dpkg-shlibdeps](https://manpages.debian.org/trixie/dpkg-dev/dpkg-shlibdeps.1.en.html)
with the private bundled library directory included in the analysis.
Review indirectly loaded libraries and embedded runtime search paths
separately. Reject missing/unresolved
metadata, unintended dependencies on another package's CEF, and guessed
package names. Check each final `control.tar` for unintended scripts or
hooks and `data.tar` for exact paths, owner IDs, modes and contents, and
retain the exact CEF credits and required licenses. Static package
metadata verification never launches the app or proves installation.

Run the install, exact-package launch, and removal sequence
on clean **Ubuntu 22.04** and **Debian 13** hosts or full desktop VMs
separately. An explicitly approved exact package is installed by the
platform package manager there, then started as the ordinary test user
via `/usr/bin/symul`, with no terminal CEF overrides or root/startup scripts.
Verify the real native Start window, its process identity and the fixed
program/resource bindings, navigate via the physical UI to an exact local
HTTP fixture with a request receipt, and close normally. Verify package
removal and install-owned paths afterwards. A clean Ubuntu runner, a
Debian container sharing that Ubuntu host, or the extracted portable Xvfb
smoke is not installed Debian proof. Other versions, including Ubuntu
24.04 with its
[different user-namespace policy](https://documentation.ubuntu.com/release-notes/24.04/),
need separate gated runs without weakening the sandbox. See
[Linux target acceptance](linux-target-acceptance.md) for host and package
evidence requirements.

## What the current tests do not prove

- `scripts/run-linux-preview.sh` is a user-owned portable helper. Its
  checked input path parameters and ownership rules are intentional and
  should not be loosened to suit an installed package.
- `scripts/test-check-linux-installed-layout.py` distinguishes staged
  ordinary ownership from declared package root ownership.
- `scripts/test-linux-synthetic-deb.py` demonstrates actual `dpkg-deb`
  tar owner/mode normalization and static metadata reading using fake
  contents. It does not qualify any real installer or a launcher.
- Another detached pure helper is not useful on its own. When the first
  actual launcher is approved, keep one internal launch-plan constructor
  whose tests use in-memory path/identity metadata and inert argument and
  environment cases (including malformed or unknown options). Its output
  cannot claim installed safety without the native, real-package checks.
