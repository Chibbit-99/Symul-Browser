//! A local disclosure inside the owning browser menu, not page content.

use cef::*;

use super::{BUTTON_HEIGHT, ChromeAppearance, PANEL_ID};

const ABOUT_BUTTON_ID: i32 = 884;
const ABOUT_WIDTH: i32 = 112;
const STATUS_HEIGHT: i32 = 28;
const STATUS_TEXT: &str = concat!(
    "Symul ",
    env!("CARGO_PKG_VERSION"),
    "  Linux developer preview"
);

#[derive(Clone)]
pub(super) struct AboutDisclosure {
    button: LabelButton,
    details: Panel,
    summary: LabelButton,
}

impl AboutDisclosure {
    pub(super) fn build(window_row: &Panel) -> Option<Self> {
        let details = panel_create(None)?;
        let layout = details.set_to_box_layout(Some(&BoxLayoutSettings {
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
        let mut summary_delegate = AboutText::new();
        let summary = label_button_create(
            Some(&mut summary_delegate),
            Some(&CefString::from(STATUS_TEXT)),
        )?;
        summary.set_enabled(0);
        summary.set_focusable(0);
        summary.set_horizontal_alignment(HorizontalAlignment::LEFT);
        let mut summary_view = View::from(&summary);
        details.add_child_view(Some(&mut summary_view));
        layout.set_flex_for_view(Some(&mut summary_view), 1);
        details.set_visible(0);

        let mut button_delegate = AboutButton::new(details.clone());
        let button = label_button_create(
            Some(&mut button_delegate),
            Some(&CefString::from("About Symul")),
        )?;
        button.set_id(ABOUT_BUTTON_ID);
        button.set_focusable(1);
        button.set_accessible_name(Some(&CefString::from("About Symul")));
        window_row.add_child_view(Some(&mut View::from(&button)));
        Some(Self {
            button,
            details,
            summary,
        })
    }

    pub(super) fn attach_details(&self, menu: &Panel) {
        menu.add_child_view(Some(&mut View::from(&self.details)));
    }

    pub(super) fn reset(&self) {
        self.details.set_visible(0);
        self.button
            .set_accessible_name(Some(&CefString::from("About Symul")));
    }

    pub(super) fn show_from_toolbar(&self, window: &Window) -> bool {
        let button = Button::from(&self.button);
        if !owns(window, &button, &self.details) {
            return false;
        }
        present(window, &button, &self.details, true);
        if !owns(window, &button, &self.details) {
            return false;
        }
        button.request_focus();
        button.has_focus() != 0 && owns(window, &button, &self.details)
    }

    pub(super) fn paint(&self, appearance: ChromeAppearance) {
        appearance.apply_tab(&self.button, false);
        appearance.apply_tab_strip(&self.details);
        appearance.apply_tab(&self.summary, false);
        // The summary is an inert native label-button. Explicitly match the
        // disabled foreground to the same light/dark canvas rather than
        // relying on a toolkit's disabled text color being legible.
        let canvas = self.details.background_color();
        let text = if ((canvas >> 16) & 0xff) >= 128 {
            0xff252138
        } else {
            0xfff3effe
        };
        self.summary.set_text_color(ButtonState::DISABLED, text);
    }
}

fn owns(window: &Window, button: &Button, details: &Panel) -> bool {
    if currently_on(ThreadId::UI) == 0
        || window.is_valid() == 0
        || window.is_closed() != 0
        || window.is_active() == 0
        || button.is_valid() == 0
        || button.is_enabled() == 0
        || button.is_drawn() == 0
    {
        return false;
    }
    let mut own_window = View::from(window);
    let Some(projected) = window.view_for_id(ABOUT_BUTTON_ID) else {
        return false;
    };
    let Some(menu) = window.view_for_id(PANEL_ID) else {
        return false;
    };
    let Some(mut details_parent) = details.parent_view() else {
        return false;
    };
    let Some(mut row_parent) = button.parent_view().and_then(|row| row.parent_view()) else {
        return false;
    };
    menu.is_visible() != 0
        && menu.is_drawn() != 0
        && button
            .window()
            .is_some_and(|actual| actual.is_same(Some(&mut own_window)) != 0)
        && projected.is_same(Some(&mut View::from(button))) != 0
        && menu.is_same(Some(&mut details_parent)) != 0
        && menu.is_same(Some(&mut row_parent)) != 0
}

fn present(window: &Window, button: &Button, details: &Panel, opening: bool) {
    let accessible_name = if opening { STATUS_TEXT } else { "About Symul" };
    details.set_visible(i32::from(opening));
    button.set_accessible_name(Some(&CefString::from(accessible_name)));
    window.layout();
}

wrap_button_delegate! {
    struct AboutText {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 252, height: STATUS_HEIGHT }
        }
    }

    impl ButtonDelegate {}
}

wrap_button_delegate! {
    struct AboutButton {
        // This sibling does not retain a Button, Window, or menu delegate.
        details: Panel,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: ABOUT_WIDTH, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let Some(button) = button
                && let Some(window) = button.window()
                && owns(&window, button, &self.details)
            {
                present(
                    &window,
                    button,
                    &self.details,
                    self.details.is_visible() == 0,
                );
            }
        }
    }
}
