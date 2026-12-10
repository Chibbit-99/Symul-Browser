//! In-window address suggestions for tabs that are already open. Rows only
//! show live tab titles and displayed addresses. A highlight restyles a row;
//! it never loads, switches tabs or rewrites the typed address text.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::{
    TabId,
    address_suggestions::{AddressSuggestions, Enter, Escape, MAX_ROWS, OpenTab, Step},
};
use symul_portable::calculator::Calculation;
use url::Url;

use super::{appearance::ChromeAppearance, tabs::Tabs};

const ROW_HEIGHT: i32 = 28;
const MAX_TITLE_CHARS: usize = 60;
const MAX_SITE_CHARS: usize = 64;
type RowButtons = [LabelButton; MAX_ROWS];

/// Address-field keys the list may claim while it is visible.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Key {
    Down,
    Up,
    ClearHighlight,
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
    appearance: Rc<Cell<ChromeAppearance>>,
    panel: Panel,
    tabs: Weak<Tabs>,
    rows: RefCell<RowButtons>,
    live_rows_enabled: Cell<bool>,
    calculator_row: LabelButton,
    calculator_dismissed: Cell<bool>,
    state: RefCell<AddressSuggestions>,
}

impl SuggestionList {
    pub(super) fn build(
        tabs: Weak<Tabs>,
        initial_appearance: ChromeAppearance,
    ) -> Option<Rc<Self>> {
        let appearance = Rc::new(Cell::new(initial_appearance));
        let mut theme = SuggestionPanelTheme::new(Rc::clone(&appearance));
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
        initial_appearance.apply_suggestion_list(&panel);
        let rows = Self::new_rows(&tabs)?;
        for button in &rows {
            panel.add_child_view(Some(&mut View::from(button)));
        }
        let mut delegate = CalculatorRow::new(Rc::clone(&appearance));
        let calculator_row = label_button_create(Some(&mut delegate), Some(&CefString::from("")))?;
        calculator_row.set_focusable(0);
        calculator_row.set_enabled(0);
        calculator_row.set_horizontal_alignment(HorizontalAlignment::LEFT);
        calculator_row.set_visible(0);
        panel.add_child_view(Some(&mut View::from(&calculator_row)));
        panel.set_visible(0);
        Some(Rc::new(Self {
            appearance,
            panel,
            tabs,
            rows: RefCell::new(rows),
            live_rows_enabled: Cell::new(true),
            calculator_row,
            calculator_dismissed: Cell::default(),
            state: RefCell::default(),
        }))
    }

    fn new_rows(tabs: &Weak<Tabs>) -> Option<RowButtons> {
        let mut rows = Vec::with_capacity(MAX_ROWS);
        for index in 0..MAX_ROWS {
            let mut delegate = SuggestionRow::new(tabs.clone(), index);
            let button = label_button_create(Some(&mut delegate), Some(&CefString::from("")))?;
            // A row must not take focus from the address field on press.
            button.set_focusable(0);
            button.set_horizontal_alignment(HorizontalAlignment::LEFT);
            button.set_visible(0);
            rows.push(button);
        }
        rows.try_into().ok()
    }

    /// A native button can keep a press through a repaint. Never give its
    /// identity to a different row presentation (or re-enable a retired row).
    fn replace_rows(&self) -> bool {
        let Some(fresh) = Self::new_rows(&self.tabs) else {
            return false;
        };
        let retired = self.rows.replace(fresh.clone());
        for button in &retired {
            button.set_enabled(0);
            if button
                .parent_view()
                .is_some_and(|mut parent| self.panel.is_same(Some(&mut parent)) != 0)
            {
                self.panel.remove_child_view(Some(&mut View::from(button)));
            }
        }
        for (index, button) in fresh.iter().enumerate() {
            self.panel
                .add_child_view_at(Some(&mut View::from(button)), index as i32);
        }
        fresh.iter().enumerate().all(|(index, expected)| {
            self.panel
                .child_view_at(index as i32)
                .is_some_and(|child| child.is_same(Some(&mut View::from(expected))) != 0)
        })
    }

    pub(super) fn live_rows_enabled(&self) -> bool {
        self.live_rows_enabled.get()
    }

