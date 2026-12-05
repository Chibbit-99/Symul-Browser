//! Native browser actions scoped to the current trusted host window.

use std::rc::Weak;

use cef::*;

use super::{appearance::ChromeAppearance, tabs::Tabs};

mod about;
use about::AboutDisclosure;

pub(super) const OPEN_MENU: i32 = 141;
pub(super) const CLOSE_MENU: i32 = 142;
pub(super) const MENU_WIDTH: i32 = 70;
const TRIGGER_ID: i32 = 143;
const PANEL_ID: i32 = 144;
const NEW_TAB_ID: i32 = 145;
const FIND_ID: i32 = 146;
const SWITCHER_ID: i32 = 147;
const LINKS_ID: i32 = 148;
const TAB_BAR_APPEARANCE_ID: i32 = 149;
const CLOSE_TAB_ID: i32 = 150;
const NEW_WINDOW_ID: i32 = 154;
const HISTORY_ID: i32 = 829;
const APPEARANCE_WIDTH: i32 = 124;
const HISTORY_WIDTH: i32 = 75;
const CLOSE_TAB_WIDTH: i32 = 72;
const CLOSE_TAB_NAME: &str = "Close active tab (Ctrl+W)";
const KEY_F: i32 = 70;
const KEY_ESCAPE: i32 = 27;
const BUTTON_HEIGHT: i32 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Toggle,
    NewTab,
    NewWindow,
    Find,
    TabSwitcher,
    Links,
    TabBarAppearance,
    CloseTab,
}

#[derive(Clone)]
pub(super) struct AppMenu {
    trigger: LabelButton,
    panel: Panel,
    rows: [Panel; 3],
    items: [LabelButton; 4],
    tab_bar_appearance: LabelButton,
    history: LabelButton,
    close_tab: LabelButton,
    new_window: LabelButton,
    about: AboutDisclosure,
    appearance: ChromeAppearance,
}

