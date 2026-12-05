# Linux two-window acceptance plan

**Status: specification only — no native multi-window verification.** At the base
snapshot `32c4dc5`, Symul creates one native `HostWindow`; there is no New Window
entry point. The test-only `src/linux/window_lifetime.rs` model is not evidence of
two native windows. This plan adds no host, shutdown wiring, fixture runner, or CI
workflow. The four scenarios below are a future acceptance contract, not results.

## Scope and prerequisites

- Use two top-level windows **in one Symul application process**, not two launches
  and not two tabs or split panes. Call the initially created window A and the
  secondary window B. A future native creation path must be available before any
  scenario can run. Do not invent a current shortcut or silently substitute a
  test-only imitation for the production window-creation/lifetime path.
- [#86](https://github.com/Chibbit-99/Symul-Browser/pull/86) owns shutdown wiring for
  the existing single window. Reuse that work and its lifetime ownership; do not
  implement a second shutdown mechanism here.
- [#87](https://github.com/Chibbit-99/Symul-Browser/pull/87) owns Dot's one-window
  default beforeunload Cancel/Leave probe. These pages have **no beforeunload
  handler**; dialog behavior is not part of this plan.
- No workspace/sidebar feature is presumed. Test existing native chrome and
  synthetic page controls. Workspace removal, shared state changes, and title
  changes alone cannot prove which window received input.
- The old fork's scratch comparison at `2b4c560` and wrong-window/readiness runs
  are behavioral warnings only. Import no old scratch files or workflows and
  transfer no passing claim from them.

## Future fixture contract

Follow the repository's dedicated CEF fixture and Linux driver pattern when the
native prerequisites exist; do not enable a production remote-debugging endpoint
or relax content security to obtain evidence. The following observations are
**requirements for a future harness**, not hooks supplied by this change.

### Unique pages and independent observations

Run on isolated X11 (Xvfb plus a window manager), with a disposable profile and
loopback-only synthetic resources. Start a fresh process and fixture state for
each scenario/close order. Record the actual browser process PID and exit status,
not just a launcher PID. Serve distinct paths such as `/RUN/a/start` and
`/RUN/b/start` with fresh per-run tokens, distinct visible labels/colors and exact
unique titles. Each page has an independently owned text field, a click button,
and a navigation link to its own `/RUN/OWNER/next` document.

Expose per-document identity/generation, field value, key and click event sequence
numbers, and committed URL through read-only observations. Bind observations to
exact native window, browser ID, frame/document generation, and A/B token; never
attribute an event solely from the URL requested. A loopback request log is useful
secondary evidence but cannot by itself identify its window. Native control state
must come from the actual attached control/accessibility state; fixture observations
must not invoke the action or mutate focus/state to manufacture success.

Before and after each action capture both owners' URLs, document identities,
field values, counters, and native active/focus ownership. Unexpected activity in
the other window fails the step even if the target also changed. For negative
checks, obtain fresh acknowledgments from both live renderers **after** the input
has been processed and UI/renderer observations have drained; a cached snapshot
or a single early unchanged read is insufficient. Preserve cumulative counters
so a transient wrong-window event cannot disappear before sampling. If this
ordering cannot be established, report the negative assertion as unverified, not
passed. Bounded polling intervals are scheduling only, never evidence of readiness
or absence of input.

### Exact window identity

1. Discover candidates owned by the recorded application PID, using an anchored,
   escaped full title containing the run token only as a discovery aid. Require
   exactly one candidate per owner, never `head -n 1` or a broad title match.
2. Record distinct X client window IDs `WA != WB`. Verify PID ownership, mapped
   state, and each ID's binding to its CEF window/browser and unique document.
   Distinguish client IDs from window-manager decoration/frame IDs and children.
3. Thereafter activate, move, query, sample, and close by the recorded exact ID.
   Revalidate its ownership and document mapping before every action; navigation
   changes the title, not the identity used for targeting. A vanished/reused ID,
   duplicate match, third unexpected app window, or ambiguous mapping fails.

### Observable readiness gate (before every input)

Poll bounded predicates with named deadlines and fail with the last observed state;
never use a fixed sleep, window visibility, address-bar presence, or HTTP 200 as
a substitute for an interactive target.

- The exact target client window is alive, mapped, not closing, and active according
  to both the window manager and native host. Its browser/view is live, attached
  to that window, and projects the expected current document.
- The **specific control to receive this action** is attached to that window,
  drawn, visible, enabled, and has nonempty measured bounds. Page controls also
  have layout/paint confirmation and installed handlers for this document
  generation; a ready title emitted before this point is invalid evidence.
- For keyboard input, confirm the exact editor/view owns effective input focus.
  A background window may retain an internal focused-control pointer: assert it
  is not the active input owner, rather than assuming that pointer must be null.
- For pointer input, translate the live control bounds into screen coordinates,
  confirm the point is within them, and resolve the topmost client/child at that
  point back to the intended window. Recheck after moving the pointer because
  focus-follows-mouse may alter state. Activation success alone is insufficient.
- Capture ownership immediately before dispatch and verify the actual receiver
  afterward. Ordinary screen pointer/keyboard events must exercise real routing;
  synthetic direct-to-window/DOM dispatch cannot bypass overlap or focus checks.

## Scenario 1: Bidirectional input ownership

1. Open A and B via the future native path; record `WA`, `WB`, distinct browsers,
   and both start-page baselines. Place them non-overlapping.
2. Activate WA and satisfy the gate for A's page field. Type a fresh A-only token.
   Require A's field and key observations to reflect exactly that input, with A
   the effective input owner. Require B's field, event counters, URL and document
   unchanged and B not the effective input owner.
3. Gate and click A's button. Require only A's click sequence to advance once.
   Use A's native address control (currently control ID 102, scoped under WA),
   verify its actual editor focus, and enter A's distinct loopback next URL.
   Require A's committed next document and painted label, while B remains at its
   original document with no key, click, or navigation activity.
4. Repeat field entry, button click, and native address navigation with roles
   reversed and a fresh B token, using B's exact ID and current bounds. A's new
   baseline must remain unchanged. Take paired post-input observations each time,
   not just one final screenshot. No outcome based on shared workspace removal
   counts as routing evidence.

## Scenario 2: Overlap rejects the wrong receiver

1. With fresh A/B pages, measure both buttons. Overlap the windows so a screen
   point in A's button is covered by B's button. Raise/activate B and verify
   stacking and the actual topmost client at that point is WB, not WA. Ensure
   pointer movement does not invalidate that arrangement; otherwise fail setup.
2. Request a guarded click intended for A **without raising A to repair the
   precondition**. The gate must return an explicit wrong-topmost-window rejection
   and dispatch no click. Require both click counters unchanged via fresh paired
   observations. A timeout, silent activation/retry, or a generic "no change"
   result does not demonstrate this rejection.
3. Calibrate the result oracle in a separate deliberate misroute subcase: bypass
   only the harness gate and send one ordinary screen click at the covered point.
   Require B's click receipt to advance and A's to stay unchanged. The A-success
   evaluator must return **rejected: wrong receiver**, even if both windows later
   show a similar/shared effect. Treat that expected rejection as the subcase's
   outcome, never as a successful A action. If neither page receives it, the
   calibration is inconclusive/fails setup, not a passing negative test.
4. Save the new paired baseline, raise A, remeasure and satisfy the full gate.
   Repeat the click: exactly A advances, B does not, and effective focus is A's.
   Repeat the covered/guarded/calibration/recovery chain with A and B reversed.
   Capture stacking, point/geometry, exact IDs and paired event receipts for each
   phase. This distinguishes rejection by the harness from any nonexistent
   product promise that a covered window can intercept physical clicks.

## Scenario 3: Close A first, B survives

1. Fresh process: open A and B, establish readiness and perform a paired routing
   check. Keep one ordinary synthetic tab in each; no pending dialogs/downloads.
2. Activate exact WA and request its normal native close (for example WM close or
   Alt+F4 after verifying active WA), not process termination or a test-only destroy.
3. Wait for WA's native destruction and its owned browser-close receipts to drain.
   Require WB to remain owned, mapped and usable, and the application process to
   remain alive without shutdown committed. A remaining painted/frozen window or
   `kill -0` alone is insufficient.
4. Using WB and newly gated controls, type a new B token, click B's button, and
   navigate via B's actual address editor to a fresh loopback document. Require
   exact B receipts and painted result. No recreation of A, crash, or restart is
   allowed. The closed A identity must not receive further events.
5. Close exact WB normally. Wait for all remaining browser/window close receipts,
   disappearance of both owned windows, and normal application exit status 0
   within the deadline. Process exit before this last close is a failure; hanging
   afterward is a failure. Record a successful `wait`/exit status as well as PID
   liveness observations. Cleanup kills after a timeout never count as exit proof.

## Scenario 4: Close B first, A survives

Repeat Scenario 3 in an independent fresh process with B closed first and A as the
survivor. Require B's native/browser destruction, no application shutdown while A
remains, fresh field/click/native-address navigation receipts in A, and normal
exit only after A's final close and all owned close receipts drain. This must not
be inferred from the A-first run or from portable lifetime tests.

## Evidence, failures, and promotion

For each phase retain: commit and command, environment/CEF version, run token,
process PID and exit status, A/B XIDs and native/browser/document mapping,
monotonic action/observation sequence, readiness predicates, active/focused owner,
control geometry, stacking/hit-test data, paired before/after receipts, loopback
requests, and labeled screenshots. Screenshots supplement event ownership; they
do not replace it. On timeout preserve those artifacts and the last failed
predicate before bounded cleanup of only the owned process/windows/profile.

This document keeps all four scenarios as a plan only; it ships no ignored Rust
placeholders or executable acceptance checks.

Once Dot's two-window fixture is runnable, the next QA task is to check whether
it catches Scenario 2's deliberate wrong-window input. Record the actual receiver
and the evaluator's rejection; do not infer this from a guarded no-dispatch result.

When native capabilities exist, adapt the native fixture/driver to exercise the
real creation, input and close paths. All four
scenarios, including the wrong-receiver calibration and both close orders, must
pass on Linux before proposing native multi-window evidence in
`docs/feature-claims.md` and `docs/migration-verification-matrix.md`, with exact
commit/run links and scope. Documentation review, single-window #86/#87 results,
portable models, and old-fork runs do not satisfy this gate. No Windows, private
window, workspace, cross-window move/remove, or persistence claim is implied.
