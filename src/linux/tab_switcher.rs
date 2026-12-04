//! Native in-window tab search. This module never creates or destroys a browser.

use std::{
    cell::Cell,
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::{Chrome, SwitcherKey, TabId};

use super::{appearance::ChromeAppearance, tabs::Tabs};

pub(super) const TOGGLE: i32 = 115;
pub(super) const SUMMARY_WIDTH: i32 = 204;
const KEY_A: i32 = 65;
const KEY_ENTER: i32 = 13;
const KEY_ESCAPE: i32 = 27;
const KEY_UP: i32 = 38;
const KEY_DOWN: i32 = 40;
const MAX_QUERY_CHARS: usize = 128;

pub(super) struct Projection {
    caption: String,
    summary_name: String,
    expanded: bool,
    rows: Vec<Row>,
}

struct Row {
    id: TabId,
    caption: String,
    accessible_name: String,
    selected: bool,
}

pub(super) fn project(model: &Chrome) -> Projection {
    let chrome = model.view(u32::MAX);
    let count = chrome.tab_count;
    let tabs = if count == 1 { "tab" } else { "tabs" };
    let compact: String = chrome.active_title.chars().take(20).collect();
    let caption = format!("{compact} · {count} {tabs}");
    let summary_name = format!(
        "Current tab: {}; {count} {tabs}; search tabs",
        chrome.active_title
    );
    let switcher = model.switcher_view();
    let expanded = switcher.is_some();
    let rows = switcher.map_or_else(Vec::new, |view| {
        view.results
            .into_iter()
            .map(|tab| {
                let id = tab.id();
                let selected = view.selection == Some(id);
                let title: String = tab.title().chars().take(52).collect();
                let accessible_name = if selected {
                    format!("{title}, selected")
                } else {
                    title.clone()
                };
                let caption = if selected {
                    format!("› {title}")
                } else {
                    title
                };
                Row {
                    id,
                    caption,
                    accessible_name,
                    selected,
                }
            })
            .collect()
    });
    Projection {
        caption,
        summary_name,
        expanded,
        rows,
    }
}

#[derive(Clone)]
pub(super) struct Picker {
    summary: LabelButton,
    panel: Panel,
    search: Textfield,
    empty: LabelButton,
    results: Vec<ResultControl>,
}

#[derive(Clone)]
struct ResultControl {
    button: LabelButton,
    target: Rc<Cell<Option<TabId>>>,
}

impl Picker {
    pub(super) fn build(tabs: Weak<Tabs>, capacity: usize) -> Option<Self> {
        let mut summary_delegate = SummaryButton::new(tabs.clone());
        let summary = label_button_create(
            Some(&mut summary_delegate),
            Some(&CefString::from("Search tabs")),
        )?;
        let panel = panel_create(None)?;
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 4,
            inside_border_insets: Insets {
                top: 4,
                left: 8,
                bottom: 6,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let mut search_delegate = SearchEditor::new(tabs.clone());
        let search = textfield_create(Some(&mut search_delegate))?;
        search.set_accessible_name(Some(&CefString::from("Search tabs")));
        search.set_placeholder_text(Some(&CefString::from("Search open tabs by title")));
        panel.add_child_view(Some(&mut View::from(&search)));
        let mut results = Vec::with_capacity(capacity);
        for _ in 0..capacity {
            let target = Rc::new(Cell::new(None));
            let mut result_delegate = ResultButton::new(tabs.clone(), Rc::clone(&target));
            let button =
                label_button_create(Some(&mut result_delegate), Some(&CefString::from("")))?;
            button.set_visible(0);
            panel.add_child_view(Some(&mut View::from(&button)));
            results.push(ResultControl { button, target });
        }
        let mut empty_delegate = EmptyStatus::new();
        let empty = label_button_create(
            Some(&mut empty_delegate),
            Some(&CefString::from("No matching tabs")),
        )?;
        empty.set_enabled(0);
        empty.set_focusable(0);
        empty.set_visible(0);
        panel.add_child_view(Some(&mut View::from(&empty)));
        panel.set_visible(0);
        Some(Self {
            summary,
            panel,
            search,
            empty,
            results,
        })
    }

    pub(super) fn attach(&self, window: &Window, strip: &Panel) {
        strip.add_child_view(Some(&mut View::from(&self.summary)));
        window.add_child_view(Some(&mut View::from(&self.panel)));
        window.set_accelerator(TOGGLE, KEY_A, 1, 1, 0, 1);
    }

    pub(super) fn reset_query(&self) {
        self.search.set_text(Some(&CefString::from("")));
    }

    pub(super) fn focus_search(&self) {
        self.search.request_focus();
    }

    pub(super) fn focus_summary(&self) {
        self.summary.request_focus();
    }

    pub(super) fn render(&self, window: &Window, view: &Projection, appearance: ChromeAppearance) {
        self.summary
            .set_text(Some(&CefString::from(view.caption.as_str())));
        self.summary
            .set_accessible_name(Some(&CefString::from(view.summary_name.as_str())));
        appearance.apply_tab(&self.summary, view.expanded);
        appearance.apply_tab_strip(&self.panel);
        for (index, result) in self.results.iter().enumerate() {
            let row = view.rows.get(index);
            result.target.set(row.map(|row| row.id));
            if let Some(row) = row {
                result
                    .button
                    .set_text(Some(&CefString::from(row.caption.as_str())));
                result
                    .button
                    .set_accessible_name(Some(&CefString::from(row.accessible_name.as_str())));
                appearance.apply_tab(&result.button, row.selected);
            }
            result
                .button
                .set_visible(i32::from(view.expanded && row.is_some()));
        }
        appearance.apply_tab(&self.empty, false);
        self.empty
            .set_visible(i32::from(view.expanded && view.rows.is_empty()));
        let changed = (self.panel.is_visible() != 0) != view.expanded;
        self.panel.set_visible(i32::from(view.expanded));
        if changed || view.expanded {
            window.layout();
        }
    }
}

wrap_button_delegate! {
    struct SummaryButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: SUMMARY_WIDTH, height: 30 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(window)) =
                (self.tabs.upgrade(), button.and_then(|button| button.window()))
            {
                tabs.toggle_switcher(&window);
            }
        }
    }
}

