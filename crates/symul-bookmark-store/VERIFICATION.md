# Standalone local verification

Scope: this crate only, Linux x86_64, ordinary user (UID 1001), disposable test
directories. This is not native-browser, real-profile, Windows, release, or
power-loss evidence. The draft PR records the exact tested commit.

## Environment and caveat

The sandbox had no installed Rust toolchain and cannot reach the ordinary Cargo
download hosts. Temporary tooling was installed outside the repository from the
npm `@rustbin/*-1.88.0-x86_64-unknown-linux-gnu` component packages (install scripts
disabled). The final checks used:

- `rustc 1.88.0 (6b00bc388 2025-06-23)`
- `cargo 1.88.0 (873a06493 2025-05-10)`
- matching Rust 1.88 rustfmt and Clippy

Cargo used an **external, temporary directory-source replacement**, not downloaded
crates.io archives. Compiled dependency sources came from their upstream GitHub
release tags; dependency manifests were normalized from crates.io-index metadata
retrieved via the GitHub API. Checksums in the crate lockfile are the published
registry checksums, but published archive bytes were **not** downloaded/verified.
Inactive target dependencies were available as registry metadata only. These
local checks therefore do **not** replace a clean, registry-backed CI run on the
exact commit. No toolchain, vendored dependency, source-replacement configuration
or temporary test data is committed.

The optional `tempfile` OS-random dependency is disabled. This affects only
dev-only temporary-directory naming, not the production filesystem implementation.

## Commands and observed results

With the temporary toolchain on `PATH` and `CARGO_HOME=/tmp/symul-cargo-home`:

```sh
cargo fmt --manifest-path crates/symul-bookmark-store/Cargo.toml -- --check

cargo clippy --offline --locked \
  --manifest-path crates/symul-bookmark-store/Cargo.toml --all-targets \
  --config 'source.crates-io.replace-with="local-vendor"' \
  --config 'source.local-vendor.directory="/tmp/symul-vendor"' \
  -- -D warnings

cargo test --offline --locked \
  --manifest-path crates/symul-bookmark-store/Cargo.toml \
  --config 'source.crates-io.replace-with="local-vendor"' \
  --config 'source.local-vendor.directory="/tmp/symul-vendor"'
```

- Formatting: passed.
- All-target strict Clippy: passed.
- Unit tests: **1 passed, 0 failed, 0 ignored**.
- Integration tests: **11 passed, 0 failed, 0 ignored**.
- Doc tests: 0.

Exact test names:

```text
tests::partial_write_failure_preserves_last_committed_bytes_and_snapshot
existing_validator_rejects_duplicate_order_missing_parent_and_cycles
loading_exact_loopback_urls_makes_no_connection_and_no_filesystem_changes
occupied_staging_path_fails_without_touching_good_data_or_foreign_staging
opening_missing_data_is_read_only_and_only_explicit_save_creates_a_file
permission_denied_data_is_never_overwritten
stale_handle_cannot_replace_a_newer_successful_save_or_deleted_data
symlinked_data_and_staging_are_refused_without_touching_targets
two_links_reopen_with_exact_urls_titles_folder_and_explicit_order
unknown_version_is_never_repaired_or_overwritten_including_after_open
unreadable_data_path_is_not_treated_as_missing_or_overwritten
malformed_missing_version_invalid_schema_and_oversized_data_are_preserved
```

The loopback listener test observes no connection to the exact stored URL during
three synchronous opens and checks unchanged data bytes and directory contents.
Together with the implementation's read-only filesystem path and lack of any
networking dependency/callback, this guards against fetch-on-load. It is not an
OS-wide packet capture or a claim about a future UI consumer.

## Required independent follow-up

Run the three ordinary commands in README on a clean runner with registry-backed
dependencies. Existing workflows are deliberately unchanged and do not test this
standalone crate. Their result must not be substituted for this crate's checks.
