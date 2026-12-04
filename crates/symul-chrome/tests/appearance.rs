use symul_chrome::appearance::{CHROME_SPACING, Rgb, Theme, ThemePreference};

fn luminance(color: Rgb) -> f64 {
    fn linear(byte: u8) -> f64 {
        let channel = f64::from(byte) / 255.0;
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    }

    0.2126 * linear(color.red) + 0.7152 * linear(color.green) + 0.0722 * linear(color.blue)
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn system_preference_and_explicit_overrides_are_deterministic() {
    assert_eq!(ThemePreference::default().resolve(None), Theme::Light);
    for theme in [Theme::Light, Theme::Dark] {
        assert_eq!(ThemePreference::System.resolve(Some(theme)), theme);
    }
    for observed in [None, Some(Theme::Light), Some(Theme::Dark)] {
        assert_eq!(ThemePreference::Light.resolve(observed), Theme::Light);
        assert_eq!(ThemePreference::Dark.resolve(observed), Theme::Dark);
    }
}

#[test]
fn palette_text_edges_and_focus_ring_clear_internal_contrast_thresholds() {
    for theme in [Theme::Light, Theme::Dark] {
        let palette = theme.chrome_palette();
        for background in [palette.canvas, palette.bar, palette.selected_tab] {
            for text in [palette.text, palette.muted_text] {
                assert!(contrast(text, background) >= 4.5, "{theme:?}: {text:?}");
            }
            for indicator in [palette.control_edge, palette.focus_ring] {
                assert!(
                    contrast(indicator, background) >= 3.0,
                    "{theme:?}: {indicator:?}"
                );
            }
        }
        assert_ne!(palette.selected_tab, palette.bar);
    }
}

#[test]
fn native_color_encoding_is_opaque_and_has_explicit_channel_order() {
    let color = Rgb {
        red: 0x12,
        green: 0x34,
        blue: 0x56,
    };
    assert_eq!(color.to_opaque_argb(), 0xff12_3456);
    assert_eq!(
        Theme::Dark.chrome_palette().canvas.to_opaque_argb(),
        0xff18_1620
    );
}

#[test]
fn spacing_leaves_room_for_a_distinct_focus_ring() {
    let spacing = std::hint::black_box(CHROME_SPACING);
    assert!(spacing.focus_width >= 2);
    assert!(spacing.control_gap >= 2 * spacing.focus_width);
    assert!(spacing.edge_inset >= spacing.control_gap);
    assert!(spacing.minimum_control_height >= 32);
}
