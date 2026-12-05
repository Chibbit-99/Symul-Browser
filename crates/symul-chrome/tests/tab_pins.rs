use std::num::NonZeroU64;

use symul_chrome::{
    Chrome, TabId,
    tab_pins::{MAX_PIN_STRIP, PinError, PinIntent, PinScope, PinTab, plan_pin},
};

fn scope(owner: u64, revision: u64) -> PinScope {
    PinScope {
        owner: NonZeroU64::new(owner).unwrap(),
        revision: NonZeroU64::new(revision).unwrap(),
    }
}

fn tabs<const N: usize>() -> (Chrome, [TabId; N]) {
    let mut chrome = Chrome::default();
    let ids = std::array::from_fn(|index| chrome.open_tab(&format!("Tab {index}")).unwrap());
    (chrome, ids)
}

fn tab(id: TabId, pinned: bool) -> PinTab {
    PinTab { id, pinned }
}

fn intent(scope: PinScope, tab: TabId, pinned: bool) -> PinIntent {
    PinIntent { scope, tab, pinned }
}

#[test]
fn pinning_appends_to_existing_prefix_and_leaves_selection_and_focus_alone() {
    let (mut chrome, [a, b, c, d, e]) = tabs::<5>();
    assert!(chrome.activate_tab(c));
    let original_active = chrome.view(1600).active;
    let expected_focus = chrome.take_focus_request();
    assert!(chrome.activate_tab(c));
    let before = [
        tab(a, true),
        tab(b, true),
        tab(c, false),
        tab(d, false),
        tab(e, false),
    ];
    let scope = scope(1, 1);
    let plan = plan_pin(scope, &before, intent(scope, e, true))
        .unwrap()
        .unwrap();
    let after = [
        tab(a, true),
        tab(b, true),
        tab(e, true),
        tab(c, false),
        tab(d, false),
    ];
    assert_eq!(
        plan.order_if_current(scope, &before),
        Some(after.as_slice())
    );
    assert_eq!(chrome.view(1600).active, original_active);
    assert_eq!(chrome.take_focus_request(), expected_focus);
}

#[test]
fn unpinning_inserts_after_remaining_pinned_tabs_without_reordering_others() {
    let (_, [a, b, c, d, e]) = tabs::<5>();
    let before = [
        tab(a, true),
        tab(b, true),
        tab(c, true),
        tab(d, false),
        tab(e, false),
    ];
    let scope = scope(2, 1);
    let plan = plan_pin(scope, &before, intent(scope, b, false))
        .unwrap()
        .unwrap();
    let after = [
        tab(a, true),
        tab(c, true),
        tab(b, false),
        tab(d, false),
        tab(e, false),
    ];
    assert_eq!(
        plan.order_if_current(scope, &before),
        Some(after.as_slice())
    );
}

#[test]
fn first_pin_and_last_unpin_can_change_state_without_moving_the_tab() {
    let (_, [a, b]) = tabs::<2>();
    let unpinned = [tab(a, false), tab(b, false)];
    let pinned = [tab(a, true), tab(b, false)];
    let scope = scope(1, 1);
    let pin = plan_pin(scope, &unpinned, intent(scope, a, true))
        .unwrap()
        .unwrap();
    assert_eq!(
        pin.order_if_current(scope, &unpinned),
        Some(pinned.as_slice())
    );
    let unpin = plan_pin(scope, &pinned, intent(scope, a, false))
        .unwrap()
        .unwrap();
    assert_eq!(
        unpin.order_if_current(scope, &pinned),
        Some(unpinned.as_slice())
    );
}

#[test]
fn redundant_commands_and_missing_tab_are_distinct() {
    let (_, [a, b]) = tabs::<2>();
    let before = [tab(a, true)];
    let scope = scope(1, 1);
    assert_eq!(plan_pin(scope, &before, intent(scope, a, true)), Ok(None));
    assert_eq!(
        plan_pin(scope, &before, intent(scope, b, true)),
        Err(PinError::MissingTab)
    );
}

#[test]
fn stale_revision_foreign_window_and_any_before_image_change_fail_closed() {
    let (_, [a, b, c]) = tabs::<3>();
    let before = [tab(a, true), tab(b, false), tab(c, false)];
    let live = scope(1, 7);
    let foreign = scope(2, 7);
    let stale = scope(1, 6);
    assert_eq!(
        plan_pin(live, &before, intent(foreign, c, true)),
        Err(PinError::StaleScope)
    );
    assert_eq!(
        plan_pin(live, &before, intent(stale, c, true)),
        Err(PinError::StaleScope)
    );
    let plan = plan_pin(live, &before, intent(live, c, true))
        .unwrap()
        .unwrap();
    assert!(plan.order_if_current(foreign, &before).is_none());
    assert!(plan.order_if_current(stale, &before).is_none());
    let swapped = [before[0], before[2], before[1]];
    assert!(plan.order_if_current(live, &swapped).is_none());
    let changed = [before[0], tab(b, true), before[2]];
    assert!(plan.order_if_current(live, &changed).is_none());
}

#[test]
fn invalid_projections_are_rejected_before_proposing_an_order() {
    let (_, ids) = tabs::<{ MAX_PIN_STRIP + 1 }>();
    let too_many = ids.map(|id| tab(id, false));
    let scope = scope(1, 1);
    assert_eq!(
        plan_pin(scope, &too_many, intent(scope, ids[0], true)),
        Err(PinError::TooManyTabs)
    );
    let duplicate = [tab(ids[0], true), tab(ids[0], false)];
    assert_eq!(
        plan_pin(scope, &duplicate, intent(scope, ids[0], true)),
        Err(PinError::DuplicateTab)
    );
    let broken = [tab(ids[0], false), tab(ids[1], true)];
    assert_eq!(
        plan_pin(scope, &broken, intent(scope, ids[0], true)),
        Err(PinError::BrokenPrefix)
    );
}
