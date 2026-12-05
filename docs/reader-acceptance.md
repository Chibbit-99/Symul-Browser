# Native Reader acceptance specification

**Status: specification only.** Symul has no native Reader: no Reader entry or exit, no
appearance controls, no rendered Reader surface, no profile-scoped persistence of Reader
preferences, and no private window. The four scenarios below are the acceptance contract
for when those exist. They adapt the behavioral checkpoints of the old repository's draft
[PR #36](https://github.com/Chibbit-99/scBrowser-in-rust/pull/36) to Symul's architecture
and test conventions; that PR's test implementation is behavioral reference only. Until
adapted tests pass against Symul's native Reader, this document is a specification and the
checks in `tests/reader_acceptance.rs` stay `#[ignore]`d with reasons. No portable model
test, no placeholder run, and no old-repository run claims acceptance.

## Preferences model — reuse, do not rebuild

All four axes come from the portable model in
[`crates/symul-content-primitives/src/reader_preferences.rs`](../crates/symul-content-primitives/src/reader_preferences.rs)
(merged in [#74](https://github.com/Chibbit-99/Symul-Browser/pull/74), owned by Dot). Do
not build a competing implementation.

| Scenario axis | Model type | Built-in default |
| --- | --- | --- |
| font | `Typeface` (`SansSerif`, `Serif`) | `SansSerif` |
| size | `TextSize` (`Reduced`, `Regular`, `Increased`, `Maximum`) | `Regular` |
| width | `LineLength` (`Short`, `Regular`, `Long`) | `Regular` |
| theme | `PageColor` (`FollowWindow`, `Daylight`, `LowLight`, `WarmPaper`) | `FollowWindow` |

The model is an inert typed value: `ProfileReader::snapshot()` / `from_snapshot()` carry
the normal-profile choices, `open_private()` copies them once into a `PrivateReader` with
no write-back path, and `ReaderUpdate::Reset` restores the built-ins. It performs no
storage, no rendering, and no UI. Persisting the snapshot into the disposable profile,
applying it to a rendered surface, and exposing four real controls are native-Reader work
required below; their storage format and control design are native decisions to
coordinate with the model owner, not invitations to fork the model. The model's own tests
(`crates/symul-content-primitives/tests/reader_preferences.rs`) verify these semantics
only — they are not Reader acceptance.

## Missing native capabilities and test hooks

| Capability | Needed by | Current state |
| --- | --- | --- |
| Reader entry and exit on an article | 1–4 | No Reader view, route, menu entry, or keyboard action exists in Symul. |
| Four appearance controls with observable active options | 1–4 | No Reader UI exists; each control must expose its active option semantically (accessibility / control state) so tests can observe it. |
| Rendered appearance applying the four choices | 1–4 | No Reader surface exists. Observation must come from outside the Reader document (chrome side, window sampling, accessibility tree) — never by enabling scripting in the article or relaxing its content isolation. |
| Profile-scoped persistence of `ReaderPreferences` | 1–4 | The model stores nothing and Symul has no settings persistence; save and read-back after reopen/restart are unimplemented. |
| Relaunch against the same disposable profile | 2, 3 | Every launch currently mints a fresh temp profile; a test hook following the existing `SYMUL_TEST_*` fixture-hook pattern is required. |
| Reader Reset control | 3 | No Reader UI exists; Reset must run through the actual control, not a test-only API. |
| Private window with copy-once isolation | 4 | No private window exists (`BookmarkScope::Private` in the library model is unrelated). |
| Synthetic Reader article fixture | 1–4 | Loopback fixtures serve ordinary pages; a disposable article for Reader entry does not exist. |
| Observable waits for Reader render, persistence, and shutdown | 1–4 | The `scripts/linux-*.sh` wait helpers cover window titles, menus, and chrome paint only. |

## Fixture and observation rules

- Disposable profiles and synthetic local loopback articles only; no remote addresses and
  no real user profiles.
- Strict Reader content isolation stays in force: do not weaken the Reader CSP and do not
  enable scripting in the article to make tests observable.
- Every checkpoint observes all three of:
  1. **Selected controls** — each control's active option, read semantically from the
     live control, never from serialized preferences alone.
  2. **Applied appearance** — the rendered Reader surface reflecting the choices.
  3. **Saved profile preferences** — read back from profile storage; after a restart this
     read-back must come from disk, not from process memory.
- Use observable waits (bounded polling of real state, as in `scripts/linux-smoke.sh`)
  for navigation, rendering, persistence, and shutdown. No fixed sleeps.
- Active HTML/SVG/JS file previews are out of scope for these scenarios.

## Scenario 1: Reopen

**Placeholder:** `tests/reader_acceptance.rs::reopen_keeps_all_four_reader_choices_selected_and_applied`.

1. Open a disposable synthetic article in native Reader through Symul's own entry
   control.
2. Change font, size, width, and theme through the four real controls, choosing a
   non-default value on each axis.
3. **Checkpoint A:** all three observations show the four chosen values — selected,
   applied, and saved.
4. Leave Reader, then reopen Reader on the same article.
5. **Checkpoint B:** all three observations again show the four chosen values — still
   selected, still applied, still saved.

Pass = A and B on the stated platform, with the commands and run link recorded as
described under Evidence.

## Scenario 2: Restart

**Placeholder:** `tests/reader_acceptance.rs::restart_keeps_all_four_reader_choices_selected_and_applied`.

1. Fresh disposable profile; choose non-default values on all four axes in Reader;
   **Checkpoint A** (all three observations).
2. Shut the browser down normally — observe the process exit the way the fixture scripts
   do (`kill -0` polling), never a kill.
3. Relaunch against the same disposable profile and reopen Reader. The article may be
   gone: recover or reload it from the loopback fixture if necessary. Preference
   persistence must not depend on retaining the article cache — the saved values live
   with the profile, not with the article.
4. **Checkpoint B:** all three observations show the four non-default values.

## Scenario 3: Reset

**Placeholder:** `tests/reader_acceptance.rs::reset_restores_defaults_that_persist_through_reopen_and_restart`.

1. Fresh disposable profile; change all four axes away from the defaults; **Checkpoint
   A** (all three observations).
2. Activate Reset through the actual Reader control — not a test-only API and not a
   direct model call.
3. **Checkpoint B:** all three observations show the four built-in defaults — selected,
   applied, and saved.
4. Leave and reopen Reader → **Checkpoint C:** the defaults are still selected and
   applied.
5. Normal shutdown, relaunch the same disposable profile, reopen Reader → **Checkpoint
   D:** the defaults are still selected and applied.

## Scenario 4: Private-window isolation

**Placeholder:** `tests/reader_acceptance.rs::private_window_reader_choices_never_reach_the_normal_profile`.

Pre-state: the normal profile has non-default values saved on all four axes
(**Checkpoint N0**: all three observations).

1. Open a private window and enter Reader. **Checkpoint P1:** the intended initial
   preferences are the copy-once seed of the normal profile's current snapshot (per
   `ProfileReader::open_private()`) — the non-default values from N0 — observed as
   selected and applied in the private window, while the normal profile still reads back
   N0.
2. Change all four axes privately. **Checkpoint P2:** the private controls and rendered
   surface show the private values; the normal profile's saved preferences still read
   back N0 unchanged, and the normal window's Reader (if open) is unchanged.
3. Reset privately. **Checkpoint P3:** the private Reader shows the four built-in
   defaults; the normal profile still reads back N0.
4. Close the private window. **Checkpoint N1:** the normal Reader's controls and saved
   preferences are unchanged (N0), including after leaving and reopening the normal
   Reader.
5. **No private persistence:** after close, no private value appears in profile storage;
   a later private session seeds again from the normal profile's then-current snapshot,
   never from the closed session's private values.

## Placeholders and promotion

`tests/reader_acceptance.rs` carries one `#[test]` per scenario, each `#[ignore]`d with
the capability it waits for, plus `specification_document_defines_all_four_scenarios`,
which pins this document's four scenario headings so the specification and the
placeholders cannot drift apart silently.

- `cargo test --test reader_acceptance` — the specification check passes and the four
  scenarios report `ignored` with their reasons. This is the current, expected state; it
  is not acceptance.
- `cargo test --test reader_acceptance -- --include-ignored` — each scenario fails with
  an actionable message; the placeholders never pass silently.

When the native capabilities exist, replace each placeholder with an adapted test — most
likely a dedicated `harness = false` CEF fixture plus a `scripts/linux-reader-fixture.sh`
driver with observable waits, following the existing fixture pattern — remove the
`#[ignore]`, and only then record evidence.

A test-only prototype (`tests/reader_prototype.rs`) already renders an already-supplied
synthetic article under the four preferences — a pure function over Dot's
`symul-content-primitives` model that exposes both the declared choice and the resolved
appearance. It is inert: no browser wiring, no extraction from live pages, no profile
persistence, no private-session use — and it satisfies none of the scenarios above, so it
is not evidence for any of them.

## Evidence and non-requirements

- Acceptance requires all four scenarios passing against **Symul's native Reader**, with
  observed active controls after reopening and after restarting, plus the private-window
  isolation chain, on the platform claimed. Record the exact commands, run links, and
  commit in `docs/feature-claims.md` and `docs/migration-verification-matrix.md`; propose
  those rows only when the evidence exists.
- Old-repository runs — including draft PR #36's green Ubuntu run — are old-browser-only
  evidence. No passing or completion claims are carried over.
- Portable model tests are model evidence only.
- **Not requirements from the old draft:** pixel coordinates, palette values, keyboard or
  tab counts, routes, storage paths, UI layout, styles, tokens, and branding. Symul's
  Reader chooses its own entry mechanism, controls, storage format, and visual design.
