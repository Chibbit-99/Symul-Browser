//! CEF Views styling for the trusted Linux tab strip and the address
//! suggestion list. Navigation fields, their toolbar, the content deck and
//! browser views keep native colors.

use cef::{ImplLabelButton, ImplView, LabelButton, Panel};
use symul_chrome::appearance::{Rgb, Theme, ThemePreference};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ConceptColors {
    pub(super) titlebar: u32,
    pub(super) toolbar: u32,
    pub(super) hover: u32,
    pub(super) field: u32,
    pub(super) text: u32,
    pub(super) border: u32,
    pub(super) accent: u32,
    pub(super) badge_text: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ChromeAppearance {
    theme: Theme,
}

fn developer_preference(value: Option<&str>) -> ThemePreference {
    match value {
        Some("dark") => ThemePreference::Dark,
        _ => ThemePreference::Light,
    }
}

impl Default for ChromeAppearance {
    fn default() -> Self {
        // The optional developer preview only seeds a new window.
        let value = std::env::var("SYMUL_CHROME_THEME").ok();
        Self {
            theme: developer_preference(value.as_deref()).resolve(None),
        }
    }
}

impl ChromeAppearance {
    pub(super) const fn concept(self) -> ConceptColors {
        match self.theme {
            Theme::Light => ConceptColors {
                titlebar: 0xffde_e1e6,
                toolbar: 0xffff_ffff,
                hover: 0xffcf_d3da,
                field: 0xfff1_f3f4,
                text: 0xff20_2124,
                border: 0xffda_dce0,
                accent: 0xff1a_73e8,
                badge_text: 0xffff_ffff,
            },
            Theme::Dark => ConceptColors {
                titlebar: 0xff1f_1f23,
                toolbar: 0xff35_363a,
                hover: 0xff2b_2c30,
                field: 0xff20_2124,
                text: 0xffe8_eaed,
                border: 0xff3c_4043,
                accent: 0xff8a_b4f8,
                // Retain readable text on the light blue dark-mode accent.
                badge_text: 0xff20_2124,
            },
        }
    }

    pub(super) const fn toggled(self) -> Self {
        Self {
            theme: match self.theme {
                Theme::Light => Theme::Dark,
                Theme::Dark => Theme::Light,
            },
        }
    }

    pub(super) const fn tab_bar_label(self) -> &'static str {
        match self.theme {
            Theme::Light => "Tab bar: Light",
            Theme::Dark => "Tab bar: Dark",
        }
    }

    pub(super) const fn tab_bar_action_name(self) -> &'static str {
        match self.theme {
            Theme::Light => "Tab bar appearance: Light. Switch to dark.",
            Theme::Dark => "Tab bar appearance: Dark. Switch to light.",
        }
    }

    pub(super) fn apply_tab_strip(self, tab_strip: &Panel) {
        tab_strip.set_background_color(self.theme.chrome_palette().canvas.to_opaque_argb());
    }

    /// Apply matched foreground/background colors to enabled tab labels.
    /// Keyboard focus and native interaction state remain managed by CEF.
    pub(super) fn apply_tab(self, button: &LabelButton, selected: bool) {
        let palette = self.theme.chrome_palette();
        let (background, text) = if selected {
            (palette.selected_tab, palette.text)
        } else {
            (palette.canvas, palette.muted_text)
        };
        button.set_background_color(background.to_opaque_argb());
        button.set_enabled_text_colors(text.to_opaque_argb());
    }

    /// Background and text for one suggestion row. The list fill and plain
    /// rows share the bar color; only the highlighted row differs.
    fn suggestion_colors(self, selected: bool) -> (Rgb, Rgb) {
        let palette = self.theme.chrome_palette();
        let background = if selected {
            palette.selected_tab
        } else {
            palette.bar
        };
        (background, palette.text)
    }

    /// Fill behind the rows, including the list insets and row gaps.
    pub(super) fn apply_suggestion_list(self, panel: &Panel) {
        let (background, _) = self.suggestion_colors(false);
        panel.set_background_color(background.to_opaque_argb());
    }

    /// Restyle a suggestion row. Selection is visual only; focus stays in
    /// the address field because rows are not focusable.
    pub(super) fn apply_suggestion_row(self, button: &LabelButton, selected: bool) {
        let (background, text) = self.suggestion_colors(selected);
        button.set_background_color(background.to_opaque_argb());
        button.set_enabled_text_colors(text.to_opaque_argb());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tab_bar_action_round_trips_and_describes_the_local_choice() {
        let light = ChromeAppearance {
            theme: Theme::Light,
        };
        let dark = light.toggled();
        assert_eq!(light.tab_bar_label(), "Tab bar: Light");
        assert_eq!(dark.tab_bar_label(), "Tab bar: Dark");
        assert!(light.tab_bar_action_name().ends_with("Switch to dark."));
        assert!(dark.tab_bar_action_name().ends_with("Switch to light."));
        assert_eq!(dark.toggled().theme, Theme::Light);
        assert_eq!(light.theme, Theme::Light);
    }

    fn relative_luminance(color: Rgb) -> f64 {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.red) + 0.7152 * channel(color.green) + 0.0722 * channel(color.blue)
    }

    fn contrast(first: Rgb, second: Rgb) -> f64 {
        let (first, second) = (relative_luminance(first), relative_luminance(second));
        (first.max(second) + 0.05) / (first.min(second) + 0.05)
    }

    #[test]
    fn suggestion_rows_follow_the_window_theme_and_stay_readable() {
        for theme in [Theme::Light, Theme::Dark] {
            let appearance = ChromeAppearance { theme };
            let palette = theme.chrome_palette();
            let (plain, plain_text) = appearance.suggestion_colors(false);
            let (selected, selected_text) = appearance.suggestion_colors(true);
            assert_eq!((plain, plain_text), (palette.bar, palette.text));
            assert_eq!(
                (selected, selected_text),
                (palette.selected_tab, palette.text)
            );
            assert_ne!(plain, selected);
            assert!(contrast(plain, plain_text) >= 4.5, "{theme:?} row text");
            assert!(
                contrast(selected, selected_text) >= 4.5,
                "{theme:?} highlight text"
            );
        }
        let light = ChromeAppearance {
            theme: Theme::Light,
        };
        let dark = light.toggled();
        assert_ne!(
            light.suggestion_colors(false),
            dark.suggestion_colors(false)
        );
        assert_ne!(light.suggestion_colors(true), dark.suggestion_colors(true));
    }

    #[test]
    fn only_the_explicit_dark_preview_selects_dark() {
        assert_eq!(developer_preference(Some("dark")), ThemePreference::Dark);
        for value in [None, Some("light"), Some("Dark"), Some("unknown")] {
            assert_eq!(developer_preference(value), ThemePreference::Light);
        }
    }
}
