# Symul feature parity TODO

This is the product backlog, organized by browser behavior rather than source files. [Feature claims](docs/feature-claims.md) track ownership; the [verification matrix](docs/migration-verification-matrix.md) records evidence; [UI direction](docs/ui-direction.md) identifies the visual reference. The old Rust fork is a read-only behavior reference, not a dependency or a source tree to copy. Its file counts are not a measure of Symul’s progress.

A checked box means only the named scope is complete. Unless otherwise noted, verified desktop behavior below is native Ubuntu CEF/X11 with disposable profiles. A portable test, fixture, staging check, or Windows build is not a shipped browser feature.

## P0 · Finish the current UI preview

- [x] Wide vertical tabs provide native selection, hover, and Close. Keep the compact picker available below 720 px.
- [x] Wide toolbar provides a selected bookmark folder preview, built-in Viewport Size tool, canceled-attachment activity, and About. These are not a bookmark editor, external extension host, or file-saving Downloads panel.
- [ ] Widen the rail to 252 px, round both the live counter and the outline around it and the active tab title, and put the bookmark star inside the single address-bar outline. Verify light and dark, six tabs at 720 px, compact behavior at 719 and 320 px, real selection and Close, and keyboard focus and editing at the bookmark join. Deliver a real screenshot and wait for owner approval before merging these visual changes.
- [ ] Compare current chrome against the [UI reference](docs/ui-direction.md) with the vertical rail as the intentional addition. Check readable controls, spacing, focus, wide and compact layouts, and distinguish OS frame from application chrome.

## P1 · Everyday browser parity

- [x] Integrated Ubuntu preview verifies address editing, navigation, reload/stop, offline Start, core Find, native tab switching/reordering, and independent normal windows within current limits.
- [ ] Finish address suggestions beyond open tabs: opt-in local history and bookmarks, inline completion, and exact Enter/Escape, empty result, and stale selection behavior. Do not send address text to a remote provider by default.
- [ ] Extend window-local pins, Work tabs, Recently Closed, and Session Links into opted-in persistent sessions, named workspaces, and tab groups. Restore order and selection from the correct profile.
- [ ] Wire split view to the product. Test real entry and exit, independent focus, resize, close, and no unexpected remount or requests; split fixtures are not shipped split view.
- [ ] Add settings for startup/new-tab behavior, chrome theme, keyboard shortcuts, and tab/sidebar options. Keep the OS frame until support for drag, resize, maximize, and close is verified.
- [ ] Finish page actions: Find shortcuts, page information, zoom, fullscreen, and printing. Verify each real entry point and avoid operating on stale or unrelated pages.
- [ ] Verify visible load failures, renderer recovery, and safe tab shutdown through real tab, menu, refresh, and restart interactions.

## P1 · Profiles, library, privacy, and files

- [ ] Connect explicitly selected normal profiles and separate private windows. Verify restart persistence, cookie and storage isolation, and no private URLs or records in normal history and restore lists.
- [ ] Extend the title-only Bookmarks preview and opt-in first save to opening, editing, folders, reordering, and explicit import/export. Review before mutation; preserve exact records across restart and reject stale actions.
- [ ] Add persistent profile History search, reopen, removal, and deliberate Clear All. Verify held-key repeat, blur, expiry, cancellation, and committed deletion; the current-tab panel is not global history.
- [ ] Add safe opt-in Downloads and file saving. Require the owning document, an explicit destination, no overwrite, cancellation, and readback. Keep saving disabled when those guarantees are unavailable.
- [ ] Add offline Save and Archive only after an actual save-and-reopen round trip preserves tested document content and supported resources. The reopen fixture is not a writer.
- [ ] Enable Reader for eligible live articles and pass the [native acceptance scenarios](docs/reader-acceptance.md): reopen, restart, reset, and private isolation. A synthetic reader prototype is not browser Reader.
- [ ] Add site permissions, safe clear-data controls, and per-site settings. Image blocking needs a verified top-level document association; the in-memory model and cross-origin fixture do not prove enforcement. Allow on unknown ownership.
- [ ] Design profile-scoped password save/fill with explicit save, exact origin matching, private isolation, and no passwords in logs or ordinary exports.

## P2 · Extended features

- [ ] Define a supported extension surface beyond Viewport Size. Verify permission boundaries, host isolation, disable/uninstall, and private-window behavior before allowing external code. Do not assume Chrome Web Store compatibility.
- [ ] Scope parity for reading lists, site shortcuts and web apps, file/PDF tools, timers, highlights, and page watches. Split this row into independently testable features as work starts.
- [ ] Keep optional translation and assistant support separate from core browsing. Define provider consent and page-data permissions and verify with synthetic data before enabling network access. Legacy-only projects and VPN are not assumed migration requirements.

## P3 · Windows, installers, and updates

- [ ] Verify a sandboxed Windows x64 native launch with the matched CEF runtime and bootstrap. Exercise two real tabs, input, relaunch, profiles, and normal shutdown. Windows portable tests and synthetic staging are not native launch.
- [ ] Build and install disposable Ubuntu/Debian and Windows packages. Verify runtime integrity, clean launch, upgrade/rollback, uninstall, and profile preservation. Test AppImage mount separately from extract-and-run. No public release without separate approval.
- [ ] Prepare authenticated update manifests and safe installer rollback before live auto-update. Test target/channel matching, stale/replayed metadata, integrity, and preservation of the owner’s data. A staging check is not an enabled updater.
- [ ] Measure startup, one-tab and six-tab RAM, and binary, runtime, and installed sizes on named machines with repeatable workloads.

## Closing a row

Record the exact commit, runnable check, OS, and whether evidence is portable, native, installed, or release-level in the [verification matrix](docs/migration-verification-matrix.md). Preserve the sandbox and use synthetic data. Close only the scope actually verified. Keep the old fork intact until functionality parity is reconciled.
