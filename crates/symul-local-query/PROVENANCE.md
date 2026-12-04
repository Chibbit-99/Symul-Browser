# Bounded local query provenance

This isolated crate does not run a browser. It is a standalone `symul-local-query` crate with no dependencies, lockfile import, CEF, native/browser access, URLs, history/bookmarks, storage, network, profiles, search providers, CSS/JS, original UI, or assistant calls. All tests use synthetic strings. No workspace or application dependency is added. Paste confirmed no conflicting work on reusable matching; #3's existing chrome and its tab-switcher filter are untouched. The generic label scorer has no tab model, recency sort, view, event, titlebar, or native navigation.

## Evidence and exact boundaries

- Old Rust `main` `799b9c2afe7fa1a87e1b9e36a218c285ed0c21a5`, tree `01c827753cc54c965a85e8f2cf16aec8fcdd8ee4`.
- `src/tab_text.rs` at that pin: `25045a2d0ff5c56facb9fe8d884e08e8f4122c26`; `tests/tab_text.rs`: `46eda0a8834941d4f5e4528f0b69025f17a2beeb`. Both introduced by `b99010ad4ae3d284cd916be9112efd6400bbaa00` and formatted by `2cf654c225574bfbeecc83e9c1afb19ddb3ffb61`. The old source claim remains Dot/rust-paste; no live code or ledger is changed.
- Only source lines 33–75, containing Rust-specific `prefix_units`, `suffix_units` and `original_bounds` (with crate-private visibility), are transferred straight into `src/boundaries.rs`. At original reference pin `7b7943774120b021254a9174587c686e25fb14b6`, `apps/desktop/src/main/tabText.ts` blob `91a6fa162da3c8b52e339bfa118f6250e899138d` executes browser scripts and directly slices the source using lowercase UTF-16 indices. It does not contain the Rust scalar-boundary helpers or lowercase-offset remapping. No old query/snippet/default constants, tests, cached text, script or page reads move.
- All query admission, bounded borrowed snippet response, generic ranker and synthetic fixtures here are new. Old `src/tab_tools/tabs.rs` `0b277edb695ec43b16fae28c8bce51544d0e7037` and original `packages/shared/src/tabs.ts` `5a5c147cf0751e87c6da6ec08ef2bb8d608de26b` both match title/URL/workspace concatenations and sort by recency; none of that transfers. This ranker operates on one bounded opaque-ID label, ordering exact, then prefix, then multiple-term results with caller-order ties. It never reads a tab or any other records. It is not another live tab switcher. No #22 or held-draft code is used.
- [Exact old Ubuntu non-desktop CI](https://github.com/Chibbit-99/scBrowser-in-rust/actions/runs/47281336217/job/144867404212) passed six `tab_text` tests: literal case/whitespace behavior, UTF-16-safe snippet context, first-match/count logic, remapping lowercase expansions, and source/query caps. This supports the old reusable algorithm; it does **not** certify this newly composed crate.

## Bounds and verification

- Raw query rejects above 192 UTF-16 units or 16 terms; labels consider at most 256 supplied rows of 384 units each and emit at most 24 ID/class results. Oversized labels are excluded, not silently made exact; oversize/row/result clipping is reported. First-seen ID is authoritative for the query. There is no global or persistent index.
- Text scanner bounds its prefix to 32,768 UTF-16 units before allocating lowercase text. It returns one borrowed snippet, at most 64 units of context per side, and a count capped at 64 (extra match flagged). Source clipping is visible even when no match is returned. Matching is Unicode lowercase, not locale-aware collation, accent folding, grapheme segmentation, or full Unicode case folding. Snippets match the normalized query literally against source whitespace; one set of native tests will be needed if ever integrated with page selection or browser input.
- Nine fresh synthetic tests are prepared: admission/collapse; Latin and multibyte offsets (dotted I, contextual Greek sigma); clipped/no-hit and capped-count distinctions; whole-scalar snippets; stable top-k ranks, identity conflicts and all result and row limits. Standalone CI checks locked offline tests, strict Clippy and formatting on Ubuntu and Windows. Keep it disabled from connectivity and do not automatically wire it into #3, omnibox or host start.
- Operational ownership: migration worker owns only this new crate proposal. Foundation, native look/navigation, layout, old unsettled claims, and all history/bookmark/browser/profile work remain excluded. Review exact bytes with the source owner and approving integrator before a scoped stage. A private test pass does not authorize distribution.

## Initial reviewed payload

- `crates/symul-local-query/Cargo.toml`: `8ea93d13517ff6289abea1ea82331879fa6fc39e`
- `crates/symul-local-query/src/lib.rs`: `dc42d114631cbda6785eb74a490a72eb304a9cbf`
- `crates/symul-local-query/src/boundaries.rs`: `df9ad9cc6e3d6c1254336bb8d452ef451d9acc0c`
- `crates/symul-local-query/src/query.rs`: `75ad937cd6bb9f84f02f2165e86c803dfd7f49b6`
- `crates/symul-local-query/src/text.rs`: `b0800940f4b906c4ee6591b6eecc3926145701c3`
- `crates/symul-local-query/src/labels.rs`: `0830012d8ad2bf0dd0798c1a5d6ad649cbc8ee45`
- `crates/symul-local-query/tests/query.rs`: `37ef27a800e49c05ba8274894e0e0e1330808fe4`
- `crates/symul-local-query/tests/text.rs`: `43e1f326de10aef9d79ed180e72042add1c48d16`
- `crates/symul-local-query/tests/labels.rs`: `45e254e63cd04c36a0102235214bc9a267be1b7e`
