use symul_layout::{
    Frame, MAX_SPLIT_FRACTION, MIN_SPLIT_FRACTION, OverlayRegion, SplitFraction, horizontal_split,
    overlay_bounds,
};

fn frame(x: f64, y: f64, width: f64, height: f64) -> Frame {
    Frame::at(x, y, width, height).unwrap()
}

#[test]
fn invalid_or_unrepresentable_geometry_is_refused() {
    assert!(Frame::at(f64::NAN, 2.0, 6.0, 4.0).is_none());
    assert!(Frame::at(0.0, 0.0, -1.0, 3.0).is_none());
    assert!(Frame::at(0.0, 0.0, 4.0, 0.0).is_none());
    assert!(Frame::at(0.0, 0.0, 4.0, f64::INFINITY).is_none());
    assert!(Frame::at(f64::MAX, 0.0, f64::MAX, 2.0).is_none());
    assert!(Frame::at(f64::MAX, 0.0, 1.0, 2.0).is_none());
}

#[test]
fn clips_at_fractional_edges_and_excludes_edge_only_contact() {
    let viewport = frame(-1.25, 0.5, 9.0, 5.25);
    let crossing = frame(-2.0, 2.25, 4.25, 6.0);
    assert_eq!(
        viewport.intersection(crossing).unwrap().edges(),
        [-1.25, 2.25, 2.25, 5.75]
    );
    assert!(viewport.intersection(frame(7.75, 2.0, 2.0, 2.0)).is_none());
}

#[test]
fn overlay_uses_rank_then_intersections_and_stable_ties() {
    let viewport = frame(0.0, 0.0, 100.0, 80.0);
    let regions = [
        OverlayRegion {
            priority: 1,
            frame: frame(80.0, 40.0, 5.0, 5.0),
        },
        OverlayRegion {
            priority: 0,
            frame: frame(-0.25, 4.5, 8.5, 4.0),
        },
        OverlayRegion {
            priority: 0,
            frame: frame(8.25, 4.5, 6.0, 4.0),
        },
        OverlayRegion {
            priority: 2,
            frame: frame(7.75, 6.0, 3.25, 4.0),
        },
    ];
    assert_eq!(
        overlay_bounds(viewport, &regions).unwrap().edges(),
        [0.0, 4.5, 11.0, 10.0]
    );
    assert!(overlay_bounds(viewport, &[]).is_none());

    let a = regions[0];
    let b = OverlayRegion {
        priority: a.priority,
        frame: regions[1].frame,
    };
    assert_eq!(overlay_bounds(viewport, &[a, b]), Some(a.frame));
    assert_eq!(
        overlay_bounds(viewport, &[b, a]).unwrap().edges(),
        [0.0, 4.5, 8.25, 8.5]
    );
}

#[test]
fn split_fraction_parses_clamps_and_has_a_stable_default() {
    assert_eq!(" 0.375 ".parse::<SplitFraction>().unwrap().get(), 0.375);
    assert_eq!("6.25e-1".parse::<SplitFraction>().unwrap().get(), 0.625);
    assert_eq!(
        SplitFraction::bounded(-4.0).unwrap().get(),
        MIN_SPLIT_FRACTION
    );
    assert_eq!(
        SplitFraction::bounded(7.0).unwrap().get(),
        MAX_SPLIT_FRACTION
    );
    for malformed in ["", "40%", "0,4", "NaN", "inf", "-inf", "1e999"] {
        let value = malformed.parse::<SplitFraction>();
        assert!(value.is_err(), "{malformed}");
        assert_eq!(value.unwrap_or_default().get(), 0.5);
    }
    assert_eq!(
        SplitFraction::bounded(0.375).unwrap().mirrored().get(),
        0.625
    );
}

#[test]
fn split_frames_preserve_fractional_gaps_and_never_return_empty_panes() {
    let area = frame(-2.5, 1.25, 20.25, 7.5);
    let [a, b] = horizontal_split(area, 0.75, SplitFraction::default()).unwrap();
    assert_eq!(a.edges(), [-2.5, 1.25, 7.25, 8.75]);
    assert_eq!(b.edges(), [8.0, 1.25, 17.75, 8.75]);
    assert_eq!(a.width() + 0.75 + b.width(), area.width());
    assert_eq!(a.height(), b.height());
    assert!(a.intersection(b).is_none());
    for gap in [-1.0, 20.25, 21.0, f64::NAN] {
        assert!(horizontal_split(area, gap, SplitFraction::default()).is_none());
    }
}
