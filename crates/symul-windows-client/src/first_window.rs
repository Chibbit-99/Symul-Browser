//! First native Windows browser window, based on the reviewed Views diagnostic.
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::{Chrome, TabId};

use super::{native_deck, native_window_lifetime as ownership};
use ownership::{BrowserTicket, Shutdown, WindowId, WindowLifetime};

// This candidate admits exactly one primary window. Its marker is issued
// by WindowLifetime; deck lookup must not reuse that positive marker.
const CONTENT_DECK_ID: i32 = 10_001;

struct Tab {
    id: TabId,
    ticket: BrowserTicket,
    view: BrowserView,
    browser_id: Option<i32>,
}

#[derive(Default)]
struct State {
    lifetime: WindowLifetime,
    tabs: Chrome,
    mounted: Vec<Tab>,
    owner: Option<WindowId>,
    closing: bool,
}

pub(crate) struct Session {
    state: RefCell<State>,
    completed: Cell<Option<Shutdown>>,
    close_sweep: Cell<bool>,
    destinations: [String; 2],
    browser_settings_size: usize,
    trial: RefCell<Option<super::Trial>>,
}

fn invariant() -> ! {
    eprintln!("Symul Windows candidate: native ownership invariant failed.");
    std::process::abort()
}

fn ui_thread() {
    if currently_on(ThreadId::UI) == 0 {
        invariant();
    }
}

impl Session {
    /// Snapshot of this session's single reducer-issued drain receipt. An
    /// initialized host may only consume it after returning to its loop owner.
    pub(crate) fn shutdown_receipt(&self) -> Option<Shutdown> {
        self.completed.get()
    }

    pub(crate) fn report_stopped(&self) -> std::io::Result<()> {
        if let Some(trial) = self.trial.borrow_mut().as_mut() {
            trial.stopped()?;
        }
        Ok(())
    }

    fn observe_drain(&self) {
        let receipt = {
            let mut state = self.state.borrow_mut();
            if state.owner.is_some() || !state.mounted.is_empty() {
                return;
            }
            state.lifetime.take_shutdown()
        };
        if let Some(receipt) = receipt {
            if self.shutdown_receipt().is_some() {
                invariant();
            }
            self.completed.set(Some(receipt));
            quit_message_loop();
        }
    }

    // Both callers are before browser-view attachment. The pinned CEF Views
    // API does not create the native browser until attachment; a pending or
    // bound view on/after that stack is never rolled back here.
    fn abort_unattached_tab(&self, id: TabId, ticket: BrowserTicket) {
        let mut state = self.state.borrow_mut();
        if !state.lifetime.browser_create_aborted(ticket) || !state.tabs.close_tab(id) {
            invariant();
        }
    }

    fn mount_one(
        self: &Rc<Self>,
        owner: WindowId,
        index: usize,
        deck: &Panel,
        layout: &BoxLayout,
        chrome: &Panel,
    ) -> Result<(), ()> {
        let (id, ticket) = {
            let mut state = self.state.borrow_mut();
            let id = state
                .tabs
                .open_tab(if index == 0 {
                    "First tab"
                } else {
                    "Second tab"
                })
                .ok_or(())?;
            let Some(ticket) = state.lifetime.reserve_browser(owner) else {
                if !state.tabs.close_tab(id) {
                    invariant();
                }
                return Err(());
            };
            (id, ticket)
        };
        let mut button_handler = ChooseTab::new(Rc::downgrade(self), id);
        let mut client = FirstTabClient::new(Rc::downgrade(self), id, ticket);
        let caption = CefString::from(if index == 0 {
            "First tab"
        } else {
            "Second tab"
        });
        let mut view_delegate = TabView::new();
        let Some(button) = label_button_create(Some(&mut button_handler), Some(&caption)) else {
            self.abort_unattached_tab(id, ticket);
            return Err(());
        };
        let Some(view) = browser_view_create(
            Some(&mut client),
            Some(&CefString::from(self.destinations[index].as_str())),
            Some(&BrowserSettings {
                size: self.browser_settings_size,
                ..BrowserSettings::default()
            }),
            None,
            None,
            Some(&mut view_delegate),
        ) else {
            self.abort_unattached_tab(id, ticket);
            return Err(());
        };
        // Attaching can synchronously deliver on_after_created. The slot and
        // exact ticket are already published, without a borrow across CEF.
        self.state.borrow_mut().mounted.push(Tab {
            id,
            ticket,
            view: view.clone(),
            browser_id: None,
        });
        chrome.add_child_view(Some(&mut View::from(&button)));
        native_deck::mount(deck, layout, &view);
        let native_id = view
            .browser()
            .filter(|browser| browser.is_valid() != 0)
            .map(|browser| browser.identifier())
            .unwrap_or_else(|| invariant());
        let state = self.state.borrow();
        if !state.lifetime.browser_is_bound(ticket, native_id)
            || !state
                .mounted
                .iter()
                .any(|tab| tab.ticket == ticket && tab.browser_id == Some(native_id))
        {
            invariant();
        }
        Ok(())
    }

