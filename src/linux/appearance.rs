//! CEF Views styling for the trusted Linux tab strip. Navigation fields,
//! their toolbar, the content deck and browser views keep native colors.

use cef::{ImplLabelButton, ImplView, LabelButton, Panel};
use symul_chrome::appearance::{ChromePalette, ThemePreference};

#[derive(Clone, Copy, Debug)]
pub(super) struct ChromeAppearance {
    palette: ChromePalette,
}

fn developer_preference(value: Option<&str>) -> ThemePreference {
    match value {
        Some("dark") => ThemePreference::Dark,
        _ => ThemePreference::Light,
    }
}

impl Default for ChromeAppearance {
    fn default() -> Self {
        // A process-local developer preview, not a persisted or OS setting.
        let value = std::env::var("SYMUL_CHROME_THEME").ok();
        Self {
            palette: developer_preference(value.as_deref())
                .resolve(None)
                .chrome_palette(),
        }
    }
}

impl ChromeAppearance {
    pub(super) fn apply_tab_strip(self, tab_strip: &Panel) {
        tab_strip.set_background_color(self.palette.canvas.to_opaque_argb());
    }

    /// Apply matched foreground/background colors to enabled tab labels.
    /// Keyboard focus and native interaction state remain managed by CEF.
    pub(super) fn apply_tab(self, button: &LabelButton, selected: bool) {
        let (background, text) = if selected {
            (self.palette.selected_tab, self.palette.text)
        } else {
            (self.palette.canvas, self.palette.muted_text)
        };
        button.set_background_color(background.to_opaque_argb());
        button.set_enabled_text_colors(text.to_opaque_argb());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_explicit_dark_preview_selects_dark() {
        assert_eq!(developer_preference(Some("dark")), ThemePreference::Dark);
        for value in [None, Some("light"), Some("Dark"), Some("unknown")] {
            assert_eq!(developer_preference(value), ThemePreference::Light);
        }
    }
}
