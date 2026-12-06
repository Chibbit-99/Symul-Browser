# Symul bookmark store (standalone draft)

A versioned store for **new Symul-owned data**, independent of the desktop app.
It does not discover a profile, import legacy data, wire Session Links, add UI,
or implement private-window behavior. No root manifest, lockfile, workflow or
existing model is changed. Nothing calls this crate from the browser yet.

## API and format

- `Store::open(directory)` requires an explicitly supplied, existing directory.
  It reads `bookmarks.json` without creating anything. Only a missing data file
  means an empty snapshot. Missing directories, read errors, non-regular files,
  malformed JSON, invalid trees and unsupported versions return errors.
- `Snapshot::new(Vec<Record>)` reuses
  `symul_library_model::bookmark_tree::BookmarkTree::project` unchanged. The
  existing entry/depth limits, separate folder/link ID namespaces, parent
  validation, cycle checks and unique mixed sibling order apply. Records are
  returned and saved in parent-first tree order, not input or ID order.
- `Record::Folder` stores ID, optional parent ID, explicit sibling order and
  title. `Record::Link` additionally stores the exact URL string. IDs/order are
  caller supplied. The store does not generate IDs, deduplicate URLs or mutate
  individual entries; save is an explicit whole-snapshot replacement.
- `Store::save(snapshot)` commits that validated snapshot. `snapshot()` exposes
  the last successfully opened/saved snapshot, never a partially written one.
- JSON envelope version **1** is independent of the Cargo package version:

```json
{
  "version": 1,
  "records": [
    {"kind":"folder","id":7,"parent":null,"order":4,"title":"Synthetic"},
    {"kind":"link","id":9,"parent":7,"order":10,"title":"First","url":"https://one.example.test/a?x=1#part"},
    {"kind":"link","id":1,"parent":7,"order":30,"title":"Second","url":"https://two.example.test/b"}
  ]
}
```

Reads and encoded documents are capped at 1 MiB; each title/URL at 16 KiB;
link URLs must be nonempty. Other text is preserved as UTF-8, including case,
escapes, queries, fragments and Unicode. Unknown version-1 fields and duplicate
fields are rejected; there is no automatic repair or version migration.

**URLs are inert data**, not validated navigation destinations. This crate has
no networking/HTTP client, URL parser, CEF callback, icon fetcher or background
worker. Consumers must separately enforce navigation and display policy. Loading
must not be used to imply that any stored address is safe to open.

## Explicit Linux read-only directory

`linux_read::OwnedBookmarkDirectory` is an independent Linux-only reader; it is
not used by the browser and grants no save authority. Supply one existing
literal absolute path (maximum 4096 bytes and 64 components); no home, XDG or
profile lookup, symlink expansion, dot components or normalization. Ancestors
must be owned by root or the effective UID and not group/other writable, except
root-owned sticky ancestors such as `/tmp`. The final directory must be owned by
the effective UID and have mode 0700 or 0500. The data entry must be an
owner-owned, singly linked regular file of mode 0600 or 0400.

The reader holds the opened directory, not its pathname. Renaming or replacing
that pathname does not redirect it; opening a new capability is explicit.
A detached directory is unavailable. A committed same-directory file rename is
visible on a subsequent read; disappearance or replacement of a preflighted
file during a read fails rather than following it or reporting empty.
Only an absent data entry in the verified directory is empty; permission,
type, mode and data errors remain errors. The reader never creates, writes,
repairs, or follows symlink data and uses the same bounded version-1 decoder.
As with other reads, the OS may update access time. This is not a same-UID
attacker defense, mount/filesystem attestation, browser profile, or Windows API.

## Write and failure contract

1. Encode the validated snapshot in memory.
2. Exclusively create `.bookmarks.pending` beside the data file. Existing files
   or symlinks at that staging name block saving; they are never deleted by a
   failed create. This serializes writers following this protocol.
3. Re-read/validate the destination and compare its exact bytes with the handle's
   last successful open/save. Changed/deleted data requires reopening; unreadable,
   malformed or unsupported-version data is not replaced.
4. Write the staging file completely, sync its contents, and close it.
5. Recheck the destination, then rename the staging file over it. No truncate,
   remove-original or copy-over-original fallback exists. Rename is the commit
   point; no fallible operation follows it. On pre-commit error, the previous
   destination and in-memory snapshot remain unchanged.

The failure guard attempts to remove only this operation's staging file. If
cleanup fails or a process crashes before commit, a leftover staging file blocks
future saves; opening still reads the committed data. There is no automatic
staging-file recovery or deletion. After commit the guard is disarmed so it cannot
remove another writer's newly created staging file.

### Explicit limits

- The caller must control/trust the directory and its parent path. Symlinked data
  paths are rejected, but this is not a race-proof sandbox against an attacker
  replacing filesystem paths or a noncooperating writer between checks.
- Cooperating stale handles are rejected, not merged. There is no cross-process
  notification, generation counter, automatic conflict resolution or hostile
  filesystem defense.
- File contents are synced before same-directory rename. Standalone normal
  reopen is tested on Ubuntu and Windows; parent-directory fsync, power-loss
  recovery, network-filesystem semantics and Windows ACLs are not verified.
  Neither standalone reader establishes browser profile persistence.
- Do not point a test at an existing browser profile. Every filesystem fixture
  uses its own `tempfile::TempDir`. The only socket fixture is an ephemeral
  loopback listener used to detect unintended URL connections; it never contacts
  an external host. `tempfile` is dev-only, with its optional OS-random feature
  disabled. The original store uses standard-library filesystem operations;
  the descriptor-bound Linux reader uses the pinned Rustix dependency.

## Focused checks

Run independently of root Cargo and the native browser:

```sh
cargo fmt --manifest-path crates/symul-bookmark-store/Cargo.toml -- --check
cargo clippy --locked --manifest-path crates/symul-bookmark-store/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path crates/symul-bookmark-store/Cargo.toml
```

The suite covers exact two-link folder/order round-trip; read-only empty opens;
partial staging-write failure; occupied staging preservation; unknown versions
both at open and after an already-open handle; malformed/oversized/invalid-schema
inputs; unreadable paths; actual Unix `PermissionDenied`; stale handles; existing
tree-validator rejection; inert URL loads; and Unix symlink refusal. The Unix
permission test intentionally fails if run with privileges that bypass mode bits:
run it as an ordinary user rather than crediting an unobserved permission denial.

The private unit-test write seam injects failure **after writing part of the real
staging file**, without adding any public fault-injection API. A subsequent retry
also proves that the failed operation did not change the handle's baseline.

The dedicated bookmark-store workflow tests this crate separately on Ubuntu
and Windows. Root Foundation CI alone is not a bookmark-store test. The new
owned-directory tests run on Linux only.