    fn select(&self, id: TabId) {
        ui_thread();
        let views = {
            let mut state = self.state.borrow_mut();
            let Some(owner) = state.owner else {
                return;
            };
            if state.closing
                || !state.lifetime.is_usable(owner)
                || state.mounted.len() != 2
                || !state.mounted.iter().any(|tab| tab.id == id)
                || !state.mounted.iter().all(|tab| {
                    tab.ticket.belongs_to(owner)
                        && tab.browser_id.is_some_and(|browser_id| {
                            state.lifetime.browser_is_bound(tab.ticket, browser_id)
                        })
                })
                || !state.tabs.activate_tab(id)
            {
                return;
            }
            state
                .mounted
                .iter()
                .map(|tab| (tab.view.clone(), tab.id == id))
                .collect::<Vec<_>>()
        };
        for (view, _) in views.iter().filter(|(_, active)| !active) {
            View::from(view).set_visible(0);
        }
        if let Some((view, _)) = views.iter().find(|(_, active)| *active) {
            View::from(view).set_visible(1);
        }
    }

    fn exact_host(&self, owner: WindowId, ticket: BrowserTicket, id: i32) -> Option<BrowserHost> {
        let view = {
            let state = self.state.borrow();
            if state.owner != Some(owner)
                || state.closing
                || !ticket.belongs_to(owner)
                || !state.lifetime.browser_is_bound(ticket, id)
            {
                return None;
            }
            state
                .mounted
                .iter()
                .find(|tab| tab.ticket == ticket && tab.browser_id == Some(id))?
                .view
                .clone()
        };
        view.browser()
            .filter(|browser| browser.is_valid() != 0 && browser.identifier() == id)?
            .host()
    }

    fn close_allowed(&self, owner: WindowId) -> bool {
        ui_thread();
        // TryCloseBrowser can ask the same window to close synchronously.
        // The outer sweep, not another stack frame, owns this attempt.
        if self.close_sweep.replace(true) {
            return false;
        }
        let _sweep = CloseSweep(&self.close_sweep);
        let targets = {
            let state = self.state.borrow();
            if state.owner != Some(owner) || state.closing {
                return false;
            }
            state
                .mounted
                .iter()
                .map(|tab| Some((tab.ticket, tab.browser_id?)))
                .collect::<Option<Vec<_>>>()
        };
        let Some(targets) = targets else {
            return false;
        };
        let mut already_ready = Vec::with_capacity(targets.len());
        for &(ticket, id) in &targets {
            let Some(host) = self.exact_host(owner, ticket, id) else {
                return false;
            };
            // Do not short-circuit for a pending beforeunload confirmation.
            already_ready.push(host.try_close_browser() != 0);
        }
        // A first TryCloseBrowser can return false even after its synchronous
        // nested notification. Consult fresh exact hosts; never approve a
        // still-pending/canceled close or keep asking in an unbounded loop.
        targets
            .into_iter()
            .zip(already_ready)
            .all(|((ticket, id), ready)| {
                self.exact_host(owner, ticket, id)
                    .is_some_and(|host| ready || host.is_ready_to_be_closed() != 0)
            })
    }
}

struct CloseSweep<'a>(&'a Cell<bool>);

impl Drop for CloseSweep<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

