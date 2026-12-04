# Selective Rust intake

Work in small, reviewable transfers. No old branch ancestry is brought into this repository. The prototype remains a design reference, not a dependency. See the [feature ledger](feature-claims.md) and [UI direction](ui-direction.md); active claims in the old repo are unchanged.

## Transfer 1: tab-drag preview lifecycle model

| Path | Decision and evidence |
| --- | --- |
| [Old Rust `src/tab_drag_state.rs`](https://github.com/Chibbit-99/scBrowser-in-rust/blob/799b9c2afe7fa1a87e1b9e36a218c285ed0c21a5/src/tab_drag_state.rs), blob `0707548e311d3641a0dc7acf81267284b9eb7667` | **Reviewed for private transfer**, introduced as a new Rust file by [PR #4](https://github.com/Chibbit-99/scBrowser-in-rust/pull/4) in `38b57935be0618e1bd8781774ecee9ad4b5b34b6`. The transferred Rust code is exact apart from two neutralized doc-comment lines about eligibility. |
| `crates/symul-portable/Cargo.toml`, `src/lib.rs` within that crate | **New for Symul**, dependency-free isolated library with publishing disabled. No root manifest, launcher, CEF hooks, runtime resources, or internal schemes consumed. |
| `crates/symul-portable/tests/tab_drag_state.rs` | **New synthetic fixtures** for eligibility, generation-checked capture/paint, reused preview IDs, duplicate acknowledgments, and cancel/restore. The old test file was not transferred. |
| Native drag/capture/compositing integration | **Hold** until Symul has stable native tab lifecycle and a defined disposable CEF test. No pixels, encoded preview URLs, stored data, renderer scripts, or IPC are accepted by this crate. |

**Provenance and license boundary.** In the pinned TypeScript reference the implementation uses a Zustand state store, asynchronous screenshot strings, ID comparisons, and IPC/animation-frame callbacks. The separately authored Rust file uses a typed four-phase state model with opaque preview handles and generation-bearing receipts. It does not copy the reference's store, screenshot/string, IPC, or animation implementation. Functional behaviors (such as waiting for paint before hiding a page) are the comparison points. The original project's all-rights-reserved license remains relevant to its material; this intake brings in no original-project source or art, adds no SPDX license, and is not a legal clearance or release permission. Old main has no project-level license grant recorded in its tree.

**Dependency closure.** The model uses only Rust language and standard facilities; its module has no imports, external crates, `include!`, or I/O. The new crate can be built independently with `cargo test --manifest-path crates/symul-portable/Cargo.toml`. There is no dependency on the old `Cargo.toml`, browser, or profile format. [Old exact non-desktop CI](https://github.com/Chibbit-99/scBrowser-in-rust/actions/runs/47281336217/job/144867404212) ran all six source model tests successfully on `799b9c2afe7fa1a87e1b9e36a218c285ed0c21a5`; test evidence in one repo is not a run of the fresh suite in the other.

**Proposed owner and follow-up gate.** Migration worker owns only this library intake. The future native tabs owner should add an isolated Ubuntu CEF smoke on a disposable profile: with two local synthetic tabs, cancellation must restore content after a preview hides it, and a delayed acknowledgement from an earlier drag of the same tab must never hide the current page. Test active/split exclusions and leave native drag unverified until that run exists. No claim or checkbox in either ledger changes through this intake.

## Next candidates: behaviors only, not repository copies

- **Replace independently: current-tab switcher.** Use titles of currently open tabs supplied by Symul, stable tab IDs, keyboard selection, Escape, and narrow-width focus. Do not copy `src/tab_text.rs`, `src/tab_tools/tabs.rs`, or their tests: the old text helper includes content-search policy and old shared tab types; this first slice needs no DOM extraction, navigation or old renderer. Coordinate a new local model only after the foundation and tab identifiers are stable.
- **Hold legacy address code and fixtures.** The existing `src/navigation.rs` and `tests/navigation.rs` combine web input with legacy internal routes, provider aliases, local-file, app, and script handling. Symul foundation owns a separate first-launch policy; don't duplicate that claim.

**Always excluded from this intake:** original TypeScript branch/history, Python prototype files, copied or adapted CSS/icon/design tokens and generated UI, old product branding, browser profiles and credentials, bundled caches/binaries, and unreviewed dependency manifests. Third-party code/art, including the eventual CEF runtime, needs its own version/provenance and notices. The branch does not publish, deploy, reopen old PRs, or change repository visibility.
