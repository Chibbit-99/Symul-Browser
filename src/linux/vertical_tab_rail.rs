//! The wide browser's left rail. These controls project the existing Chrome
//! tab identities; the adjacent deck continues to own the mounted browsers.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::TabId;

use super::{appearance::ConceptColors, tabs::Tabs};

pub(super) const WIDTH: i32 = 168;
const ROW_HEIGHT: i32 = 32;
const CAPTION_CHARS: usize = 42;
const TOOLTIP_CHARS: usize = 120;

#[derive(Clone)]
struct Row {
    id: TabId,
    panel: Panel,
    select: LabelButton,
    close: LabelButton,
}

impl Row {
    fn set_title_tooltip(&self, text: Option<&str>) {
        self.select
            .set_tooltip_text(Some(&CefString::from(text.unwrap_or_default())));
    }
}

pub(super) struct Rail {
    panel: Panel,
    rows: RefCell<Vec<Row>>,
    epoch: Cell<u64>,
    refresh: Cell<bool>,
    tabs: Weak<Tabs>,
}

impl Rail {
    pub(super) fn build(tabs: Weak<Tabs>) -> Option<Rc<Self>> {
        let mut delegate = RailSize::new();
        let panel = panel_create(Some(&mut delegate))?;
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 4,
            inside_border_insets: Insets {
                top: 8,
                left: 8,
                right: 8,
                ..Insets::default()
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        panel.set_visible(0);
        Some(Rc::new(Self {
            panel,
            rows: RefCell::new(Vec::new()),
            epoch: Cell::new(0),
            refresh: Cell::new(false),
            tabs,
        }))
    }

    pub(super) fn attach(&self, body: &Panel) {
        body.add_child_view(Some(&mut View::from(&self.panel)));
    }

    pub(super) fn show(&self, show: bool, colors: ConceptColors) {
        self.panel.set_background_color(colors.titlebar);
        if (self.panel.is_visible() != 0) != show {
            self.epoch.set(self.epoch.get().saturating_add(1));
            if !show {
                self.refresh.set(true);
            }
            self.panel.set_visible(i32::from(show));
            if !show {
                let rows = self.rows.borrow().clone();
                for row in rows {
                    row.set_title_tooltip(None);
                }
            }
        }
    }

    fn new_row(&self, id: TabId) -> Option<Row> {
        let panel = panel_create(None)?;
        let layout = panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let mut choose_delegate = RailButton::new(self.tabs.clone(), id, false);
        let select = label_button_create(Some(&mut choose_delegate), Some(&CefString::from("")))?;
        select.set_focusable(1);
        select.set_horizontal_alignment(HorizontalAlignment::LEFT);
        let mut select_view = View::from(&select);
        panel.add_child_view(Some(&mut select_view));
        layout.set_flex_for_view(Some(&mut select_view), 1);

        let mut close_delegate = RailButton::new(self.tabs.clone(), id, true);
        let close = label_button_create(Some(&mut close_delegate), Some(&CefString::from("×")))?;
        close.set_focusable(1);
        close.set_visible(0);
        close.set_enabled(0);
        close.set_accessible_name(Some(&CefString::from("Close current tab")));
        close.set_tooltip_text(Some(&CefString::from("Close current tab")));
        panel.add_child_view(Some(&mut View::from(&close)));

        Some(Row {
            id,
            panel,
            select,
            close,
        })
    }

    pub(super) fn present(
        &self,
        ordered: &[(TabId, String)],
        active: Option<TabId>,
        colors: ConceptColors,
    ) {
        let old = self.rows.borrow().clone();
        let refresh = self.refresh.get();
        if refresh
            || old
                .iter()
                .map(|row| row.id)
                .ne(ordered.iter().map(|(id, _)| *id))
        {
            let Some(rows) = ordered
                .iter()
                .map(|(id, _)| {
                    if refresh {
                        self.new_row(*id)
                    } else {
                        old.iter()
                            .find(|row| row.id == *id)
                            .cloned()
                            .or_else(|| self.new_row(*id))
                    }
                })
                .collect::<Option<Vec<_>>>()
            else {
                return;
            };
            self.epoch.set(self.epoch.get().saturating_add(1));
            *self.rows.borrow_mut() = rows.clone();
            self.refresh.set(false);
            for retired in old
                .iter()
                .filter(|old| refresh || !rows.iter().any(|new| new.id == old.id))
            {
                retired.set_title_tooltip(None);
                retired.select.set_enabled(0);
                retired.close.set_enabled(0);
                self.panel
                    .remove_child_view(Some(&mut View::from(&retired.panel)));
            }
            for (index, row) in rows.iter().enumerate() {
                let index = index as i32;
                let mut view = View::from(&row.panel);
                if view.parent_view().is_none() {
                    self.panel.add_child_view_at(Some(&mut view), index);
                } else if !self.at_index(index, &mut view) {
                    self.panel.reorder_child_view(Some(&mut view), index);
                }
            }
        }
        let rows = self.rows.borrow().clone();
        for (pos, (row, (id, title))) in rows.iter().zip(ordered).enumerate() {
            let attached = row.id == *id && self.at_index(pos as i32, &mut View::from(&row.panel));
            let selected = attached && Some(*id) == active;
            let caption = caption(title);
            let name = if selected {
                format!("{caption}, selected tab")
            } else {
                format!("Switch to tab: {caption}")
            };
            let color = if selected {
                colors.toolbar
            } else {
                colors.titlebar
            };
            row.panel.set_background_color(color);
            row.select
                .set_text(Some(&CefString::from(caption.as_str())));
            row.select
                .set_accessible_name(Some(&CefString::from(name.as_str())));
            row.select.set_background_color(color);
            row.select.set_enabled_text_colors(colors.text);
            row.select.set_enabled(i32::from(attached));
            let tooltip = if attached
                && self.panel.is_visible() != 0
                && row
                    .select
                    .parent_view()
                    .is_some_and(|mut parent| row.panel.is_same(Some(&mut parent)) != 0)
            {
                title_tooltip(title)
            } else {
                None
            };
            row.set_title_tooltip(tooltip.as_deref());
            row.close.set_background_color(color);
            row.close.set_enabled_text_colors(colors.text);
            row.close.set_enabled(i32::from(selected));
            row.close.set_visible(i32::from(selected));
        }
    }

    fn at_index(&self, index: i32, view: &mut View) -> bool {
        view.parent_view()
            .is_some_and(|mut parent| self.panel.is_same(Some(&mut parent)) != 0)
            && self
                .panel
                .child_view_at(index)
                .is_some_and(|child| child.is_same(Some(view)) != 0)
    }

    pub(super) fn owned_hit(
        &self,
        window: &Window,
        id: TabId,
        index: usize,
        hit: &Button,
        close: bool,
    ) -> Option<u64> {
        let epoch = self.epoch.get();
        if epoch == u64::MAX
            || self.refresh.get()
            || self.panel.is_drawn() == 0
            || hit.is_drawn() == 0
            || hit.is_enabled() == 0
            || hit.is_valid() == 0
        {
            return None;
        }
        let row = self.rows.try_borrow().ok()?.get(index)?.clone();
        if row.id != id
            || !self.at_index(index as i32, &mut View::from(&row.panel))
            || !self
                .panel
                .window()
                .is_some_and(|actual| window.is_same(Some(&mut View::from(&actual))) != 0)
        {
            return None;
        }
        let expected = if close { row.close } else { row.select };
        (hit.is_same(Some(&mut View::from(&expected))) != 0
            && hit
                .parent_view()
                .is_some_and(|mut parent| row.panel.is_same(Some(&mut parent)) != 0))
        .then_some(epoch)
    }
}

fn is_title_char(ch: char) -> bool {
    !ch.is_control()
        && !matches!(
            ch,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

fn caption(title: &str) -> String {
    let text: String = title
        .chars()
        .filter(|&ch| is_title_char(ch))
        .take(CAPTION_CHARS)
        .collect();
    if text.trim().is_empty() {
        "Untitled tab".to_owned()
    } else {
        text
    }
}

fn title_tooltip(title: &str) -> Option<String> {
    // The model supplies only a tab title, not a URL. Titles can themselves
    // be addresses or include an address after the visible caption. Accept
    // plain words with prose punctuation only, never an address-like suffix.
    let chars = title.chars().filter(|&ch| is_title_char(ch));
    let mut text = String::new();
    for (index, ch) in chars.enumerate() {
        if index == TOOLTIP_CHARS
            || !(ch.is_alphanumeric()
                || matches!(
                    ch,
                    ' ' | '-'
                        | '–'
                        | '—'
                        | ','
                        | '\''
                        | '’'
                        | '"'
                        | '“'
                        | '”'
                        | '('
                        | ')'
                        | '!'
                        | '?'
                ))
        {
            return None;
        }
        text.push(ch);
    }
    let text = text.trim();
    (text.chars().count() > CAPTION_CHARS).then(|| text.to_owned())
}

wrap_panel_delegate! {
    struct RailSize {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            // CEF discards preferred sizes with either dimension zero.
            // The parent stretches height; a real row height keeps the
            // non-flex rail's width independent of its child layout.
            Size {
                width: WIDTH,
                height: ROW_HEIGHT,
            }
        }
    }
    impl PanelDelegate {}
}

wrap_button_delegate! {
    struct RailButton {
        tabs: Weak<Tabs>,
        id: TabId,
        close: bool,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: if self.close { 26 } else { 64 }, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && let Some(window) = button.window()
            {
                tabs.activate_rail_control(&window, self.id, button, self.close);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CAPTION_CHARS, TOOLTIP_CHARS, caption, title_tooltip};

    #[test]
    fn rail_labels_reject_unsupplied_control_sequences() {
        assert_eq!(caption("Page\u{202e}\n"), "Page");
        assert_eq!(caption("\t"), "Untitled tab");
        assert_eq!(caption(&"x".repeat(50)).len(), 42);
    }

    #[test]
    fn tooltip_uses_the_sanitized_long_title_without_changing_its_caption() {
        let title = "Résumé de l’été – 京都の学習記録 (chapter four), continued!";
        assert_eq!(title_tooltip(title).as_deref(), Some(title));
        assert_eq!(
            caption(title),
            title.chars().take(CAPTION_CHARS).collect::<String>()
        );

        let clean = "Current notes for this week and the next revision session";
        let marked = format!("{}\u{202e}\t{}", &clean[..14], &clean[14..]);
        assert_eq!(title_tooltip(&marked).as_deref(), Some(clean));
        assert_eq!(caption(&marked), caption(clean));
    }

    #[test]
    fn tooltip_requires_a_long_plain_title_within_the_model_bound() {
        assert_eq!(title_tooltip("Short title"), None);
        assert_eq!(title_tooltip(&"é".repeat(CAPTION_CHARS)), None);
        let longer = "é".repeat(CAPTION_CHARS + 1);
        assert_eq!(title_tooltip(&longer), Some(longer));
        let longest = "漢".repeat(TOOLTIP_CHARS);
        assert_eq!(title_tooltip(&longest), Some(longest));
        assert_eq!(title_tooltip(&"漢".repeat(TOOLTIP_CHARS + 1)), None);
        assert_eq!(title_tooltip(&" ".repeat(60)), None);
    }

    #[test]
    fn tooltips_never_add_address_shaped_titles_or_hidden_suffixes() {
        for candidate in [
            "https://secret.example/a-long-path?token=hidden",
            "www.hidden.example",
            "hidden.example",
            "192.0.2.123",
            "C:\\Users\\synthetic\\Private",
            "/private/synthetic/path",
            "file%3A%2F%2Fsomewhere",
            "https：／／example．test／hidden",
            "hidden\u{202e}.example",
            "private@example",
        ] {
            let t = format!("Long safe caption before any hidden suffix appears {candidate}");
            assert!(caption(&t).chars().count() == CAPTION_CHARS);
            assert_eq!(title_tooltip(&t), None, "{candidate}");
        }
    }
}
