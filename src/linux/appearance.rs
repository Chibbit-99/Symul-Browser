//! CEF Views styling for the trusted Linux tab strip. Navigation fields,
//! their toolbar, the content deck and browser views keep native colors.

use cef::{ImplLabelButton, ImplView, LabelButton, Panel};
use symul_chrome::appearance::{Theme, ThemePreference};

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
            Theme::Light => "Tab bar appearance: Light",
            Theme::Dark => "Tab bar appearance: Dark",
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
        assert_eq!(light.tab_bar_label(), "Tab bar appearance: Light");
        assert_eq!(dark.tab_bar_label(), "Tab bar appearance: Dark");
        assert!(light.tab_bar_action_name().ends_with("Switch to dark."));
        assert!(dark.tab_bar_action_name().ends_with("Switch to light."));
        assert_eq!(dark.toggled().theme, Theme::Light);
        assert_eq!(light.theme, Theme::Light);
    }

    #[test]
    fn only_the_explicit_dark_preview_selects_dark() {
        assert_eq!(developer_preference(Some("dark")), ThemePreference::Dark);
        for value in [None, Some("light"), Some("Dark"), Some("unknown")] {
            assert_eq!(developer_preference(value), ThemePreference::Light);
        }
    }
}
