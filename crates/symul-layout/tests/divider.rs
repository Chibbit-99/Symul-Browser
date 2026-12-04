use symul_layout::{
    SplitFraction,
    divider::{Divider, Dock, PaneWidths},
};

fn widths(plan: PaneWidths) -> (u32, u32, u32) {
    (plan.leading(), plan.gutter(), plan.trailing())
}

#[test]
fn gutter_is_reserved_before_rounding_and_the_last_pane_takes_the_remainder() {
    let divider = Divider::fit(105, 4, 1, 1).unwrap();
    let plan = divider.preferred(SplitFraction::default());

    assert_eq!(widths(plan), (51, 4, 50));
    assert_eq!(plan.trailing_start(), 55);
    assert_eq!(plan.trailing_start() + plan.trailing(), 105);
    assert_eq!(widths(plan.mirrored()), (50, 4, 51));
    assert_eq!(plan.mirrored().mirrored(), plan);
}

#[test]
fn hard_minimums_override_a_preference_and_bound_both_docks() {
    let divider = Divider::fit(320, 6, 225, 52).unwrap();
    let preferred = divider.preferred(SplitFraction::default());

    assert_eq!(widths(preferred), (225, 6, 89));
    assert_eq!(divider.dock(Dock::Leading), preferred);
    assert_eq!(widths(divider.dock(Dock::Trailing)), (262, 6, 52));
    assert_eq!(divider.preview_pointer(i64::MIN), preferred);
    assert_eq!(
        divider.preview_pointer(i64::MAX),
        divider.dock(Dock::Trailing)
    );
}

#[test]
fn keyboard_offsets_use_the_current_budget_and_saturate_safely() {
    let divider = Divider::fit(260, 10, 80, 90).unwrap();

    assert_eq!(divider.preview_keyboard(100, 12).leading(), 112);
    assert_eq!(divider.preview_keyboard(100, -12).leading(), 88);
    assert_eq!(divider.preview_keyboard(u32::MAX, -10).leading(), 150);
    assert_eq!(divider.preview_keyboard(0, 10).leading(), 90);
    assert_eq!(
        divider.preview_keyboard(100, i64::MAX),
        divider.dock(Dock::Trailing)
    );
    assert_eq!(
        divider.preview_keyboard(100, i64::MIN),
        divider.dock(Dock::Leading)
    );
}

#[test]
fn a_tiny_area_can_fit_exactly_but_never_yields_empty_panes() {
    for (width, gutter, leading, trailing) in [
        (0, 0, 0, 0),
        (1, 0, 0, 0),
        (2, 1, 0, 0),
        (9, 10, 1, 1),
        (25, 3, 11, 12),
        (u32::MAX, 1, u32::MAX, 1),
    ] {
        assert!(Divider::fit(width, gutter, leading, trailing).is_none());
    }

    let divider = Divider::fit(3, 1, 0, 0).unwrap();
    assert_eq!(widths(divider.dock(Dock::Leading)), (1, 1, 1));
    assert_eq!(divider.dock(Dock::Leading), divider.dock(Dock::Trailing));
}

#[test]
fn every_preview_conserves_available_width_and_keeps_both_panes_drawable() {
    for width in 0..32 {
        for gutter in 0..=width {
            for minimum in 0..8 {
                if let Some(divider) = Divider::fit(width, gutter, minimum, 2) {
                    for coordinate in -2..i64::from(width) + 3 {
                        let plan = divider.preview_pointer(coordinate);
                        assert!(plan.leading() >= minimum.max(1));
                        assert!(plan.trailing() >= 2);
                        assert_eq!(plan.gutter(), gutter);
                        assert_eq!(plan.trailing_start() + plan.trailing(), width);
                    }
                }
            }
        }
    }

    let divider = Divider::fit(u32::MAX, 19, 14, 27).unwrap();
    for plan in [
        divider.preferred(SplitFraction::bounded(0.8).unwrap()),
        divider.dock(Dock::Leading),
        divider.dock(Dock::Trailing),
    ] {
        assert_eq!(plan.trailing_start() + plan.trailing(), u32::MAX);
    }
}
