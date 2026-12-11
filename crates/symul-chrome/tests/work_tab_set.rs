use std::num::NonZeroU64;

use symul_chrome::{
    Chrome, FocusRequest, TabId,
    work_tab_set::{LiveTabs, WorkSetSlot, WorkSets, WorkTabs},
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

#[test]
fn two_sets_keep_selection_names_and_live_membership_independent() {
    let mut chrome = Chrome::default();
    let a = chrome.open_tab("A").unwrap();
    let b = chrome.open_tab("B").unwrap();
    let order = [a, b];
    let mut work = WorkSets::new(number(1));
    let active_a = live(1, 1, a, &order);
    let initial = work.observe(active_a).unwrap();
    assert!(work.current_label().is_none());
    assert!(work.set_active_member(&initial, active_a, true));
    let named = work.observe(active_a).unwrap();
    assert!(work.rename(&named, active_a, Some("Research".into())));
    let before_create = work.observe(active_a).unwrap();
    assert!(work.create_second(&before_create, active_a));
    assert_eq!(work.current_label(), Some("Research"));
    assert_eq!(work.observe(active_a).unwrap().rows(), &[a]);
    assert!(!work.switch(&before_create, active_a, WorkSetSlot::Second));
    let first = work.observe(active_a).unwrap();
    assert!(!work.create_second(&first, active_a));
    assert!(work.switch(&first, active_a, WorkSetSlot::Second));
    assert_eq!(work.current_label(), Some("Second set"));
    assert!(work.observe(active_a).unwrap().rows().is_empty());
    assert!(!work.set_active_member(&first, active_a, false));
    assert_eq!(work.chosen_member(&first, active_a, a), None);

    let active_b = live(1, 2, b, &order);
    let second = work.observe(active_b).unwrap();
    assert!(!work.can_rename(&second, active_b, Some("research")));
    assert!(!work.can_rename(&second, active_b, Some("name/path")));
    assert!(work.rename(&second, active_b, Some("Writing".into())));
    let writing = work.observe(active_b).unwrap();
    assert!(work.set_active_member(&writing, active_b, true));
    let writing = work.observe(active_b).unwrap();
    assert_eq!(writing.rows(), &[b]);
    assert_eq!(work.chosen_member(&writing, active_b, b), Some(b));
    assert!(work.switch(&writing, active_b, WorkSetSlot::First));
    assert_eq!(work.current_label(), Some("Research"));
    assert_eq!(work.other(), Some((WorkSetSlot::Second, "Writing")));
    assert_eq!(work.observe(active_b).unwrap().rows(), &[a]);
    assert!(!work.rename(&writing, active_b, Some("Stale".into())));
    assert_eq!(chrome.view(u32::MAX).active, Some(b));
}

#[test]
fn second_set_receipts_are_window_local_and_default_names_do_not_collide() {
    let mut chrome = Chrome::default();
    let a = chrome.open_tab("A").unwrap();
    let order = [a];
    let local = live(1, 1, a, &order);
    let other = live(2, 1, a, &order);
    let mut work = WorkSets::new(number(1));
    let shown = work.observe(local).unwrap();
    assert!(!work.create_second(&shown, other));
    assert!(work.rename(&shown, local, Some("Second Set".into())));
    let shown = work.observe(local).unwrap();
    assert!(work.create_second(&shown, local));
    assert_eq!(work.other(), Some((WorkSetSlot::Second, "Other set")));
    let shown = work.observe(local).unwrap();
    assert!(!work.switch(&shown, other, WorkSetSlot::Second));
    assert!(work.switch(&shown, local, WorkSetSlot::Second));
    assert!(work.observe(other).is_none());
    assert!(WorkSets::new(number(2)).other().is_none());
}

#[test]
fn merging_second_deduplicates_live_members_without_switching_the_native_tab() {
    let mut chrome = Chrome::default();
    let a = chrome.open_tab("Alpha").unwrap();
    let b = chrome.open_tab("Beta").unwrap();
    let c = chrome.open_tab("Cedar").unwrap();
    let order = [a, b, c];
    let active_a = live(1, 1, a, &order);
    let active_b = live(1, 2, b, &order);
    let active_c = live(1, 3, c, &order);
    let mut work = WorkSets::new(number(1));
    let first = work.observe(active_b).unwrap();
    assert!(work.set_active_member(&first, active_b, true));
    let first = work.observe(active_a).unwrap();
    assert!(work.set_active_member(&first, active_a, true));
    let first = work.observe(active_a).unwrap();
    assert!(work.rename(&first, active_a, Some("Research".into())));
    let first = work.observe(active_a).unwrap();
    assert!(!work.merge_second(&first, active_a));
    assert!(work.create_second(&first, active_a));
    let first = work.observe(active_a).unwrap();
    assert!(work.switch(&first, active_a, WorkSetSlot::Second));
    let second = work.observe(active_a).unwrap();
    assert!(work.set_active_member(&second, active_a, true));
    let second = work.observe(active_c).unwrap();
    assert!(work.set_active_member(&second, active_c, true));
    let second = work.observe(active_c).unwrap();
    assert!(work.rename(&second, active_c, Some("Writing".into())));
    assert!(!work.merge_second(&second, active_c));
    let writing = work.observe(active_c).unwrap();
    assert_eq!(writing.rows(), &[a, c]);
    assert!(!work.merge_second(&writing, live(2, 3, c, &order)));
    assert!(!work.merge_second(&writing, live(1, 4, c, &order)));
    assert!(!work.merge_second(&writing, live(1, 3, c, &[b, a, c])));
    assert!(!work.merge_second(&writing, live(1, 3, a, &order)));
    assert!(work.merge_second(&writing, active_c));

    let merged = work.observe(active_c).unwrap();
    assert_eq!(merged.rows(), &[a, b, c]);
    assert!(merged.active_is_member());
    assert_eq!(work.current_name(), Some("Research"));
    assert!(work.other().is_none());
    assert_eq!(work.chosen_member(&writing, active_c, c), None);
    assert_eq!(chrome.view(u32::MAX).active, Some(c));
    assert!(work.create_second(&merged, active_c));
    let first = work.observe(active_c).unwrap();
    assert!(work.switch(&first, active_c, WorkSetSlot::Second));
    assert_eq!(work.current_label(), Some("Second set"));
    assert!(work.observe(active_c).unwrap().rows().is_empty());
}

#[test]
fn reviewed_move_changes_only_exact_membership_and_keeps_order_pins_and_active() {
    let mut chrome = Chrome::default();
    let a = chrome.open_tab("Alpha").unwrap();
    let b = chrome.open_tab("Beta").unwrap();
    let c = chrome.open_tab("Cedar").unwrap();
    assert!(chrome.activate_tab(a));
    let pin = chrome.plan_active_pin(number(1), true).unwrap().unwrap();
    assert!(chrome.commit_active_pin(number(1), &pin));
    chrome.request_address_focus();
    let order = [a, b, c];
    let active = live(1, 1, a, &order);
    let mut sets = WorkSets::new(number(1));
    assert!(sets.rename(
        &sets.observe(active).unwrap(),
        active,
        Some("Research".into())
    ));
    assert!(sets.set_active_member(&sets.observe(active).unwrap(), active, true));
    assert!(
        sets.move_plan(&sets.observe(active).unwrap(), active)
            .is_none()
    );
    let cedar = live(1, 2, c, &order);
    assert!(sets.set_active_member(&sets.observe(cedar).unwrap(), cedar, true));
    assert!(sets.create_second(&sets.observe(active).unwrap(), active));
    assert!(sets.switch(&sets.observe(active).unwrap(), active, WorkSetSlot::Second));
    assert!(sets.rename(
        &sets.observe(active).unwrap(),
        active,
        Some("Writing".into())
    ));
    let beta = live(1, 3, b, &order);
    assert!(sets.set_active_member(&sets.observe(beta).unwrap(), beta, true));
    assert!(sets.switch(&sets.observe(active).unwrap(), active, WorkSetSlot::First));

    let shown = sets.observe(active).unwrap();
    let plan = sets.move_plan(&shown, active).unwrap();
    assert_eq!(plan.destination_label(), "Writing");
    assert_eq!(shown.rows(), &[a, c]); // Reviewing is not a mutation.
    assert!(sets.move_plan(&sets.observe(beta).unwrap(), beta).is_none());
    for drifted in [
        live(2, 1, a, &order),
        live(1, 2, a, &order),
        live(1, 1, b, &order),
        live(1, 1, a, &[a, c, b]),
        live(1, 1, a, &[a, b]),
    ] {
        assert!(!sets.move_active(&shown, drifted, &plan));
    }
    // An explicitly mounted confirmation has a new presentation serial, but
    // keeps the original membership/source plan. Old controls cannot use it.
    let confirming = live(1, 4, a, &order);
    let confirm_view = sets.observe(confirming).unwrap();
    assert!(sets.move_active(&confirm_view, confirming, &plan));
    assert!(!sets.move_active(&confirm_view, confirming, &plan));
    let source = sets.observe(confirming).unwrap();
    assert_eq!(source.rows(), &[c]);
    assert_eq!(sets.current_label(), Some("Research"));
    assert_eq!(sets.other(), Some((WorkSetSlot::Second, "Writing")));
    assert!(sets.switch(&source, confirming, WorkSetSlot::Second));
    assert_eq!(sets.observe(confirming).unwrap().rows(), &[a, b]);

    let chrome_view = chrome.view(u32::MAX);
    assert_eq!(chrome_view.active, Some(a));
    assert_eq!(
        chrome_view
            .visible_tabs
            .iter()
            .map(|tab| (tab.id(), tab.is_pinned()))
            .collect::<Vec<_>>(),
        [(a, true), (b, false), (c, false)]
    );
    assert_eq!(chrome.take_focus_request(), Some(FocusRequest::Address));
}

#[test]
fn destination_changes_or_existing_membership_refuse_the_whole_move() {
    let a = Chrome::default().open_tab("Alpha").unwrap();
    let order = [a];
    let current = live(1, 1, a, &order);
    let mut sets = WorkSets::new(number(1));
    assert!(sets.set_active_member(&sets.observe(current).unwrap(), current, true));
    assert!(sets.create_second(&sets.observe(current).unwrap(), current));
    let plan = sets
        .move_plan(&sets.observe(current).unwrap(), current)
        .unwrap();
    assert!(sets.switch(
        &sets.observe(current).unwrap(),
        current,
        WorkSetSlot::Second
    ));
    let longest = "W".repeat(20);
    let shown = sets.observe(current).unwrap();
    assert!(sets.rename(&shown, current, Some(longest.clone())));
    let shown = sets.observe(current).unwrap();
    assert!(sets.switch(&shown, current, WorkSetSlot::First));
    let shown = sets.observe(current).unwrap();
    let fresh = sets.move_plan(&shown, current).unwrap();
    assert_eq!(fresh.destination_label(), longest);
    assert!(!sets.move_active(&shown, current, &plan));
    assert_eq!(sets.observe(current).unwrap().rows(), &[a]);
    assert!(sets.switch(
        &sets.observe(current).unwrap(),
        current,
        WorkSetSlot::Second
    ));
    assert!(sets.set_active_member(&sets.observe(current).unwrap(), current, true));
    assert!(sets.switch(&sets.observe(current).unwrap(), current, WorkSetSlot::First));
    assert!(
        sets.move_plan(&sets.observe(current).unwrap(), current)
            .is_none()
    );
    assert_eq!(sets.observe(current).unwrap().rows(), &[a]);
}
