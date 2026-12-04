# Feature claims

Claim one user-visible behavior at a time. Record one owner, exact files or shared functions, expected test, and platform evidence. Portable model tests do not establish browser integration. Keep ownership in the old repo until the specific handoff is coordinated; do not claim or overwrite active Arena or Codex work.

| Feature | Owner | Scope | Acceptance and status |
| --- | --- | --- | --- |
| Sandboxed single-window Linux baseline | Dot, Rust integration | `src/linux.rs`, native entry, local fixture | **Verified on Ubuntu.** A disposable CEF window opens the local page and closes normally in [main CI](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47285939746). This does not verify a packaged build. |
| Build and verification | Dot | Repository CI, smoke scripts, developer docs | **In progress.** Use exact green run and commit per platform; no publication from this work. |
| Native address and navigation | Dot, Rust integration | `src/linux.rs`, `src/linux/navigation.rs`; Dot owns the smoke script | **Verified on Ubuntu main.** [Native CI](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47288225640) exercises physical address entry, a local redirect, Back, Forward, Reload, and close. |
| Compact tab strip and switcher | Dot, Chrome model | `crates/symul-chrome/`; native adapter not yet assigned | **Six live tabs verified on Ubuntu main.** [Native CI](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47299608537) covers Ctrl+W, title switcher, physically narrow overflow, full cycling, independent history and no reload on switch. Durable sessions and Windows remain separate. |
| Fractional layout and content operations | Dot, Layout and Migration | `crates/symul-layout/`, `crates/symul-content-primitives/` | **Models verified.** Separate native checks required for resizing, split view, print/ICO handling, and deliberate confirmation. |
| Library search and bookmark review | Dot, Library model | `crates/symul-library-model/` | **Models verified.** No live history, bookmark storage, or deletion attached. |
| Bounded local search and snippets | Dot, Migration | `crates/symul-local-query/` | **Models verified on Ubuntu and Windows.** [PR #9](https://github.com/Chibbit-99/Symul-Browser/pull/9) tests result caps and scalar-safe snippets; no browser access. |
| Windows entry | Unassigned | Platform bootstrap, runtime layout and native smoke | **Pending.** Windows model checks are not a desktop build or launch. |
| Installers and distribution | Unassigned | Package launcher, dependency notices, installers | **Pending and not authorized for publication.** Development verification is not release clearance. |

Agree on shared paths before coding. Independently author behavior and fixtures, record proven transferable Rust separately, and hold unknown provenance rather than importing old source, styles, or profiles.
