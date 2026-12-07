use symul_chrome::{Chrome, FocusRequest, SwitcherKey, Tab, TabId};

fn order(chrome: &Chrome) -> Vec<TabId> {
    chrome
        .view(u32::MAX)
        .visible_tabs
        .iter()
        .map(Tab::id)
        .collect()
}

#[test]
fn provisional_tab_is_invisible_and_commit_keeps_the_nonlast_source_and_focus() {
    let mut chrome = Chrome::default();
    let first = chrome.open_tab("first").unwrap();
    let source = chrome.open_tab("source").unwrap();
    let last = chrome.open_tab("last").unwrap();
    assert!(chrome.activate_tab(source));

    let staged = chrome.reserve_inactive_tab(4).unwrap();
    assert_eq!(order(&chrome), [first, source, last]);
    assert_eq!(chrome.view(0).tab_count, 3);
    assert_eq!(chrome.view(0).active, Some(source));
    assert!(!chrome.activate_tab(staged.id()));
    assert!(!chrome.close_tab(staged.id()));
    assert!(!chrome.set_title(staged.id(), "not a live tab"));

    let new = chrome.commit_inactive_tab(&staged).unwrap();
    assert_eq!(new, staged.id());
    assert_eq!(order(&chrome), [first, source, last, new]);
    let strip = chrome.view(u32::MAX);
    assert_eq!(strip.active, Some(source));
    assert_eq!(strip.active_title, "source");
    assert_eq!(strip.visible_tabs[3].title(), "Untitled tab");
    assert_eq!(strip.visible_tabs[3].site_host(), None);
    assert!(!strip.visible_tabs[3].is_pinned());
    assert_eq!(
        chrome.take_focus_request(),
        Some(FocusRequest::Page(source))
    );
    assert_eq!(chrome.take_focus_request(), None);
    assert_eq!(chrome.commit_inactive_tab(&staged), None);
    assert!(!chrome.abort_inactive_tab(&staged));
    assert!(chrome.close_tab(new));
    assert_eq!(chrome.commit_inactive_tab(&staged), None);
    assert_eq!(order(&chrome), [first, source, last]);
}

#[test]
fn capacity_includes_the_pending_slot_and_abort_releases_it_without_eviction() {
    let mut chrome = Chrome::default();
    assert!(chrome.reserve_inactive_tab(2).is_none());
    let source = chrome.open_tab("source").unwrap();
    assert!(chrome.reserve_inactive_tab(0).is_none());
    assert!(chrome.reserve_inactive_tab(1).is_none());
    let staged = chrome.reserve_inactive_tab(2).unwrap();

    assert!(chrome.reserve_inactive_tab(99).is_none());
    assert_eq!(chrome.open_tab("would exceed capacity"), None);
    assert_eq!(order(&chrome), [source]);
    assert!(chrome.abort_inactive_tab(&staged));
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Address));

    let next = chrome.open_tab("ordinary").unwrap();
    assert_ne!(next, staged.id());
    assert_eq!(order(&chrome), [source, next]);
    assert_eq!(chrome.view(0).active, Some(next));
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Address));
    assert!(!chrome.abort_inactive_tab(&staged));
    assert_eq!(chrome.commit_inactive_tab(&staged), None);
}

#[test]
fn same_numeric_id_in_a_different_model_is_not_the_same_reservation() {
    let mut first = Chrome::default();
    let mut second = Chrome::default();
    first.open_tab("first owner").unwrap();
    second.open_tab("second owner").unwrap();
    let first_stage = first.reserve_inactive_tab(2).unwrap();
    let second_stage = second.reserve_inactive_tab(2).unwrap();
    assert_eq!(first_stage.id(), second_stage.id());

    assert_eq!(first.commit_inactive_tab(&second_stage), None);
    assert!(!first.abort_inactive_tab(&second_stage));
    assert_eq!(second.commit_inactive_tab(&first_stage), None);
    assert!(!second.abort_inactive_tab(&first_stage));
    assert_eq!(
        first.commit_inactive_tab(&first_stage),
        Some(first_stage.id())
    );
    assert_eq!(
        second.commit_inactive_tab(&second_stage),
        Some(second_stage.id())
    );
}