wrap_button_delegate! {
    struct ResultButton {
        tabs: Weak<Tabs>,
        target: Rc<Cell<Option<TabId>>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 240, height: 28 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(window), Some(id)) = (
                self.tabs.upgrade(),
                button.and_then(|button| button.window()),
                self.target.get(),
            ) {
                tabs.choose_switcher_result(&window, id);
            }
        }
    }
}

// CEF requires a non-null ButtonDelegate even for a disabled LabelButton.
wrap_button_delegate! {
    struct EmptyStatus {}

    impl ViewDelegate {}
    impl ButtonDelegate {}
}

wrap_textfield_delegate! {
    struct SearchEditor {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 240, height: 34 }
        }
    }

    impl TextfieldDelegate {
        fn on_after_user_action(&self, textfield: Option<&mut Textfield>) {
            let (Some(tabs), Some(field)) = (self.tabs.upgrade(), textfield) else { return };
            let Some(window) = field.window() else { return };
            let raw = CefString::from(&field.text()).to_string();
            let query: String = raw.chars().take(MAX_QUERY_CHARS).collect();
            if query.len() != raw.len() {
                field.set_text(Some(&CefString::from(query.as_str())));
            }
            tabs.update_switcher_query(&window, &query);
        }

        fn on_key_event(&self, textfield: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            let (Some(tabs), Some(field), Some(event)) =
                (self.tabs.upgrade(), textfield, event)
            else {
                return 0;
            };
            if field.has_focus() == 0
                || !matches!(event.type_, KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN)
            {
                return 0;
            }
            let key = match event.windows_key_code {
                KEY_UP => SwitcherKey::Previous,
                KEY_DOWN => SwitcherKey::Next,
                KEY_ENTER => SwitcherKey::Confirm,
                KEY_ESCAPE => SwitcherKey::Cancel,
                _ => return 0,
            };
            let Some(window) = field.window() else { return 0 };
            i32::from(tabs.switcher_key(&window, key))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_is_compact_and_keeps_the_local_tab_count() {
        let mut model = Chrome::default();
        model.open_tab("Fixture one").unwrap();
        model
            .open_tab("A second fixture with a long title")
            .unwrap();

        let view = project(&model);
        assert_eq!(view.caption, "A second fixture wit · 2 tabs");
        assert!(
            view.summary_name
                .contains("A second fixture with a long title")
        );
        assert!(!view.expanded);
        assert!(view.rows.is_empty());
    }

    #[test]
    fn filtered_projection_selects_a_result_without_activating_it() {
        let mut model = Chrome::default();
        let first = model.open_tab("Navigation fixture").unwrap();
        let second = model.open_tab("Current fixture").unwrap();
        model.open_switcher();
        assert!(model.set_switcher_query("navigation"));

        let view = project(&model);
        assert!(view.expanded);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].id, first);
        assert!(view.rows[0].selected);
        assert_eq!(model.view(u32::MAX).active, Some(second));
        assert!(model.set_switcher_query("not present"));
        assert!(project(&model).rows.is_empty());
    }

    #[test]
    fn the_picker_search_reaches_every_live_tab() {
        let mut model = Chrome::default();
        let names = ["Amber", "Blue", "Cyan", "Gold", "Rose", "Violet"];
        for name in names {
            model.open_tab(name).unwrap();
        }
        model.open_switcher();
        assert_eq!(project(&model).rows.len(), 6);
        for name in names {
            assert!(model.set_switcher_query(name));
            let view = project(&model);
            assert_eq!(view.rows.len(), 1);
            assert!(view.rows[0].accessible_name.starts_with(name));
        }
    }
}