    pub(super) fn set_live_rows_enabled(&self, window: &Window, enabled: bool) {
        if !self.belongs_to_window(window) || enabled == self.live_rows_enabled.get() {
            return;
        }
        self.state.borrow_mut().rebase("");
        if !enabled {
            // Revoke dispatch before changing Views. Leave pressed native
            // objects attached and inert until a distinct Menu action.
            self.live_rows_enabled.set(false);
            let buttons = self.rows.borrow().clone();
            for button in &buttons {
                button.set_enabled(0);
            }
            self.render(window);
            return;
        }
        // The calculator and panel themselves are not replaced, nor is a
        // prior draft rematched.
        if !self.replace_rows() {
            return;
        }
        self.live_rows_enabled.set(true);
        self.render(window);
    }

    /// Install directly below the navigation toolbar in the window column.
    pub(super) fn attach(&self, window: &Window) {
        window.add_child_view(Some(&mut View::from(&self.panel)));
    }

    /// Repaint this window only. Never rebase the address draft, change the
    /// highlighted tab, or rematch candidates to apply a palette.
    pub(super) fn set_appearance(&self, window: &Window, appearance: ChromeAppearance) {
        if !self.belongs_to_window(window) {
            return;
        }
        self.appearance.set(appearance);
        if self.panel.is_visible() != 0 {
            self.render(window);
        }
    }

    /// Adopt the field's text when focus arrives; that is not typing.
    pub(super) fn focused(&self, window: &Window, text: &str) {
        self.reset_calculator();
        self.state.borrow_mut().rebase(text);
        self.render(window);
    }

    /// Hide for focus loss, a tab switch or a replaced address.
    pub(super) fn dismiss(&self, window: &Window, text: Option<&str>) {
        self.reset_calculator();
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
        if !self.belongs_to_window(window) {
            return;
        }
        let calculator_hidden = self.reset_calculator();
        let (changed, rebind) = {
            let mut state = self.state.borrow_mut();
            if state.query() == text {
                (false, false)
            } else {
                let previous = state.rows().to_vec();
                let changed = state.observe_input(text, active, tabs);
                (
                    changed,
                    !state.rows().is_empty() && previous.as_slice() != state.rows(),
                )
            }
        };
        // Same targets only need a repaint (e.g. the highlight was cleared).
        // A new, reopened or retargeted list must have fresh controls.
        if rebind && !self.replace_rows() {
            self.state.borrow_mut().hide();
        }
        if changed || calculator_hidden {
            self.render(window);
        }
    }

    pub(super) fn show_calculation(&self, window: &Window, result: Calculation) {
        if !self.belongs_to_window(window) {
            return;
        }
        let caption = match result {
            Calculation::NotCalculator => return,
            Calculation::Invalid => "Result unavailable".to_owned(),
            Calculation::Result(number) => format!("Result: {number}"),
        };
        // Never share a candidate slot or TabId with the disabled value row.
        // Rebase clears the old highlight and revokes stale mouse choices.
        self.state.borrow_mut().rebase("");
        self.calculator_dismissed.set(false);
        let caption = CefString::from(caption.as_str());
        self.calculator_row.set_text(Some(&caption));
        self.calculator_row.set_accessible_name(Some(&caption));
        self.calculator_row.set_visible(1);
        self.render(window);
    }

    fn belongs_to_window(&self, window: &Window) -> bool {
        let mut exact = View::from(window);
        self.panel
            .window()
            .is_some_and(|owned| owned.is_same(Some(&mut exact)) != 0)
    }

    pub(super) fn calculator_draft_is_current(&self, window: &Window) -> bool {
        self.belongs_to_window(window)
            && (self.calculator_dismissed.get() || self.calculator_row.is_visible() != 0)
    }

    pub(super) fn dismiss_calculator(&self, window: &Window) {
        if self.belongs_to_window(window) && self.reset_calculator() {
            self.render(window);
        }
    }

    fn reset_calculator(&self) -> bool {
        self.calculator_dismissed.set(false);
        if self.calculator_row.is_visible() == 0 {
            return false;
        }
        self.calculator_row.set_visible(0);
        let empty = CefString::from("");
        self.calculator_row.set_text(Some(&empty));
        self.calculator_row.set_accessible_name(Some(&empty));
        true
    }

