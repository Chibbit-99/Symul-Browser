use std::num::NonZeroU64;

use symul_content_primitives::page_zoom::{TabZoom, ZOOM_STEPS, ZoomCommand, ZoomError};

fn id(raw: u64) -> NonZeroU64 {
    NonZeroU64::new(raw).unwrap()
}

#[test]
fn begins_at_one_hundred_percent_with_the_exact_document() {
    let mut zoom = TabZoom::new(id(7));
    let initial = zoom.bind(id(41)).unwrap();
    assert_eq!(initial.percent(), 100);
    assert_eq!(initial.document().tab(), id(7));
    assert_eq!(initial.document().generation(), id(41));
    assert!(zoom.is_current(initial));
}

#[test]
fn steps_and_stops_at_each_end_without_inventing_a_new_receipt() {
    let mut zoom = TabZoom::new(id(1));
    let document = zoom.bind(id(1)).unwrap().document();
    for step in ZOOM_STEPS.into_iter().skip_while(|step| *step <= 100) {
        assert_eq!(
            zoom.apply(document, ZoomCommand::In)
                .unwrap()
                .unwrap()
                .percent(),
            step
        );
    }
    assert_eq!(zoom.apply(document, ZoomCommand::In), Ok(None));

    for step in ZOOM_STEPS.into_iter().rev().skip(1) {
        assert_eq!(
            zoom.apply(document, ZoomCommand::Out)
                .unwrap()
                .unwrap()
                .percent(),
            step
        );
    }
    assert_eq!(zoom.apply(document, ZoomCommand::Out), Ok(None));
}

#[test]
fn reset_is_explicit_and_redundant_reset_does_not_emit_work() {
    let mut zoom = TabZoom::new(id(1));
    let document = zoom.bind(id(1)).unwrap().document();
    assert_eq!(zoom.apply(document, ZoomCommand::Reset), Ok(None));
    let changed = zoom
        .apply(document, ZoomCommand::SetPercent(175))
        .unwrap()
        .unwrap();
    assert_eq!(changed.percent(), 175);
    let reset = zoom.apply(document, ZoomCommand::Reset).unwrap().unwrap();
    assert_eq!(reset.percent(), 100);
    assert!(!zoom.is_current(changed));
    assert!(zoom.is_current(reset));
    assert_eq!(zoom.apply(document, ZoomCommand::Reset), Ok(None));
}

#[test]
fn rejects_unsupported_and_out_of_range_percentages_without_mutating() {
    let mut zoom = TabZoom::new(id(1));
    let initial = zoom.bind(id(1)).unwrap();
    for percent in [0, 66, 101, 201, u16::MAX] {
        assert_eq!(
            zoom.apply(initial.document(), ZoomCommand::SetPercent(percent)),
            Err(ZoomError::UnsupportedPercent)
        );
        assert!(zoom.is_current(initial));
    }
}

#[test]
fn tabs_with_the_same_document_generation_are_isolated() {
    let mut left = TabZoom::new(id(1));
    let mut right = TabZoom::new(id(2));
    let left_initial = left.bind(id(7)).unwrap();
    let right_initial = right.bind(id(7)).unwrap();

    let left_changed = left
        .apply(left_initial.document(), ZoomCommand::Out)
        .unwrap()
        .unwrap();
    assert_eq!(left_changed.percent(), 90);
    assert_eq!(
        right.apply(left_changed.document(), ZoomCommand::Reset),
        Err(ZoomError::StaleDocument)
    );
    assert_eq!(
        right.unbind(left_changed.document()),
        Err(ZoomError::StaleDocument)
    );
    assert!(!right.is_current(left_changed));
    assert!(right.is_current(right_initial));
}

#[test]
fn newer_navigation_reapplies_the_tab_value_and_revokes_old_authority() {
    let mut zoom = TabZoom::new(id(1));
    let previous = zoom.bind(id(3)).unwrap();
    let changed = zoom
        .apply(previous.document(), ZoomCommand::SetPercent(150))
        .unwrap()
        .unwrap();
    let current = zoom.bind(id(4)).unwrap();
    assert_eq!(current.percent(), 150);
    assert!(!zoom.is_current(previous));
    assert!(!zoom.is_current(changed));
    assert_eq!(
        zoom.apply(previous.document(), ZoomCommand::Reset),
        Err(ZoomError::StaleDocument)
    );
    assert_eq!(zoom.bind(id(3)), Err(ZoomError::StaleDocument));
    assert_eq!(zoom.bind(id(4)), Err(ZoomError::StaleDocument));
    assert!(zoom.is_current(current));
}

#[test]
fn unbind_revokes_receipts_and_never_allows_generation_reuse() {
    let mut zoom = TabZoom::new(id(1));
    let old = zoom.bind(id(2)).unwrap();
    zoom.unbind(old.document()).unwrap();
    assert!(!zoom.is_current(old));
    assert_eq!(zoom.bind(id(2)), Err(ZoomError::StaleDocument));
    assert_eq!(zoom.unbind(old.document()), Err(ZoomError::StaleDocument));
    let fresh = zoom.bind(id(3)).unwrap();
    assert!(zoom.is_current(fresh));
}

#[test]
fn an_old_effect_is_stale_even_when_the_percentage_returns_to_its_value() {
    let mut zoom = TabZoom::new(id(1));
    let old = zoom.bind(id(1)).unwrap();
    let document = old.document();
    let increased = zoom.apply(document, ZoomCommand::In).unwrap().unwrap();
    let reset = zoom.apply(document, ZoomCommand::Reset).unwrap().unwrap();
    assert_eq!(old.percent(), reset.percent());
    assert!(!zoom.is_current(old));
    assert!(!zoom.is_current(increased));
    assert!(zoom.is_current(reset));
}
