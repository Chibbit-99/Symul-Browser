use symul_portable::tab_drag_state::{PreviewId, TabDragState};

#[test]
fn eligibility_does_not_hide_the_current_page() {
    let mut drag = TabDragState::default();
    for (tab, active, split, count) in [
        (11, Some(11), false, 3),
        (12, Some(11), true, 3),
        (12, Some(11), false, 1),
    ] {
        let start = drag.start(tab, active, split, count);
        assert_eq!(drag.dragged_tab(), Some(tab));
        assert!(start.capture.is_none() && !start.restore_page);
        assert!(drag.preview().is_none());
    }
    assert!(!drag.end());
}

#[test]
fn late_tokens_from_a_previous_drag_cannot_hide_the_page() {
    let mut drag = TabDragState::default();
    let prior = drag.start(24, Some(23), false, 4).capture.unwrap();
    let prior_paint = drag.captured(prior, Some(PreviewId(19))).unwrap();

    let current = drag.start(24, Some(23), false, 4).capture.unwrap();
    assert_ne!(prior, current);
    assert!(drag.captured(prior, Some(PreviewId(99))).is_none());
    assert!(!drag.painted(prior_paint));
    let paint = drag.captured(current, Some(PreviewId(19))).unwrap();
    assert_eq!(paint.preview(), prior_paint.preview());
    assert!(!drag.painted(prior_paint));
    assert!(drag.painted(paint));
    assert!(!drag.painted(paint));
}

#[test]
fn cancelling_before_or_after_paint_has_different_restore_requirements() {
    let mut drag = TabDragState::default();
    let unpainted = drag.start(44, Some(43), false, 2).capture.unwrap();
    let old_paint = drag.captured(unpainted, Some(PreviewId(61))).unwrap();
    assert!(!drag.end());
    assert!(!drag.painted(old_paint));

    let captured = drag.start(44, Some(43), false, 2).capture.unwrap();
    let paint = drag.captured(captured, Some(PreviewId(62))).unwrap();
    assert!(drag.painted(paint));
    let replacement = drag.start(45, Some(43), false, 3);
    assert!(replacement.restore_page && replacement.capture.is_some());
    assert_eq!(drag.preview(), None);
    assert!(!drag.end());
    assert!(drag.dragged_tab().is_none());
}
