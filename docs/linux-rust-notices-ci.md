# Linux Rust notices and SBOM review

**Plan only.** This audit did not build, download a CEF runtime, create a
reviewed notice bundle, or certify any license. Keep packaging gated until
the scoped graph and the actual notices are reviewed.

## Exact current evidence

- Symul main `e0575680ba2c356a6cd618d6f02ae221ed56a128`: root `Cargo.lock`
  blob `b08e881d10b2585b67412dcca745c4820faea9b0`, SHA-256
  `4f0f5e37cea2cf882e0647cacc98a821eabb5b098d05097bdc15d9bbf3d37949`.
  It contains 167 package identities: 163 from the registry and four local
  entries including the application. That is not a shipped package count.
- The root Linux `desktop` feature selects `cef` (its defaults disabled,
  `sandbox` enabled), `tempfile`, and local `symul-chrome`; `url` and local
  `symul-library-model` are ordinary root dependencies. The root's
  `symul-layout` dependency is dev-only. Separate bookmark/update/offline or
  Windows crate lockfiles are not inputs to this binary by virtue of being
  present in the repository. Trace the target graph rather than labeling
  by crate name or comparing package counts.
- Exact lock entries include `cef` and `cef-dll-sys` `158.0.0+158.0.6`,
  `tempfile 3.27.0`, `url 2.5.9`, and `download-cef 3.0.1`. The matching upstream
  [cef-dll-sys build logic](https://github.com/tauri-apps/cef-rs/blob/32107920c9e9a4ffcd30a8a9bd7243f40d875122/sys/build.rs#L165-L172)
  links the Linux `libcef` dynamically. The downloader belongs to the
  build path; its separate downloaded CEF binary is not covered by Cargo
  crate checksums. Review that payload separately even when the Rust
  graph tools say all Rust packages are recognized.
- The [Ubuntu compiled-step witness](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47496024012/job/145599210990)
  at `dfe46bd4216d80c9db38581189bf44ee73055805` used the identical root lock
  and listed 102 distinct locked identities as `Compiling` during its
  native dev-profile build. Caching can hide some dependencies, and this
  output mixes host tools and normal libraries. It does not establish the
  linked Release graph or the license inventory.
- The committed root `LICENSE` is the Apache 2.0 text; root and two local
  runtime crate manifests do not declare `license`/`license-file`.
  Confirm how the reviewed root license/provenance applies to each local
  component; do not invent manifest labels or assume transfers are cleared
  from the crate name. No reviewed `RUST-DEPENDENCIES.txt` or SBOM is
  committed. The [distribution guide](linux-distribution.md) requires
  actual review; its static fixture proves notice filenames and digests
  are gated but does not inspect notice obligations or their meaning.

## Non-publishing CI plan

Use a read-only permission workflow, exact checkout/lock and Rust toolchain
pins, fresh runner-owned scratch, a locked public crate-source cache, and
no release/deploy credentials or upload steps. Source intake may separately
use `cargo fetch --locked --target` under its normal registry policy; this
fetches crate sources, not the CEF archive, and does not run `build.rs`.
Run all review passes offline after the cache is ready. A missing crate,
mismatched lock or missing notice evidence is a blocker, not permission to
vend packages or run a browser.

Capture both the [target-filtered dependency graph](https://doc.rust-lang.org/stable/cargo/commands/cargo-metadata.html)
and [normal/build edge report](https://doc.rust-lang.org/cargo/commands/cargo-tree.html)
using the same target/features planned for the Linux Release binary:

```sh
set -eu
target=x86_64-unknown-linux-gnu
# Run with the protected checkout and approved pinned Rust toolchain.
[ "$(rustc -vV | sed -n 's/^host: //p')" = "$target" ]
cargo metadata --frozen --manifest-path "$checkout/Cargo.toml" --format-version 1 \
  --filter-platform "$target" --no-default-features --features desktop \
  >"$scratch/cargo-metadata.json"
cargo tree --frozen --manifest-path "$checkout/Cargo.toml" --target "$target" \
  --no-default-features --features desktop --edges normal,build \
  >"$scratch/cargo-normal-build.txt"
```

Traverse the resolved `symul` root, not the metadata `packages` catalog.
Resolve by full package identity (name, version and source), preserve
target/feature and edge evidence, omit dev paths from the release candidate
and record separate roles for normal, build-host, proc-macro and generated
native components, preserving multiple roles when a dependency is shared.
Keep a build inventory even when build-only tools are not distributed.
`cargo tree`, metadata and an SBOM are inputs, not exact linked-byte proof.
Before delivery, reconcile the actual approved `--release --bin symul`
compiler-artifact/build-script receipts and static ELF dependency inventory.
Include any shipped toolchain/runtime notices not represented by Cargo;
system libraries needed on the host are not necessarily files we ship.

### Maintained tooling for review candidates

- Generate an offline license report with approved
  [cargo-about 0.9.3](https://github.com/EmbarkStudios/cargo-about/releases/tag/0.9.3),
  pinned and verified independently under the workflow's tool intake. Use
  `generate --frozen --fail --format json` with the same manifest, target
  and feature selection. Do not use an all-features or all-targets default.
  Set only reviewed configuration decisions; dev-only can be omitted from
  the release view, but keep build scope for review. The
  [generation options](https://github.com/EmbarkStudios/cargo-about/blob/0.9.3/src/cargo-about/generate.rs#L44-L95)
  explicitly allow fallback synthesized license text when offline sources
  lack the actual license file. A successful generator result is therefore
  not acceptable as the sole notice evidence.
- Generate a candidate CycloneDX BOM with approved
  [cargo-cyclonedx 0.5.10](https://github.com/CycloneDX/cyclonedx-rust-cargo/releases/tag/cargo-cyclonedx-0.5.10),
  `--target x86_64-unknown-linux-gnu --no-default-features --features desktop
  --describe binaries --format json --spec-version 1.5`. The
  [plugin's documented options](https://github.com/CycloneDX/cyclonedx-rust-cargo/blob/cargo-cyclonedx-0.5.10/cargo-cyclonedx/README.md#L31-L85)
  do not provide a lock flag. Run in an isolated copy with `CARGO_NET_OFFLINE=true`,
  require exact lock/manifest bytes unchanged and reconcile its `symul`
  component identities to the separately frozen graph. Validate against
  the pinned CycloneDX schema; never present this Rust-side BOM as a
  complete Chromium or installer BOM.

### Fail-closed review receipt

Match the candidate graph to a reviewed receipt keyed by exact component
identity. For each included component retain its scope, published crate
source/checksum, declared license expression, chosen reviewed terms when
there is a choice, the matching license/notice paths and SHA-256 values,
and the reviewer decision. Check real license/notice bytes from the exact
source; if the published crate omits text, use a separately reviewed exact
origin/commit/file, not a guessed upstream license or a generic template.
Retain required attribution and applicable license exceptions/additional
terms. Manual clarification is per identity/version and exact bytes.

Compare scope and coverage in both directions. Fail on omissions,
unexplained extras, same-name different versions/sources, changed hash
or chosen-expression drift, unreviewed `LicenseRef`/ambiguous metadata,
fallback-only license text or missing copyright notices. A package present
only in build tooling must not be silently labeled shipped, nor may it be
discarded if its generated or bundled contents enter the deliverable.
Record receipt inputs, exact tool versions, release graph evidence and
normalized output digests. Generate the real `RUST-DEPENDENCIES.txt` from
the reviewed attributions only after matching this receipt; hash and
pass those final bytes to the packager. Until then CI may report coverage
and gaps, but should not attach an installer or publish a notice claim.

### CEF stays separate

Treat the approved exact CEF binary and its redistributable resources as
non-Cargo shipped components. Follow
[the CEF intake evidence](linux-cef-intake-evidence.md): the CEF root
source license is pinned separately, while the matching archive root
`LICENSE.txt` and actual Chromium `CREDITS.html` still need byte-exact
verification from the approved archive, before flattening discards the
root license. Preserve the approved CEF license and credits and account
for other applicable bundled material independently. A Rust SBOM,
`archive.json`, SHA-1 catalog receipt, or successful CEF launch cannot
replace that review.