#[test]
fn loss_of_source_never_replaces_the_tab_selected_by_the_normal_close_path() {
    let mut chrome = Chrome::default();
    let source = chrome.open_tab("source").unwrap();
    let other = chrome.open_tab("other").unwrap();
    assert!(chrome.activate_tab(source));
    let staged = chrome.reserve_inactive_tab(3).unwrap();
    assert!(chrome.close_tab(source));
    assert_eq!(chrome.commit_inactive_tab(&staged), None);
    assert!(chrome.abort_inactive_tab(&staged));
    assert_eq!(order(&chrome), [other]);
    assert_eq!(chrome.view(0).active, Some(other));
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Page(other)));
}

#[test]
fn leaving_and_returning_to_the_same_source_does_not_refresh_a_stale_token() {
    let mut chrome = Chrome::default();
    let source = chrome.open_tab("source").unwrap();
    let other = chrome.open_tab("other").unwrap();
    assert!(chrome.activate_tab(source));
    let stale = chrome.reserve_inactive_tab(3).unwrap();

    assert!(chrome.activate_tab(other));
    assert!(chrome.activate_tab(source));
    assert_eq!(chrome.commit_inactive_tab(&stale), None);
    assert_eq!(chrome.open_tab("blocked until abort"), None);
    assert!(chrome.abort_inactive_tab(&stale));

    let fresh = chrome.reserve_inactive_tab(3).unwrap();
    assert_ne!(fresh.id(), stale.id());
    assert_eq!(chrome.commit_inactive_tab(&stale), None);
    assert!(!chrome.abort_inactive_tab(&stale));
    assert_eq!(chrome.commit_inactive_tab(&fresh), Some(fresh.id()));
    assert_eq!(order(&chrome), [source, other, fresh.id()]);
    assert_eq!(chrome.view(0).active, Some(source));
}

#[test]
fn ordinary_open_can_use_other_capacity_but_does_not_refresh_the_old_stage() {
    let mut chrome = Chrome::default();
    let source = chrome.open_tab("source").unwrap();
    let staged = chrome.reserve_inactive_tab(3).unwrap();
    let visible = chrome.open_tab("ordinary").unwrap();
    assert_eq!(chrome.open_tab("would exceed capacity"), None);
    assert_eq!(chrome.commit_inactive_tab(&staged), None);
    assert_eq!(order(&chrome), [source, visible]);
    assert!(chrome.abort_inactive_tab(&staged));
    assert_eq!(chrome.view(0).active, Some(visible));
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Address));
}

#[test]
fn unused_dropped_token_holds_no_capacity_and_its_id_is_not_reused() {
    let mut chrome = Chrome::default();
    chrome.open_tab("source").unwrap();
    let staged = chrome.reserve_inactive_tab(2).unwrap();
    let unused_id = staged.id();
    drop(staged);
    let second_stage = chrome.reserve_inactive_tab(2).unwrap();
    assert_ne!(second_stage.id(), unused_id);
    drop(second_stage);
    assert!(chrome.open_tab("ordinary").is_some());
    assert_eq!(chrome.view(0).tab_count, 2);
}

#[test]
fn pending_work_never_selects_or_replaces_the_open_tab_chooser() {
    let mut chrome = Chrome::default();
    let source = chrome.open_tab("source").unwrap();
    chrome.open_switcher();
    assert!(chrome.set_switcher_query("source"));
    assert!(chrome.reserve_inactive_tab(2).is_none());
    assert!(chrome.switcher_key(SwitcherKey::Cancel));

    let staged = chrome.reserve_inactive_tab(2).unwrap();
    chrome.open_switcher();
    assert!(chrome.set_switcher_query("source"));
    assert_eq!(chrome.commit_inactive_tab(&staged), None);
    assert!(chrome.abort_inactive_tab(&staged));
    let switcher = chrome.switcher_view().unwrap();
    assert_eq!(switcher.query, "source");
    assert_eq!(switcher.selection, Some(source));
    assert_eq!(switcher.results.len(), 1);
    assert_eq!(
        chrome.take_focus_request(),
        Some(FocusRequest::SwitcherSearch)
    );
}