    pub(super) fn key(&self, window: &Window, key: Key) -> Outcome {
        if key == Key::ClearHighlight {
            if self.live_rows_enabled.get()
                && self.calculator_row.is_visible() == 0
                && self.belongs_to_window(window)
            {
                let changed = self.state.borrow_mut().clear_highlight();
                if changed {
                    self.render(window);
                }
            }
            // Never consume a caret key. The Textfield still edits normally.
            return Outcome::Continue;
        }
        if self.calculator_row.is_visible() != 0 {
            return match key {
                Key::Escape => {
                    self.reset_calculator();
                    self.calculator_dismissed.set(true);
                    self.render(window);
                    Outcome::Consumed
                }
                Key::Enter => Outcome::Consumed,
                Key::Down | Key::Up | Key::ClearHighlight => Outcome::Continue,
            };
        }
        if !self.live_rows_enabled.get() {
            return Outcome::Continue;
        }
        let (outcome, changed) = {
            let mut state = self.state.borrow_mut();
            let was_visible = state.is_visible();
            let outcome = match key {
                Key::Down => stepped(&mut state, Step::Down),
                Key::Up => stepped(&mut state, Step::Up),
                Key::ClearHighlight => Outcome::Continue,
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

    pub(super) fn choose(&self, window: &Window, hit: &Button, index: usize) -> Option<TabId> {
        let expected = self.rows.borrow().get(index)?.clone();
        if currently_on(ThreadId::UI) == 0
            || !self.live_rows_enabled.get()
            || !self.belongs_to_window(window)
            || hit.is_valid() == 0
            || hit.is_drawn() == 0
            || hit.is_enabled() == 0
            || !hit
                .parent_view()
                .is_some_and(|mut parent| self.panel.is_same(Some(&mut parent)) != 0)
            || expected.is_same(Some(&mut View::from(hit))) == 0
            || self.calculator_row.is_visible() != 0
            || super::navigation::calculator_address_claimed(window)
        {
            return None;
        }
        let chosen = self.state.borrow_mut().choose(index);
        if chosen.is_some() {
            self.render(window);
        }
        chosen
    }

    fn render(&self, window: &Window) {
        let appearance = self.appearance.get();
        let rows = if self.live_rows_enabled.get() {
            project(&self.state.borrow())
        } else {
            Vec::new()
        };
        let buttons = self.rows.borrow().clone();
        for (index, button) in buttons.iter().enumerate() {
            if let Some(row) = rows.get(index) {
                button.set_text(Some(&CefString::from(row.caption.as_str())));
                button.set_accessible_name(Some(&CefString::from(row.accessible_name.as_str())));
                appearance.apply_suggestion_row(button, row.selected);
                button.set_visible(1);
            } else {
                button.set_text(Some(&CefString::from("")));
                button.set_accessible_name(Some(&CefString::from("")));
                button.set_visible(0);
            }
        }
        let calculator_visible = self.calculator_row.is_visible() != 0;
        if calculator_visible {
            paint_calculator_row(appearance, &self.calculator_row);
        }
        let visible = calculator_visible || !rows.is_empty();
        let changed = (self.panel.is_visible() != 0) != visible;
        if visible {
            appearance.apply_suggestion_list(&self.panel);
        }
        self.panel.set_visible(i32::from(visible));
        if changed || visible {
            window.layout();
        }
    }
}

wrap_panel_delegate! {
    struct SuggestionPanelTheme {
        appearance: Rc<Cell<ChromeAppearance>>,
    }

    impl ViewDelegate {
        fn on_theme_changed(&self, view: Option<&mut View>) {
            // CEF clears pre-attach backgrounds when it applies the window's
            // theme; restore the list color after that and later changes.
            if let Some(view) = view.and_then(|view| view.as_panel()) {
                self.appearance.get().apply_suggestion_list(&view);
            }
        }
    }
    impl PanelDelegate {}
}

fn paint_calculator_row(appearance: ChromeAppearance, row: &LabelButton) {
    appearance.apply_suggestion_row(row, false);
    // Disabled Views controls have a separate text color. The light/dark row
    // backgrounds are well apart; keep the inert value readable in either.
    let rgb = row.background_color();
    let intensity = 299 * ((rgb >> 16) & 255) + 587 * ((rgb >> 8) & 255) + 114 * (rgb & 255);
    let color = if intensity >= 128_000 {
        0xff00_0000
    } else {
        0xffff_ffff
    };
    row.set_text_color(ButtonState::DISABLED, color);
}

wrap_button_delegate! {
    struct CalculatorRow {
        appearance: Rc<Cell<ChromeAppearance>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 240, height: ROW_HEIGHT }
        }

        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 0, height: ROW_HEIGHT }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(row) = view
                .and_then(|view| view.as_button())
                .and_then(|button| button.as_label_button())
            {
                paint_calculator_row(self.appearance.get(), &row);
            }
        }
    }

    impl ButtonDelegate {}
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
                tabs.choose_address_suggestion(&window, button, self.index);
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
