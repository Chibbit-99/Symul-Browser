use symul_content_primitives::reader_preferences::{
    LineLength, PageColor, ProfileReader, ReaderPatch, ReaderPreferences, ReaderUpdate,
    ResolvedPageColor, TextSize, Typeface, WindowContrast,
};

const BUILT_INS: ReaderPreferences = ReaderPreferences {
    typeface: Typeface::SansSerif,
    size: TextSize::Regular,
    line_length: LineLength::Regular,
    page_color: PageColor::FollowWindow,
};

const CHOSEN: ReaderPreferences = ReaderPreferences {
    typeface: Typeface::Serif,
    size: TextSize::Increased,
    line_length: LineLength::Long,
    page_color: PageColor::WarmPaper,
};

#[test]
fn fresh_profile_and_partial_typed_seed_use_only_built_in_defaults() {
    assert_eq!(ProfileReader::default().snapshot(), BUILT_INS);
    let imported_values = BUILT_INS.with_patch(ReaderPatch {
        typeface: Some(Typeface::Serif),
        line_length: Some(LineLength::Short),
        ..ReaderPatch::default()
    });
    let profile = ProfileReader::from_snapshot(imported_values);
    assert_eq!(
        profile.snapshot(),
        ReaderPreferences {
            typeface: Typeface::Serif,
            line_length: LineLength::Short,
            ..BUILT_INS
        }
    );
    assert_eq!(ProfileReader::default().snapshot(), BUILT_INS);
}

#[test]
fn independent_axes_reconstruct_from_the_normal_snapshot_and_reset_without_drift() {
    let mut profile = ProfileReader::default();
    assert!(!profile.apply(ReaderUpdate::Reset));
    assert!(!profile.apply(ReaderUpdate::Adjust(ReaderPatch::default())));

    let adjustment = ReaderUpdate::Adjust(ReaderPatch {
        typeface: Some(Typeface::Serif),
        size: Some(TextSize::Increased),
        line_length: Some(LineLength::Long),
        page_color: Some(PageColor::WarmPaper),
    });
    assert!(profile.apply(adjustment));
    assert!(!profile.apply(adjustment));
    let mut reopened = ProfileReader::from_snapshot(profile.snapshot());
    assert_eq!(reopened.snapshot(), CHOSEN);

    for size in [TextSize::Reduced, TextSize::Maximum, TextSize::Regular] {
        let update = ReaderUpdate::Adjust(ReaderPatch {
            size: Some(size),
            ..ReaderPatch::default()
        });
        assert!(reopened.apply(update));
        assert!(!reopened.apply(update));
        assert_eq!(reopened.snapshot(), ReaderPreferences { size, ..CHOSEN });
    }

    assert!(reopened.apply(ReaderUpdate::Reset));
    assert!(!reopened.apply(ReaderUpdate::Reset));
    assert_eq!(reopened.snapshot(), BUILT_INS);
    assert_eq!(profile.snapshot(), CHOSEN);
}

#[test]
fn private_sessions_copy_once_then_isolate_changes_and_reset_in_both_directions() {
    let mut profile = ProfileReader::from_snapshot(CHOSEN);
    let mut first_private = profile.open_private();
    let second_private = profile.open_private();
    assert_eq!(first_private.preferences(), CHOSEN);
    assert!(first_private.apply(ReaderUpdate::Adjust(ReaderPatch {
        typeface: Some(Typeface::SansSerif),
        page_color: Some(PageColor::LowLight),
        ..ReaderPatch::default()
    })));
    assert_eq!(
        first_private.preferences(),
        ReaderPreferences {
            typeface: Typeface::SansSerif,
            page_color: PageColor::LowLight,
            ..CHOSEN
        }
    );
    assert_eq!(profile.snapshot(), CHOSEN);
    assert_eq!(second_private.preferences(), CHOSEN);

    assert!(first_private.apply(ReaderUpdate::Reset));
    assert!(!first_private.apply(ReaderUpdate::Reset));
    assert_eq!(first_private.preferences(), BUILT_INS);
    assert_eq!(profile.snapshot(), CHOSEN);
    assert_eq!(profile.open_private().preferences(), CHOSEN);

    assert!(profile.apply(ReaderUpdate::Reset));
    assert_eq!(second_private.preferences(), CHOSEN);
    assert_eq!(profile.open_private().preferences(), BUILT_INS);
}

#[test]
fn automatic_tone_reacts_to_window_contrast_without_mutating_saved_choice() {
    let profile = ProfileReader::default();
    let private = profile.open_private();
    let light = WindowContrast::Light;
    let dark = WindowContrast::Dark;
    assert_eq!(
        profile.snapshot().resolved_page_color(light),
        ResolvedPageColor::Daylight
    );
    assert_eq!(
        private.preferences().resolved_page_color(dark),
        ResolvedPageColor::LowLight
    );
    assert_eq!(private.preferences().page_color, PageColor::FollowWindow);
    assert_eq!(profile.snapshot(), BUILT_INS);

    for (page_color, expected) in [
        (PageColor::Daylight, ResolvedPageColor::Daylight),
        (PageColor::LowLight, ResolvedPageColor::LowLight),
        (PageColor::WarmPaper, ResolvedPageColor::WarmPaper),
    ] {
        let settings = ReaderPreferences {
            page_color,
            ..CHOSEN
        };
        assert_eq!(settings.resolved_page_color(light), expected);
        assert_eq!(settings.resolved_page_color(dark), expected);
        assert_eq!(settings.page_color, page_color);
    }
}
