use symul_chrome::{Chrome, FocusRequest, PRODUCT_NAME, SwitcherKey, Tab};

#[test]
fn stable_ids_and_active_neighbors_survive_closes() {
    let mut chrome = Chrome::default();
    assert_eq!(chrome.view(1000).active_title, PRODUCT_NAME);
    let first = chrome.open_tab("First").unwrap();
    let second = chrome.open_tab("Middle").unwrap();
    let third = chrome.open_tab(" Last ").unwrap();
    assert_eq!(chrome.view(1000).active_title, "Last");
    assert!(chrome.activate_tab(second));
    assert!(chrome.close_tab(second));
    assert_eq!(chrome.view(1000).active, Some(third));
    assert!(!chrome.activate_tab(second));
    assert!(!chrome.set_title(second, "stale change"));
    assert!(chrome.close_tab(third));
    assert_eq!(chrome.view(1000).active, Some(first));
    let fourth = chrome.open_tab("").unwrap();
    assert_ne!(fourth, second);
    assert_ne!(fourth, third);
    assert_eq!(chrome.view(1000).active_title, "Untitled tab");
}

#[test]
fn logical_strip_preserves_active_tab_when_space_shrinks() {
    let mut chrome = Chrome::default();
    let mut ids = Vec::new();
    for title in ["One", "Two", "Three", "Four", "Five", "Six"] {
        ids.push(chrome.open_tab(title).unwrap());
    }
    assert!(chrome.activate_tab(ids[3]));
    let wide = chrome.view(2000);
    assert_eq!(wide.visible_tabs.len(), 6);
    assert!(!wide.prioritize_switcher);
    let medium = chrome.view(400);
    assert_eq!(
        medium.visible_tabs.iter().map(Tab::id).collect::<Vec<_>>(),
        ids[2..4]
    );
    assert_eq!(medium.hidden_count, 4);
    assert!(medium.prioritize_switcher);
    let tiny = chrome.view(0);
    assert!(tiny.visible_tabs.is_empty());
    assert_eq!(tiny.active_title, "Four");
    assert_eq!(tiny.tab_count, 6);
    assert_eq!(tiny.hidden_count, 6);
    let one = chrome.view(264);
    assert_eq!(one.visible_tabs[0].id(), ids[3]);
}

#[test]
fn keyboard_highlight_is_separate_from_active_tab_until_confirmed() {
    let mut chrome = Chrome::default();
    let first = chrome.open_tab("Weather Notes").unwrap();
    let second = chrome.open_tab("Travel WEATHER").unwrap();
    let third = chrome.open_tab("Books").unwrap();
    chrome.open_switcher();
    assert_eq!(
        chrome.take_focus_request(),
        Some(FocusRequest::SwitcherSearch)
    );
    assert_eq!(chrome.take_focus_request(), None);
    assert!(chrome.set_switcher_query("  WEATHER "));
    assert_eq!(chrome.switcher_view().unwrap().selection, Some(first));
    assert_eq!(chrome.view(700).active, Some(third));
    assert!(chrome.switcher_key(SwitcherKey::Previous));
    assert_eq!(chrome.switcher_view().unwrap().selection, Some(second));
    assert!(chrome.switcher_key(SwitcherKey::Next));
    assert_eq!(chrome.switcher_view().unwrap().selection, Some(first));
    assert!(chrome.switcher_key(SwitcherKey::Last));
    assert!(chrome.switcher_key(SwitcherKey::Confirm));
    assert!(chrome.switcher_view().is_none());
    assert_eq!(chrome.view(700).active, Some(second));
    assert_eq!(
        chrome.take_focus_request(),
        Some(FocusRequest::Page(second))
    );
}

#[test]
fn close_selected_remains_inside_filtered_switcher() {
    let mut chrome = Chrome::default();
    let first = chrome.open_tab("Blue notebook").unwrap();
    let second = chrome.open_tab("Blue camera").unwrap();
    let outside = chrome.open_tab("Orange train").unwrap();
    chrome.open_switcher();
    let _ = chrome.take_focus_request();
    assert!(chrome.set_switcher_query("blue"));
    assert_eq!(chrome.switcher_view().unwrap().selection, Some(first));
    assert!(chrome.switcher_key(SwitcherKey::CloseSelected));
    assert_eq!(chrome.switcher_view().unwrap().selection, Some(second));
    assert_eq!(chrome.view(700).active, Some(outside));
    assert_eq!(chrome.take_focus_request(), None);
    assert!(chrome.switcher_key(SwitcherKey::CloseSelected));
    assert!(chrome.switcher_view().unwrap().results.is_empty());
    assert!(!chrome.switcher_key(SwitcherKey::CloseSelected));
    assert!(chrome.switcher_key(SwitcherKey::Cancel));
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::TabSummary));
    assert_eq!(chrome.view(700).tab_count, 1);
}

#[test]
fn focus_intents_are_one_shot_and_only_contain_live_tabs() {
    let mut chrome = Chrome::default();
    let first = chrome.open_tab("Alpha").unwrap();
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Address));
    assert_eq!(chrome.take_focus_request(), None);
    assert!(chrome.activate_tab(first));
    assert!(chrome.close_tab(first));
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::TabSummary));
    chrome.open_switcher();
    assert!(!chrome.switcher_key(SwitcherKey::Confirm));
    chrome.request_address_focus();
    assert!(chrome.switcher_view().is_none());
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Address));
    assert!(!chrome.switcher_key(SwitcherKey::Next));
}

#[test]
fn new_titles_refresh_filtered_matches_without_stale_selection() {
    let mut chrome = Chrome::default();
    let first = chrome.open_tab("Night notes").unwrap();
    let second = chrome.open_tab("Notes at dawn").unwrap();
    chrome.open_switcher();
    assert!(chrome.set_switcher_query("notes DAWN"));
    assert_eq!(chrome.switcher_view().unwrap().selection, Some(second));
    assert!(chrome.set_title(second, "Record"));
    assert_eq!(chrome.switcher_view().unwrap().selection, None);
    assert!(chrome.set_title(first, "Dawn and notes"));
    assert_eq!(chrome.switcher_view().unwrap().selection, Some(first));
    assert_eq!(chrome.view(700).active, Some(second));
}
