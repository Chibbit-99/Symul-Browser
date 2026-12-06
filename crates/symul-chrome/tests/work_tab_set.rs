use std::num::NonZeroU64;

use symul_chrome::{
    Chrome, FocusRequest, TabId,
    work_tab_set::{LiveTabs, WorkTabs},
};

fn number(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}

fn live(owner: u64, generation: u64, active: TabId, ordered: &[TabId]) -> LiveTabs<'_> {
    LiveTabs::new(number(owner), number(generation), active, ordered).unwrap()
}

#[test]
fn membership_projects_stock_order_without_touching_active_or_pending_focus() {
    let mut chrome = Chrome::default();
    let a = chrome.open_tab("A").unwrap();
    let b = chrome.open_tab("B").unwrap();
    let c = chrome.open_tab("C").unwrap();
    let order = [a, b, c];
    let mut work = WorkTabs::new(number(1));

    let current = live(1, 1, c, &order);
    let empty = work.observe(current).unwrap();
    assert!(empty.rows().is_empty());
    assert!(work.set_active_member(&empty, current, true));
    assert!(chrome.activate_tab(a));

    let current = live(1, 2, a, &order);
    let shown = work.observe(current).unwrap();
    assert_eq!(shown.rows(), &[c]);
    assert!(!shown.active_is_member());
    assert!(work.set_active_member(&shown, current, true));

    let shown = work.observe(current).unwrap();
    assert_eq!(shown.rows(), &[a, c]);
    assert!(shown.active_is_member());
    assert_eq!(work.chosen_member(&shown, current, c), Some(c));
    assert_eq!(work.chosen_member(&shown, current, b), None);
    let chrome_view = chrome.view(u32::MAX);
    assert_eq!(chrome_view.active, Some(a));
    assert_eq!(
        chrome_view
            .visible_tabs
            .iter()
            .map(|tab| tab.id())
            .collect::<Vec<_>>(),
        order
    );
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Page(a)));
}

#[test]
fn stale_presentation_order_active_and_membership_receipts_are_inert() {
    let mut chrome = Chrome::default();
    let a = chrome.open_tab("A").unwrap();
    let b = chrome.open_tab("B").unwrap();
    let order = [a, b];
    let reversed = [b, a];
    let mut work = WorkTabs::new(number(1));
    let current = live(1, 1, a, &order);
    let empty = work.observe(current).unwrap();
    assert!(work.set_active_member(&empty, current, true));
    let shown = work.observe(current).unwrap();

    for drifted in [
        live(1, 2, a, &order),
        live(1, 1, b, &order),
        live(1, 1, a, &reversed),
    ] {
        assert_eq!(work.chosen_member(&shown, drifted, a), None);
        assert!(!work.set_active_member(&shown, drifted, false));
    }
    assert!(!work.set_active_member(&shown, current, true));
    assert_eq!(work.chosen_member(&shown, current, a), Some(a));
    assert!(work.set_active_member(&shown, current, false));
    assert_eq!(work.chosen_member(&shown, current, a), None);
    assert!(!work.set_active_member(&empty, current, true));
    assert!(work.observe(current).unwrap().rows().is_empty());
}

#[test]
fn matching_local_ids_in_distinct_windows_do_not_share_rows_or_actions() {
    let mut first = Chrome::default();
    let mut second = Chrome::default();
    let a = first.open_tab("First window").unwrap();
    let b = second.open_tab("Second window").unwrap();
    assert_eq!(a, b); // Chrome issues IDs per window, not process-wide.
    let first_order = [a];
    let second_order = [b];
    let first_live = live(1, 1, a, &first_order);
    let second_live = live(2, 1, b, &second_order);
    let mut first_work = WorkTabs::new(number(1));
    let mut second_work = WorkTabs::new(number(2));
    let first_empty = first_work.observe(first_live).unwrap();
    assert!(first_work.set_active_member(&first_empty, first_live, true));
    let first_rows = first_work.observe(first_live).unwrap();

    assert!(first_work.observe(second_live).is_none());
    assert!(!first_work.set_active_member(&first_rows, second_live, false));
    assert!(!first_work.forget_closed(number(2), b));
    assert!(second_work.observe(second_live).unwrap().rows().is_empty());
    assert!(!second_work.set_active_member(&first_rows, second_live, true));
    assert_eq!(second_work.chosen_member(&first_rows, second_live, b), None);
    assert_eq!(
        first_work.chosen_member(&first_rows, first_live, a),
        Some(a)
    );
}

#[test]
fn close_and_same_title_reopen_never_inherit_membership() {
    let mut chrome = Chrome::default();
    let a = chrome.open_tab("Same title").unwrap();
    let b = chrome.open_tab("Keep tab").unwrap();
    let order = [a, b];
    let current = live(1, 1, a, &order);
    let mut work = WorkTabs::new(number(1));
    let empty = work.observe(current).unwrap();
    assert!(work.set_active_member(&empty, current, true));
    let shown = work.observe(current).unwrap();

    // Pending close removes A from the adapter's freshly validated input.
    let closing = [b];
    let pending = live(1, 1, b, &closing);
    assert!(work.observe(pending).unwrap().rows().is_empty());
    assert_eq!(work.chosen_member(&shown, pending, a), None);
    assert!(!work.set_active_member(&shown, pending, true));
    assert!(chrome.close_tab(a));
    assert!(work.forget_closed(number(1), a));
    assert!(!work.forget_closed(number(1), a));

    let reopened = chrome.open_tab("Same title").unwrap();
    assert_ne!(reopened, a);
    let order = [b, reopened];
    let current = live(1, 2, reopened, &order);
    let new_view = work.observe(current).unwrap();
    assert!(new_view.rows().is_empty());
    assert_eq!(work.chosen_member(&shown, current, reopened), None);
    assert!(work.set_active_member(&new_view, current, true));
    assert_eq!(work.observe(current).unwrap().rows(), &[reopened]);
}

#[test]
fn admission_rejects_ambiguous_or_unbounded_live_inputs() {
    let mut chrome = Chrome::default();
    let ids: Vec<_> = (0..7).map(|_| chrome.open_tab("Tab").unwrap()).collect();
    let a = ids[0];
    let b = ids[1];
    let generation = number(1);
    let owner = number(1);
    assert!(LiveTabs::new(owner, generation, a, &[]).is_none());
    assert!(LiveTabs::new(owner, generation, a, &[b]).is_none());
    assert!(LiveTabs::new(owner, generation, a, &[a, b, a]).is_none());
    assert!(LiveTabs::new(owner, generation, a, &ids).is_none());
    assert!(LiveTabs::new(owner, generation, a, &ids[..6]).is_some());
}