impl AppMenu {
    pub(super) fn build(tabs: Weak<Tabs>, appearance: ChromeAppearance) -> Option<Self> {
        let trigger = button(
            &tabs,
            Action::Toggle,
            TRIGGER_ID,
            "Menu",
            "Browser menu (Alt+F)",
            MENU_WIDTH,
        )?;
        let panel = panel_create(None)?;
        panel.set_id(PANEL_ID);
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let action_row = panel_create(None)?;
        action_row.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            inside_border_insets: Insets {
                top: 3,
                left: 8,
                bottom: 3,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let links = button(&tabs, Action::Links, LINKS_ID, "Links", "Session links", 68)?;
        links.set_tooltip_text(Some(&CefString::from("Session links")));
        // Four controls, three gaps and both insets fit the 320px client.
        let items = [
            button(
                &tabs,
                Action::NewTab,
                NEW_TAB_ID,
                "New",
                "New tab (Ctrl+T)",
                70,
            )?,
            button(
                &tabs,
                Action::Find,
                FIND_ID,
                "Find",
                "Find in page (Ctrl+F)",
                66,
            )?,
            button(
                &tabs,
                Action::TabSwitcher,
                SWITCHER_ID,
                "Tabs",
                "Tab switcher (Ctrl+Shift+A)",
                66,
            )?,
            links,
        ];
        for item in &items {
            action_row.add_child_view(Some(&mut View::from(item)));
        }
        let appearance_row = panel_create(None)?;
        // 124 + 75 + 72 + two gaps + both insets = 299px.
        // Keep the tile actions on the existing second row.
        appearance_row.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            inside_border_insets: Insets {
                bottom: 3,
                left: 8,
                right: 8,
                ..Insets::default()
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let tab_bar_appearance = button(
            &tabs,
            Action::TabBarAppearance,
            TAB_BAR_APPEARANCE_ID,
            appearance.tab_bar_label(),
            appearance.tab_bar_action_name(),
            APPEARANCE_WIDTH,
        )?;
        tab_bar_appearance
            .set_tooltip_text(Some(&CefString::from(appearance.tab_bar_action_name())));
        let mut history_delegate = HistoryButton::new(tabs.clone());
        let history = label_button_create(
            Some(&mut history_delegate),
            Some(&CefString::from("History")),
        )?;
        history.set_id(HISTORY_ID);
        history.set_accessible_name(Some(&CefString::from("This tab's history")));
        history.set_focusable(1);
        let close_tab = button(
            &tabs,
            Action::CloseTab,
            CLOSE_TAB_ID,
            "Close tab",
            CLOSE_TAB_NAME,
            CLOSE_TAB_WIDTH,
        )?;
        close_tab.set_tooltip_text(Some(&CefString::from(CLOSE_TAB_NAME)));
        appearance_row.add_child_view(Some(&mut View::from(&tab_bar_appearance)));
        appearance_row.add_child_view(Some(&mut View::from(&history)));
        appearance_row.add_child_view(Some(&mut View::from(&close_tab)));
        let window_row = panel_create(None)?;
        window_row.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            inside_border_insets: Insets {
                top: 3,
                left: 8,
                right: 8,
                ..Insets::default()
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let new_window = button(
            &tabs,
            Action::NewWindow,
            NEW_WINDOW_ID,
            "New window",
            "New normal window",
            112,
        )?;
        new_window.set_enabled(0);
        window_row.add_child_view(Some(&mut View::from(&new_window)));
        let about = AboutDisclosure::build(&window_row)?;
        // Keep the established action rows next to the web-page edge.
        panel.add_child_view(Some(&mut View::from(&window_row)));
        panel.add_child_view(Some(&mut View::from(&action_row)));
        panel.add_child_view(Some(&mut View::from(&appearance_row)));
        about.attach_details(&panel);
        panel.set_visible(0);
        Some(Self {
            trigger,
            panel,
            rows: [window_row, action_row, appearance_row],
            items,
            tab_bar_appearance,
            history,
            close_tab,
            new_window,
            about,
            appearance,
        })
    }

    pub(super) fn attach(&self, window: &Window, strip: &Panel) {
        strip.add_child_view(Some(&mut View::from(&self.trigger)));
        window.add_child_view(Some(&mut View::from(&self.panel)));
        window.set_accelerator(OPEN_MENU, KEY_F, 0, 0, 1, 1);
        self.paint();
    }

    pub(super) fn set_tab_bar_appearance(&self, appearance: ChromeAppearance) {
        let name = CefString::from(appearance.tab_bar_action_name());
        self.tab_bar_appearance
            .set_text(Some(&CefString::from(appearance.tab_bar_label())));
        self.tab_bar_appearance.set_accessible_name(Some(&name));
        self.tab_bar_appearance.set_tooltip_text(Some(&name));
    }

    pub(super) fn history_button(&self) -> Button {
        Button::from(&self.history)
    }

    pub(super) fn focus_trigger(&self) {
        self.trigger.request_focus();
    }

    pub(super) fn is_open(&self) -> bool {
        self.panel.is_visible() != 0
    }

    pub(super) fn open(&self, window: &Window, can_open_tab: bool, can_open_window: bool) {
        self.items[0].set_enabled(i32::from(can_open_tab));
        self.new_window.set_enabled(i32::from(can_open_window));
        let hint = if can_open_window {
            "Open a separate normal window"
        } else {
            "A new normal window is not currently available"
        };
        self.new_window
            .set_tooltip_text(Some(&CefString::from(hint)));
        self.about.reset();
        self.panel.set_visible(1);
        window.set_accelerator(CLOSE_MENU, KEY_ESCAPE, 0, 0, 0, 1);
        self.paint();
        window.layout();
        // Focus the first available command; Tab and Shift+Tab use CEF Views.
        self.items[usize::from(!can_open_tab)].request_focus();
    }

    pub(super) fn close(&self, window: &Window, restore_focus: bool) -> bool {
        // Also revoke any stale registration when the panel is already hidden.
        window.remove_accelerator(CLOSE_MENU);
        if !self.is_open() {
            return false;
        }
        self.panel.set_visible(0);
        self.about.reset();
        self.paint();
        window.layout();
        if restore_focus {
            self.trigger.request_focus();
        }
        true
    }

    fn paint(&self) {
        self.appearance.apply_tab(&self.trigger, self.is_open());
        self.appearance.apply_tab_strip(&self.panel);
        for row in &self.rows {
            self.appearance.apply_tab_strip(row);
        }
        for item in &self.items {
            self.appearance.apply_tab(item, false);
        }
        self.appearance.apply_tab(&self.tab_bar_appearance, false);
        self.appearance.apply_tab(&self.history, false);
        self.appearance.apply_tab(&self.close_tab, false);
        self.appearance.apply_tab(&self.new_window, false);
        self.about.paint(self.appearance);
    }
}

fn button(
    tabs: &Weak<Tabs>,
    action: Action,
    id: i32,
    title: &str,
    accessible_name: &str,
    width: i32,
) -> Option<LabelButton> {
    let mut delegate = MenuButton::new(tabs.clone(), action, width);
    let button = label_button_create(Some(&mut delegate), Some(&CefString::from(title)))?;
    button.set_id(id);
    button.set_accessible_name(Some(&CefString::from(accessible_name)));
    button.set_focusable(1);
    Some(button)
}

wrap_button_delegate! {
    struct MenuButton {
        tabs: Weak<Tabs>,
        action: Action,
        width: i32,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && button.is_enabled() != 0
                && let Some(window) = button.window()
                && (self.action == Action::Toggle
                    || window
                        .view_for_id(PANEL_ID)
                        .is_some_and(|panel| panel.is_visible() != 0))
            {
                tabs.app_menu_action(&window, self.action);
            }
        }
    }
}

wrap_button_delegate! {
    struct HistoryButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: HISTORY_WIDTH, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && let Some(window) = button.window()
            {
                tabs.open_history_from_button(&window, button);
            }
        }
    }
}
