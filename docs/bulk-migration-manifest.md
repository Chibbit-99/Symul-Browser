# Symul bulk migration intake (draft)

This is a **proposal, not a transfer or permission decision**. Migrate in parallel by a small number of independently reviewable feature batches, not one PR per old file. A code snapshot for a batch is not a feature acceptance test.

## Pins and ownership

- Old `Chibbit-99/scBrowser-in-rust` `main`: [`799b9c2afe7fa1a87e1b9e36a218c285ed0c21a5`](https://github.com/Chibbit-99/scBrowser-in-rust/commit/799b9c2afe7fa1a87e1b9e36a218c285ed0c21a5). Exact tree `01c827753cc54c965a85e8f2cf16aec8fcdd8ee4` was untruncated and contains 294 Rust files. The ledger is `RUST_REWRITE.md` blob `d9c5df93a9886fb2739d0a41c923c4167a1ebcd3`; `BROWSER_ROADMAP.md` blob `47801f29c0295c64d2c8a0db725bb4c3f3a4de36`. Migration roadmap pin: [PR #34](https://github.com/Chibbit-99/scBrowser-in-rust/pull/34) head `307f7626c671f98c80355b748a677e56e1daefa2`, file blob `9547cb73ccc463bb83169950a0b63329ab8400e1`, not on old main at this check. Original behavior reference at `7b7943774120b021254a9174587c686e25fb14b6` is evidence only, not a source for destination files.
- Private standalone Symul main: `d3f8a7f9a0869a14017881e0e6385ebffe09fa62`. [Foundation PR #1](https://github.com/Chibbit-99/Symul-Browser/pull/1) head `a7e24b72e8929bb545fa8f4d36df8a118756577c` and [pilot PR #2](https://github.com/Chibbit-99/Symul-Browser/pull/2) head `d9c618b595401d0d306ce610374c5e237146c789` are open and separate. `ui-concept` is `2cc77f4493d775b01f43990912dafc0c7c4cd3fe`, visual goals only; keep the Python implementation out.
- This manifest does not punch through anyone's claims. Old claims remain on old main, even when a **separable, frozen Rust slice** enters review. The foundation worker still owns root Cargo/main/native smoke; the migration worker's proposed batch is only the portable crate. Verify with the active owners that the exact slices are settled before taking them. Old PR #34 is docs-only; #6, #22, #26 and #28 do not touch the seven files in the portable audit at the observed heads. #24 was not inspected or assessed; work in that scope stays with its owner.

## P: First bulk cohort — portable window and renderer lifecycle

Target: three **new** Rust model slices and their fresh tests in one review, building on the already staged tab-drag pilot. Closure is **the standard library and the existing Symul portable crate only**. No features, packages, CEF, timer thread, HTML/CSS/JS, drawing, network, profile or OS integration. Do not copy the old `lib.rs`, `Cargo.toml`, `tab_tools/mod.rs`, or any test fixture. Keep old test blobs below as evidence, not payload. A module's independent Rust structure is the evidence for internal staging; no distribution or licensing conclusion follows from it.

| Disposition | Exact old Rust source at pin and earliest/additive change | Eligibility and exact transfer boundary |
| --- | --- | --- |
| Already in Symul PR #2; do not copy twice | `src/tab_drag_state.rs` blob `0707548e311d3641a0dc7acf81267284b9eb7667`, introduced by [#4](https://github.com/Chibbit-99/scBrowser-in-rust/commit/38b57935be0618e1bd8781774ecee9ad4b5b34b6); `tests/tab_drag_state.rs` blob `6526fd1112a44cfd1c6a106d7294edc96edcad58` | Independently modeled generation-checked capture and paint receipts for opaque handles instead of UI-store screenshots, URLs and animation frames. Preserve the pilot's replacement comment/branding exclusions. Symul [portable CI](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47282368107) is green at its exact head; nothing connects it to live browser chrome. |
| Reviewable portable Rust slice | `src/crash_reload.rs` blob `b1473b6dfbc7c48032d691ca74b473cbeb7c911e`, introduced at [`849bab8a8f08515d180f6d821cf586caeb9af7e6`](https://github.com/Chibbit-99/scBrowser-in-rust/commit/849bab8a8f08515d180f6d821cf586caeb9af7e6), formatted at `2cf654c225574bfbeecc83e9c1afb19ddb3ffb61`; `tests/crash_reload.rs` blob `33a3d31e74391c591465b72a9ffda8363c210c21` | Transfer the typed **per-renderer, bounded VecDeque** policy (std collections/time). At the pinned original `apps/desktop/src/main/crashReload.ts` blob `9c1b18035d90908626fcc8f0a24e913304d7994d` the Electron callback keeps a growing timestamp array in a wall-clock closure, computes exponential wait online, logs branded text and itself schedules reloads. None of those constructions or strings are included in the destination. Preserve the pure policy and supply fresh exact-window boundary, burst-cap and independent renderer-state tests. |
| Reviewable new Rust cadence only | `src/tab_tools/memory_saver.rs` blob `271d94a321e8e54423205e15996e4ecc5e009b1c`; [#23 change `a04166558542f8a857d4e57ccd1d49873797fed3`](https://github.com/Chibbit-99/scBrowser-in-rust/commit/a04166558542f8a857d4e57ccd1d49873797fed3) adds the cadence and its unit tests to this one file | Take only the independently written `Instant` deadline state from the #23 addition (start/due, remaining delay, cancellation); preserve the no-replay algorithm and make the interval and due callback caller supplied. Do not take old `MemoryInfo`, converted pressure thresholds or `check` and sleep callbacks. Original `apps/desktop/src/main/memorySaver.ts` blob `818881c69aa5828fa75a77f459aa44bca588d62b` uses Node's `setInterval/unref/clearInterval`, not an explicit checked monotonic deadline or a late-tick receipt. New tests: due boundary, late tick fires once and anchors to captured now, cancel prevents queued callback. Explicitly record that the adapter and assertions are new, not externally verified by #23. |
| Reviewable narrow Rust control revalidation; old presentation **excluded** | `src/app_window_policy.rs` blob `2851db1b05f8616cebe0340eb5cb43f96f47275a`, introduced by [#4](https://github.com/Chibbit-99/scBrowser-in-rust/commit/38b57935be0618e1bd8781774ecee9ad4b5b34b6); `tests/app_window_policy.rs` blob `f984c8f4d2e5b8401e2f180f9c0f5c227d9986e7` | Take only the inert enabled/load state and the original Rust **rendered-vs-current snapshot revalidation** producing typed tab-scoped actions. Original `apps/desktop/src/renderer/src/components/AppWindowBar.tsx` blob `d9ff0db67ad637647fd730b03ad5575458541e88` uses the React active tab plus Electron IPC; it does not implement the two-snapshot attempted dispatch model. Explicitly omit labels, shortcut strings, title/display model, branded text and `OpenInBrowser`. Keep fresh test assertions for stale/different-tab rejection, hidden/disabled controls and reload-to-stop transition. Never dispatch from this crate. |

On the [exact old non-desktop job](https://github.com/Chibbit-99/scBrowser-in-rust/actions/runs/47281336217/job/144867404212), the following functions actually ran: crash `original_capped_backoff`, `precise_rolling_boundary_after_large_burst`, `ignores_clean_destroyed_and_keeps_per_renderer_state`; cadence `cadence_waits_twenty_seconds_and_forwards_one_pressure_check`, `a_late_tick_does_not_replay_or_read_memory_while_disabled`, `cancellation_ignores_an_already_enqueued_timer`; app window `no_active_tab_disables_navigation_but_keeps_full_browser_action`, `loading_uses_stop_and_preserves_navigation_shortcuts_and_title`, `a_loaded_page_offers_reload_and_binds_actions_to_the_current_tab`, `stale_or_disabled_rendered_controls_do_not_select_navigation`; six tab-drag fixtures including `same_tab_restart_rejects_the_old_capture_generation`. This is old model evidence, not evidence for the proposed adapter changes, live activation, or Windows. No root old LICENSE was found in this tree; do not invent one. Anything unclear remains held and loses no build progress.

### First bulk staging boundaries and gates

- Suggested destination allowlist on top of PR #2, after root approval: new `crates/symul-portable/src/crash_reload.rs`, `crates/symul-portable/src/deadline_cadence.rs`, `crates/symul-portable/src/tab_controls.rs` and new corresponding `crates/symul-portable/tests/crash_reload.rs`, `crates/symul-portable/tests/deadline_cadence.rs`, `crates/symul-portable/tests/tab_controls.rs`; modify only `crates/symul-portable/src/lib.rs` module declarations and the inventory note if approved. No asset paths or export of old foreign commit objects. Preserve the complete exact payload list with expected destination blob hashes after review.
- Same-batch verification: `cargo fmt --manifest-path crates/symul-portable/Cargo.toml -- --check`; `cargo clippy --manifest-path crates/symul-portable/Cargo.toml --all-targets -- -D warnings`; `cargo test --manifest-path crates/symul-portable/Cargo.toml`. Run on exact branch commits and again against the integrated baseline. Show the exact job and test names; run Windows std-only checks separately before claiming Windows support.
- No desktop feature status moves from these tests. Native integration is a distinct later claim: disposable Ubuntu CEF smoke has to show switch/cancel restores the painted view; closed views cannot receive a pending reload; late/cancelled ticks cannot touch a stopped host; and fresh-window routing refuses stale actions. Windows requires its own bootstrap and smoke, not a cross-check. No root CI/main changes belong to this batch.

## Parallel cohorts and hard blockers

The roster below accounts for all **294** Rust paths, assigning each once. Group size is not a readiness or effort estimate. A later cohort is queued for a **feature-sized** diff (e.g. Sidebar, Library, Reader), not accepted wholesale. For each future batch, calculate the real compile-time closure including feature flags, `include_str!`/`include_bytes!`, macro files, lockfile versions, run-time prerequisites and fixture provenance; then enumerate only that closed set as the approval payload.

| Key | Cohort and proposed lane | Observed shared dependencies and review gate |
| --- | --- | --- |
| P | Portable tab/window lifecycle; migration worker | Exact closure, slices and tests above. Local runnable behavior remains unverified. |
| N | Native window, host and tab chrome; foundation worker/integrator | `src/desktop/mod.rs` declares sibling modules, uses CEF/directories/old library and loads desktop surfaces; `src/desktop/client.rs` imports the shared host. `src/desktop/chrome.rs` uses sidebar model, dispatch, and settings; `src/desktop/vertical_tabs.rs` embeds `vertical_tabs.css` and takes old Workspace types. Open #6/#22/#26/#28 overlap these shared hosts; merged #33 emphasized original-layout parity. Use Symul foundation, newly authored chrome, explicit host sections and drag/resize/tab lifecycle Xvfb fixtures. Hold old entrypoints, original CSS, assets and runtime/profiles. |
| O | Address bar and safe navigation; next isolated owner | `src/navigation.rs` uses `url`, `percent-encoding`, `serde` and carries old scheme, site/sign-in and template defaults. `src/units.rs` depends on `src/calc.rs` and regex. Review URL policy and provider behavior independently, replace old scheme/default strings, and exercise synthetic loopback input, redirects, keyboard and suggestions in-window. Do not pull assistant or sign-in just to make imports work. |
| W | Tabs, sidebar and local tab tools; isolated models then host owner | `src/tab_tools/mod.rs` brings archive, schedule, shortcuts, window overlays, and persisted `state`; `src/tab_tools/tabs.rs` and `state.rs` use serde. `src/now_playing_view.rs` needs old TabState/Playback and url; site/chime/resize claims or their visual implementations remain with owners. Split candidate model slices from native callbacks and replacement UI; test focus, stable selection, resize/restore and waking without copying old CSS. |
| S | History, bookmarks, downloads, settings persistence; storage owner | `src/profile.rs` imports theme/navigation/sidebar/privacy/library/tab utilities; `src/library/storage.rs` pulls serde/JSON, reading/bookmarks/download/highlights, and privacy permissions; `src/library/history.rs` uses old Profile Visit. Old profile code and all real profile data held; start with a fresh Symul schema and synthetic records. Chromium storage and disposable restart/migration tests are separate from copying fixtures. |
| U | Internal UI shell, settings UI, onboarding and design; design owner | `src/internal_pages/mod.rs` calls `src/web_ui/mod.rs`, which uses styles, JS, icon definitions and font embeds even without desktop. Several Rust views embed CSS directly. Use independently authored Symul UI based on observable user interactions and `ui-concept` visual requirements. Entire old generated and source styling chain held. Verify accessibility, both themes and first-run/replay behavior in a new profile. |
| T | Reader and page tools; tool owners | `src/page_tools/json_viewer.rs` embeds toolbar JS and inline CSS, uses reader escaping and hashes; `src/page_tools/link_hints.rs` embeds DOM JS. Source #29 verifies helpers but not native overlay. Reader uses the host and profile/preferences; #32 proves Ubuntu native entry/return and plain file open, not Reader style restart or active document execution. Pin dependency licenses and resource boundaries, redesign independently, and keep isolated preview/navigation tests. |
| I | Privacy policies, per-site settings and Page Watch; privacy/storage owners | Old privacy service composes blocker/content/HTTPS settings; profile imports privacy, and `src/watch/service.rs` calls old Profile. Native paths share the desktop client; storage stats #31 and Page Watch #25 do not prove live capture or a migrated profile. Hold secrets, auth/session data, and native hooks until new profile isolation and synthetic permission tests are reviewed. |
| A | Assistant, provider and Google/translation/search plumbing; existing Codex lane | `src/assistant/context.rs` imports report and file instructions and serialized data; old desktop assistant registration crosses `src/desktop/mod.rs` and client. Pending provider/assistant integration and permissions remain with owners. Keep default app offline from these services; require mock-only tests and reviewed privacy/request boundaries before any separate migration decision. |
| X | Reports, export/hosted, packaging/updaters and experimental stacks; explicit scope decision | Old `Cargo.toml` defines a separate hosted-AI binary with Axum/reqwest/Tokio alongside optional desktop dependencies; report code uses chat model/content and office exporters. Existing Arena #22/#28 shared paths and licensing/approval need review. No server, CLI/installer, updates, old settings imports, or third-party service wiring in the cutover batch. Reconsider optional cohorts only after browser baseline and staged artifacts review. |

## Pin, batch, test, cut over

1. **Now:** Keep scoped Arena/Codex work on old repository and stage independent Symul batches on approved branches. Keep one authoritative owner for each old claim, and note the proposed destination owner without reallocating yet. Never wait for the full tree to be settled before reviewing a proven slice.
2. **After agreed Arena landings:** Read fresh old `refs/heads/main` exact commit and tree; record included merge SHAs and still-open/held work. Diff the new tree against both this snapshot and previously reviewed path/blob pairs. Same bytes can retain evidence; a changed blob, embedded resource, permission basis, or owner conflict invalidates that path until rereview. No freeze is needed until cutover coordination; never force-update or close old PRs as part of this process.
3. **Build reviewed payloads onto exact new base:** Use an explicit per-path and per-blob allowlist per cohort with a held list and named integrator. Construct fresh Symul commits: no merging, fetching old ancestry into Symul, wholesale checkout/transplant, branch/archive/theme copy, cherry-pick of mixed old commits, generated cargo lockfile from the old product, or persistent inputs from an actual old browser profile. Keep provenance links, preserve relevant notices, and fail a batch if the resulting diff shows an extra path, changed blob, copied label, dependency, resource, or package not reviewed.
4. **Gate cutover on what actually runs:** Use an exact clean commit and locked fresh build. Require reviewed disconnected std-only/core CI and sandboxed real Ubuntu CEF/Xvfb tests against synthetic loopback/navigation and disposable data, plus native tab open/switch/close. Do not call a baseline proven by launch-only CI. Verify Windows separately before reporting Windows as supported. Green old CI is useful input but insufficient; if a cohort fails, hold or unhook that cohort instead of importing its old dependencies.
5. **Move claims, not branches:** When a feature has acceptance on Symul, record new root/branch/commit, owner, platform and CI evidence, and disposition `moved`, `still active on old` or `held`. Specify the old integration stop point and share it with the agents. Roll back by leaving the old refs/checklist intact and reverting the exact Symul integration commit, not by moving or destructively replacing history.
6. **Distribution remains separate:** No publishing, visibility/deployment, release signing, credential or user-profile transfer. Exclude original TypeScript, prototype Python and their copied tests, old app names and icon, HTML/JS/CSS both separate and Rust-embedded, generated CSS, old tokens/assets/fonts and generated output unless explicitly reviewed on their own provenance. Third-party licenses/notices apply to the actual staged package, including reviewed CEF/Chromium; do not equate private access or a clean Git history with rights clearance.

## Exact snapshot roster (inventory only; not an import list)

### P: 7 paths

- `src/app_window_policy.rs`
- `src/crash_reload.rs`
- `src/tab_drag_state.rs`
- `src/tab_tools/memory_saver.rs`
- `tests/app_window_policy.rs`
- `tests/crash_reload.rs`
- `tests/tab_drag_state.rs`

### N: 10 paths

- `src/desktop/audible.rs`
- `src/desktop/chrome.rs`
- `src/desktop/client.rs`
- `src/desktop/mod.rs`
- `src/desktop/sidebar_sites.rs`
- `src/desktop/site_appearance.rs`
- `src/desktop/vertical_tabs.rs`
- `src/lib.rs`
- `src/main.rs`
- `tests/desktop_smoke.rs`

### O: 10 paths

- `src/calc.rs`
- `src/navigation.rs`
- `src/omnibox.rs`
- `src/paste.rs`
- `src/search_suggestions.rs`
- `src/units.rs`
- `tests/calc.rs`
- `tests/navigation.rs`
- `tests/omnibox.rs`
- `tests/paste.rs`

### W: 31 paths

- `src/chime.rs`
- `src/desktop/tab_utility_actions.rs`
- `src/gestures.rs`
- `src/now_playing_view.rs`
- `src/resize_handle.rs`
- `src/sidebar_sites.rs`
- `src/sidebar_timer_display.rs`
- `src/snooze.rs`
- `src/tab_group_header.rs`
- `src/tab_text.rs`
- `src/tab_tools/closed_groups.rs`
- `src/tab_tools/focus_timer.rs`
- `src/tab_tools/mod.rs`
- `src/tab_tools/overlay.rs`
- `src/tab_tools/schedule.rs`
- `src/tab_tools/shortcuts.rs`
- `src/tab_tools/snooze.rs`
- `src/tab_tools/state.rs`
- `src/tab_tools/tabs.rs`
- `src/tab_tools/tests.rs`
- `src/task_snapshot.rs`
- `tests/chime.rs`
- `tests/gestures.rs`
- `tests/now_playing_view.rs`
- `tests/resize_handle.rs`
- `tests/sidebar_sites.rs`
- `tests/sidebar_timer_display.rs`
- `tests/snooze.rs`
- `tests/tab_group_header.rs`
- `tests/tab_text.rs`
- `tests/task_snapshot.rs`

### S: 42 paths

- `src/archive.rs`
- `src/bookmarks_html.rs`
- `src/desktop/bookmark_actions.rs`
- `src/desktop/downloads.rs`
- `src/desktop/reading_page.rs`
- `src/download_rules.rs`
- `src/download_text.rs`
- `src/highlights.rs`
- `src/internal_pages/archive.rs`
- `src/internal_pages/bookmarks.rs`
- `src/internal_pages/downloads.rs`
- `src/internal_pages/history.rs`
- `src/internal_pages/settings.rs`
- `src/library/bookmarks.rs`
- `src/library/bookmarks_html.rs`
- `src/library/browser_import.rs`
- `src/library/downloads.rs`
- `src/library/highlights.rs`
- `src/library/history.rs`
- `src/library/mod.rs`
- `src/library/storage.rs`
- `src/link_check.rs`
- `src/named_profiles.rs`
- `src/profile.rs`
- `src/reading_library.rs`
- `src/reading_list.rs`
- `src/settings.rs`
- `src/settings_backup.rs`
- `src/site_tweaks/settings.rs`
- `src/tab_tools/archive.rs`
- `tests/archive.rs`
- `tests/bookmarks_html.rs`
- `tests/download_rules.rs`
- `tests/download_text.rs`
- `tests/highlights.rs`
- `tests/library.rs`
- `tests/named_profiles.rs`
- `tests/reading_library.rs`
- `tests/reading_list.rs`
- `tests/reading_page.rs`
- `tests/settings_backup.rs`
- `tests/settings_helpers.rs`

### U: 58 paths

- `src/bookmark_editor_view.rs`
- `src/browser_flags.rs`
- `src/choice_list.rs`
- `src/color_picker.rs`
- `src/confirm_button.rs`
- `src/desktop/pages.rs`
- `src/desktop/site_icons.rs`
- `src/downloads_panel_view.rs`
- `src/empty_state.rs`
- `src/favicon_choice.rs`
- `src/flags_page_view.rs`
- `src/focus_page_view.rs`
- `src/fun_flags.rs`
- `src/internal_pages/mod.rs`
- `src/native_theme.rs`
- `src/onboarding.rs`
- `src/preset_gallery_view.rs`
- `src/settings_navigation.rs`
- `src/site_icon_validation.rs`
- `src/spinner.rs`
- `src/ui_button.rs`
- `src/ui_chip.rs`
- `src/ui_class_names.rs`
- `src/ui_field.rs`
- `src/ui_icon_button.rs`
- `src/ui_menu.rs`
- `src/ui_notice.rs`
- `src/ui_segmented.rs`
- `src/ui_tooltip.rs`
- `src/vertical_bookmarks_view.rs`
- `src/web_ui/icons.rs`
- `src/web_ui/mod.rs`
- `tests/bookmark_editor_view.rs`
- `tests/browser_flags.rs`
- `tests/choice_list.rs`
- `tests/color_picker.rs`
- `tests/confirm_button.rs`
- `tests/downloads_panel_view.rs`
- `tests/empty_state.rs`
- `tests/favicon_choice.rs`
- `tests/flags_page_view.rs`
- `tests/focus_page_view.rs`
- `tests/fun_flags.rs`
- `tests/onboarding.rs`
- `tests/preset_gallery_view.rs`
- `tests/settings_navigation.rs`
- `tests/site_icon_validation.rs`
- `tests/spinner.rs`
- `tests/ui_button.rs`
- `tests/ui_chip.rs`
- `tests/ui_class_names.rs`
- `tests/ui_field.rs`
- `tests/ui_icon_button.rs`
- `tests/ui_menu.rs`
- `tests/ui_notice.rs`
- `tests/ui_segmented.rs`
- `tests/ui_tooltip.rs`
- `tests/vertical_bookmarks_view.rs`

### T: 29 paths

- `src/blocked_page_view.rs`
- `src/code_highlight.rs`
- `src/desktop/file_actions.rs`
- `src/desktop/print_dialog.rs`
- `src/desktop/qr_actions.rs`
- `src/desktop/reader_actions.rs`
- `src/mark_found.rs`
- `src/missing_page.rs`
- `src/new_tab_background.rs`
- `src/page_tools/file_preview.rs`
- `src/page_tools/force_dark.rs`
- `src/page_tools/json_viewer.rs`
- `src/page_tools/link_hints.rs`
- `src/page_tools/mod.rs`
- `src/page_tools/newtab.rs`
- `src/page_tools/page_view.rs`
- `src/page_tools/print.rs`
- `src/page_tools/qr.rs`
- `src/page_tools/reader.rs`
- `src/page_tools/save.rs`
- `src/presentation_view.rs`
- `src/print.rs`
- `tests/blocked_page_view.rs`
- `tests/code_highlight.rs`
- `tests/mark_found.rs`
- `tests/missing_page.rs`
- `tests/page_tools.rs`
- `tests/presentation_view.rs`
- `tests/print.rs`

### I: 33 paths

- `src/clear_data.rs`
- `src/desktop/clear_data.rs`
- `src/http_auth.rs`
- `src/privacy/app_links.rs`
- `src/privacy/blocker.rs`
- `src/privacy/certificates.rs`
- `src/privacy/containers.rs`
- `src/privacy/cookie_banners.rs`
- `src/privacy/mod.rs`
- `src/privacy/permissions.rs`
- `src/privacy/secrets.rs`
- `src/privacy/service.rs`
- `src/privacy/site_ai_tweak.rs`
- `src/privacy/site_content.rs`
- `src/privacy/site_notifications.rs`
- `src/privacy/stats.rs`
- `src/privacy/stats/store.rs`
- `src/privacy/totp.rs`
- `src/session_cookies.rs`
- `src/site_font.rs`
- `src/site_tweaks.rs`
- `src/watch.rs`
- `src/watch/service.rs`
- `src/watch_chart.rs`
- `tests/clear_data.rs`
- `tests/http_auth.rs`
- `tests/page_watch_service.rs`
- `tests/privacy_ports.rs`
- `tests/privacy_stats_store.rs`
- `tests/site_font.rs`
- `tests/site_tweaks.rs`
- `tests/watch.rs`
- `tests/watch_chart.rs`

### A: 21 paths

- `src/assistant/anthropic.rs`
- `src/assistant/context.rs`
- `src/assistant/google_translate.rs`
- `src/assistant/mod.rs`
- `src/assistant/openai.rs`
- `src/assistant/shared.rs`
- `src/assistant/sse.rs`
- `src/assistant/tasks.rs`
- `src/assistant/types.rs`
- `src/assistant/web_search.rs`
- `src/chat_search.rs`
- `src/citations.rs`
- `src/desktop/assistant_actions.rs`
- `src/google_sign_in.rs`
- `src/memory.rs`
- `tests/assistant.rs`
- `tests/browser_services.rs`
- `tests/chat_search.rs`
- `tests/citations.rs`
- `tests/memory.rs`
- `tests/web_search.rs`

### X: 53 paths

- `src/briefs_text.rs`
- `src/files.rs`
- `src/hosted_ai/app.rs`
- `src/hosted_ai/config.rs`
- `src/hosted_ai/limits.rs`
- `src/hosted_ai/main.rs`
- `src/hosted_ai/mod.rs`
- `src/hosted_ai/routes.rs`
- `src/hosted_ai/upstream.rs`
- `src/mac_update_policy.rs`
- `src/recap.rs`
- `src/release_selection.rs`
- `src/reports/chat_export.rs`
- `src/reports/chat_extras.rs`
- `src/reports/citation_navigation.rs`
- `src/reports/diagnostics.rs`
- `src/reports/diff.rs`
- `src/reports/export.rs`
- `src/reports/mod.rs`
- `src/reports/notes.rs`
- `src/reports/office/docx.rs`
- `src/reports/office/mod.rs`
- `src/reports/office/pptx.rs`
- `src/reports/presets.rs`
- `src/reports/projects.rs`
- `src/reports/questions.rs`
- `src/reports/quiz.rs`
- `src/reports/recap_flow.rs`
- `src/reports/report.rs`
- `src/reports/report_call.rs`
- `src/reports/slides.rs`
- `src/self_launch.rs`
- `src/study.rs`
- `src/study_runtime.rs`
- `src/sync_model.rs`
- `src/update_screen.rs`
- `src/web_app_launch.rs`
- `tests/briefs_text.rs`
- `tests/files.rs`
- `tests/hosted_ai.rs`
- `tests/mac_update_policy.rs`
- `tests/recap.rs`
- `tests/release064.rs`
- `tests/release102.rs`
- `tests/release_selection.rs`
- `tests/report_office.rs`
- `tests/reports.rs`
- `tests/self_launch.rs`
- `tests/study.rs`
- `tests/study_runtime.rs`
- `tests/sync_model.rs`
- `tests/update_screen.rs`
- `tests/web_app_launch.rs`
