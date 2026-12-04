use symul_layout::split_pair::{
    MIN_PANE_WIDTH, PairRevision, SPLIT_GUTTER, SplitPair, SplitProjection,
};

const EXACT_MIN: u32 = MIN_PANE_WIDTH * 2 + SPLIT_GUTTER;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Id(u8);

const LEADING: Id = Id(1);
const TRAILING: Id = Id(2);
const OTHER: Id = Id(3);

fn live(id: Id) -> bool {
    [LEADING, TRAILING, OTHER].contains(&id)
}

fn fixture() -> SplitPair<Id> {
    let mut pair = SplitPair::default();
    assert!(pair.show_single(LEADING, live));
    assert!(pair.pair_with(TRAILING, live));
    pair
}

fn revision(pair: &SplitPair<Id>) -> PairRevision {
    let SplitProjection::Paired { revision, .. } = pair.project(EXACT_MIN) else {
        panic!("fixture should fit exactly");
    };
    revision
}

#[test]
fn equal_geometry_at_exact_minimum_and_one_rounding_at_odd_width() {
    let pair = fixture();
    let SplitProjection::Paired {
        leading,
        trailing,
        active,
        widths,
        ..
    } = pair.project(EXACT_MIN)
    else {
        panic!("two 240px panes and the gutter must fit");
    };
    assert_eq!((leading, trailing, active), (LEADING, TRAILING, LEADING));
    assert_eq!(EXACT_MIN, 488);
    assert_eq!(
        (widths.leading(), widths.gutter(), widths.trailing()),
        (240, 8, 240)
    );
    let SplitProjection::Paired { widths, .. } = pair.project(EXACT_MIN + 1) else {
        panic!("one extra pixel should not suspend the pair");
    };
    assert_eq!((widths.leading(), widths.trailing()), (241, 240));
    assert_eq!(widths.trailing_start() + widths.trailing(), EXACT_MIN + 1);
}

#[test]
fn narrow_projection_preserves_the_explicitly_focused_identity_and_wide_order() {
    let mut pair = fixture();
    let id = revision(&pair);
    assert!(pair.focus_visible(id, TRAILING, 1000, live));
    let wide = pair.project(1000);
    assert!(matches!(
        wide,
        SplitProjection::Paired {
            leading: LEADING,
            trailing: TRAILING,
            active: TRAILING,
            ..
        }
    ));
    for width in [0, 320, EXACT_MIN - 1] {
        assert_eq!(
            pair.project(width),
            SplitProjection::Single {
                active: TRAILING,
                suspended: true,
            }
        );
        assert!(!pair.focus_visible(id, LEADING, width, live));
    }
    assert_eq!(pair.project(1000), wide);
    assert_eq!(revision(&pair), id);
}

#[test]
fn only_live_distinct_members_can_be_chosen_or_focused() {
    let mut pair = SplitPair::default();
    assert_eq!(pair.project(320), SplitProjection::Empty);
    assert!(!pair.show_single(Id(99), live));
    assert!(!pair.pair_with(TRAILING, live));
    assert!(pair.show_single(LEADING, live));
    assert!(!pair.pair_with(LEADING, live));
    assert!(!pair.pair_with(Id(99), live));
    assert!(!pair.pair_with(TRAILING, |id| id != LEADING));
    assert!(pair.pair_with(TRAILING, live));
    let token = revision(&pair);
    assert!(!pair.pair_with(OTHER, live));
    assert!(!pair.focus_visible(token, OTHER, EXACT_MIN, live));
    assert!(!pair.focus_visible(token, TRAILING, EXACT_MIN, |id| id != TRAILING));
    assert!(pair.focus_visible(token, TRAILING, EXACT_MIN, live));
    assert!(pair.unpair());
    assert_eq!(
        pair.project(1000),
        SplitProjection::Single {
            active: TRAILING,
            suspended: false,
        }
    );
}

#[test]
fn close_during_suspension_collapses_without_resurrecting_the_closed_member() {
    let mut pair = fixture();
    let token = revision(&pair);
    assert!(pair.focus_visible(token, TRAILING, EXACT_MIN, live));
    assert!(matches!(
        pair.project(320),
        SplitProjection::Single {
            suspended: true,
            ..
        }
    ));
    assert!(!pair.close(OTHER));
    assert!(pair.close(TRAILING));
    assert_eq!(
        pair.project(1000),
        SplitProjection::Single {
            active: LEADING,
            suspended: false,
        }
    );
    assert!(!pair.focus_visible(token, TRAILING, 1000, live));
    assert!(pair.close(LEADING));
    assert_eq!(pair.project(1000), SplitProjection::Empty);
}

#[test]
fn stale_focus_cannot_retarget_the_same_pair_after_explicit_reassignment() {
    let mut pair = fixture();
    let stale = revision(&pair);
    assert!(pair.unpair());
    assert!(pair.pair_with(TRAILING, live));
    let current = revision(&pair);
    assert_ne!(stale, current);
    assert!(!pair.focus_visible(stale, TRAILING, EXACT_MIN, live));
    assert!(pair.focus_visible(current, TRAILING, EXACT_MIN, live));
    assert!(pair.reconcile_live(|id| id == TRAILING));
    assert_eq!(
        pair.project(320),
        SplitProjection::Single {
            active: TRAILING,
            suspended: false,
        }
    );

    assert!(pair.pair_with(OTHER, live));
    assert!(pair.reconcile_live(|_| false));
    assert_eq!(pair.project(1000), SplitProjection::Empty);
}