wrap_app! {
    struct CandidateApp {
        session: Rc<Session>,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            if let Some(command_line) = command_line {
                command_line.append_switch(Some(&CefString::from("disable-background-networking")));
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(StartWindow::new(Rc::clone(&self.session)))
        }
    }
}

wrap_browser_process_handler! {
    struct StartWindow {
        session: Rc<Session>,
    }

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            ui_thread();
            let owner = {
                let mut state = self.session.state.borrow_mut();
                let owner = state.lifetime.reserve_primary().unwrap_or_else(|| invariant());
                state.owner = Some(owner);
                owner
            };
            let mut delegate = OwnedWindow::new(Rc::downgrade(&self.session), owner);
            if window_create_top_level(Some(&mut delegate)).is_none() {
                {
                    let mut state = self.session.state.borrow_mut();
                    if state.owner.take() != Some(owner) || !state.lifetime.window_create_aborted(owner) {
                        invariant();
                    }
                }
                self.session.observe_drain();
            }
        }
    }
}

wrap_window_delegate! {
    struct OwnedWindow {
        session: Weak<Session>,
        owner: WindowId,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 900, height: 600 }
        }
    }
    impl PanelDelegate {}
    impl WindowDelegate {
        fn window_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }

        fn on_window_created(&self, window: Option<&mut Window>) {
            ui_thread();
            let session = self.session.upgrade().unwrap_or_else(|| invariant());
            let window = window.unwrap_or_else(|| invariant());
            if window.is_valid() == 0 {
                invariant();
            }
            {
                let mut state = session.state.borrow_mut();
                if state.owner != Some(self.owner) || !state.lifetime.window_created(self.owner) {
                    invariant();
                }
            }
            let window_id = self.owner.native_view_id().unwrap_or_else(|| invariant());
            window.set_id(window_id);
            if window.id() != window_id {
                invariant();
            }
            window.set_title(Some(&CefString::from("Symul")));
            let install = || -> Result<TabId, ()> {
                let column = window.set_to_box_layout(Some(&BoxLayoutSettings {
                    horizontal: 0,
                    ..BoxLayoutSettings::default()
                })).ok_or(())?;
                let chrome = panel_create(None).ok_or(())?;
                chrome.set_to_box_layout(Some(&BoxLayoutSettings {
                    horizontal: 1,
                    ..BoxLayoutSettings::default()
                })).ok_or(())?;
                let deck = native_deck::build(CONTENT_DECK_ID).ok_or(())?;
                let deck_layout = native_deck::layout(&deck).ok_or(())?;
                window.add_child_view(Some(&mut View::from(&chrome)));
                let mut deck_view = View::from(&deck);
                window.add_child_view(Some(&mut deck_view));
                column.set_flex_for_view(Some(&mut deck_view), 1);
                session.mount_one(self.owner, 0, &deck, &deck_layout, &chrome)?;
                session.mount_one(self.owner, 1, &deck, &deck_layout, &chrome)?;
                let mut state = session.state.borrow_mut();
                if !state.lifetime.window_installed(self.owner) {
                    return Err(());
                }
                state.mounted.first().map(|tab| tab.id).ok_or(())
            };
            match install() {
                Ok(id) => {
                    session.select(id);
                    window.show();
                    if let Some(trial) = session.trial.borrow_mut().as_mut()
                        && let Err(error) = trial.ready()
                    {
                        eprintln!("Symul Windows readiness: {error}");
                    }
                }
                Err(()) => {
                    if !session.state.borrow_mut().lifetime.window_install_failed(self.owner) {
                        invariant();
                    }
                    let mut cleanup = CloseFailed::new(window.clone());
                    if post_task(ThreadId::UI, Some(&mut cleanup)) == 0 {
                        invariant();
                    }
                }
            }
        }

        fn can_resize(&self, _window: Option<&mut Window>) -> i32 { 1 }

        fn can_close(&self, window: Option<&mut Window>) -> i32 {
            let Some(window) = window else { return 0; };
            if window.is_valid() == 0 || Some(window.id()) != self.owner.native_view_id() {
                return 0;
            }
            i32::from(self.session.upgrade().is_some_and(|session| session.close_allowed(self.owner)))
        }

        fn on_window_closing(&self, window: Option<&mut Window>) {
            ui_thread();
            let session = self.session.upgrade().unwrap_or_else(|| invariant());
            let window = window.unwrap_or_else(|| invariant());
            if window.is_valid() == 0 || Some(window.id()) != self.owner.native_view_id() {
                invariant();
            }
            let mut state = session.state.borrow_mut();
            if state.owner != Some(self.owner) {
                invariant();
            }
            // CEF accepted the host close. A failed CanClose probe (including
            // canceling beforeunload) never makes selection stay disabled.
            state.closing = true;
        }

        fn on_window_destroyed(&self, _window: Option<&mut Window>) {
            ui_thread();
            let session = self.session.upgrade().unwrap_or_else(|| invariant());
            {
                // Widget queries are not safe after CEF destroyed its native
                // widget. This delegate is bound to one reserved owner only.
                let mut state = session.state.borrow_mut();
                if state.owner.take() != Some(self.owner) || !state.lifetime.window_destroyed(self.owner) {
                    invariant();
                }
                state.closing = true;
            }
            session.observe_drain();
        }
    }
}

