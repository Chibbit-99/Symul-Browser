# Feature claims

Claim one user-visible behavior at a time. Record the owner, exact files or shared functions, the expected test, and evidence with platform and commit. A helper or mock is not an end-to-end pass. Leave existing ownership in the old repo until the feature's handoff is coordinated; do not duplicate an active claim across both repos.

| Feature | Owner | Scope | Acceptance and status |
| --- | --- | --- | --- |
| Sandboxed single-window Linux baseline | Dot, Rust integration | Cargo manifest, native entry, and first synthetic fixture | **In progress.** Fresh checkout builds; CEF opens one local page and closes cleanly in disposable Ubuntu/Xvfb. |
| Build and verification | Dot | Repository CI and setup docs | **In progress.** Non-publishing Rust format/lint, core tests, and desktop launch tests on exact commits. |
| Symul browser chrome | Pending | Compact tabs, current-tab control, and address/navigation surface | **Pending.** Real tab selection and keyboard focus with no privileged page access. |
| Windows entry | Pending | Platform bootstrap, runtime layout and native smoke | **Pending.** Real Windows launch and clean shutdown; Linux success is not proof. |

Agree on shared paths before coding. Use independently authored behavior and fixtures. Record provenance separately for any asset and keep releases approval-gated.
