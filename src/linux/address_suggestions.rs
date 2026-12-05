//! In-window address suggestions for tabs that are already open. Rows only
//! show live tab titles and displayed addresses. A highlight restyles a row;
//! it never loads, switches tabs or rewrites the typed address text.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::{
    TabId,
    address_suggestions::{AddressSuggestions, Enter, Escape, MAX_ROWS, OpenTab, Step},
    appearance::Theme,
};
use url::Url;

use super::tabs::Tabs;

const ROW_HEIGHT: i32 = 28;
const MAX_TITLE_CHARS: usize = 60;
const MAX_SITE_CHARS: usize = 64;

/// Address-field keys the list may claim while it is visible.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Key {
    Down,
    Up,
    Enter,
    Escape,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Outcome {
    /// The list used the key; the address field must not act on it.
    Consumed,
    /// Switch to this already-open tab. The list is already hidden.
    SwitchTo(TabId),
    /// Run the address field's existing submit, revert or caret behavior.
    Continue,
}

#[derive(Debug, Eq, PartialEq)]
struct RowText {
    caption: String,
    accessible_name: String,
    selected: bool,
}

fn bounded(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut shown: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        shown.push('…');
    }
    shown
}

/// Host and any explicit port of an already-displayed web address.
fn site_label(address: &str) -> String {
    let site = Url::parse(address).ok().and_then(|url| {
        let host = url.host_str()?.to_owned();
        Some(match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host,
        })
    });
    bounded(site.as_deref().unwrap_or(address), MAX_SITE_CHARS)
}

/// Insets and row gaps use the same color as the rows themselves.
fn list_background() -> u32 {
    Theme::Light.chrome_palette().bar.to_opaque_argb()
}

fn stepped(state: &mut AddressSuggestions, step: Step) -> Outcome {
    if state.step(step) {
        Outcome::Consumed
    } else {
        Outcome::Continue
    }
}

fn project(state: &AddressSuggestions) -> Vec<RowText> {
    let selection = state.selection();
    state
        .rows()
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let title = bounded(row.title(), MAX_TITLE_CHARS);
            let site = site_label(row.address());
            let selected = selection == Some(index);
            let marker = if selected { "› " } else { "" };
            let suffix = if selected { ", selected" } else { "" };
            RowText {
                caption: format!("{marker}{title} · {site}"),
                accessible_name: format!("Switch to open tab: {title}, {site}{suffix}"),
                selected,
            }
        })
        .collect()
}

pub(super) struct SuggestionList {
    panel: Panel,
    rows: Vec<LabelButton>,
    state: RefCell<AddressSuggestions>,
}

