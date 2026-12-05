//! UI-thread adapter for the application's one existing native host window.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use cef::*;

use super::window_lifetime::{BrowserTicket, Shutdown, WindowId, WindowLifetime};

#[derive(Default)]
pub(super) struct ProcessLifetime {
    state: RefCell<WindowLifetime>,
    pending_error: Cell<Option<&'static str>>,
    finished: Cell<bool>,
}

impl ProcessLifetime {
    pub(super) fn primary(self: &Rc<Self>) -> Rc<WindowOwner> {
        let Some(id) = self.state.borrow_mut().reserve_primary() else {
            inconsistent("could not reserve the primary window");
        };
        let Some(marker) = id.native_view_id() else {
            inconsistent("the primary window has no native identity");
        };
        Rc::new(WindowOwner {
            process: Rc::clone(self),
            id,
            marker,
            destroying: Cell::new(false),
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
            if receipt == Shutdown::StartupFailed && self.pending_error.get().is_none() {
                self.pending_error
                    .set(Some("The first window did not become ready"));
            }
            self.finished.set(true);
            quit_message_loop();
        }
    }
}

/// The native window delegate and Tabs share this owner, but it retains neither
/// of them nor any native Window/Browser handles.
pub(super) struct WindowOwner {
    process: Rc<ProcessLifetime>,
    id: WindowId,
    marker: i32,
    destroying: Cell<bool>,
}

impl WindowOwner {
    #[cfg(test)]
    pub(super) fn fixture_id(&self) -> WindowId {
        self.id
    }

    #[cfg(test)]
    pub(super) fn fixture_secondary(&self) -> Option<Rc<Self>> {
        let id = self.process.state.borrow_mut().reserve_secondary(self.id)?;
        let Some(marker) = id.native_view_id() else {
            inconsistent("the fixture window has no native identity");
        };
        Some(Rc::new(Self {
            process: Rc::clone(&self.process),
            id,
            marker,
            destroying: Cell::new(false),
        }))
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
        self.process
            .pending_error
            .set(Some("Could not create the main window"));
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

    pub(super) fn install_failed(&self, message: &'static str) {
        if !self
            .process
            .state
            .borrow_mut()
            .window_install_failed(self.id)
        {
            inconsistent("could not record native window installation failure");
        }
        self.process.pending_error.set(Some(message));
    }

    pub(super) fn begin_destroy(&self, window: &Window) -> bool {
        if self.destroying.get() {
            return false;
        }
        if !self.owns(window) {
            inconsistent("native window destruction did not match its registered owner");
        }
        self.destroying.set(true);
        true
    }

    pub(super) fn finish_destroy(&self) {
        if !self.process.state.borrow_mut().window_destroyed(self.id) {
            inconsistent("could not acknowledge native window destruction");
        }
        #[cfg(test)]
        super::window_lifetime_fixture::window_destroyed(self.id);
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
        self.process.maybe_quit();
    }
}

/// An impossible CEF lifecycle contradiction cannot safely become a normal
/// close or a guessed receipt. Ordinary errors use native close and drain.
pub(super) fn inconsistent(message: &str) -> ! {
    eprintln!("Symul native lifetime invariant: {message}");
    std::process::abort()
}
