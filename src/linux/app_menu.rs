//! Native browser actions scoped to the current trusted host window.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;
use symul::launch::NewTabPage;
use symul_chrome::{BlankTabPlacement, TabId, TabMove};

#[cfg(target_os = "linux")]
use super::bookmark_save_panel::{Action as BookmarkCreateAction, SavePanel};
use super::{
    appearance::{ChromeAppearance, ConceptColors},
    bookmark_startup::BookmarkPreview,
    focus_timer, navigation, tab_audio,
    tabs::{OpenPageTarget, Tabs},
};

mod about;
#[path = "bookmark_listing.rs"]
mod bookmark_listing;
mod home_settings;
#[path = "keyboard_help.rs"]
mod keyboard_help;
mod page_info;
use about::AboutDisclosure;
use bookmark_listing::BookmarkListing;

pub(super) const OPEN_MENU: i32 = 141;
pub(super) const CLOSE_MENU: i32 = 142;
pub(super) const MENU_WIDTH: i32 = 70;
const TRIGGER_ID: i32 = 143;
const PANEL_ID: i32 = 144;
const CONCEPT_TRIGGER_ID: i32 = 924;
const CONCEPT_TRIGGER_NAME: &str = "Browser menu (Alt+F)";
const NEW_TAB_ID: i32 = 145;
const FIND_ID: i32 = 146;
const SWITCHER_ID: i32 = 147;
const LINKS_ID: i32 = 148;
const TAB_BAR_APPEARANCE_ID: i32 = 149;
const CLOSE_TAB_ID: i32 = 150;
const NEW_WINDOW_ID: i32 = 154;
const HISTORY_ID: i32 = 829;
const PAGE_AUDIO_ID: i32 = 885;
const PAGE_AUDIO_WIDTH: i32 = 64;
const APPEARANCE_WIDTH: i32 = 124;
const HISTORY_WIDTH: i32 = 75;
const CLOSE_TAB_WIDTH: i32 = 72;
const CLOSE_TAB_NAME: &str = "Close active tab (Ctrl+W)";
const KEY_F: i32 = 70;
const KEY_ESCAPE: i32 = 27;
const BUTTON_HEIGHT: i32 = 30;
const RECENT_WIDTH: i32 = 136;
const RECENT_CLIENT_MIN: i32 = 456;
const TAB_ORDER_WIDTH: i32 = 112;
const TAB_ORDER_CLIENT_MIN: i32 = 560;
const NEW_TAB_PAGE_WIDTH: i32 = 152;
const NEW_TAB_PAGE_MIN: i32 = 850;
const TAB_PLACEMENT_WIDTH: i32 = 148;
const TAB_PLACEMENT_MIN: i32 = 1040;

pub(super) fn new_tab_page_fits(window: &Window) -> bool {
    window.client_area_bounds_in_screen().width >= NEW_TAB_PAGE_MIN
}

pub(super) type NewTabPageTarget = (super::tabs::ToolbarReceipt, NewTabPage);
pub(super) type TabPlacementTarget = (super::tabs::ToolbarReceipt, BlankTabPlacement);

pub(super) fn tab_placement_fits(window: &Window) -> bool {
    window.client_area_bounds_in_screen().width >= TAB_PLACEMENT_MIN
}

#[derive(Clone)]
struct TabPlacementControl {
    view: LabelButton,
    target: TabPlacementTarget,
    queued: Rc<Cell<bool>>,
}

#[derive(Clone)]
struct NewTabPageControl {
    view: LabelButton,
    target: NewTabPageTarget,
    queued: Rc<Cell<bool>>,
}
const OPEN_PAGE_WIDTH: i32 = 160;
pub(super) const OPEN_PAGE_CLIENT_MIN: i32 = 600;
const TAB_SUGGESTIONS_WIDTH: i32 = 148;
pub(super) const TAB_SUGGESTIONS_CLIENT_MIN: i32 = 616;
pub(super) const TAB_ORDER_DIRECTIONS: [TabMove; 2] = [TabMove::Earlier, TabMove::Later];

#[derive(Clone, Copy)]
pub(super) struct TabOrderTarget {
    pub(super) tab: TabId,
    pub(super) browser_id: i32,
    pub(super) neighbor: TabId,
    pub(super) from: usize,
    pub(super) to: usize,
}

impl TabOrderTarget {
    pub(super) fn same_move(self, other: Self) -> bool {
        self.tab == other.tab
            && self.browser_id == other.browser_id
            && self.neighbor == other.neighbor
            && self.from == other.from
            && self.to == other.to
    }
}

pub(super) fn tab_order_slot(direction: TabMove) -> usize {
    usize::from(direction == TabMove::Later)
}

fn can_fit_tab_order(width: i32) -> bool {
    width >= TAB_ORDER_CLIENT_MIN
}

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

enum BookmarkSlot {
    Preview(BookmarkListing),
    #[cfg(target_os = "linux")]
    Create(SavePanel),
}

#[derive(Clone)]
struct OpenPageControl {
    view: LabelButton,
    target: OpenPageTarget,
    epoch: u64,
}

