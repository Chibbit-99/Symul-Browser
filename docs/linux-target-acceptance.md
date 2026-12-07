# Linux target acceptance and Debian-package pathway

This is a test plan, not a compatibility report, package, release or approval
to install. Current reference: Symul `b9c0dc3ac05f1f87538531e7b75aedc9e75c8eb6`
has a sandbox-configured Xvfb build-tree smoke on Ubuntu 22.04. Run the staged
archive separately; it is not tested by that job. The portable packager and
extracted-archive verifier are separately reviewed delivery work. Neither
the archive tests nor the existing launcher make a `.deb` installable.

## Serial portable acceptance

Run the same independently reviewed x86-64 candidate in an ordinary account
on a clean **Ubuntu 22.04** machine first, then on a separate **Debian 13**
machine or full desktop VM. Use a clean snapshot and the distribution's
normal kernel, sandbox and security settings. Test Ubuntu 24.04 or another
version separately before listing it as supported. An Ubuntu-hosted
GitHub result does not prove Debian, and a Debian container with host
privilege or nondefault namespace policy does not prove a Debian desktop.

Use the distribution's normal runtime/test dependencies, including the
locked CEF host libraries, Python 3.10+, GNU coreutils, Xvfb, xauth, Openbox,
xdotool, and English Tesseract data. The package names in
[Ubuntu foundation CI](../.github/workflows/foundation.yml) are a starting
point, not a Debian dependency declaration. Provision the disposable
machine separately; this plan does not install host software automatically.

Copy the already-approved candidate and its independent receipt to the
machine. Use the exact reviewed verifier checkout for the chosen smoke
scripts. Fill the variables from the approved receipt, not by trusting
a checksum read from the same unreviewed bundle.

```sh
set -eu
id -u                                    # must be the ordinary test user
uname -srm
grep -E '^(ID|VERSION_ID)=' /etc/os-release
test "$(id -u)" -ne 0

asset=/absolute/path/to/symul-version-linux-x86_64-commit.tar.gz
outer_sha256=REPLACE_WITH_APPROVED_64_HEX_SHA256
source_commit=REPLACE_WITH_APPROVED_FULL_40_HEX_COMMIT
checkout=/absolute/path/to/reviewed-verifier-checkout
scratch=$(mktemp -d "$HOME/.symul-target-smoke.XXXXXX")
trap 'rmdir -- "$scratch"' EXIT

printf "%s  %s\n" "$outer_sha256" "$asset" | sha256sum --check --strict
/usr/bin/python3 -I "$checkout/scripts/verify-linux-preview.py" \
  --archive "$asset" --sha256 "$outer_sha256" --source-commit "$source_commit" \
  --scratch-parent "$scratch"
/usr/bin/python3 -I "$checkout/scripts/verify-linux-preview.py" \
  --archive "$asset" --sha256 "$outer_sha256" --source-commit "$source_commit" \
  --scratch-parent "$scratch" --native-smoke
```

The structural pass verifies an outer trusted digest, correct source
origin, safe extraction and all the file hashes. It never launches CEF.
The opt-in pass extracts afresh again, uses the staged launcher's exact
binary and CEF paths, and runs real native loopback tests under a fresh
Xvfb with the existing production sandbox settings. It is a local-fixture
test, not an independent audit of every Chromium sandbox layer, a network
isolation claim, an install, or proof of a physical desktop launch.

