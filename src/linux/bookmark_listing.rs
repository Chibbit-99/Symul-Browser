//! Read-only native menu disclosure, backed only by the owner's startup projection.

use std::rc::Weak;

use cef::*;

use super::super::bookmark_startup::BookmarkPreview;
use super::{ChromeAppearance, Tabs};

const TRIGGER_HEIGHT: i32 = 28;
const LINE_HEIGHT: i32 = 21;
const MAX_TITLES: usize = 8;
// Allow the compact toolbar, all stock menu rows, About, our trigger and a
// small layout margin even when the user shrinks the client to 300px.
const RESERVED_HEIGHT: i32 = 256;

fn title_slots(height: i32) -> usize {
    ((height.saturating_sub(RESERVED_HEIGHT) / LINE_HEIGHT).saturating_sub(1))
        .clamp(0, MAX_TITLES as i32) as usize
}

#[derive(Clone)]
pub(super) struct BookmarkListing {
    row: Panel,
    button: LabelButton,
    details: Panel,
    status: LabelButton,
    titles: [LabelButton; MAX_TITLES],
}

impl BookmarkListing {
    pub(super) fn build(tabs: Weak<Tabs>) -> Option<Self> {
        let row = panel_create(None)?;
        row.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            inside_border_insets: Insets {
                top: 3,
                left: 8,
                bottom: 3,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let mut delegate = PreviewButton::new(tabs);
        let button = label_button_create(
            Some(&mut delegate),
            Some(&CefString::from("Bookmark preview")),
        )?;
        button.set_focusable(1);
        row.add_child_view(Some(&mut View::from(&button)));
        row.set_visible(0);

        let details = panel_create(None)?;
        details.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            inside_border_insets: Insets {
                left: 8,
                right: 8,
                ..Insets::default()
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let status = Self::line(&details)?;
        let titles = (0..MAX_TITLES)
            .map(|_| Self::line(&details))
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()?;
        details.set_visible(0);
        let listing = Self {
            row,
            button,
            details,
            status,
            titles,
        };
        listing.set_expanded_name(false);
        Some(listing)
    }

    fn line(panel: &Panel) -> Option<LabelButton> {
        let mut delegate = PreviewText::new();
        let label = label_button_create(Some(&mut delegate), Some(&CefString::from("")))?;
        label.set_horizontal_alignment(HorizontalAlignment::LEFT);
        label.set_focusable(0);
        label.set_enabled(0);
        label.set_visible(0);
        panel.add_child_view(Some(&mut View::from(&label)));
        Some(label)
    }

    pub(super) fn attach(&self, menu: &Panel) {
        menu.add_child_view(Some(&mut View::from(&self.row)));
        menu.add_child_view(Some(&mut View::from(&self.details)));
    }

    fn owns(&self, window: &Window, menu: &Panel) -> bool {
        let Some(mut row_parent) = self.row.parent_view() else {
            return false;
        };
        let Some(mut detail_parent) = self.details.parent_view() else {
            return false;
        };
        let Some(owner) = menu.window() else {
            return false;
        };
        currently_on(ThreadId::UI) != 0
            && window.is_valid() != 0
            && owner.is_same(Some(&mut View::from(window))) != 0
            && menu.is_same(Some(&mut row_parent)) != 0
            && menu.is_same(Some(&mut detail_parent)) != 0
    }

    pub(super) fn sync(&self, window: &Window, menu: &Panel, preview: Option<&BookmarkPreview>) {
        if !self.owns(window, menu) {
            return;
        }
        let Some(preview) = preview.filter(|_| {
            window.is_active() != 0 && window.is_closed() == 0 && menu.is_visible() != 0
        }) else {
            self.close(window, menu);
            return;
        };
        self.row.set_visible(1);
        if self.details.is_visible() != 0 {
            self.present(window, preview);
        }
    }

    pub(super) fn toggle(
        &self,
        window: &Window,
        menu: &Panel,
        source: &Button,
        preview: &BookmarkPreview,
    ) -> bool {
        if !self.owns(window, menu)
            || window.is_active() == 0
            || window.is_closed() != 0
            || menu.is_drawn() == 0
            || self.row.is_drawn() == 0
            || source.is_valid() == 0
            || source.is_drawn() == 0
            || source.is_enabled() == 0
            || self.button.is_same(Some(&mut View::from(source))) == 0
            || !source
                .parent_view()
                .is_some_and(|mut parent| self.row.is_same(Some(&mut parent)) != 0)
        {
            return false;
        }
        if self.details.is_visible() == 0 {
            self.present(window, preview);
        } else {
            self.collapse();
        }
        true
    }

    pub(super) fn close(&self, window: &Window, menu: &Panel) -> bool {
        // Deactivation invalidates permission to render. It still leaves us
        // free to clear data from the exact same attached native controls.
        if !self.owns(window, menu) {
            return false;
        }
        let visible = self.row.is_visible() != 0 || self.details.is_visible() != 0;
        if visible {
            self.collapse();
            self.row.set_visible(0);
        }
        visible
    }

    fn present(&self, window: &Window, preview: &BookmarkPreview) {
        let shown = if let BookmarkPreview::Ready { titles, total } = preview {
            titles
                .len()
                .min(*total)
                .min(title_slots(window.client_area_bounds_in_screen().height))
        } else {
            0
        };
        let status = match preview {
            BookmarkPreview::Unavailable => "Bookmark preview unavailable".to_owned(),
            BookmarkPreview::Ready { total: 0, .. } => "No bookmarks in preview".to_owned(),
            BookmarkPreview::Ready { total: 1, .. } => format!("1 bookmark · {shown} shown"),
            BookmarkPreview::Ready { total, .. } => format!("{total} bookmarks · {shown} shown"),
        };
        set_line(&self.status, Some(&status));
        for (index, line) in self.titles.iter().enumerate() {
            let title = match preview {
                BookmarkPreview::Ready { titles, .. } if index < shown => {
                    titles.get(index).map(String::as_str)
                }
                _ => None,
            };
            set_line(line, title);
        }
        self.details.set_visible(1);
        self.set_expanded_name(true);
    }

    fn collapse(&self) {
        self.details.set_visible(0);
        set_line(&self.status, None);
        for title in &self.titles {
            set_line(title, None);
        }
        self.set_expanded_name(false);
    }

    fn set_expanded_name(&self, expanded: bool) {
        let label = if expanded {
            "Hide bookmark preview"
        } else {
            "Show bookmark preview"
        };
        self.button
            .set_accessible_name(Some(&CefString::from(label)));
    }

    pub(super) fn paint(&self, appearance: ChromeAppearance) {
        appearance.apply_tab_strip(&self.row);
        appearance.apply_tab_strip(&self.details);
        appearance.apply_tab(&self.button, self.details.is_visible() != 0);
        let light = ((self.details.background_color() >> 16) & 0xff) >= 128;
        let foreground = if light { 0xff252138 } else { 0xfff3effe };
        for label in std::iter::once(&self.status).chain(self.titles.iter()) {
            appearance.apply_tab(label, false);
            label.set_text_color(ButtonState::DISABLED, foreground);
        }
    }
}

fn set_line(label: &LabelButton, value: Option<&str>) {
    let text = CefString::from(value.unwrap_or(""));
    label.set_text(Some(&text));
    label.set_accessible_name(Some(&text));
    label.set_visible(i32::from(value.is_some()));
}

wrap_button_delegate! {
    struct PreviewButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 162, height: TRIGGER_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button) else { return };
            if currently_on(ThreadId::UI) != 0 && let Some(window) = button.window() {
                tabs.toggle_bookmarks_from_menu(&window, button);
            }
        }
    }
}

wrap_button_delegate! {
    struct PreviewText {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 280, height: LINE_HEIGHT }
        }
    }

    impl ButtonDelegate {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_titles_fit_after_all_compact_controls() {
        assert_eq!(title_slots(0), 0);
        assert_eq!(title_slots(300), 1);
        assert_eq!(title_slots(348), 3);
        assert_eq!(title_slots(620), 8);
        assert_eq!(title_slots(i32::MAX), 8);
    }
}
