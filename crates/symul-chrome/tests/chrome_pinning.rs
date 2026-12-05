use std::num::NonZeroU64;

use symul_chrome::{Chrome, FocusRequest, SwitcherKey, TabId, TabMove, tab_pins::PinError};

const OWNER: NonZeroU64 = NonZeroU64::MIN;

fn order(model: &Chrome) -> Vec<(TabId, bool)> {
    model
        .view(u32::MAX)
        .visible_tabs
        .iter()
        .map(|tab| (tab.id(), tab.is_pinned()))
        .collect()
}

fn set_pin(model: &mut Chrome, pinned: bool) {
    let plan = model.plan_active_pin(OWNER, pinned).unwrap().unwrap();
    assert!(model.commit_active_pin(OWNER, &plan));
}

#[test]
fn pin_and_unpin_keep_selection_focus_and_live_tab_metadata() {
    let mut chrome = Chrome::default();
    assert_eq!(
        chrome.plan_active_pin(OWNER, true).unwrap_err(),
        PinError::MissingTab
    );
    let a = chrome.open_tab("One").unwrap();
    let b = chrome.open_tab("Two").unwrap();
    let c = chrome.open_tab("Three").unwrap();
    assert!(chrome.activate_tab(b));
    let plan = chrome.plan_active_pin(OWNER, true).unwrap().unwrap();
    assert_eq!(order(&chrome), [(a, false), (b, false), (c, false)]);
    assert!(chrome.set_title(b, "New title"));
    assert!(chrome.set_site_host(b, Some("docs.example")));
    assert!(chrome.commit_active_pin(OWNER, &plan));
    assert!(!chrome.commit_active_pin(OWNER, &plan));
    assert_eq!(order(&chrome), [(b, true), (a, false), (c, false)]);
    assert_eq!(chrome.view(u32::MAX).active, Some(b));
    assert_eq!(chrome.view(u32::MAX).active_title, "New title");
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Page(b)));
    assert_eq!(chrome.take_focus_request(), None);
    assert!(chrome.plan_active_pin(OWNER, true).unwrap().is_none());

    chrome.open_switcher();
    assert!(chrome.set_switcher_query("docs.example"));
    assert_eq!(chrome.switcher_view().unwrap().selection, Some(b));
    assert!(chrome.set_switcher_query(""));
    assert!(chrome.switcher_key(SwitcherKey::Next));
    assert_eq!(chrome.switcher_view().unwrap().selection, Some(a));
    set_pin(&mut chrome, false);
    let switcher = chrome.switcher_view().unwrap();
    assert_eq!(switcher.selection, Some(a));
    assert_eq!(switcher.results[0].id(), b);
    assert_eq!(switcher.results[0].title(), "New title");
    assert!(!switcher.results[0].is_pinned());
    assert_eq!(
        chrome.take_focus_request(),
        Some(FocusRequest::SwitcherSearch)
    );
}

#[test]
fn zero_visible_chips_keep_logical_slots_and_the_same_active_identity() {
    let mut chrome = Chrome::default();
    let ids: Vec<_> = (0..6)
        .map(|_| chrome.open_tab("Identical title").unwrap())
        .collect();
    let [a, b, c, d, e, f] = ids.as_slice() else {
        panic!("expected six tabs");
    };
    assert!(chrome.activate_tab(*d));
    let plan = chrome.plan_active_pin(OWNER, true).unwrap().unwrap();
    let preview = chrome.planned_active_pin_order(OWNER, &plan).unwrap();
    assert_eq!(
        preview.iter().map(|tab| tab.id).collect::<Vec<_>>(),
        [*d, *a, *b, *c, *e, *f]
    );
    assert!(chrome.commit_active_pin(OWNER, &plan));
    let hidden = chrome.view(263);
    assert!(hidden.visible_tabs.is_empty());
    assert_eq!(hidden.hidden_count, 6);
    assert_eq!(hidden.active, Some(*d));
    let one = chrome.view(264);
    assert_eq!(one.visible_tabs.len(), 1);
    assert_eq!(one.visible_tabs[0].id(), *d);
    assert!(one.visible_tabs[0].is_pinned());
    assert_eq!(chrome.view(u32::MAX).tab_count, 6);
    assert_eq!(
        order(&chrome),
        [
            (*d, true),
            (*a, false),
            (*b, false),
            (*c, false),
            (*e, false),
            (*f, false)
        ]
    );
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Page(*d)));
}