impl SuggestionList {
    pub(super) fn build(tabs: Weak<Tabs>) -> Option<Rc<Self>> {
        let mut theme = SuggestionPanelTheme::new();
        let panel = panel_create(Some(&mut theme))?;
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 2,
            inside_border_insets: Insets {
                top: 2,
                left: 8,
                bottom: 4,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        panel.set_background_color(list_background());
        let mut rows = Vec::with_capacity(MAX_ROWS);
        for index in 0..MAX_ROWS {
            let mut delegate = SuggestionRow::new(tabs.clone(), index);
            let button = label_button_create(Some(&mut delegate), Some(&CefString::from("")))?;
            // Rows never take focus. A press leaves the address field focused,
            // so its blur handling cannot hide the list before the click lands.
            button.set_focusable(0);
            button.set_horizontal_alignment(HorizontalAlignment::LEFT);
            button.set_visible(0);
            panel.add_child_view(Some(&mut View::from(&button)));
            rows.push(button);
        }
        panel.set_visible(0);
        Some(Rc::new(Self {
            panel,
            rows,
            state: RefCell::default(),
        }))
    }

    /// Install directly below the navigation toolbar in the window column.
    pub(super) fn attach(&self, window: &Window) {
        window.add_child_view(Some(&mut View::from(&self.panel)));
    }

    /// Adopt the field's text when focus arrives; that is not typing.
    pub(super) fn focused(&self, window: &Window, text: &str) {
        self.state.borrow_mut().rebase(text);
        self.render(window);
    }

    /// Hide for focus loss, a tab switch or a replaced address.
    pub(super) fn dismiss(&self, window: &Window, text: Option<&str>) {
        {
            let mut state = self.state.borrow_mut();
            match text {
                Some(text) => state.rebase(text),
                None => state.hide(),
            }
        }
        self.render(window);
    }

    pub(super) fn edited(
        &self,
        window: &Window,
        text: &str,
        active: Option<TabId>,
        tabs: &[OpenTab<'_>],
    ) {
        let changed = self.state.borrow_mut().observe_input(text, active, tabs);
        if changed {
            self.render(window);
        }
    }

    pub(super) fn key(&self, window: &Window, key: Key) -> Outcome {
        let (outcome, changed) = {
            let mut state = self.state.borrow_mut();
            let was_visible = state.is_visible();
            let outcome = match key {
                Key::Down => stepped(&mut state, Step::Down),
                Key::Up => stepped(&mut state, Step::Up),
                Key::Enter => match state.enter() {
                    Enter::SwitchTo(id) => Outcome::SwitchTo(id),
                    Enter::SubmitTyped => Outcome::Continue,
                },
                Key::Escape => match state.escape() {
                    Escape::Hidden => Outcome::Consumed,
                    Escape::Revert => Outcome::Continue,
                },
            };
            (outcome, was_visible || state.is_visible())
        };
        if changed {
            self.render(window);
        }
        outcome
    }

    pub(super) fn choose(&self, window: &Window, index: usize) -> Option<TabId> {
        let chosen = self.state.borrow_mut().choose(index);
        if chosen.is_some() {
            self.render(window);
        }
        chosen
    }

    fn render(&self, window: &Window) {
        let rows = project(&self.state.borrow());
        let palette = Theme::Light.chrome_palette();
        for (index, button) in self.rows.iter().enumerate() {
            if let Some(row) = rows.get(index) {
                button.set_text(Some(&CefString::from(row.caption.as_str())));
                button.set_accessible_name(Some(&CefString::from(row.accessible_name.as_str())));
                let background = if row.selected {
                    palette.selected_tab
                } else {
                    palette.bar
                };
                button.set_background_color(background.to_opaque_argb());
                button.set_enabled_text_colors(palette.text.to_opaque_argb());
                button.set_visible(1);
            } else {
                button.set_text(Some(&CefString::from("")));
                button.set_accessible_name(Some(&CefString::from("")));
                button.set_visible(0);
            }
        }
        let visible = !rows.is_empty();
        let changed = (self.panel.is_visible() != 0) != visible;
        if visible {
            self.panel.set_background_color(list_background());
        }
        self.panel.set_visible(i32::from(visible));
        if changed || visible {
            window.layout();
        }
    }
}

wrap_panel_delegate! {
    struct SuggestionPanelTheme {}

    impl ViewDelegate {
        fn on_theme_changed(&self, view: Option<&mut View>) {
            // CEF clears pre-attach backgrounds when it applies the window's
            // theme; restore the list color after that and later changes.
            if let Some(view) = view {
                view.set_background_color(list_background());
            }
        }
    }
    impl PanelDelegate {}
}

wrap_button_delegate! {
    struct SuggestionRow {
        tabs: Weak<Tabs>,
        index: usize,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 240, height: ROW_HEIGHT }
        }

        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 0, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let Some(button) = button else { return };
            if button.is_visible() == 0 {
                return;
            }
            if let (Some(tabs), Some(window)) = (self.tabs.upgrade(), button.window()) {
                tabs.choose_address_suggestion(&window, self.index);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symul_chrome::Chrome;

    #[test]
    fn rows_show_title_and_site_and_mark_only_the_highlight() {
        let mut chrome = Chrome::default();
        let alpha = chrome.open_tab("Omni Alpha").unwrap();
        let bravo = chrome.open_tab("Omni Bravo").unwrap();
        let tabs = [
            OpenTab {
                id: alpha,
                title: "Omni Alpha",
                address: "http://127.0.0.1:8000/symul-omni-alpha?q=1",
            },
            OpenTab {
                id: bravo,
                title: "Omni Bravo",
                address: "https://bravo.test/path",
            },
        ];
        let mut state = AddressSuggestions::default();
        state.observe_input("omni", None, &tabs);
        let rows = project(&state);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].caption, "Omni Alpha · 127.0.0.1:8000");
        assert_eq!(rows[1].caption, "Omni Bravo · bravo.test");
        assert!(rows.iter().all(|row| !row.selected));
        state.step(Step::Up);
        let rows = project(&state);
        assert_eq!(rows[1].caption, "› Omni Bravo · bravo.test");
        assert_eq!(
            rows[1].accessible_name,
            "Switch to open tab: Omni Bravo, bravo.test, selected"
        );
        assert!(rows[1].selected && !rows[0].selected);
    }

    #[test]
    fn long_labels_are_bounded_and_hidden_lists_project_nothing() {
        assert_eq!(bounded("abc", 3), "abc");
        assert_eq!(bounded("abcd", 3), "abc…");
        assert_eq!(site_label("not a url"), "not a url");
        let mut state = AddressSuggestions::default();
        assert!(project(&state).is_empty());
        state.observe_input("anything", None, &[]);
        assert!(project(&state).is_empty());
    }
}
