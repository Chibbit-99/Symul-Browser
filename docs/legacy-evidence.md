# Legacy migration evidence

This is Symul's local record of the old Rust fork, `Chibbit-99/scBrowser-in-rust`. It
preserves source IDs, observed behavior, and check results without depending on that
repository staying online. It does not include source files, archives, or logs from
the old project. Old results are not Symul results; the
[migration verification matrix](migration-verification-matrix.md) points to Symul's
own evidence.

## Migration roadmap

The old roadmap was reviewed in draft PR #34 at
`307f7626c671f98c80355b748a677e56e1daefa2`; the reviewed document had blob
`9547cb73ccc463bb83169950a0b63329ab8400e1`. Its plan was to use legacy behavior
as a reference, move independent features in small verified batches, and keep
installers and distribution approval separate. Current priority and evidence
live in [the matrix](migration-verification-matrix.md) and
[the intake notes](arena-intake.md).

## Pinned source baseline

The old Rust inventory used commit `799b9c2afe7fa1a87e1b9e36a218c285ed0c21a5`
and tree `01c827753cc54c965a85e8f2cf16aec8fcdd8ee4` (294 Rust files).
The ledger was `RUST_REWRITE.md`. The original project's behavioral reference
was pinned separately at `7b7943774120b021254a9174587c686e25fb14b6`.
A source hash is a reference, not a license grant or a Symul completion mark.

## Small Rust transfers

- Old PR #4 and commit `38b57935be0618e1bd8781774ecee9ad4b5b34b6` introduced
  the Rust tab-drag state and window-action models. The pinned tab-drag blob is
  `0707548e311d3641a0dc7acf81267284b9eb7667`. Symul's intake
  [inventory](migration-inventory.md) records the exact scope of reuse and adaptation.
- The old Rust crash backoff was introduced at
  `849bab8a8f08515d180f6d821cf586caeb9af7e6`. Symul retains its Rust blob
  `b1473b6dfbc7c48032d691ca74b473cbeb7c911e`. The project owner confirmed it
  was not derived from the original TypeScript.
- Old PR #23 commit `a04166558542f8a857d4e57ccd1d49873797fed3` supplied the
  cadence behavior reference: explicit deadline, late-tick handling, and cancellation.
  The Symul model does not include the old memory-pressure integration.

## Portable test evidence

Old Ubuntu non-desktop run `47281336217`, job `144867404212`, passed source
tests for crash backoff, cadence, tab controls, tab dragging, bounded snippets,
and layout/content primitives. This is a receipt for the pinned old Rust code,
not native Ubuntu, Windows, or product proof for Symul. The relevant local
models and their current tests are listed in the [verification matrix](migration-verification-matrix.md).

## Reader acceptance

The old draft PR #36, head `58489818540b8cffa6eea407c23526ef0854ee30`, recorded
a passing old Ubuntu desktop run `47288521055`, job `144890978204`, which tested
the synthetic merge `30047442d2ccdb11b6532bae5180ab9af73f4e21`. The separate old
standard and non-desktop workflows passed for the same PR head in runs
`47288521174` and `47288521026`. Only the behaviors (reopen, restart, reset and private
isolation) inform [Symul's Reader acceptance specification](reader-acceptance.md).
The old test source and its pass status were not carried over.

## Offline save

The recorded old draft PR #26 head was `6ee8f6303c260da4bff18bf05cf75030bfeb0c77`.
The earlier native run `47283852037`, job `144875651314`, used PR source head
`d4a618c1106aa97cef342aaa2a63a66d5b2c0ba6` and tested synthetic merge
`f8276dbdc0acaace0f1f480a25bca692dd950ad5`: 20 of 22 exercised scenarios passed.
The offline reopen never reached the expected document, so the saved stylesheet
was not verified. The notification-settings detachment scenario also failed.
[Symul #78](https://github.com/Chibbit-99/Symul-Browser/pull/78) verified an
independent local stylesheet control, not a complete-page writer.

## Multi-window testing

The old scratch range was
`799b9c2afe7fa1a87e1b9e36a218c285ed0c21a5` to
`2b4c560c141003ed8dc7bc07d06964a613ecad4f`. It added 832 lines across 31
diagnostic paths, with no committed product changes. Agent 4 observed clicks
landing in the higher window and early clicks reaching a sidebar before it
could receive input. The Symul QA requirement is to verify the intended
window, readiness of its control, and the resulting action in that window.
No old scratch scripts or workflows were imported.

## Other agent handoffs

- Old PR #22 at `72bd5d60cced516c2a47a53c07cb232bb807628d` and two separately
  reviewed patch exports covered address suggestions, library models, and other
  changes. The [local intake notes](arena-intake.md) separate what Symul shipped
  from inline-completion and assistant work that remains distinct.
- Old draft PR #28 at `cdb44593a2840fc2993e87647e05b51490636311` included
  source checks for layout, bookmarks, and image rules. The old Ubuntu desktop
  workflow passed in run `47282338472`, job `144870700488`; the old Windows
  non-desktop tests passed in run `47282338511`, job `144870700019`. Both tested
  synthetic merge `f34ad9e317d27c190ebb5b7a5f2ca17f21cb5742`. These do not
  validate an image-rule implementation in Symul. For the current baseline,
  see [the image-rule gap](image-rule-test-gap.md).

## Preservation limits

This record is not a backup. Identifiers and summaries do not retain the pointed-to
Git objects, unmerged changes, PR discussions or CI logs. Symul's own build and
verification do not need the old fork. If historical re-auditing or any unfinished
handoff still matters, retain the relevant authorized material privately before
deleting the fork. This record does not establish transfer or distribution rights.

## Other open legacy drafts

- Draft #35 at `a66e2bcd02940e3269596e7efac0a60e1e9561c6` was the old Web Search
  assistant bridge. Run `47282733360`, job `144872010807`, passed typed action,
  cancellation, stale-event and loopback tests. Ubuntu run `47282729716`, job
  `144871997200`, passed browser smoke at the same head without exercising native
  assistant dispatch. This is not an implementation in Symul.
- Draft #24 at `4bd02d441d0facd49ff562d71518dfcd92c2c79a` was earlier reporting
  and parity-tracker work. Ubuntu run `47245224680`, job `144746688751`, passed nine
  reporter tests and a native crash/clean-shutdown smoke against tested merge
  `bb4fd1c37af6a5f2361365bd2b51a75f9ed76618`. This is not reporting parity in Symul.
- Draft #6 at `eb4cbdae7b1d25aba79aea59cc1c42d9ef1a59ef` was a sidebar-click
  diagnostic. Run `47085943180`, job `144181886606`, observed two rail toggles and
  then failed on site appearance against tested merge
  `2e70e96b7917dab840dc25084ef635a7dcc52f6a`. No fix was demonstrated.

These IDs preserve what was left open, not the raw PRs, their comments or the run logs.
Any separately retained material should be limited to authorized work and should not be
published as part of Symul's source or releases.
