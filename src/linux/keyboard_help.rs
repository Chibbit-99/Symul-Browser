//! A small native, read-only reminder of existing Linux shortcuts.

use cef::*;

use super::{ChromeAppearance, ConceptColors};

const MIN_WIDTH: i32 = 1120;
const MIN_HEIGHT: i32 = 500;
const TEXT_HEIGHT: i32 = 28;
const SUMMARY: &str = concat!(
    "Keyboard shortcuts: Ctrl+L Address  |  Ctrl+T New tab  |  Ctrl+W Close tab  |  ",
    "Ctrl+Shift+T Reopen tab  |  Ctrl+Tab Next tab  |  Ctrl+F Find",
);

#[derive(Clone)]
pub(super) struct KeyboardHelp {
    row: Panel,
    summary: LabelButton,
}

impl KeyboardHelp {
    pub(super) fn build(menu: &Panel) -> Option<Self> {
        let row = panel_create(None)?;
        let layout = row.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            inside_border_insets: Insets {
                top: 2,
                left: 8,
                bottom: 2,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let mut delegate = ReminderText::new();
        let summary = label_button_create(Some(&mut delegate), Some(&CefString::from(SUMMARY)))?;
        summary.set_enabled(0);
        summary.set_focusable(0);
        summary.set_accessible_name(Some(&CefString::from(SUMMARY)));
        summary.set_horizontal_alignment(HorizontalAlignment::LEFT);
        let mut view = View::from(&summary);
        row.add_child_view(Some(&mut view));
        layout.set_flex_for_view(Some(&mut view), 1);
        row.set_visible(0);
        menu.add_child_view(Some(&mut View::from(&row)));
        Some(Self { row, summary })
    }

    pub(super) fn sync(&self, window: &Window, menu: &Panel) -> bool {
        if currently_on(ThreadId::UI) == 0 || self.row.is_valid() == 0 {
            return false;
        }
        let show = window.is_valid() != 0
            && window.is_closed() == 0
            && menu.is_valid() != 0
            && menu.is_visible() != 0
            && self
                .row
                .parent_view()
                .is_some_and(|mut actual| menu.is_same(Some(&mut actual)) != 0)
            && menu
                .window()
                .is_some_and(|actual| actual.is_same(Some(&mut View::from(window))) != 0)
            && fits(window.client_area_bounds_in_screen());
        let show = i32::from(show);
        if self.row.is_visible() == show {
            return false;
        }
        self.row.set_visible(show);
        true
    }

    pub(super) fn hide(&self) {
        if currently_on(ThreadId::UI) == 0 || self.row.is_valid() == 0 {
            return;
        }
        if self.row.is_visible() != 0 {
            self.row.set_visible(0);
        }
    }

    pub(super) fn paint(&self, appearance: ChromeAppearance, concept: Option<ConceptColors>) {
        appearance.apply_tab_strip(&self.row);
        appearance.apply_tab(&self.summary, false);
        let text = if let Some(colors) = concept {
            self.row.set_background_color(colors.toolbar);
            self.summary.set_background_color(colors.toolbar);
            colors.text
        } else if ((self.row.background_color() >> 16) & 0xff) >= 128 {
            0xff252138
        } else {
            0xfff3effe
        };
        self.summary.set_text_color(ButtonState::DISABLED, text);
    }
}

fn fits(client: Rect) -> bool {
    client.width >= MIN_WIDTH && client.height >= MIN_HEIGHT
}

wrap_button_delegate! {
    struct ReminderText {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 680, height: TEXT_HEIGHT }
        }
    }

    impl ButtonDelegate {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_only_takes_space_in_a_spare_wide_menu() {
        for (width, height, expected) in [
            (320, 620, false),
            (1000, 620, false),
            (1119, 620, false),
            (1120, 499, false),
            (1120, 500, true),
        ] {
            assert_eq!(
                fits(Rect {
                    width,
                    height,
                    ..Rect::default()
                }),
                expected
            );
        }
    }
}
