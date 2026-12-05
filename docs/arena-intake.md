# Arena intake for Symul

The source repository and its checklist stay separate from this project's record. Passing old CI only verifies the original tree. Each Symul slice must pass its own checks before getting product credit.

| Source handoff | Intake decision | Destination and status |
| --- | --- | --- |
| Arena 5 portable address completion, `4d762555f7a903141ebc7542ef5743eb3674e77d`; supplied SHA-256 `b7b0d748a5b881fcc41cade5be239bee60068fe4863c4fb7542797d09e87d7c6` | Use the behavior proposal. The patch depends on the old omnibox module and calls out its reference TypeScript. Do not apply the patch or import icons, hints, assistant kinds, or the old tracker. | Independent `symul-chrome::address_completion`: literal local-only suffix, known end-of-field typing, UTF-16 selection and guarded acceptance. No native address-bar integration, candidate lookup, network or navigation. |
| Arena 5 assistant/library/new-tab, `c7e3f092529564449772368cce615be8fd02ea12`; supplied SHA-256 `35438f96be43cb392943264d7b165f3ccf2c45a27b4c509fffca70f96c7a5ab4` | Separate review; not a prerequisite for address completion. | Pending selected behavior and dependency review. No legacy profile, old registry, runtime provider tests, assets or tracker imported. |

Native completion remains gated on an actual editor trace establishing an ordinary insertion, known selection and composition status, invalidation when the tab or editor changes, and no navigation on preview or acceptance alone.

## Full migration queue

Use the old default branch at `799b9c2afe7fa1a87e1b9e36a218c285ed0c21a5` plus the six handoffs below as evidence, not ancestry. Group its feature ledger by user-visible Symul behavior; do not carry over original file checkmarks. Apply the older CI reports only to their original snapshots. Review each compatible reuse separately for provenance, effective permission, and dependencies; implement missing or uncleared behavior independently.

| Lane | Verified source snapshot or handoff | Symul disposition and next gate |
| --- | --- | --- |
| Arena 1: Reader appearance | [Draft #36](https://github.com/Chibbit-99/scBrowser-in-rust/pull/36) at `58489818540b8cffa6eea407c23526ef0854ee30`, three source workflows green; [Ubuntu live result](https://github.com/Chibbit-99/scBrowser-in-rust/actions/runs/47288521055). | Portable typed appearance and copy-once private isolation are in this review. Then a real Reader, settings persistence, restart/reset/private tests, and an isolated rendered-page security review. Do not import old Reader CSS, HTML, setting storage, or active-file preview. |
| Arena 2: history confirmation | No patch or open PR in the handoff; the reported branch is not available. | Existing generic confirmation model is not a History clear action. Later use an owned native history fixture with first action, blur/expiry, held Enter/repeat, two deliberate presses, and no accidental removal. No credit for an unrun test. |
| Arena 3: page export and browser readiness | [Draft #26](https://github.com/Chibbit-99/scBrowser-in-rust/pull/26) at `6ee8f6303c260da4bff18bf05cf75030bfeb0c77` publishes three separable patch descriptions. Earlier [native source run](https://github.com/Chibbit-99/scBrowser-in-rust/actions/runs/47283852037/job/144875651314) executed 22 scenarios: 20 passed, complete HTML computed style and Notification Settings detachment path did not pass. | Keep Symul's own CEF runtime discovery. Portable filename suggestion is the first slice; it does not write files. Scope a separate complete-save architecture, path containment, atomic writes, active content, and offline verification before enabling it. Independently account for Watch picking, notifications, bookmark results, session/diagnostic work and settings; do not transfer the aggregate PR. |
| Arena 4: multi-window sidebar and workspaces | [Exact scratch comparison](https://github.com/Chibbit-99/scBrowser-in-rust/compare/799b9c2afe7fa1a87e1b9e36a218c285ed0c21a5...2b4c560c141003ed8dc7bc07d06964a613ecad4f): 31 diagnostic/fixture/workflow paths, 832 insertions, zero deletions and no product source; a copied scenario showed a click arriving before the intended sidebar drew, not a proven exact-CI root cause. | Reference only: wait for the exact target window and its actual interactive view, not a title or fixed sleep. No scratch workflow or branch merge. Workspaces and cross-window move/remove remain unmigrated unless separately verified. |
| Arena 5: address bar, library, assistant, UI | [PR #22](https://github.com/Chibbit-99/scBrowser-in-rust/pull/22) at `72bd5d60cced516c2a47a53c07cb232bb807628d` plus the two byte-verified exports above. | Address completion model [#72](https://github.com/Chibbit-99/Symul-Browser/pull/72) merged; no editor integration. Bookmark-folder model [#73](https://github.com/Chibbit-99/Symul-Browser/pull/73) tests mixed ordering only; no organizer yet. Inventory site controls, tab/workspace UI, new-tab defaults, and assistant actions separately; no legacy provider/UI/profile imports. |
| Arena 6: layout, settings, bookmarks, site content | [Draft #28](https://github.com/Chibbit-99/scBrowser-in-rust/pull/28) at `cdb44593a2840fc2993e87647e05b51490636311`; source receipts include Windows portable tests and Ubuntu native bookmark/image rules. | The Symul layout model and split fixtures are separate evidence, not full native split or old-schema compatibility. Prioritize split/layout, bookmark-all-tabs, and settings; define a separate origin-scoped image-rule and privacy verification. Reports depend on their implementation. Do not copy old release history/styling, hosted configuration or workflows blindly. |

Still to reconcile outside these handoffs: the complete old-main feature ledger, verified Codex work, and all destination product gaps. Product status must distinguish portable logic, native control behavior, durable profile behavior, Windows execution, and owner-approved distribution. No old branch merge, user-profile import, release, or new runtime trust change is implied.

### Old main coverage baseline

The frozen old-main checklist contains **512 tracked rows**: 155 marked Done, 155 In progress, 202 Pending. This counts original files, not Symul features or migration progress. Reference-only rows and the old VPN/Terra Code exclusions are not product parity claims.

| Old checklist area | Rows | Destination acceptance route |
| --- | ---: | --- |
| Desktop process + preload | 154 | Native CEF lifecycle and browser controls, then independently reviewed site/extension boundaries. No Electron preload replication. |
| Desktop interface + reusable UI | 130 | Fresh native controls based on Symul's design; real narrow-window, keyboard and ownership checks. |
| Shared browser logic + AI provider library | 111 | Individual portable models first, then native wiring and exact feature tests; AI requires its separate consent/transport gates. |
| Hosted assistant service | 19 | Identify compatible behaviors separately from the old hosted implementation. No live service or provider from this migration. |
| Desktop packaging + CI, workspace and root | 32 | Linux and Windows verification first; separate release authorization and properly licensed distribution. |
| End-to-end tests + asset | 66 | Independently authored fixture scenarios, new or verified licensed assets, and separate exact Windows/Linux outcomes. |

Tackle usable slices in this order while running independent checks in parallel: core browser controls and organizer, Reader/export and local content, split/workspaces and profile/site controls, then remaining validated assistant and distribution work. Each lane needs its own known-good and rejected-case acceptance. A model behind an unused API is not a completed browser feature.