wrap_task! {
    struct CloseFailed { window: Window, }
    impl Task {
        fn execute(&self) { self.window.close(); }
    }
}

wrap_button_delegate! {
    struct ChooseTab { session: Weak<Session>, id: TabId, }
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 110, height: 32 }
        }
    }
    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(session), Some(window)) =
                (self.session.upgrade(), button.and_then(|button| button.window()))
            {
                let expected = session.state.borrow().owner.and_then(WindowId::native_view_id);
                if Some(window.id()) == expected {
                    session.select(self.id);
                }
            }
        }
    }
}

wrap_browser_view_delegate! {
    struct TabView {}
    impl ViewDelegate {}
    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }
    }
}

wrap_client! {
    struct FirstTabClient { session: Weak<Session>, id: TabId, ticket: BrowserTicket, }
    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(FirstTabLife::new(self.session.clone(), self.id, self.ticket))
        }
    }
}

wrap_life_span_handler! {
    struct FirstTabLife { session: Weak<Session>, id: TabId, ticket: BrowserTicket, }
    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            _target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 { 1 }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            ui_thread();
            let session = self.session.upgrade().unwrap_or_else(|| invariant());
            let native_id = browser
                .filter(|browser| browser.is_valid() != 0)
                .map(|browser| browser.identifier())
                .unwrap_or_else(|| invariant());
            let mut state = session.state.borrow_mut();
            if native_id <= 0 || !state.lifetime.browser_created(self.ticket, native_id) {
                invariant();
            }
            let tab = state.mounted.iter_mut()
                .find(|tab| tab.id == self.id && tab.ticket == self.ticket && tab.browser_id.is_none())
                .unwrap_or_else(|| invariant());
            tab.browser_id = Some(native_id);
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            ui_thread();
            let session = self.session.upgrade().unwrap_or_else(|| invariant());
            let native_id = browser.map(|browser| browser.identifier()).unwrap_or_else(|| invariant());
            let retired = {
                let mut state = session.state.borrow_mut();
                if !state.lifetime.browser_closed(self.ticket, native_id) {
                    invariant();
                }
                let position = state.mounted.iter().position(|tab| {
                    tab.id == self.id && tab.ticket == self.ticket && tab.browser_id == Some(native_id)
                }).unwrap_or_else(|| invariant());
                if !state.tabs.close_tab(self.id) {
                    invariant();
                }
                state.mounted.remove(position)
            };
            drop(retired);
            session.observe_drain();
        }
    }
}

pub(crate) fn create_app(
    destinations: [String; 2],
    browser_settings_size: usize,
    trial: Option<super::Trial>,
) -> (App, Rc<Session>) {
    let session = Rc::new(Session {
        state: RefCell::new(State::default()),
        completed: Cell::new(None),
        close_sweep: Cell::new(false),
        destinations,
        browser_settings_size,
        trial: RefCell::new(trial),
    });
    let app = CandidateApp::new(Rc::clone(&session));
    (app, session)
}