For each distro and version, retain exact source commit, archive digest,
observed distro and kernel, occurrence of ordinary-user launch, selected
CEF ID, verified staged launcher and harness identities, verified local
page/navigation and normal-close outcome, and any failure from the real
run. One passed structural result plus a skipped/failed native run is
not accepted. If CEF cannot initialize under that host's default policy,
leave that platform blocked and retain its real error; do not clear
AppArmor, change global namespace policy, elevate the browser, add
`--no-sandbox`, or make `chrome-sandbox` setuid to turn a check green.
Ubuntu 24.04 documents a distinct
[unprivileged user-namespace policy](https://documentation.ubuntu.com/release-notes/24.04/).
Treat any future distro integration there as a separate review and
test, not as an implicit exception or global configuration change.

## Separate `.deb` candidate

The existing source helper at
`scripts/run-linux-preview.sh` blob `e5582ebcb7a97634532bdf4112ec344c11247f35`
refuses root launch and deliberately requires the binary, selected CEF
files, runtime and locales directories to be owned by the invoking user.
That is correct for the portable archive and incompatible with a root-owned
Debian installation. Keep this contract as-is; do not add an arbitrary
`--allow-root-owned` mode, copy installed libs into user-writable storage,
or make package files writable by the user.

**Proposed separately reviewed launcher:** use a root-owned `/usr/bin/symul`
entry with fixed paths `/usr/lib/symul/symul` and `/usr/lib/symul/cef`.
These code/runtime locations are immutable to the normal user, not
to administrators. The launcher must refuse root and mismatched effective
IDs; reject untrusted paths, symlinks, mixed ownership, set-id or group/world
writable files or ancestry; and validate the package-owned ELF and pinned
CEF manifest. Use no arbitrary binary/CEF path parameters, and no
fallback discovery. Reject inherited loader/sandbox overrides before
using an absolute executable and the fixed CEF resource/loader paths
only for that process tree. This assumes the user's own trusted OS session;
a shell wrapper cannot undo loader activity that occurred before it started.
Start with no browser arguments; do not add
desktop URL handling until separately reviewed. Do not change CEF's
current sandbox settings or use setuid permissions or capabilities.

Build a candidate as a normal user from the same reviewed inputs. Keep
licenses and exact CEF notices; install package copyright material at
`/usr/share/doc/symul/copyright` per
[Debian policy](https://www.debian.org/doc/debian-policy/ch-docs.html#copyright-information).
Use distribution-matched `dpkg-shlibdeps` with the private CEF library path
for actual shipped ELFs, including the application and bundled shared
objects, plus a separate audit and native proof of dynamically loaded
requirements. See [dependency policy](https://www.debian.org/doc/debian-policy/ch-sharedlibs.html)
and the [tool's private-library path option](https://manpages.debian.org/trixie/dpkg-dev/dpkg-shlibdeps.1.en.html).
Do not promote a placeholder `Depends` list or assume that Ubuntu and
Debian's packages satisfy the same minimum ABI. Prevent build tooling
from stripping or rewriting the pinned vendor library. Package ordinary
modes, fixed root ownership, no set-id/capability files, no unreviewed
maintainer scripts, no global loader entries, and no apt sources.

Before installing or executing candidate code, inventory every actual shipped
ELF, including the app, `libcef.so`, and any shipped helper binaries or shared
objects. Bind the reviewed relative path and exact SHA-256 to the architecture
and interpreter (`readelf -h` and `-l`), needed libraries and loader search
entries (`readelf -d`), and version requirements grouped by needed library
(`readelf --version-info`). Distinguish required versions from weak entries.
Compare with the exact providers in each clean target; unknown or unsatisfied
required versions stop promotion. Keep runtime-loaded dependencies and the
ordinary-account sandboxed launch as separate acceptance checks.

[The held Ubuntu 24.04 experiment](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47619127813/job/145985972470)
reported `GLIBC_2.34` as the highest direct `libc.so.6` requirement of its
debug Symul executable. [Ubuntu 22.04 ships glibc 2.35](https://packages.ubuntu.com/jammy/libc6),
so that debug binary did not require a newer direct libc version than Jammy
offers. The job subsequently aborted during CEF sandbox startup; it did not
record version requirements for every shipped ELF. It is not a release-build,
installer, or sandbox qualification.

Before asking anyone to install, inspect the real candidate without
execution on each target. Use a candidate built for that target when
dependencies differ:

```sh
deb=/absolute/path/to/reviewed-symul-linux-amd64.deb
deb_sha256=REPLACE_WITH_APPROVED_PACKAGE_SHA256
printf "%s  %s\n" "$deb_sha256" "$deb" | sha256sum --check --strict
dpkg-deb -f "$deb" Package Version Architecture Depends
dpkg-deb -c "$deb"
lintian "$deb"
```

Check the package archive against the reviewed payload, owner/modes,
dependency output, allowed metadata/scripts and file list. Package contents
and a clean Lintian result do not prove a real install. On a disposable
snapshot **after explicit approval** only, install this exact verified
candidate using the distro's actual package manager and approved dependency
sources:

```sh
sudo apt install "$deb"
dpkg-query -W -f='${Package} ${Version} ${Architecture} ${Status}\n' symul
dpkg -V symul
```

Then run a dedicated installed-launch acceptance as an ordinary user
through the real `/usr/bin/symul`, and verify `readlink /proc/<test-pid>/exe`
points to `/usr/lib/symul/symul` until normal close. The installed fixture
must physically navigate to the local HTTP title, verify its exact request
and normal window close, and use a disposable profile. A menu launch is a
separate witness if a desktop entry is included. The current portable
smoke launches through the portable helper; it cannot be relabeled as
the installed fixture. Test upgrade from an actual prior candidate if
advertising upgrade compatibility. Then remove in the same disposable
VM with `sudo apt remove symul`; require package-owned executable, runtime
and desktop entry to disappear with no unexpected writes to the ordinary
user's home. Restore the snapshot before the next variant.

### Installed runtime mapping witness

Collect this evidence inside the installed fixture, before normal close and
without an intervening package replacement. The layout above is proposed:
both a separate launcher and a single installed application ELF with reviewed
pre-main loading remain provisional. The process and mapping checks apply
to either design; the portable launcher is unchanged.

- Tie observations to the actual ordinary-user fixture launch. Record the
  browser's PID and start time and the observed parent links and start times
  of its zygote, renderer and service processes. Confirm identities before
  and after sampling so a reused PID or a reparented process is not silently
  attributed to the fixture. Use only the bounded launched tree, not other
  user processes; record which roles and links were actually observed. A
  zygote can fork a helper that inherits mappings without executing a new
  binary. An executable path match alone does not identify its loaded CEF
  library.
- During the real local HTTP fixture, compare executable, file-backed
  `libcef.so` mappings in each witnessed process with the independently
  reviewed installed file. Use the device major/minor and inode from
  [`/proc/<pid>/maps`](https://docs.kernel.org/filesystems/proc.html)
  and the installed file's matching `stat` identity; verify the expected
  installed pathname is not marked `(deleted)`. Bind that identity to the approved
  installed file's SHA-256, measured for this fixture with the same file
  identity before and after the observation. A matching name or
  `/proc/<pid>/exe` is not a substitute. This is installed acceptance
  evidence, not a requirement to hash the library at ordinary browser
  startup.
- A stable, readable required process with no matching executable CEF
  mapping, a deleted mapping, an unexpected CEF file or conflicting map
  identity fails this witness. If a role cannot be observed, the identity
  changes during sampling or the default policy denies access, record
  `unavailable` and why, not a pass or a proven mismatch. Leave affected
  coverage unverified; do not elevate the fixture, change ptrace or kernel
  policy, or relax the browser sandbox. Report the bounded evidence by observed role,
  not raw maps or command lines; success is not evidence about all helpers
  or all sandbox layers.

Report real install, normal-user native launch and removal separately for
each exact distro/version/asset digest. Until those are observed, mark
`.deb` **not verified**. No apt repository, automatic install, publication
or change to live hosts is authorized by this note.
