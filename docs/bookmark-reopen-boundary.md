# First bookmark: explicit reopen in the same tab

The Linux pilot is intentionally narrower than a general bookmark manager.
It supports only the single root-level exact HTTP(S) bookmark shape produced by
first-save, read once via the existing explicit `--bookmarks-dir=…` grant.
It never re-reads the store, persists new state, or takes ownership of another
window. Unsupported, unavailable, or empty snapshots still use the inert preview.
A title, hover, or expand action is never consent to navigate.

The primary owner retains an opaque parsed target beside its title-only
projection. A separate native Review action displays the complete short origin;
Cancel receives default focus and Open has to be deliberately activated. The
only route is a single-use UI task with the exact selected control and review ID,
not a page-provided address or a queued URL. The task rechecks window/TabId,
bound CEF BrowserTicket and mounted BrowserView, document revision, browser and
visible navigation entry agreement, and the still-focused native action twice.
It then calls normal CEF `Frame::load_url` in that same main frame. There is no
tab reservation, deferred URL, extra tab, force-close, or menu transition within
that final check-to-request boundary. This uses normal browser navigation and
does not install or override a page dialog handler.

Compact and wide layouts share the same vertical listing. With a source that
is not a verified committed plain HTTP(S) page (including offline Start), or if
the full origin/action does not fit, the Review affordance is not offered. The
existing Open-page-copy command's wide layout and tab capacity restrictions do
not apply to this same-tab action.

## Native acceptance required before promotion

Use the ordinary build, pinned Linux CEF with sandbox enabled, ordinary UID,
and the private authenticated Xvfb setup from
`scripts/linux-bookmark-preview-fixture.sh`. Create only synthetic fixtures
through the existing explicitly selected launch option. Bind a fixture server
to loopback with distinct request counters: an ordinary source page,
a beforeunload source with an editable field, and the unique saved root on a
different non-default loopback port. Keep logs, file data, and profile paths
private. Use the existing exact X11 ownership checks. A real committed CEF
load (not a merely visible URL) must precede opening the native Menu.

- At 320 px wide and again above 600 px, prove the existing preview labels are
  real and no bookmark request occurs on expand, hover, title click, or Review.
  Review via keyboard/delegate and verify default focus is Cancel. Pointer
  activation and a separate keyboard Open each produce exactly one fresh GET
  to the exact saved root (not source or a poisoned title); both use the same
  current tab and native window, with no new tab/window. Escape and Cancel
  produce no request and the old receipt cannot authorize the next review.
- Check pending/loading, Start, missing grant, malformed/multiple-record,
  before-document, a second normal window, a destroyed/deactivated window,
  and read-only preview from another scope. Check a real same-URL reload, tab
  switch (including switch-away-and-back), source address/hash/page change, and
  a stale pre-resize or retired native Open control. Count zero target requests
  for each rejection and prove the original source tab remains intact.
- Interact genuinely with the beforeunload fixture page first, e.g., focus/type
  in its field for sticky activation. Open and explicitly Stay in the
  existing default CEF dialog: see zero root GETs, unchanged native source/tab
  and field content. A fresh review + affirmative Leave must be needed for
  exactly one root GET. Verify that the normal UI path did not force-close or
  auto-dismiss the dialog; lack of a beforeunload prompt fails this criterion.
- Verify original store bytes, identity, and mode unchanged and no staging
  entries after every case. No releases or Windows launch claim.

The offline Rust tests only prove the dispatch boundary with synthetic data
and fake dispatch; they do not establish native visual behavior, navigation,
or default dialog preservation.
