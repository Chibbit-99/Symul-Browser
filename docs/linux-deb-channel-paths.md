# Linux Debian package channels: proposed path separation

This is an inert candidate contract, not a production package identity or a
release decision. It assumes a separately installable preview is wanted. Until
that decision and package trust gates are approved, the proposed stable and
preview paths are not installed, reserved on a host, or made default handlers.

| In-package role | Stable candidate | Preview candidate |
| --- | --- | --- |
| Binary package/entry point | `symul`, `/usr/bin/symul` | `symul-preview`, `/usr/bin/symul-preview` |
| Private executable | `/usr/lib/symul/symul` | `/usr/lib/symul-preview/symul` |
| Resources and exact loader inputs | `/usr/lib/symul/cef` | `/usr/lib/symul-preview/cef` |
| Package copyright | `/usr/share/doc/symul/copyright` | `/usr/share/doc/symul-preview/copyright` |
| Desktop entry / same-size icon names | `org.symul.Browser.desktop` / `symul.png` | `org.symul.BrowserPreview.desktop` / `symul-preview.png` |

Use fixed absolute same-channel executable, resource and loader paths; no
PATH-discovered or shared-library fallback, cross-channel alias, desktop
action, MIME/default-browser registration or profile takeover. Code-bearing
files and checked directories in a future package are package-owned and
immutable to the ordinary invoking account; this is not the invoking-user-owned
portable tar launcher. Sharing ordinary parent directories is fine; sharing
regular files or masking a channel's directory with a file is not. No
cross-channel Depends, Provides, Replaces, Breaks, Conflicts, or transition
package. Real distro system dependencies would be reviewed separately.
See [Debian Policy on file replacement](https://www.debian.org/doc/debian-policy/ch-relationships.html#overwriting-files-and-replacing-packages-replaces).

## What the synthetic check proves

`python3 -I scripts/test-linux-deb-channel-paths.py -v` checks two explicit,
small in-memory manifests for canonical names, separate regular-member
ownership paths, declared root modes and IDs, same-channel launcher inputs,
and matching desktop Exec/Icon. Negative cases cover overlaps, aliases,
mismatched loader, desktop and icon, and takeover metadata. It does not read
the system, inspect a real executable, build a package or invoke dpkg.
The separate synthetic Debian version test checks only ordering; preview
sorts below stable without implying that either package can replace the other.

If the owner subsequently chooses to support both installed channels, a
separate ordinary-user launch gate must check actual reviewed package bytes,
exact data-tar and on-disk ownership, per-distro dependencies, independent
launch and normal sandboxing on Ubuntu and Debian. Upgrade/removal of one
channel must leave the other channel's files, registration and state intact.
Origin approval and notices, production launcher implementation and release
authorization are separate. Do not weaken the sandbox or infer co-installation
from these in-memory checks.
