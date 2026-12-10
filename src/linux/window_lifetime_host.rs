//! UI-thread adapter for ordinary host windows and their exact close receipts.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
};

use cef::*;
use symul::launch::NewTabPage;
use url::Url;

#[cfg(target_os = "linux")]
use super::bookmark_save_panel::{
    Flow as BookmarkCreateFlow, Selection as BookmarkCreateSelection,
};
use super::{
    HostWindow, Tabs,
    bookmark_startup::BookmarkPreview,
    tabs::PageWindowSource,
    trial::Trial,
    window_lifetime::{BrowserTicket, Shutdown, WindowId, WindowLifetime},
};

pub(super) type OwnedWindows = RefCell<BTreeMap<WindowId, Rc<Tabs>>>;

pub(super) struct ProcessLifetime {
    state: RefCell<WindowLifetime>,
    // The run loop owns this registry. Each Tabs strongly owns its WindowOwner
    // and hence the ProcessLifetime; keep only a weak link in the other direction.
    owned: Weak<OwnedWindows>,
    pending_primary_home: Cell<Option<Url>>,
    pending_primary_bookmarks: Cell<Option<BookmarkPreview>>,
    #[cfg(target_os = "linux")]
    pending_primary_bookmark_create: Cell<Option<BookmarkCreateSelection>>,
    pending_error: Cell<Option<&'static str>>,
    trial: Option<Rc<Trial>>,
    finished: Cell<bool>,
}

impl ProcessLifetime {
    pub(super) fn new(
        owned: &Rc<OwnedWindows>,
        primary_home: Option<Url>,
        primary_bookmarks: Option<BookmarkPreview>,
        #[cfg(target_os = "linux")] primary_bookmark_create: Option<BookmarkCreateSelection>,
        trial: Option<Rc<Trial>>,
    ) -> Self {
        Self {
            state: RefCell::default(),
            owned: Rc::downgrade(owned),
            pending_primary_home: Cell::new(primary_home),
            pending_primary_bookmarks: Cell::new(primary_bookmarks),
            #[cfg(target_os = "linux")]
            pending_primary_bookmark_create: Cell::new(primary_bookmark_create),
            pending_error: Cell::default(),
            trial,
            finished: Cell::default(),
        }
    }

    fn owned(&self) -> Rc<OwnedWindows> {
        self.owned
            .upgrade()
            .unwrap_or_else(|| inconsistent("the application lost its tab owner registry"))
    }

    fn pinned_tabs(&self, id: WindowId) -> Option<Rc<Tabs>> {
        self.owned().borrow().get(&id).cloned()
    }

    fn open_normal_window(self: &Rc<Self>, source: WindowId, browser_id: i32) {
        let id = self
            .state
            .borrow_mut()
            .reserve_normal_window(source, browser_id);
        let Some(id) = id else {
            return;
        };
        let owner = self.make_owner(id, OwnerKind::Secondary);
        let tabs = owner.pin_fresh_tabs();
        let mut delegate = HostWindow::new(
            symul::launch::start_page().to_owned(),
            Rc::clone(&owner),
            tabs,
        );
        if window_create_top_level(Some(&mut delegate)).is_none() {
            owner.create_aborted();
        }
    }

    pub(super) fn primary(self: &Rc<Self>) -> Rc<WindowOwner> {
        let Some(id) = self.state.borrow_mut().reserve_primary() else {
            inconsistent("could not reserve the primary window");
        };
        self.make_owner(id, OwnerKind::Primary)
    }