#[test]
fn keyboard_and_drag_policy_allow_only_reordering_within_each_band() {
    let mut chrome = Chrome::default();
    let a = chrome.open_tab("A").unwrap();
    let b = chrome.open_tab("B").unwrap();
    let c = chrome.open_tab("C").unwrap();
    let d = chrome.open_tab("D").unwrap();
    assert!(chrome.activate_tab(c));
    set_pin(&mut chrome, true);
    assert!(chrome.activate_tab(b));
    set_pin(&mut chrome, true);
    assert_eq!(
        order(&chrome),
        [(c, true), (b, true), (a, false), (d, false)]
    );

    assert!(chrome.permits_tab_reorder(c, 1));
    assert!(chrome.permits_tab_reorder(d, 2));
    assert!(!chrome.permits_tab_reorder(c, 2));
    assert!(!chrome.permits_tab_reorder(d, 1));
    assert!(!chrome.permits_tab_reorder(d, 3));
    assert!(!chrome.permits_tab_reorder(d, 4));

    assert_eq!(chrome.active_move_positions(TabMove::Later), None);
    assert!(!chrome.move_active_tab(TabMove::Later));
    assert!(chrome.move_active_tab(TabMove::Earlier));
    assert!(chrome.activate_tab(a));
    assert!(!chrome.move_active_tab(TabMove::Earlier));
    assert!(chrome.move_active_tab(TabMove::Later));
    assert_eq!(
        order(&chrome),
        [(b, true), (c, true), (d, false), (a, false)]
    );

    assert!(chrome.activate_tab(b));
    set_pin(&mut chrome, false);
    assert_eq!(
        order(&chrome),
        [(c, true), (b, false), (d, false), (a, false)]
    );
    assert!(!chrome.permits_tab_reorder(c, 1));
    assert!(!chrome.permits_tab_reorder(b, 0));
    assert!(chrome.permits_tab_reorder(b, 3));
}

#[test]
fn aliased_tab_ids_and_active_aba_cannot_commit_a_proposal() {
    let other_owner = NonZeroU64::new(2).unwrap();
    let mut first = Chrome::default();
    let mut second = Chrome::default();
    let a = first.open_tab("A").unwrap();
    let b = first.open_tab("B").unwrap();
    assert_eq!(second.open_tab("A"), Some(a));
    assert_eq!(second.open_tab("B"), Some(b));
    let plan = first.plan_active_pin(OWNER, true).unwrap().unwrap();
    assert!(
        second
            .planned_active_pin_order(other_owner, &plan)
            .is_none()
    );
    assert!(!second.commit_active_pin(other_owner, &plan));
    assert_eq!(order(&second), [(a, false), (b, false)]);

    assert!(first.activate_tab(a));
    assert!(first.activate_tab(b));
    assert!(first.planned_active_pin_order(OWNER, &plan).is_none());
    assert!(!first.commit_active_pin(OWNER, &plan));
    assert_eq!(order(&first), [(a, false), (b, false)]);
}

#[test]
fn strip_order_aba_and_closed_tab_invalidate_proposals() {
    let mut chrome = Chrome::default();
    let a = chrome.open_tab("A").unwrap();
    let b = chrome.open_tab("B").unwrap();
    let c = chrome.open_tab("C").unwrap();

    let move_aba = chrome.plan_active_pin(OWNER, true).unwrap().unwrap();
    assert!(chrome.move_active_tab(TabMove::Earlier));
    assert!(chrome.move_active_tab(TabMove::Later));
    assert_eq!(order(&chrome), [(a, false), (b, false), (c, false)]);
    assert!(!chrome.commit_active_pin(OWNER, &move_aba));

    let close = chrome.plan_active_pin(OWNER, true).unwrap().unwrap();
    assert!(chrome.close_tab(c));
    let next = chrome.open_tab("D").unwrap();
    assert!(!chrome.permits_tab_reorder(c, 0));
    assert!(!chrome.commit_active_pin(OWNER, &close));
    assert_eq!(order(&chrome), [(a, false), (b, false), (next, false)]);
}

#[test]
fn closing_a_pinned_tab_keeps_normal_neighbour_and_reopening_starts_unpinned() {
    let mut chrome = Chrome::default();
    let a = chrome.open_tab("A").unwrap();
    set_pin(&mut chrome, true);
    let b = chrome.open_tab("B").unwrap();
    let c = chrome.open_tab("C").unwrap();
    assert!(chrome.activate_tab(a));
    assert!(chrome.close_tab(a));
    assert_eq!(chrome.view(u32::MAX).active, Some(b));
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Page(b)));

    let again = chrome.open_tab("A").unwrap();
    assert_ne!(again, a);
    assert_eq!(order(&chrome), [(b, false), (c, false), (again, false)]);
}

#[test]
fn planning_above_native_capacity_does_not_truncate_the_portable_chrome() {
    let mut chrome = Chrome::default();
    for _ in 0..7 {
        chrome.open_tab("Tab").unwrap();
    }
    assert_eq!(
        chrome.plan_active_pin(OWNER, true).unwrap_err(),
        PinError::TooManyTabs
    );
    assert_eq!(chrome.view(u32::MAX).tab_count, 7);
    assert!(order(&chrome).iter().all(|(_, pinned)| !pinned));
    assert!(chrome.move_active_tab(TabMove::Earlier));
}
