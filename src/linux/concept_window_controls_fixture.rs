//! Synthetic geometry only. The native acceptance must also verify real
//! decoration, pointer routing, WM state and beforeunload after HostWindow
//! wiring. None of those outcomes is inferred from this module.

use super::{Command, HitRect, safe_gutter};
use cef::Size;

const fn rect(x: i32, y: i32, width: i32, height: i32) -> HitRect {
    HitRect {
        x,
        y,
        width,
        height,
    }
}

const COMPACT: Size = Size {
    width: 320,
    height: 300,
};
const TITLE: HitRect = rect(0, 0, 320, 36);
const GUTTER: HitRect = rect(180, 8, 21, 22);

#[test]
fn only_the_full_measured_inert_gutter_is_returned() {
    let siblings = [rect(10, 5, 170, 28), rect(211, 4, 88, 28)];
    assert_eq!(safe_gutter(COMPACT, TITLE, GUTTER, &siblings), Some(GUTTER));
    let wide = Size {
        width: 800,
        height: 600,
    };
    let title = rect(0, 0, 800, 36);
    let gutter = rect(570, 8, 96, 22);
    let siblings = [rect(6, 4, 290, 28), rect(689, 4, 88, 28)];
    assert_eq!(safe_gutter(wide, title, gutter, &siblings), Some(gutter));
}

#[test]
fn resize_rim_content_and_stale_geometry_never_become_caption() {
    for gutter in [
        rect(0, 8, 21, 22),
        rect(180, 0, 21, 22),
        rect(299, 8, 21, 22),
        rect(180, 28, 21, 22),
        rect(180, 100, 21, 22),
        rect(180, 8, 15, 22),
        rect(180, 8, 21, 11),
        rect(i32::MAX - 8, 8, 21, 22),
        rect(180, 8, -1, 22),
    ] {
        assert_eq!(safe_gutter(COMPACT, TITLE, gutter, &[]), None, "{gutter:?}");
    }
    assert_eq!(
        safe_gutter(COMPACT, rect(0, 0, 719, 36), GUTTER, &[]),
        None,
    );
    assert_eq!(
        safe_gutter(COMPACT, rect(0, 1, 320, 36), GUTTER, &[]),
        None,
    );
}

#[test]
fn touch_is_allowed_but_overlapping_or_unmeasured_siblings_fail() {
    assert_eq!(
        safe_gutter(COMPACT, TITLE, GUTTER, &[rect(201, 8, 18, 22)]),
        Some(GUTTER),
    );
    for sibling in [
        rect(200, 8, 18, 22),
        rect(180, 29, 32, 2),
        rect(10, 10, 0, 2),
        rect(319, 10, 2, 2),
        rect(i32::MAX - 1, 5, 2, 2),
    ] {
        assert_eq!(safe_gutter(COMPACT, TITLE, GUTTER, &[sibling]), None);
    }
    assert_eq!(
        safe_gutter(COMPACT, TITLE, GUTTER, &[rect(1, 1, 1, 1); 16]),
        None,
    );
}

#[test]
fn maximize_label_only_reflects_observed_maximize_state() {
    assert_eq!(
        Command::ToggleMaximize.presentation(false).1,
        "Maximize window",
    );
    assert_eq!(
        Command::ToggleMaximize.presentation(true).1,
        "Restore window",
    );
    assert_eq!(Command::Minimize.presentation(false).1, "Minimize window");
    assert_eq!(Command::Close.presentation(false).1, "Close window");
}