#[derive(Clone)]
pub(super) struct AppMenu {
    trigger: LabelButton,
    concept_trigger: LabelButton,
    concept_colors: Rc<Cell<Option<ConceptColors>>>,
    concept_trigger_paint: Rc<ConceptTriggerPaint>,
    panel: Panel,
    rows: [Panel; 3],
    items: [LabelButton; 4],
    tab_bar_appearance: LabelButton,
    history: LabelButton,
    close_tab: LabelButton,
    focus_timer: LabelButton,
    recent: LabelButton,
    recent_browser: Rc<Cell<Option<i32>>>,
    tab_suggestions: LabelButton,
    new_window: LabelButton,
    new_tab_page: Rc<RefCell<Option<NewTabPageControl>>>,
    new_tab_page_suspended: Rc<Cell<bool>>,
    tab_placement: Rc<RefCell<Option<TabPlacementControl>>>,
    tab_placement_suspended: Rc<Cell<bool>>,
    about: AboutDisclosure,
    page_info: page_info::Disclosure,
    home_settings: home_settings::HomeSettings,
    keyboard_help: keyboard_help::KeyboardHelp,
    about_toolbar_origin: Rc<Cell<bool>>,
    bookmark_toolbar_origin: Rc<RefCell<Option<Button>>>,
    bookmarks: Rc<RefCell<Option<BookmarkSlot>>>,
    page_audio: LabelButton,
    audio_target: Rc<Cell<Option<PageAudioTarget>>>,
    tab_order: [LabelButton; 2],
    order_targets: Rc<Cell<[Option<TabOrderTarget>; 2]>>,
    open_page: Rc<RefCell<Option<OpenPageControl>>>,
    open_page_epoch: Rc<Cell<u64>>,
    tabs: Weak<Tabs>,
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
        let concept_trigger_paint = Rc::new(ConceptTriggerPaint::default());
        let mut concept_delegate = MenuButton::new(
            tabs.clone(),
            Action::Toggle,
            32,
            Some(Rc::clone(&concept_trigger_paint)),
        );
        let concept_trigger =
            label_button_create(Some(&mut concept_delegate), Some(&CefString::from("⋮")))?;
        concept_trigger.set_id(CONCEPT_TRIGGER_ID);
        concept_trigger.set_accessible_name(Some(&CefString::from(CONCEPT_TRIGGER_NAME)));
        concept_trigger.set_focusable(1);
        concept_trigger.set_horizontal_alignment(HorizontalAlignment::CENTER);
        concept_trigger.set_visible(0);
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
        // 304px for the existing action row plus the new 136px button and a 6px gap.
        // Show it only at 456px or wider; no stock row or narrow focus changes.
        let mut recent_delegate = RecentButton::new(tabs.clone());
        let recent = label_button_create(
            Some(&mut recent_delegate),
            Some(&CefString::from("Recently closed")),
        )?;
        recent.set_accessible_name(Some(&CefString::from("Show recently closed tabs")));
        recent.set_focusable(1);
        recent.set_enabled(0);
        recent.set_visible(0);
        action_row.add_child_view(Some(&mut View::from(&recent)));
        // 446px for the existing wide row, plus a 6px gap and 148px
        // control. Only expose it with headroom; compact layout is unchanged.
        let mut suggestions_delegate = TabSuggestionsButton::new(tabs.clone());
        let tab_suggestions =
            label_button_create(Some(&mut suggestions_delegate), Some(&CefString::from("")))?;
        tab_suggestions.set_focusable(1);
        tab_suggestions.set_enabled(0);
        tab_suggestions.set_visible(0);
        action_row.add_child_view(Some(&mut View::from(&tab_suggestions)));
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
        // 299px existing row + 6px gap + 112px timer = 417px. Preserve
        // the existing controls and give the new entry 15px headroom.
        let focus_timer = focus_timer::menu_button(&tabs)?;
        focus_timer.set_enabled(0);
        focus_timer.set_visible(0);
        appearance_row.add_child_view(Some(&mut View::from(&focus_timer)));
        let page_info =
            page_info::Disclosure::build(&action_row, &appearance_row, tabs.clone(), appearance)?;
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
        let audio_target = Rc::new(Cell::new(None));
        let mut audio_delegate = PageAudioButton::new(tabs.clone(), Rc::clone(&audio_target));
        let page_audio =
            label_button_create(Some(&mut audio_delegate), Some(&CefString::from("Mute")))?;
        page_audio.set_id(PAGE_AUDIO_ID);
        page_audio.set_focusable(1);
        show_page_audio(&page_audio, None);
        // Preserve the first two controls. 112 + 112 + 64 + 12 + 16 = 316px.
        window_row.add_child_view(Some(&mut View::from(&page_audio)));
        // Two 112px buttons and two gaps add 236px after the existing 316px.
        // At 560px the controls fit without shifting existing siblings.
        let order_targets = Rc::new(Cell::new([None; 2]));
        let order_button = |direction, caption: &str, accessible_name: &str| {
            let mut delegate =
                TabOrderButton::new(tabs.clone(), direction, Rc::clone(&order_targets));
            let button = label_button_create(Some(&mut delegate), Some(&CefString::from(caption)))?;
            button.set_accessible_name(Some(&CefString::from(accessible_name)));
            button.set_focusable(1);
            button.set_enabled(0);
            button.set_visible(0);
            window_row.add_child_view(Some(&mut View::from(&button)));
            Some(button)
        };
        let tab_order = [
            order_button(TabMove::Earlier, "Move earlier", "Move active tab earlier")?,
            order_button(TabMove::Later, "Move later", "Move active tab later")?,
        ];
        // Optional wide-only settings follow all stock controls.
        let home_settings =
            home_settings::HomeSettings::build(tabs.clone(), &panel, &window_row, appearance)?;
        // Keep the help above the existing command rows, out of their focus order.
        let keyboard_help = keyboard_help::KeyboardHelp::build(&panel)?;
        // Keep the established action rows next to the web-page edge.
        panel.add_child_view(Some(&mut View::from(&window_row)));
        panel.add_child_view(Some(&mut View::from(&action_row)));
        panel.add_child_view(Some(&mut View::from(&appearance_row)));
        about.attach_details(&panel);
        page_info.attach_details(&panel);
        panel.set_visible(0);
        Some(Self {
            trigger,
            concept_trigger,
            concept_colors: Rc::new(Cell::new(None)),
            concept_trigger_paint,
            panel,
            rows: [window_row, action_row, appearance_row],
            items,
            tab_bar_appearance,
            history,
            close_tab,
            focus_timer,
            recent,
            recent_browser: Rc::new(Cell::new(None)),
            tab_suggestions,
            new_window,
            new_tab_page: Rc::new(RefCell::new(None)),
            new_tab_page_suspended: Rc::new(Cell::new(false)),
            tab_placement: Rc::new(RefCell::new(None)),
            tab_placement_suspended: Rc::new(Cell::new(false)),
            about,
            page_info,
            home_settings,
            keyboard_help,
            about_toolbar_origin: Rc::default(),
            bookmark_toolbar_origin: Rc::default(),
            bookmarks: Rc::new(RefCell::new(None)),
            page_audio,
            audio_target,
            tab_order,
            order_targets,
            open_page: Rc::new(RefCell::new(None)),
            open_page_epoch: Rc::new(Cell::new(0)),
            tabs,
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

    pub(super) fn concept_trigger(&self) -> &LabelButton {
        &self.concept_trigger
    }

    pub(super) fn set_concept(&self, colors: Option<ConceptColors>) {
        if self.concept_colors.replace(colors) == colors {
            return;
        }
        self.concept_trigger
            .set_visible(i32::from(colors.is_some()));
        self.paint();
    }

    pub(super) fn focus_trigger(&self) {
        if self.concept_trigger.is_drawn() != 0 {
            self.concept_trigger.request_focus();
        } else {
            self.trigger.request_focus();
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.panel.is_visible() != 0
    }

    pub(super) fn open(&self, window: &Window, can_open_tab: bool, can_open_window: bool) {
        self.new_tab_page_suspended.set(false);
        self.tab_placement_suspended.set(false);
        self.items[0].set_enabled(i32::from(can_open_tab));
        self.new_window.set_enabled(i32::from(can_open_window));
        let hint = if can_open_window {
            "Open a separate normal window"
        } else {
            "A new normal window is not currently available"
        };
        self.new_window
            .set_tooltip_text(Some(&CefString::from(hint)));
        self.about_toolbar_origin.set(false);
        self.bookmark_toolbar_origin.borrow_mut().take();
        self.about.reset();
        let target = self
            .tabs
            .upgrade()
            .and_then(|tabs| page_audio_source(&tabs, window))
            .map(|(_, target)| target);
        self.audio_target.set(target);
        show_page_audio(&self.page_audio, target);
        self.recent_browser.set(
            self.tabs
                .upgrade()
                .and_then(|tabs| tabs.recent_menu_browser(window)),
        );
        self.panel.set_visible(1);
        self.keyboard_help.sync(window, &self.panel);
        self.sync_recent(window);
        self.sync_tab_suggestions(window);
        self.page_info.sync_fit(window);
        self.sync_tab_order(window);
        self.home_settings.sync_trigger(window);
        self.sync_new_tab_page(window);
        self.sync_tab_placement(window);
        self.sync_focus_timer(window);
        self.sync_bookmark_preview(window);
        #[cfg(target_os = "linux")]
        self.open_bookmark_create(window);
        self.attach_open_page_copy(window);
        window.set_accelerator(CLOSE_MENU, KEY_ESCAPE, 0, 0, 0, 1);
        self.paint();
        window.layout();
        // Focus the first available command; Tab and Shift+Tab use CEF Views.
        self.items[usize::from(!can_open_tab)].request_focus();
    }

    pub(super) fn clear_page_info_identity(&self, window: &Window) {
        if self.page_info.clear_identity() {
            window.layout();
        }
    }

    pub(super) fn sync_page_info_fit(&self, window: &Window) {
        if self.is_open() {
            let had_focus = self.page_info.has_focus();
            if self.page_info.sync_fit(window) {
                window.layout();
                if had_focus && !self.page_info.has_focus() && window.is_active() != 0 {
                    self.items[usize::from(self.items[0].is_enabled() == 0)].request_focus();
                }
            }
        }
    }

    pub(super) fn show_about_from_toolbar(&self, window: &Window) -> bool {
        if !self.is_open() || !self.about.show_from_toolbar(window) {
            return false;
        }
        self.about_toolbar_origin.set(true);
        self.dismiss_bookmark_preview(window);
        true
    }

    pub(super) fn dismiss_toolbar_bookmark(&self, window: &Window) {
        if self.bookmark_toolbar_origin.borrow().is_some() {
            self.close(window, false);
        }
    }

    pub(super) fn dismiss_toolbar_about_below_breakpoint(&self, window: &Window) {
        if self.about_toolbar_origin.get() && !navigation::fits_about_toolbar(window) {
            self.close(window, true);
        }
    }

    pub(super) fn sync_home_settings(&self, window: &Window) {
        if self.home_settings.draft_open() && !self.home_settings.live(window) {
            self.close(window, window.is_active() != 0);
        }
        let settings_changed = self.home_settings.sync_trigger(window);
        if self.keyboard_help.sync(window, &self.panel) || settings_changed {
            window.layout();
        }
    }

    pub(super) fn revoke_settings_controls_for_close(&self, window: &Window) {
        self.clear_page_info_identity(window);
        // CanClose may be canceled after an asynchronous beforeunload. Drop
        // the new-tab control registration before Home reset scrubs its editor
        // and can reenter Views. Neither stale callback may keep its authority.
        self.new_tab_page_suspended.set(true);
        let new_tab = self.new_tab_page.borrow_mut().take();
        self.tab_placement_suspended.set(true);
        self.revoke_tab_placement();
        self.home_settings.reset(window);
        if let Some(control) = new_tab {
            self.retire_new_tab_page_control(control);
        }
    }

    pub(super) fn discard_home_settings(&self, window: &Window) {
        if self.home_settings.draft_open() {
            self.close(window, false);
        }
    }

    pub(super) fn close(&self, window: &Window, restore_focus: bool) -> bool {
        self.page_info.reset();
        self.keyboard_help.hide();
        self.tab_placement_suspended.set(true);
        self.revoke_tab_placement();
        self.revoke_new_tab_page();
        self.home_settings.reset(window);
        let from_about_toolbar = self.about_toolbar_origin.replace(false);
        let from_bookmark_toolbar = self.bookmark_toolbar_origin.borrow_mut().take();
        // Also revoke any stale registration when the panel is already hidden.
        self.revoke_open_page_copy();
        window.remove_accelerator(CLOSE_MENU);
        self.audio_target.set(None);
        self.order_targets.set([None; 2]);
        self.recent_browser.set(None);
        self.clear_bookmark_preview(window);
        #[cfg(target_os = "linux")]
        self.clear_bookmark_create(window, true);
        if !self.is_open() {
            return false;
        }
        self.panel.set_visible(0);
        self.focus_timer.set_enabled(0);
        self.focus_timer.set_visible(0);
        self.recent.set_enabled(0);
        self.recent.set_visible(0);
        self.tab_suggestions.set_enabled(0);
        self.tab_suggestions.set_visible(0);
        for button in &self.tab_order {
            button.set_enabled(0);
            button.set_visible(0);
        }
        self.about.reset();
        self.paint();
        window.layout();
        if restore_focus {
            let restored_bookmark = from_bookmark_toolbar.is_some_and(|source| {
                self.tabs
                    .upgrade()
                    .is_some_and(|tabs| tabs.restore_bookmark_toolbar(window, &source))
            });
            if !restored_bookmark
                && (!from_about_toolbar || !navigation::focus_about_toolbar(window))
            {
                self.focus_trigger();
            }
        }
        true
    }

    fn new_tab_page_target(&self, window: &Window) -> Option<NewTabPageTarget> {
        if currently_on(ThreadId::UI) == 0
            || window.is_valid() == 0
            || window.is_closed() != 0
            || window.is_active() == 0
            || !self.is_open()
            || !new_tab_page_fits(window)
            || self.new_tab_page_suspended.get()
            || !self
                .panel
                .window()
                .is_some_and(|actual| actual.is_same(Some(&mut View::from(window))) != 0)
        {
            return None;
        }
        self.tabs.upgrade()?.new_tab_page_source(window)
    }

    pub(super) fn sync_new_tab_page(&self, window: &Window) {
        let target = self.new_tab_page_target(window);
        let current = self.new_tab_page.borrow().clone();
        if match (&current, target) {
            (None, None) => true,
            (Some(current), Some(target)) => {
                current.target == target
                    && current.view.is_valid() != 0
                    && current.view.is_enabled() != 0
                    && current
                        .view
                        .parent_view()
                        .is_some_and(|mut parent| self.rows[0].is_same(Some(&mut parent)) != 0)
            }
            _ => false,
        } {
            return;
        }
        let had_focus = current
            .as_ref()
            .is_some_and(|current| current.view.is_valid() != 0 && current.view.has_focus() != 0);
        self.revoke_new_tab_page();
        let Some(target) = target else {
            if window.is_valid() != 0 && window.is_closed() == 0 {
                window.layout();
                if had_focus && self.is_open() && window.is_active() != 0 {
                    self.focus_trigger();
                }
            }
            return;
        };
        let mut delegate = NewTabPageButton::new(self.tabs.clone(), target);
        let caption = CefString::from(match target.1 {
            NewTabPage::Guide => "New tabs: Guide",
            NewTabPage::Minimal => "New tabs: Minimal",
        });
        let action = CefString::from(match target.1 {
            NewTabPage::Guide => "New tabs use the Start guide. Switch to Minimal for this window.",
            NewTabPage::Minimal => {
                "New tabs use Minimal. Switch to the Start guide for this window."
            }
        });
        let Some(view) = label_button_create(Some(&mut delegate), Some(&caption)) else {
            return;
        };
        view.set_accessible_name(Some(&action));
        view.set_tooltip_text(Some(&action));
        view.set_focusable(1);
        view.set_enabled(0);
        self.appearance.apply_tab(&view, false);
        if self.new_tab_page_target(window) != Some(target) || self.new_tab_page.borrow().is_some()
        {
            return;
        }
        self.new_tab_page.replace(Some(NewTabPageControl {
            view: view.clone(),
            target,
            queued: Rc::new(Cell::new(false)),
        }));
        self.rows[0].add_child_view(Some(&mut View::from(&view)));
        let exact = self
            .new_tab_page
            .borrow()
            .as_ref()
            .is_some_and(|current| current.view.is_same(Some(&mut View::from(&view))) != 0);
        if exact {
            if self.new_tab_page_target(window) == Some(target)
                && view
                    .parent_view()
                    .is_some_and(|mut parent| self.rows[0].is_same(Some(&mut parent)) != 0)
            {
                view.set_enabled(1);
                window.layout();
            } else {
                self.revoke_new_tab_page();
            }
        }
    }

    fn revoke_new_tab_page(&self) {
        let current = self.new_tab_page.borrow_mut().take();
        if let Some(current) = current {
            self.retire_new_tab_page_control(current);
        }
    }

    fn retire_new_tab_page_control(&self, current: NewTabPageControl) {
        if current.view.is_valid() == 0 {
            return;
        }
        current.view.set_enabled(0);
        current.view.set_visible(0);
        if current
            .view
            .parent_view()
            .is_some_and(|mut parent| self.rows[0].is_same(Some(&mut parent)) != 0)
        {
            self.rows[0].remove_child_view(Some(&mut View::from(&current.view)));
        }
    }

    fn owned_new_tab_page(
        &self,
        window: &Window,
        source: &Button,
        expected: NewTabPageTarget,
    ) -> Option<NewTabPageControl> {
        if self.new_tab_page_target(window) != Some(expected)
            || source.is_valid() == 0
            || source.is_enabled() == 0
            || source.is_drawn() == 0
            || !source
                .parent_view()
                .is_some_and(|mut parent| self.rows[0].is_same(Some(&mut parent)) != 0)
        {
            return None;
        }
        let current = self.new_tab_page.try_borrow().ok()?.as_ref()?.clone();
        (current.target == expected && current.view.is_same(Some(&mut View::from(source))) != 0)
            .then_some(current)
    }

    pub(super) fn claim_new_tab_page(
        &self,
        window: &Window,
        source: &Button,
        expected: NewTabPageTarget,
    ) -> bool {
        self.owned_new_tab_page(window, source, expected)
            .is_some_and(|current| !current.queued.replace(true))
    }

    pub(super) fn unclaim_new_tab_page(
        &self,
        window: &Window,
        source: &Button,
        expected: NewTabPageTarget,
    ) {
        if let Some(current) = self.owned_new_tab_page(window, source, expected) {
            current.queued.set(false);
        }
    }

    pub(super) fn owns_new_tab_page(
        &self,
        window: &Window,
        source: &Button,
        expected: NewTabPageTarget,
    ) -> bool {
        self.owned_new_tab_page(window, source, expected)
            .is_some_and(|current| current.queued.get())
    }

    fn tab_placement_target(&self, window: &Window) -> Option<TabPlacementTarget> {
        if currently_on(ThreadId::UI) == 0
            || window.is_valid() == 0
            || window.is_closed() != 0
            || window.is_active() == 0
            || !self.is_open()
            || !tab_placement_fits(window)
            || self.tab_placement_suspended.get()
            || self.home_settings.draft_open()
            || !self
                .panel
                .window()
                .is_some_and(|actual| actual.is_same(Some(&mut View::from(window))) != 0)
        {
            return None;
        }
        self.tabs.upgrade()?.tab_placement_source(window)
    }

    pub(super) fn sync_tab_placement(&self, window: &Window) {
        let target = self.tab_placement_target(window);
        let current = self.tab_placement.borrow().clone();
        if match (&current, target) {
            (None, None) => true,
            (Some(current), Some(target)) => {
                current.target == target
                    && current.view.is_valid() != 0
                    && current.view.is_enabled() != 0
                    && current
                        .view
                        .parent_view()
                        .is_some_and(|mut parent| self.rows[0].is_same(Some(&mut parent)) != 0)
            }
            _ => false,
        } {
            return;
        }
        let had_focus = current
            .as_ref()
            .is_some_and(|current| current.view.is_valid() != 0 && current.view.has_focus() != 0);
        // Never transfer a held keyboard or pointer press to a different setting.
        self.revoke_tab_placement();
        let Some(target) = target else {
            if window.is_valid() != 0 && window.is_closed() == 0 {
                window.layout();
                if had_focus && self.is_open() && window.is_active() != 0 {
                    self.focus_trigger();
                }
            }
            return;
        };
        let mut delegate = TabPlacementButton::new(self.tabs.clone(), target);
        let (label, action) = match target.1 {
            BlankTabPlacement::End => (
                "Blank tabs: End",
                "Blank tabs open at the end. Switch to beside the active tab in this window.",
            ),
            BlankTabPlacement::BesideActive => (
                "Blank tabs: Beside",
                "Blank tabs open beside the active tab. Switch to the end in this window.",
            ),
        };
        let Some(view) = label_button_create(Some(&mut delegate), Some(&CefString::from(label)))
        else {
            return;
        };
        let action = CefString::from(action);
        view.set_accessible_name(Some(&action));
        view.set_tooltip_text(Some(&action));
        view.set_focusable(1);
        view.set_enabled(0);
        self.appearance.apply_tab(&view, false);
        if self.tab_placement_target(window) != Some(target)
            || self.tab_placement.borrow().is_some()
        {
            return;
        }
        self.tab_placement.replace(Some(TabPlacementControl {
            view: view.clone(),
            target,
            queued: Rc::new(Cell::new(false)),
        }));
        self.rows[0].add_child_view(Some(&mut View::from(&view)));
        let exact = self
            .tab_placement
            .borrow()
            .as_ref()
            .is_some_and(|current| current.view.is_same(Some(&mut View::from(&view))) != 0);
        if exact {
            if self.tab_placement_target(window) == Some(target)
                && view
                    .parent_view()
                    .is_some_and(|mut parent| self.rows[0].is_same(Some(&mut parent)) != 0)
            {
                view.set_enabled(1);
                window.layout();
            } else {
                self.revoke_tab_placement();
            }
        }
    }

    fn revoke_tab_placement(&self) {
        let current = self.tab_placement.borrow_mut().take();
        if let Some(current) = current.filter(|current| current.view.is_valid() != 0) {
            current.view.set_enabled(0);
            current.view.set_visible(0);
            if current
                .view
                .parent_view()
                .is_some_and(|mut parent| self.rows[0].is_same(Some(&mut parent)) != 0)
            {
                self.rows[0].remove_child_view(Some(&mut View::from(&current.view)));
            }
        }
    }

    fn owned_tab_placement(
        &self,
        window: &Window,
        source: &Button,
        expected: TabPlacementTarget,
    ) -> Option<TabPlacementControl> {
        if self.tab_placement_target(window) != Some(expected)
            || source.is_valid() == 0
            || source.is_enabled() == 0
            || source.is_drawn() == 0
            || !source
                .parent_view()
                .is_some_and(|mut parent| self.rows[0].is_same(Some(&mut parent)) != 0)
        {
            return None;
        }
        let current = self.tab_placement.try_borrow().ok()?.as_ref()?.clone();
        (current.target == expected && current.view.is_same(Some(&mut View::from(source))) != 0)
            .then_some(current)
    }

    pub(super) fn claim_tab_placement(
        &self,
        window: &Window,
        source: &Button,
        expected: TabPlacementTarget,
    ) -> bool {
        self.owned_tab_placement(window, source, expected)
            .is_some_and(|current| !current.queued.replace(true))
    }

    pub(super) fn finish_tab_placement_claim(
        &self,
        window: &Window,
        source: &Button,
        expected: TabPlacementTarget,
    ) -> bool {
        self.owned_tab_placement(window, source, expected)
            .is_some_and(|current| current.queued.replace(false))
    }

    fn attach_open_page_copy(&self, window: &Window) {
        // A fresh Menu presentation creates a different button. Remove the
        // retired View only from the separate Menu toggle's call, not its press.
        let retired = self.open_page.replace(None);
        if let Some(retired) = retired {
            self.rows[2].remove_child_view(Some(&mut View::from(&retired.view)));
        }
        if window.client_area_bounds_in_screen().width < OPEN_PAGE_CLIENT_MIN
            || self.bookmarks.borrow().is_some()
        {
            return;
        }
        let epoch = self.open_page_epoch.get();
        if epoch == u64::MAX {
            return;
        }
        let Some(target) = self
            .tabs
            .upgrade()
            .and_then(|tabs| tabs.open_page_target(window))
        else {
            return;
        };
        let mut delegate = OpenPageButton::new(self.tabs.clone(), target, epoch);
        let Some(view) = label_button_create(
            Some(&mut delegate),
            Some(&CefString::from("Open page in new tab")),
        ) else {
            return;
        };
        view.set_accessible_name(Some(&CefString::from("Open page in new tab")));
        view.set_tooltip_text(Some(&CefString::from("Load this address in a fresh tab")));
        view.set_focusable(1);
        view.set_enabled(0);
        view.set_visible(0);
        if self.open_page_epoch.get() != epoch || !self.is_open() {
            return;
        }
        *self.open_page.borrow_mut() = Some(OpenPageControl {
            view: view.clone(),
            target,
            epoch,
        });
        // 417px of existing controls + 6px gap + 160px, with headroom.
        self.rows[2].add_child_view(Some(&mut View::from(&view)));
        if self.open_page_epoch.get() == epoch
            && self.is_open()
            && window.is_active() != 0
            && self
                .tabs
                .upgrade()
                .is_some_and(|tabs| tabs.open_page_target(window) == Some(target))
        {
            view.set_visible(1);
            if self.open_page_epoch.get() == epoch {
                view.set_enabled(1);
            }
        }
    }

    pub(super) fn revoke_open_page_copy(&self) {
        self.open_page_epoch
            .set(self.open_page_epoch.get().saturating_add(1));
        let control = self.open_page.borrow().as_ref().cloned();
        if let Some(control) = control {
            control.view.set_enabled(0);
            control.view.set_visible(0);
        }
    }

    pub(super) fn owns_open_page_copy(
        &self,
        window: &Window,
        button: &Button,
        target: OpenPageTarget,
        epoch: u64,
    ) -> bool {
        let Some(control) = self.open_page.borrow().as_ref().cloned() else {
            return false;
        };
        if epoch == u64::MAX
            || self.open_page_epoch.get() != epoch
            || control.epoch != epoch
            || control.target != target
            || !self.is_open()
            || self.panel.is_drawn() == 0
            || window.is_active() == 0
            || window.client_area_bounds_in_screen().width < OPEN_PAGE_CLIENT_MIN
            || button.is_valid() == 0
            || button.is_drawn() == 0
            || button.is_enabled() == 0
        {
            return false;
        }
        let Some(mut parent) = button.parent_view() else {
            return false;
        };
        let Some(mut owner) = self.panel.window().map(|owner| View::from(&owner)) else {
            return false;
        };
        window.is_same(Some(&mut owner)) != 0
            && self.rows[2].is_same(Some(&mut parent)) != 0
            && control.view.is_same(Some(&mut View::from(button))) != 0
    }

    pub(super) fn remains_closed_after_open_page_copy(&self, epoch: u64) -> bool {
        !self.is_open()
            && epoch
                .checked_add(1)
                .is_some_and(|closed| self.open_page_epoch.get() == closed)
    }

    #[cfg(target_os = "linux")]
    fn create_panel(&self) -> Option<SavePanel> {
        match self.bookmarks.try_borrow().ok()?.as_ref()? {
            BookmarkSlot::Create(panel) => Some(panel.clone()),
            BookmarkSlot::Preview(_) => None,
        }
    }

    fn preview_panel(&self) -> Option<BookmarkListing> {
        match self.bookmarks.try_borrow().ok()?.as_ref()? {
            BookmarkSlot::Preview(listing) => Some(listing.clone()),
            #[cfg(target_os = "linux")]
            BookmarkSlot::Create(_) => None,
        }
    }

    #[cfg(target_os = "linux")]
    fn open_bookmark_create(&self, window: &Window) {
        let Some(tabs) = self.tabs.upgrade() else {
            return;
        };
        if !tabs.bookmark_create_available(window) {
            return;
        }
        let panel = self.create_panel().or_else(|| {
            if self.bookmarks.try_borrow().ok()?.is_some() {
                return None;
            }
            let panel = SavePanel::build(self.tabs.clone())?;
            // Publish exact widget identity before CEF can reenter attachment.
            *self.bookmarks.try_borrow_mut().ok()? = Some(BookmarkSlot::Create(panel.clone()));
            panel.attach(&self.panel);
            Some(panel)
        });
        // Only explicit Menu open samples the worker (not resize or hidden).
        if let Some(panel) = panel
            && let Some(status) = tabs.bookmark_create_status(window)
        {
            panel.show_status(status);
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn bookmark_create_control(
        &self,
        window: &Window,
        source: &Button,
        action: BookmarkCreateAction,
    ) -> Option<SavePanel> {
        let panel = self.create_panel()?;
        (self.is_open() && panel.accepts(window, &self.panel, source, action)).then_some(panel)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn paint_bookmark_create(&self) {
        if let Some(panel) = self.create_panel() {
            panel.paint(self.appearance);
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn clear_bookmark_create(&self, window: &Window, hide: bool) {
        if let Some(tabs) = self.tabs.upgrade() {
            tabs.revoke_bookmark_create(window);
        }
        let panel = self.create_panel();
        if let Some(panel) = panel
            && panel.clear(window, &self.panel, hide)
            && !hide
            && window.is_closed() == 0
        {
            window.layout();
        }
    }

    fn clear_bookmark_preview(&self, window: &Window) -> bool {
        let listing = self.preview_panel();
        listing.is_some_and(|listing| listing.close(window, &self.panel))
    }

    pub(super) fn dismiss_bookmark_preview(&self, window: &Window) {
        self.bookmark_toolbar_origin.borrow_mut().take();
        if self.clear_bookmark_preview(window) && window.is_valid() != 0 && window.is_closed() == 0
        {
            window.layout();
        }
    }

    pub(super) fn sync_bookmark_preview(&self, window: &Window) {
        if !self.is_open() {
            return;
        }
        let tabs = self.tabs.upgrade();
        let preview = tabs.as_ref().and_then(|tabs| tabs.bookmark_preview(window));
        if preview.is_none() {
            self.dismiss_bookmark_preview(window);
            return;
        }
        let listing = self.preview_panel();
        let listing = listing.or_else(|| {
            if self.bookmarks.try_borrow().ok()?.is_some() {
                return None;
            }
            let listing = BookmarkListing::build(self.tabs.clone())?;
            *self.bookmarks.try_borrow_mut().ok()? = Some(BookmarkSlot::Preview(listing.clone()));
            listing.attach(&self.panel);
            Some(listing)
        });
        if let Some(listing) = listing {
            // Creation/layout is native and potentially reentrant: take an
            // exact live primary-owner receipt again before any presentation.
            let preview = tabs.as_ref().and_then(|tabs| tabs.bookmark_preview(window));
            listing.sync(window, &self.panel, preview);
            listing.paint(self.appearance);
        }
    }

    pub(super) fn show_bookmark_from_toolbar(&self, window: &Window, source: &Button) -> bool {
        let Some(tabs) = self.tabs.upgrade() else {
            return false;
        };
        if !self.is_open() || !tabs.owns_bookmark_toolbar(window, source) {
            return false;
        }
        self.sync_bookmark_preview(window);
        window.layout();
        let Some(preview) = tabs
            .bookmark_preview(window)
            .filter(|_| tabs.owns_bookmark_toolbar(window, source))
        else {
            return false;
        };
        let Some(listing) = self.preview_panel() else {
            return false;
        };
        if !listing.show_from_toolbar(window, &self.panel, preview) {
            return false;
        }
        listing.paint(self.appearance);
        window.layout();
        if !tabs.owns_bookmark_toolbar(window, source) {
            self.dismiss_bookmark_preview(window);
            return false;
        }
        self.about_toolbar_origin.set(false);
        self.about.reset();
        window.layout();
        listing.focus_trigger(window, &self.panel);
        if !self.is_open() || !tabs.owns_bookmark_toolbar(window, source) {
            self.dismiss_bookmark_preview(window);
            return false;
        }
        self.bookmark_toolbar_origin.replace(Some(source.clone()));
        true
    }

    pub(super) fn toggle_bookmark_preview(
        &self,
        window: &Window,
        button: &Button,
        preview: &BookmarkPreview,
    ) {
        let listing = self.preview_panel();
        if listing.is_some_and(|listing| {
            if !listing.toggle(window, &self.panel, button, preview) {
                return false;
            }
            listing.paint(self.appearance);
            true
        }) {
            window.layout();
        }
    }

    pub(super) fn sync_focus_timer(&self, window: &Window) {
        if !self.is_open() {
            return;
        }
        let show = focus_timer::fits(window)
            && self
                .tabs
                .upgrade()
                .and_then(|tabs| tabs.focus_timer_owner(window))
                .is_some();
        if !show && self.focus_timer.has_focus() != 0 {
            self.items[usize::from(self.items[0].is_enabled() == 0)].request_focus();
        }
        self.focus_timer.set_enabled(i32::from(show));
        self.focus_timer.set_visible(i32::from(show));
    }

    pub(super) fn accepts_focus_timer(&self, window: &Window, button: &Button) -> bool {
        self.is_open()
            && self.panel.is_drawn() != 0
            && focus_timer::fits(window)
            && focus_timer::exact_control(window, &self.focus_timer, button)
            && button
                .parent_view()
                .is_some_and(|mut parent| self.rows[2].is_same(Some(&mut parent)) != 0)
    }

    pub(super) fn sync_recent(&self, window: &Window) {
        if !self.is_open() {
            return;
        }
        let show = window.client_area_bounds_in_screen().width >= RECENT_CLIENT_MIN
            && self.recent_browser.get().is_some();
        if !show && self.recent.has_focus() != 0 {
            self.items[usize::from(self.items[0].is_enabled() == 0)].request_focus();
        }
        self.recent.set_enabled(i32::from(show));
        self.recent.set_visible(i32::from(show));
    }

    pub(super) fn owned_recent_button(&self, window: &Window, button: &Button) -> Option<i32> {
        if window.is_valid() == 0
            || window.is_closed() != 0
            || window.is_active() == 0
            || !self.is_open()
            || self.panel.is_drawn() == 0
            || button.is_valid() == 0
            || button.is_drawn() == 0
            || button.is_enabled() == 0
            || window.client_area_bounds_in_screen().width < RECENT_CLIENT_MIN
        {
            return None;
        }
        let browser_id = self.recent_browser.get()?;
        let mut parent = button.parent_view()?;
        let mut owner = View::from(&self.panel.window()?);
        (window.is_same(Some(&mut owner)) != 0
            && self.rows[1].is_same(Some(&mut parent)) != 0
            && self.recent.is_same(Some(&mut View::from(button))) != 0)
            .then_some(browser_id)
    }

    pub(super) fn sync_tab_suggestions(&self, window: &Window) {
        if !self.is_open() {
            return;
        }
        let current = self
            .tabs
            .upgrade()
            .and_then(|tabs| tabs.tab_suggestions_setting(window));
        let show = current.is_some();
        if let Some(enabled) = current {
            let (caption, label) = if enabled {
                (
                    "Tab suggestions: On",
                    "Open-tab suggestions are on. Turn off.",
                )
            } else {
                (
                    "Tab suggestions: Off",
                    "Open-tab suggestions are off. Turn on.",
                )
            };
            let label = CefString::from(label);
            self.tab_suggestions
                .set_text(Some(&CefString::from(caption)));
            self.tab_suggestions.set_accessible_name(Some(&label));
            self.tab_suggestions.set_tooltip_text(Some(&label));
        } else if self.tab_suggestions.has_focus() != 0 {
            self.items[usize::from(self.items[0].is_enabled() == 0)].request_focus();
        }
        self.tab_suggestions.set_enabled(i32::from(show));
        self.tab_suggestions.set_visible(i32::from(show));
    }

    pub(super) fn owns_tab_suggestions_button(&self, window: &Window, button: &Button) -> bool {
        self.is_open()
            && self.panel.is_drawn() != 0
            && window.is_active() != 0
            && window.client_area_bounds_in_screen().width >= TAB_SUGGESTIONS_CLIENT_MIN
            && button.is_valid() != 0
            && button.is_drawn() != 0
            && button.is_enabled() != 0
            && button
                .parent_view()
                .is_some_and(|mut parent| self.rows[1].is_same(Some(&mut parent)) != 0)
            && self
                .panel
                .window()
                .is_some_and(|owner| window.is_same(Some(&mut View::from(&owner))) != 0)
            && self.tab_suggestions.is_same(Some(&mut View::from(button))) != 0
    }

    pub(super) fn sync_tab_order(&self, window: &Window) {
        if !self.is_open() {
            return;
        }
        let targets = if can_fit_tab_order(window.client_area_bounds_in_screen().width) {
            self.tabs
                .upgrade()
                .and_then(|tabs| tabs.tab_order_targets(window))
        } else {
            None
        };
        self.order_targets.set(targets.unwrap_or([None; 2]));
        for (button, target) in self.tab_order.iter().zip(self.order_targets.get()) {
            button.set_enabled(i32::from(target.is_some()));
            button.set_visible(i32::from(targets.is_some()));
        }
    }

    pub(super) fn owns_tab_order_button(
        &self,
        window: &Window,
        button: &Button,
        direction: TabMove,
        shown: TabOrderTarget,
    ) -> bool {
        if window.is_valid() == 0 || window.is_closed() != 0 || window.is_active() == 0 {
            return false;
        }
        let index = tab_order_slot(direction);
        let Some(mut parent) = button.parent_view() else {
            return false;
        };
        let Some(mut owner) = self.panel.window().map(|owner| View::from(&owner)) else {
            return false;
        };
        window.is_same(Some(&mut owner)) != 0
            && self.panel.is_drawn() != 0
            && self.rows[0].is_same(Some(&mut parent)) != 0
            && self.tab_order[index].is_same(Some(&mut View::from(button))) != 0
            && self.order_targets.get()[index].is_some_and(|active| active.same_move(shown))
            && can_fit_tab_order(window.client_area_bounds_in_screen().width)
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
        self.appearance.apply_tab(&self.focus_timer, false);
        let control = self.open_page.borrow().as_ref().cloned();
        if let Some(control) = control {
            self.appearance.apply_tab(&control.view, false);
        }
        self.appearance.apply_tab(&self.recent, false);
        self.appearance.apply_tab(&self.tab_suggestions, false);
        self.appearance.apply_tab(&self.new_window, false);
        self.appearance.apply_tab(&self.page_audio, false);
        for button in &self.tab_order {
            self.appearance.apply_tab(button, false);
            let light = ((button.background_color() >> 16) & 0xff) >= 128;
            let color = if light { 0xff6a6374 } else { 0xffaea4bf };
            button.set_text_color(ButtonState::DISABLED, color);
        }
        let concept = self.concept_colors.get();
        self.concept_trigger_paint
            .palette
            .set(concept.map(|colors| (colors, self.is_open())));
        self.concept_trigger_paint.paint(&self.concept_trigger);
        if let Some(colors) = concept {
            self.panel.set_background_color(colors.toolbar);
            for row in &self.rows {
                row.set_background_color(colors.toolbar);
            }
            for control in self
                .items
                .iter()
                .chain([
                    &self.tab_bar_appearance,
                    &self.history,
                    &self.close_tab,
                    &self.focus_timer,
                    &self.recent,
                    &self.tab_suggestions,
                    &self.new_window,
                    &self.page_audio,
                ])
                .chain(&self.tab_order)
            {
                control.set_background_color(colors.toolbar);
                control.set_enabled_text_colors(colors.text);
            }
            if let Some(control) = self.open_page.borrow().as_ref().cloned() {
                control.view.set_background_color(colors.toolbar);
                control.view.set_enabled_text_colors(colors.text);
            }
        }
        self.about.paint(self.appearance);
        self.page_info.paint(self.appearance);
        self.keyboard_help.paint(self.appearance, concept);
        #[cfg(target_os = "linux")]
        self.paint_bookmark_create();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PageAudioTarget {
    browser_id: i32,
    muted: bool,
}

fn page_audio_labels(muted: Option<bool>) -> (&'static str, &'static str) {
    match muted {
        Some(true) => ("Unmute", "Unmute this page"),
        Some(false) => ("Mute", "Mute this page"),
        None => ("Mute", "Page sound control unavailable"),
    }
}

fn show_page_audio(button: &LabelButton, target: Option<PageAudioTarget>) {
    let (text, label) = page_audio_labels(target.map(|target| target.muted));
    let label = CefString::from(label);
    button.set_text(Some(&CefString::from(text)));
    button.set_accessible_name(Some(&label));
    button.set_tooltip_text(Some(&label));
    button.set_enabled(i32::from(target.is_some()));
}

fn page_audio_source(tabs: &Tabs, window: &Window) -> Option<(Browser, PageAudioTarget)> {
    let browser = tabs.owned_page_audio_browser(window)?;
    let target = PageAudioTarget {
        browser_id: browser.identifier(),
        muted: tab_audio::read(&browser)?,
    };
    Some((browser, target))
}

wrap_button_delegate! {
    struct NewTabPageButton {
        tabs: Weak<Tabs>,
        target: NewTabPageTarget,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: NEW_TAB_PAGE_WIDTH, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            if let Some((tabs, button)) = self.tabs.upgrade().zip(button)
                && let Some(window) = button.window()
            {
                // The task may remove the originating button, never this callback.
                tabs.queue_new_tab_page(&window, button, self.target);
            }
        }
    }
}

wrap_button_delegate! {
    struct TabPlacementButton {
        tabs: Weak<Tabs>,
        target: TabPlacementTarget,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: TAB_PLACEMENT_WIDTH, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            if let Some((tabs, button)) = self.tabs.upgrade().zip(button)
                && let Some(window) = button.window()
            {
                tabs.queue_tab_placement(&window, button, self.target);
            }
        }
    }
}

wrap_button_delegate! {
    struct PageAudioButton {
        tabs: Weak<Tabs>,
        target: Rc<Cell<Option<PageAudioTarget>>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size {
                width: PAGE_AUDIO_WIDTH,
                height: BUTTON_HEIGHT,
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let (Some(tabs), Some(button), Some(shown)) =
                (self.tabs.upgrade(), button, self.target.get())
            else {
                return;
            };
            if button.is_valid() == 0 || button.is_enabled() == 0 || button.is_drawn() == 0 {
                return;
            }
            let Some(window) = button.window() else { return };
            if !window
                    .view_for_id(PANEL_ID)
                    .is_some_and(|panel| panel.is_drawn() != 0)
                || !window
                    .view_for_id(PAGE_AUDIO_ID)
                    .is_some_and(|expected| expected.is_same(Some(&mut View::from(&*button))) != 0)
            {
                return;
            }
            let (Some((browser, current)), Some(label)) =
                (page_audio_source(&tabs, &window), button.as_label_button())
            else {
                return;
            };
            // A previously painted action cannot affect a different tab or
            // act in reverse if the underlying engine flag already changed.
            if current != shown {
                return;
            }
            let Some(muted) = tab_audio::toggle(&browser) else { return };
            let next = PageAudioTarget { muted, ..current };
            if self.target.get() != Some(shown)
                || label.is_drawn() == 0
                || !page_audio_source(&tabs, &window).is_some_and(|(_, target)| target == next)
            {
                return;
            }
            self.target.set(Some(next));
            show_page_audio(&label, Some(next));
            tabs.refresh_tab_audio(&window);
        }
    }
}

wrap_button_delegate! {
    struct TabOrderButton {
        tabs: Weak<Tabs>,
        direction: TabMove,
        targets: Rc<Cell<[Option<TabOrderTarget>; 2]>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: TAB_ORDER_WIDTH, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let (Some(tabs), Some(button), Some(shown)) = (
                self.tabs.upgrade(),
                button,
                self.targets.get()[tab_order_slot(self.direction)],
            ) else { return };
            if button.is_valid() == 0 || button.is_enabled() == 0 || button.is_drawn() == 0 {
                return;
            }
            if let Some(window) = button.window() {
                tabs.move_tab_from_menu(&window, button, self.direction, shown);
            }
        }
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
    let mut delegate = MenuButton::new(tabs.clone(), action, width, None);
    let button = label_button_create(Some(&mut delegate), Some(&CefString::from(title)))?;
    button.set_id(id);
    button.set_accessible_name(Some(&CefString::from(accessible_name)));
    button.set_focusable(1);
    Some(button)
}

#[derive(Default)]
struct ConceptTriggerPaint {
    palette: Cell<Option<(ConceptColors, bool)>>,
    image_color: Cell<Option<u32>>,
}

impl ConceptTriggerPaint {
    fn background(&self, state: ButtonState) -> Option<u32> {
        let (colors, open) = self.palette.get()?;
        Some(match state {
            ButtonState::PRESSED => colors.border,
            // The light concept toolbar uses its softer field-hover tint,
            // while an open Menu keeps its existing selected tint.
            ButtonState::HOVERED if !open && colors.toolbar == 0xffff_ffff => 0xffe8_eaed,
            ButtonState::HOVERED => colors.hover,
            _ if open => colors.hover,
            _ => colors.toolbar,
        })
    }

    fn paint(&self, label: &LabelButton) {
        let Some((colors, _)) = self.palette.get() else {
            return;
        };
        if let Some(background) = self.background(label.state()) {
            label.set_background_color(background);
        }
        label.set_enabled_text_colors(colors.text);
        if self.image_color.get() != Some(colors.text) || label.image(ButtonState::NORMAL).is_none()
        {
            if let Some(mut image) = concept_dots_image(colors.text) {
                label.set_image(ButtonState::NORMAL, Some(&mut image));
                label.set_text(Some(&CefString::from("")));
                self.image_color.set(Some(colors.text));
            } else {
                label.set_image(ButtonState::NORMAL, None);
                label.set_text(Some(&CefString::from("⋮")));
                self.image_color.set(None);
            }
            label.set_accessible_name(Some(&CefString::from(CONCEPT_TRIGGER_NAME)));
        }
    }
}

// Three independently drawn antialiased dots in the existing 32×30 button.
// Preserve its native focus ring, hit bounds, keyboard action and tooltip path.
fn concept_dots_bitmap(color: u32, scale: usize) -> Vec<u8> {
    let size = 16 * scale;
    let [_, red, green, blue] = color.to_be_bytes();
    let mut pixels = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let mut samples = 0_u16;
            for row in [0.125, 0.375, 0.625, 0.875] {
                for column in [0.125, 0.375, 0.625, 0.875] {
                    let px = (x as f32 + column) / scale as f32 - 8.0;
                    let py = (y as f32 + row) / scale as f32;
                    if [3.8, 8.0, 12.2].iter().any(|center| {
                        let dy = py - center;
                        px * px + dy * dy <= 1.4 * 1.4
                    }) {
                        samples += 1;
                    }
                }
            }
            pixels.extend_from_slice(&[red, green, blue, ((samples * 255 + 8) / 16) as u8]);
        }
    }
    pixels
}

fn concept_dots_image(color: u32) -> Option<Image> {
    let image = image_create()?;
    for scale in [1, 2] {
        let size = (16 * scale) as i32;
        if image.add_bitmap(
            scale as f32,
            size,
            size,
            ColorType::RGBA_8888,
            AlphaType::POSTMULTIPLIED,
            Some(&concept_dots_bitmap(color, scale)),
        ) == 0
        {
            return None;
        }
    }
    Some(image)
}

wrap_button_delegate! {
    struct MenuButton {
        tabs: Weak<Tabs>,
        action: Action,
        width: i32,
        concept_paint: Option<Rc<ConceptTriggerPaint>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: BUTTON_HEIGHT }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            // CEF clears a View's previous fill before calling its delegate.
            // Restore only the attached wide Menu button's painted palette.
            if let Some(paint) = self.concept_paint.as_ref()
                && let Some(label) = view
                    .and_then(|view| view.as_button())
                    .and_then(|button| button.as_label_button())
            {
                paint.paint(&label);
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_state_changed(&self, button: Option<&mut Button>) {
            if let (Some(paint), Some(button)) = (self.concept_paint.as_ref(), button)
                && let Some(background) = paint.background(button.state())
            {
                button.set_background_color(background);
            }
        }

        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && button.is_enabled() != 0
                && button.is_drawn() != 0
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
    struct RecentButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: RECENT_WIDTH, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && let Some(window) = button.window()
            {
                tabs.open_recent_from_menu(&window, button);
            }
        }
    }
}

wrap_button_delegate! {
    struct TabSuggestionsButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: TAB_SUGGESTIONS_WIDTH, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && let Some(window) = button.window()
            {
                tabs.toggle_tab_suggestions(&window, button);
            }
        }
    }
}

wrap_button_delegate! {
    struct OpenPageButton {
        tabs: Weak<Tabs>,
        target: OpenPageTarget,
        epoch: u64,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: OPEN_PAGE_WIDTH, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && let Some(window) = button.window()
            {
                tabs.queue_open_page_copy(&window, button, self.target, self.epoch);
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

#[cfg(test)]
mod concept_trigger_tests {
    use super::*;

    #[test]
    fn concept_trigger_fill_preserves_open_and_native_pointer_states() {
        let style = ConceptTriggerPaint::default();
        assert_eq!(style.background(ButtonState::NORMAL), None);
        let appearance = ChromeAppearance::default();
        for colors in [appearance.concept(), appearance.toggled().concept()] {
            style.palette.set(Some((colors, false)));
            assert_eq!(style.background(ButtonState::NORMAL), Some(colors.toolbar));
            assert_eq!(style.background(ButtonState::PRESSED), Some(colors.border));
            let hover = if colors.toolbar == 0xffff_ffff {
                0xffe8_eaed
            } else {
                colors.hover
            };
            assert_eq!(style.background(ButtonState::HOVERED), Some(hover));
            style.palette.set(Some((colors, true)));
            assert_eq!(style.background(ButtonState::NORMAL), Some(colors.hover));
            assert_eq!(style.background(ButtonState::HOVERED), Some(colors.hover));
        }
    }

    #[test]
    fn concept_dots_are_centered_and_keep_three_separate_marks() {
        for scale in [1, 2] {
            let size = 16 * scale;
            let bitmap = concept_dots_bitmap(0xff20_2124, scale);
            assert_eq!(bitmap.len(), size * size * 4);
            let alpha = |x, y| bitmap[(y * size + x) * 4 + 3];
            let mut runs = 0;
            let mut prior = false;
            for y in 0..size {
                let filled = alpha(size / 2, y) >= 128;
                if filled && !prior {
                    runs += 1;
                }
                prior = filled;
                assert_eq!(alpha(0, y), 0);
                assert_eq!(alpha(size - 1, y), 0);
                assert_eq!(alpha(size / 2, y), alpha(size / 2 - 1, y));
            }
            assert_eq!(runs, 3);
        }
    }
}

#[cfg(test)]
mod page_audio_tests {
    use super::page_audio_labels;

    #[test]
    fn labels_expose_the_current_page_action_without_claiming_device_audio() {
        assert_eq!(page_audio_labels(Some(false)), ("Mute", "Mute this page"));
        assert_eq!(
            page_audio_labels(Some(true)),
            ("Unmute", "Unmute this page")
        );
        assert_eq!(
            page_audio_labels(None),
            ("Mute", "Page sound control unavailable")
        );
    }
}

#[cfg(test)]
mod tab_order_tests {
    use super::*;

    #[test]
    fn tab_order_never_reflows_the_compact_menu() {
        assert_eq!(316 + 2 * (TAB_ORDER_WIDTH + 6), 552);
        assert!(!can_fit_tab_order(320));
        assert!(!can_fit_tab_order(559));
        assert!(can_fit_tab_order(560));
        assert_eq!(tab_order_slot(TabMove::Earlier), 0);
        assert_eq!(tab_order_slot(TabMove::Later), 1);
    }
}