    fn make_owner(self: &Rc<Self>, id: WindowId, kind: OwnerKind) -> Rc<WindowOwner> {
        let Some(marker) = id.native_view_id() else {
            inconsistent("a reserved window has no native identity");
        };
        Rc::new(WindowOwner {
            process: Rc::clone(self),
            id,
            marker,
            kind,
            home_override: RefCell::new(if kind == OwnerKind::Primary {
                self.pending_primary_home.take()
            } else {
                None
            }),
            new_tab_choice: Cell::new(NewTabPage::Guide),
            bookmark_preview: if kind == OwnerKind::Primary {
                self.pending_primary_bookmarks.take()
            } else {
                None
            },
            #[cfg(target_os = "linux")]
            bookmark_create: if kind == OwnerKind::Primary {
                self.pending_primary_bookmark_create
                    .take()
                    .map(|selection| BookmarkCreateFlow::new(id, selection))
            } else {
                None
            },
            destroying: Cell::new(false),
            queued_open: Cell::new(false),
        })
    }

    pub(super) fn finished(&self) -> bool {
        self.finished.get()
    }

    pub(super) fn error(&self) -> Option<&'static str> {
        self.pending_error.get()
    }

    fn maybe_quit(&self) {
        let receipt = self.state.borrow_mut().take_shutdown();
        if let Some(receipt) = receipt {
            if !self.owned().borrow().is_empty() {
                inconsistent("the lifetime ended before its tabs were released");
            }
            if receipt == Shutdown::StartupFailed && self.pending_error.get().is_none() {
                self.pending_error
                    .set(Some("The first window did not become ready"));
            }
            self.finished.set(true);
            quit_message_loop();
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum OwnerKind {
    Primary,
    Secondary,
    #[cfg(test)]
    FixtureSecondary,
}

impl OwnerKind {
    const fn is_normal(self) -> bool {
        matches!(self, Self::Primary | Self::Secondary)
    }
}

/// The native window delegate and Tabs share this owner, but it retains neither
/// of them nor any native Window/Browser handles.
pub(super) struct WindowOwner {
    process: Rc<ProcessLifetime>,
    id: WindowId,
    marker: i32,
    kind: OwnerKind,
    home_override: RefCell<Option<Url>>,
    new_tab_choice: Cell<NewTabPage>,
    bookmark_preview: Option<BookmarkPreview>,
    #[cfg(target_os = "linux")]
    bookmark_create: Option<BookmarkCreateFlow>,
    destroying: Cell<bool>,
    queued_open: Cell<bool>,
}

impl WindowOwner {
    pub(super) fn is_normal(&self) -> bool {
        self.kind.is_normal()
    }

    pub(super) fn pin_fresh_tabs(self: &Rc<Self>) -> Rc<Tabs> {
        let tabs = Rc::new(Tabs::default());
        tabs.bind_window_owner(Rc::clone(self));
        let old = self
            .process
            .owned()
            .borrow_mut()
            .insert(self.id, Rc::clone(&tabs));
        if old.is_some() {
            inconsistent("tabs were already registered to the native window");
        }
        tabs
    }

    fn release_drained_tabs(&self) {
        if self.process.state.borrow().retains_window(self.id) {
            return;
        }
        // Explicit separate statement: destruction must not run Drop callbacks
        // while the app registry or lifetime reducer is mutably borrowed.
        let tabs = self.process.owned().borrow_mut().remove(&self.id);
        drop(tabs);
    }

    pub(super) fn home_for(&self, window: &Window) -> Option<String> {
        if !self.owns(window) || self.destroying.get() || window.is_closed() != 0 {
            return None;
        }
        let value = self.home_override.try_borrow().ok()?;
        Some(value.as_ref().map_or_else(
            || symul::launch::start_page().to_owned(),
            |address| address.as_str().to_owned(),
        ))
    }

    pub(super) fn set_session_home(&self, window: &Window, destination: Option<Url>) -> bool {
        if !self.is_normal()
            || !self.owns(window)
            || self.destroying.get()
            || window.is_active() == 0
            || window.is_closed() != 0
        {
            return false;
        }
        let Ok(mut value) = self.home_override.try_borrow_mut() else {
            return false;
        };
        *value = destination;
        true
    }

    pub(super) fn new_tab_page(&self, window: &Window) -> Option<NewTabPage> {
        (self.is_normal()
            && self.owns(window)
            && !self.destroying.get()
            && window.is_active() != 0
            && window.is_closed() == 0)
            .then(|| self.new_tab_choice.get())
    }

    pub(super) fn toggle_new_tab_page(&self, window: &Window, before: NewTabPage) -> bool {
        if self.new_tab_page(window) != Some(before) {
            return false;
        }
        self.new_tab_choice.set(before.toggled());
        true
    }

    pub(super) fn focus_timer_key(&self, window: &Window) -> Option<WindowId> {
        (self.is_normal()
            && self.owns(window)
            && !self.destroying.get()
            && window.is_closed() == 0
            && window.is_active() != 0)
            .then_some(self.id)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn bookmark_create_for(
        &self,
        window: &Window,
    ) -> Option<(WindowId, &BookmarkCreateFlow)> {
        if self.kind != OwnerKind::Primary
            || self.bookmark_preview.is_some()
            || !self.owns(window)
            || self.destroying.get()
            || window.is_active() == 0
            || window.is_closed() != 0
        {
            return None;
        }
        Some((self.id, self.bookmark_create.as_ref()?))
    }

    /// Revocation needs no focused window but is limited to the same owner.
    #[cfg(target_os = "linux")]
    pub(super) fn revoke_bookmark_create(&self, window: &Window) {
        if self.owns(window)
            && let Some(flow) = &self.bookmark_create
        {
            flow.revoke();
        }
    }

    pub(super) fn bookmark_preview_for(&self, window: &Window) -> Option<&BookmarkPreview> {
        if self.kind != OwnerKind::Primary
            || !self.owns(window)
            || self.destroying.get()
            || window.is_closed() != 0
            || window.is_active() == 0
        {
            return None;
        }
        self.bookmark_preview.as_ref()
    }

    pub(super) fn can_request_normal_window(&self, window: &Window, browser_id: i32) -> bool {
        self.owns(window)
            && !self.destroying.get()
            && !self.queued_open.get()
            && window.is_closed() == 0
            && window.is_active() != 0
            && self
                .process
                .state
                .borrow()
                .can_reserve_normal_window(self.id, browser_id)
    }

    pub(super) fn request_normal_window(self: &Rc<Self>, window: &Window, browser_id: i32) {
        self.queue_normal_window(window, browser_id, None);
    }

    pub(super) fn request_normal_window_from_page(
        self: &Rc<Self>,
        window: &Window,
        browser_id: i32,
        source: PageWindowSource,
    ) {
        self.queue_normal_window(window, browser_id, Some(source));
    }

    fn queue_normal_window(
        self: &Rc<Self>,
        window: &Window,
        browser_id: i32,
        page: Option<PageWindowSource>,
    ) {
        if !self.can_request_normal_window(window, browser_id) {
            return;
        }
        self.queued_open.set(true);
        let mut task = OpenNormalWindow::new(Rc::downgrade(self), browser_id, page);
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            self.queued_open.set(false);
        }
    }

    fn handle_normal_window_request(&self, browser_id: i32, page: Option<PageWindowSource>) {
        if !self.queued_open.replace(false) {
            return;
        }
        let Some(tabs) = self.process.pinned_tabs(self.id) else {
            return;
        };
        let Some((window, current)) = tabs.normal_window_source() else {
            return;
        };
        if current == browser_id
            && page.is_none_or(|source| tabs.keeps_page_window_source(&window, source))
            && self.can_request_normal_window(&window, browser_id)
        {
            self.process.open_normal_window(self.id, browser_id);
        }
    }

    #[cfg(test)]
    pub(super) fn fixture_id(&self) -> WindowId {
        self.id
    }

    #[cfg(test)]
    pub(super) fn fixture_secondary(&self) -> Option<Rc<Self>> {
        let id = self.process.state.borrow_mut().reserve_secondary(self.id)?;
        Some(self.process.make_owner(id, OwnerKind::FixtureSecondary))
    }

    #[cfg(test)]
    pub(super) fn fixture_context_reservation(
        self: &Rc<Self>,
        window: &Window,
        browser: &Browser,
    ) -> Option<Rc<Self>> {
        let browser_id = browser.identifier();
        if self.kind != OwnerKind::Primary || !self.can_request_normal_window(window, browser_id) {
            return None;
        }
        let id = self
            .process
            .state
            .borrow_mut()
            .reserve_normal_window(self.id, browser_id)?;
        Some(self.process.make_owner(id, OwnerKind::FixtureSecondary))
    }

    #[cfg(test)]
    pub(super) fn fixture_context_is_reserved(&self) -> bool {
        self.kind == OwnerKind::FixtureSecondary
            && self
                .process
                .state
                .borrow()
                .is_reserved_for_context_fixture(self.id)
    }

    #[cfg(test)]
    pub(super) fn fixture_context_route(&self, reserved: &Self, browser: &Browser) -> bool {
        self.kind == OwnerKind::Primary
            && self.id != reserved.id
            && Rc::ptr_eq(&self.process, &reserved.process)
            && !self.destroying.get()
            && reserved.fixture_context_is_reserved()
            && self.process.pinned_tabs(reserved.id).is_none()
            && self.fixture_context_source(browser).is_some()
    }

    #[cfg(test)]
    pub(super) fn fixture_context_cancelled(
        &self,
        reservation: WindowId,
        browser: &Browser,
    ) -> Option<Window> {
        if self.id == reservation
            || self.process.state.borrow().retains_window(reservation)
            || self.process.pinned_tabs(reservation).is_some()
        {
            return None;
        }
        let window = self.fixture_context_source(browser)?;
        self.can_request_normal_window(&window, browser.identifier())
            .then_some(window)
    }

    #[cfg(test)]
    fn fixture_context_source(&self, browser: &Browser) -> Option<Window> {
        let tabs = self.process.pinned_tabs(self.id)?;
        let (window, id) = tabs.normal_window_source()?;
        let mut mounted = tabs.owned_page_audio_browser(&window)?;
        (browser.is_valid() != 0
            && id == browser.identifier()
            && browser.is_same(Some(&mut mounted)) != 0
            && self.owns(&window))
        .then_some(window)
    }

    pub(super) fn created(&self, window: &Window) {
        if currently_on(ThreadId::UI) == 0
            || window.is_valid() == 0
            || !self.process.state.borrow_mut().window_created(self.id)
        {
            inconsistent("unexpected native window creation");
        }
        // Keep an opaque marker, not a Window that retains its own delegate.
        window.set_id(self.marker);
        if !self.owns(window) {
            inconsistent("could not mark the primary native window");
        }
    }

    pub(super) fn owns(&self, window: &Window) -> bool {
        currently_on(ThreadId::UI) != 0
            && window.is_valid() != 0
            && window.id() == self.marker
            && self.process.state.borrow().retains_window(self.id)
    }

    pub(super) fn create_aborted(&self) {
        if !self
            .process
            .state
            .borrow_mut()
            .window_create_aborted(self.id)
        {
            inconsistent("native window creation failed after registering a window");
        }
        if self.kind == OwnerKind::Primary {
            self.process
                .pending_error
                .set(Some("Could not create the main window"));
        }
        self.release_drained_tabs();
        self.process.maybe_quit();
    }

    pub(super) fn installed(&self) -> bool {
        let installed = self.process.state.borrow_mut().window_installed(self.id);
        #[cfg(test)]
        if installed {
            super::window_lifetime_fixture::window_installed(self.id);
        }
        installed
    }

    pub(super) fn report_trial_ready(&self) {
        if let Some(trial) = &self.process.trial
            && self.kind == OwnerKind::Primary
            && self.process.state.borrow().primary_is_ready()
            && trial.ready().is_err()
        {
            self.process.pending_error.set(Some(
                "Could not confirm the trial profile or report browser readiness",
            ));
        }
    }

    pub(super) fn install_failed(&self, message: &'static str) {
        if !self
            .process
            .state
            .borrow_mut()
            .window_install_failed(self.id)
        {
            inconsistent("could not record native window installation failure");
        }
        if self.kind == OwnerKind::Primary {
            self.process.pending_error.set(Some(message));
        }
    }

    pub(super) fn begin_destroy(&self, window: &Window) -> bool {
        if self.destroying.get() {
            return false;
        }
        if !self.owns(window) {
            inconsistent("native window destruction did not match its registered owner");
        }
        self.destroying.set(true);
        self.queued_open.set(false);
        #[cfg(target_os = "linux")]
        if let Some(flow) = &self.bookmark_create {
            flow.close();
        }
        true
    }

    pub(super) fn finish_destroy(&self) {
        if !self.process.state.borrow_mut().window_destroyed(self.id) {
            inconsistent("could not acknowledge native window destruction");
        }
        #[cfg(test)]
        super::window_lifetime_fixture::window_destroyed(self.id);
        self.release_drained_tabs();
        self.process.maybe_quit();
    }

    pub(super) fn reserve_browser(&self, window: &Window) -> Option<BrowserTicket> {
        if !self.owns(window) || self.destroying.get() || window.is_closed() != 0 {
            return None;
        }
        self.process.state.borrow_mut().reserve_browser(self.id)
    }

    pub(super) fn confirm_browser(&self, ticket: BrowserTicket, id: i32) -> bool {
        let accepted = ticket.belongs_to(self.id)
            && self.process.state.borrow_mut().browser_created(ticket, id);
        #[cfg(test)]
        if accepted {
            super::window_lifetime_fixture::browser_bound(self.id, id);
        }
        if accepted {
            self.report_trial_ready();
        }
        accepted
    }

    pub(super) fn has_browser(&self, ticket: BrowserTicket, id: i32) -> bool {
        ticket.belongs_to(self.id) && self.process.state.borrow().browser_is_bound(ticket, id)
    }

    pub(super) fn abort_browser(&self, ticket: BrowserTicket) {
        if !ticket.belongs_to(self.id)
            || !self
                .process
                .state
                .borrow_mut()
                .browser_create_aborted(ticket)
        {
            inconsistent("could not cancel an uncreated browser reservation");
        }
        self.release_drained_tabs();
        self.process.maybe_quit();
    }

    pub(super) fn close_browser(&self, ticket: BrowserTicket, id: i32) -> bool {
        if !ticket.belongs_to(self.id) {
            return false;
        }
        let (known, closed) = {
            let mut state = self.process.state.borrow_mut();
            (
                state.retains_browser(ticket),
                state.browser_closed(ticket, id),
            )
        };
        if known && !closed {
            inconsistent("native browser close contradicted its bound identity");
        }
        #[cfg(test)]
        if closed {
            super::window_lifetime_fixture::browser_closed(self.id, id);
        }
        closed
    }

    /// Called only after all native work associated with this close callback.
    pub(super) fn browser_close_cleanup_complete(&self) {
        self.release_drained_tabs();
        self.process.maybe_quit();
    }
}

wrap_task! {
    struct OpenNormalWindow {
        source: Weak<WindowOwner>,
        browser_id: i32,
        page: Option<PageWindowSource>,
    }

    impl Task {
        fn execute(&self) {
            if let Some(source) = self.source.upgrade() {
                source.handle_normal_window_request(self.browser_id, self.page);
            }
        }
    }
}

/// An impossible CEF lifecycle contradiction cannot safely become a normal
/// close or a guessed receipt. Ordinary errors use native close and drain.
pub(super) fn inconsistent(message: &str) -> ! {
    eprintln!("Symul native lifetime invariant: {message}");
    std::process::abort()
}

#[cfg(test)]
mod owner_kind_tests {
    use super::OwnerKind;

    #[test]
    fn only_the_two_ordinary_owner_kinds_enable_browser_controls() {
        assert!(OwnerKind::Primary.is_normal());
        assert!(OwnerKind::Secondary.is_normal());
        assert!(!OwnerKind::FixtureSecondary.is_normal());
    }
}
