//! Live Linux tab views driven by the renderer-independent Chrome model.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::{Chrome, FocusRequest, SwitcherKey, TabId};

use super::{
    APP_NAME, PageClient, PageViewStyle,
    appearance::ChromeAppearance,
    navigation,
    tab_switcher::{self, Picker},
};

const MAX_TABS: usize = 2;
const TAB_STRIP: i32 = 110;
const CONTENT_DECK: i32 = 111;
const NEW_TAB: i32 = 112;
const CYCLE_TAB: i32 = 113;
const CLOSE_TAB: i32 = 114;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TabClose {
    Requested,
    Ready,
}

struct LiveView {
    id: TabId,
    view: BrowserView,
    button: LabelButton,
}

#[derive(Default)]
pub(super) struct Tabs {
    appearance: ChromeAppearance,
    model: RefCell<Chrome>,
    picker: RefCell<Option<Picker>>,
    views: RefCell<Vec<LiveView>>,
    browsers: RefCell<HashSet<TabId>>,
    tab_closes: RefCell<HashMap<TabId, TabClose>>,
    destroyed: Cell<bool>,
}

impl Tabs {
    pub(super) fn install(self: &Rc<Self>, window: &Window, initial_address: &str) -> Option<()> {
        let navigation = navigation::toolbar(window)?;
        let strip = panel_create(None)?;
        strip.set_id(TAB_STRIP);
        strip.set_to_box_layout(Some(&BoxLayoutSettings {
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
        let picker = Picker::build(Rc::downgrade(self), MAX_TABS)?;
        let deck = panel_create(None)?;
        deck.set_id(CONTENT_DECK);
        deck.set_to_fill_layout()?;

        let column = window.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        window.add_child_view(Some(&mut View::from(&navigation)));
        window.add_child_view(Some(&mut View::from(&strip)));
        picker.attach(window, &strip);
        *self.picker.borrow_mut() = Some(picker);
        let mut deck_view = View::from(&deck);
        window.add_child_view(Some(&mut deck_view));
        column.set_flex_for_view(Some(&mut deck_view), 1);
        window.set_accelerator(NEW_TAB, 84, 0, 1, 0, 1);
        window.set_accelerator(CYCLE_TAB, 9, 0, 1, 0, 1);
        window.set_accelerator(CLOSE_TAB, 87, 0, 1, 0, 1);

        self.open(window, initial_address)
    }

    pub(super) fn on_accelerator(self: &Rc<Self>, window: &Window, command: i32) -> bool {
        match command {
            tab_switcher::TOGGLE => {
                self.toggle_switcher(window);
                true
            }
            NEW_TAB => {
                if let Ok(address) = symul::launch::destination([] as [&str; 0]) {
                    let _ = self.open(window, &address);
                }
                true
            }
            CLOSE_TAB => {
                self.dismiss_switcher(window);
                self.request_tab_close(window);
                true
            }
            CYCLE_TAB => {
                let alternate = {
                    let model = self.model.borrow();
                    let strip = model.view(u32::MAX);
                    strip
                        .visible_tabs
                        .iter()
                        .find(|tab| Some(tab.id()) != strip.active)
                        .map(symul_chrome::Tab::id)
                };
                if let Some(alternate) = alternate {
                    self.activate(window, alternate);
                }
                true
            }
            _ => false,
        }
    }

    fn open(self: &Rc<Self>, window: &Window, address: &str) -> Option<()> {
        if self.destroyed.get()
            || self.views.borrow().len() >= MAX_TABS
            || self.browsers.borrow().len() >= MAX_TABS
        {
            return None;
        }
        let strip = window.view_for_id(TAB_STRIP)?.as_panel()?;
        let deck = window.view_for_id(CONTENT_DECK)?.as_panel()?;
        let id = self.model.borrow_mut().open_tab("")?;
        let mut button_delegate = TabButton::new(Rc::downgrade(self), id);
        let button = label_button_create(
            Some(&mut button_delegate),
            Some(&CefString::from("Untitled tab")),
        );
        let mut client = PageClient::new(Rc::downgrade(self), id);
        let mut view_delegate = PageViewStyle::new();
        let view = button.as_ref().and_then(|_| {
            browser_view_create(
                Some(&mut client),
                Some(&CefString::from(address)),
                Some(&BrowserSettings::default()),
                None,
                None,
                Some(&mut view_delegate),
            )
        });
        let (Some(button), Some(view)) = (button, view) else {
            self.model.borrow_mut().close_tab(id);
            return None;
        };
        self.views.borrow_mut().push(LiveView {
            id,
            button: button.clone(),
            view: view.clone(),
        });
        strip.add_child_view(Some(&mut View::from(&button)));
        deck.add_child_view(Some(&mut View::from(&view)));
        self.present(window, true);
        Some(())
    }

    fn activate(&self, window: &Window, id: TabId) {
        if self.destroyed.get() {
            return;
        }
        let activated = self.model.borrow_mut().activate_tab(id);
        if activated {
            self.present(window, true);
        }
    }

    pub(super) fn toggle_switcher(&self, window: &Window) {
        if self.destroyed.get() {
            return;
        }
        let Some(picker) = self.picker.borrow().clone() else {
            return;
        };
        if self.model.borrow().switcher_view().is_some() {
            self.switcher_key(window, SwitcherKey::Cancel);
            return;
        }
        self.model.borrow_mut().open_switcher();
        picker.reset_query();
        self.render_switcher(window);
        let focus = self.model.borrow_mut().take_focus_request();
        if focus == Some(FocusRequest::SwitcherSearch) {
            picker.focus_search();
        }
    }

    pub(super) fn update_switcher_query(&self, window: &Window, query: &str) {
        let changed = {
            let mut model = self.model.borrow_mut();
            model
                .switcher_view()
                .is_some_and(|view| view.query != query)
                && model.set_switcher_query(query)
        };
        if changed {
            self.render_switcher(window);
        }
    }

    pub(super) fn switcher_key(&self, window: &Window, key: SwitcherKey) -> bool {
        if !matches!(
            key,
            SwitcherKey::Previous | SwitcherKey::Next | SwitcherKey::Confirm | SwitcherKey::Cancel
        ) {
            return false;
        }
        let handled = {
            let mut model = self.model.borrow_mut();
            if model.switcher_view().is_none() {
                return false;
            }
            model.switcher_key(key)
        };
        if handled {
            if matches!(key, SwitcherKey::Confirm | SwitcherKey::Cancel) {
                self.present(window, true);
            } else {
                self.render_switcher(window);
            }
        }
        // Absorb picker keys even with no matches, without navigating the page.
        true
    }

    pub(super) fn choose_switcher_result(&self, window: &Window, id: TabId) {
        let valid = self
            .model
            .borrow()
            .switcher_view()
            .is_some_and(|view| view.results.iter().any(|tab| tab.id() == id));
        if valid {
            self.activate(window, id);
        }
    }

    fn dismiss_switcher(&self, window: &Window) {
        let closed = {
            let mut model = self.model.borrow_mut();
            let closed = model.switcher_key(SwitcherKey::Cancel);
            if closed {
                let _ = model.take_focus_request();
            }
            closed
        };
        if closed {
            self.render_switcher(window);
        }
    }

    fn render_switcher(&self, window: &Window) {
        let picker = self.picker.borrow().clone();
        if let Some(picker) = picker {
            let projection = tab_switcher::project(&self.model.borrow());
            picker.render(window, &projection, self.appearance);
        }
    }

    fn request_tab_close(&self, window: &Window) {
        let Some(id) = self.model.borrow().view(u32::MAX).active else {
            return;
        };
        let (live_tabs, host) = {
            let tabs = self.views.borrow();
            let host = tabs
                .iter()
                .find(|tab| tab.id == id)
                .and_then(|tab| tab.view.browser())
                .and_then(|browser| browser.host());
            (tabs.len(), host)
        };
        if live_tabs == 1 {
            // The last tab follows the usual window-close path, including
            // any beforeunload dialog and the existing CEF shutdown gate.
            window.close();
        } else if let Some(host) = host {
            let previous = self.tab_closes.borrow().get(&id).copied();
            if previous != Some(TabClose::Ready) {
                self.tab_closes.borrow_mut().insert(id, TabClose::Requested);
                // A cancelled beforeunload never calls DoClose. It is safe
                // to repeat this normal request if the user presses Ctrl+W again.
                host.close_browser(0);
            }
        }
    }

    /// An Alloy DoClose is the browser's permission to continue after
    /// beforeunload. Default handling would close the entire native window.
    pub(super) fn allow_tab_teardown(self: &Rc<Self>, id: TabId) -> bool {
        let previous = self.tab_closes.borrow().get(&id).copied();
        match previous {
            Some(TabClose::Ready) => true,
            Some(TabClose::Requested) => {
                self.tab_closes.borrow_mut().insert(id, TabClose::Ready);
                let mut task = FinishTabClose::new(Rc::downgrade(self), id);
                if post_task(ThreadId::UI, Some(&mut task)) != 0 {
                    true
                } else {
                    // If the UI thread is shutting down, let CEF take its
                    // standard close path rather than leaving a partial close.
                    self.tab_closes.borrow_mut().remove(&id);
                    false
                }
            }
            None => false,
        }
    }

    fn finish_tab_close(&self, id: TabId) {
        if self.destroyed.get() || self.tab_closes.borrow().get(&id) != Some(&TabClose::Ready) {
            return;
        }
        let window = self
            .views
            .borrow()
            .iter()
            .find(|tab| tab.id == id)
            .and_then(|tab| tab.view.window());
        let Some(window) = window else { return };
        let strip = window
            .view_for_id(TAB_STRIP)
            .and_then(|view| view.as_panel());
        let deck = window
            .view_for_id(CONTENT_DECK)
            .and_then(|view| view.as_panel());
        let (Some(strip), Some(deck)) = (strip, deck) else {
            // An already dismantling native layout must finish via its host.
            window.close();
            return;
        };
        let tab = {
            let mut views = self.views.borrow_mut();
            let Some(index) = views.iter().position(|tab| tab.id == id) else {
                return;
            };
            views.remove(index)
        };
        self.model.borrow_mut().close_tab(id);
        tab.view.set_id(0);
        tab.view.set_visible(0);
        strip.remove_child_view(Some(&mut View::from(&tab.button)));
        deck.remove_child_view(Some(&mut View::from(&tab.view)));
        self.present(&window, true);
        // Dropping the detached BrowserView releases its native host and CEF
        // then reports OnBeforeClose. Do not destroy it on the DoClose stack.
        drop(tab);
    }

    pub(super) fn is_active(&self, id: TabId) -> bool {
        self.model.borrow().view(u32::MAX).active == Some(id)
    }

    pub(super) fn title_changed(&self, id: TabId, title: &str, window: Option<&Window>) {
        let title: String = title
            .chars()
            .filter(|ch| !ch.is_control())
            .take(120)
            .collect();
        let updated = self.model.borrow_mut().set_title(id, &title);
        if updated
            && let Some(window) = window
            && !self.destroyed.get()
        {
            self.update_labels(window);
        }
    }

    pub(super) fn browser_created(&self, id: TabId) {
        self.browsers.borrow_mut().insert(id);
    }

    pub(super) fn browser_closed(&self, id: TabId, window: Option<&Window>) -> bool {
        let tab_teardown = self.tab_closes.borrow_mut().remove(&id) == Some(TabClose::Ready);
        self.browsers.borrow_mut().remove(&id);
        self.model.borrow_mut().close_tab(id);
        let removed = {
            let mut views = self.views.borrow_mut();
            views
                .iter()
                .position(|tab| tab.id == id)
                .map(|index| views.remove(index))
        };
        drop(removed);
        let empty = self.browsers.borrow().is_empty() && self.views.borrow().is_empty();
        if !empty
            && !tab_teardown
            && !self.destroyed.get()
            && let Some(window) = window
        {
            self.present(window, false);
        }
        empty
    }

    pub(super) fn can_close_window(&self) -> bool {
        // A genuine host-window close supersedes every individual-tab intent.
        // Any already queued tab tasks will see that their intent is gone.
        self.tab_closes.borrow_mut().clear();
        let hosts: Vec<_> = self
            .views
            .borrow()
            .iter()
            .filter_map(|tab| tab.view.browser()?.host())
            .collect();
        // Each browser may initiate asynchronous beforeunload handling. Do not
        // short-circuit or tear down the window while any of them still refuses.
        let mut ready = true;
        for host in hosts {
            ready &= host.try_close_browser() != 0;
        }
        ready
    }

    pub(super) fn window_destroyed(&self) -> bool {
        self.destroyed.set(true);
        self.tab_closes.borrow_mut().clear();
        let picker = self.picker.borrow_mut().take();
        drop(picker);
        let views = std::mem::take(&mut *self.views.borrow_mut());
        drop(views);
        self.browsers.borrow().is_empty()
    }

    pub(super) fn present(&self, window: &Window, focus: bool) {
        let active = self.model.borrow().view(u32::MAX).active;
        let views: Vec<_> = self
            .views
            .borrow()
            .iter()
            .map(|tab| (tab.id, tab.view.clone()))
            .collect();
        for (id, view) in &views {
            if Some(*id) != active {
                view.set_id(0);
                view.set_visible(0);
            }
        }
        if let Some((_, view)) = views.iter().find(|(id, _)| Some(*id) == active) {
            view.set_id(navigation::ACTIVE_VIEW_ID);
            view.set_visible(1);
        }
        self.update_labels(window);
        navigation::synchronize(window);
        if focus {
            let request = self.model.borrow_mut().take_focus_request();
            match request {
                Some(FocusRequest::Address) => {
                    navigation::focus_address(window);
                }
                Some(FocusRequest::Page(id)) => {
                    if let Some((_, view)) = views.iter().find(|(tab, _)| *tab == id) {
                        view.request_focus();
                    }
                }
                Some(FocusRequest::TabSummary) => {
                    let picker = self.picker.borrow().clone();
                    if let Some(picker) = picker {
                        picker.focus_summary();
                    }
                }
                _ => {}
            }
        }
    }

    fn update_labels(&self, window: &Window) {
        let (active, caption, labels) = {
            let model = self.model.borrow();
            let strip = model.view(u32::MAX);
            let caption = strip.active.map_or_else(
                || APP_NAME.to_owned(),
                |_| format!("{APP_NAME} | {}", strip.active_title),
            );
            let labels: Vec<_> = strip
                .visible_tabs
                .iter()
                .map(|tab| {
                    let text: String = tab.title().chars().take(28).collect();
                    let marker = if Some(tab.id()) == strip.active {
                        "◆ "
                    } else {
                        ""
                    };
                    (tab.id(), format!("{marker}{text}"))
                })
                .collect();
            (strip.active, caption, labels)
        };
        window.set_title(Some(&CefString::from(caption.as_str())));
        let tab_strip = window
            .view_for_id(TAB_STRIP)
            .and_then(|view| view.as_panel());
        if let Some(tab_strip) = tab_strip {
            self.appearance.apply_tab_strip(&tab_strip);
        }
        let buttons: Vec<_> = self
            .views
            .borrow()
            .iter()
            .map(|tab| (tab.id, tab.button.clone()))
            .collect();
        for (id, button) in buttons {
            if let Some((_, label)) = labels.iter().find(|(tab, _)| *tab == id) {
                button.set_text(Some(&CefString::from(label.as_str())));
                button.set_accessible_name(Some(&CefString::from(label.as_str())));
                self.appearance.apply_tab(&button, Some(id) == active);
            }
        }
        self.render_switcher(window);
    }
}

wrap_button_delegate! {
    struct TabButton {
        tabs: Weak<Tabs>,
        id: TabId,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 174, height: 30 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(window)) =
                (self.tabs.upgrade(), button.and_then(|button| button.window()))
            {
                tabs.activate(&window, self.id);
            }
        }
    }
}

wrap_task! {
    struct FinishTabClose {
        tabs: Weak<Tabs>,
        id: TabId,
    }

    impl Task {
        fn execute(&self) {
            if let Some(tabs) = self.tabs.upgrade() {
                tabs.finish_tab_close(self.id);
            }
        }
    }
}
