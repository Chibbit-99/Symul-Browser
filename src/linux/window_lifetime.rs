//! Process lifetime accounting for native windows, independent of CEF.
//!
//! Callers must authenticate native callback identity and drop native resources
//! before acting on shutdown. This registry owns only opaque tickets and IDs.

use std::{
    collections::BTreeMap,
    num::{NonZeroI32, NonZeroU64},
};

const MAX_WINDOWS: usize = 8;
const NORMAL_WINDOW_LIMIT: usize = 2;
const MAX_BROWSERS_PER_WINDOW: usize = 6;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct WindowId(NonZeroU64);

impl WindowId {
    pub(crate) fn native_view_id(self) -> Option<i32> {
        i32::try_from(self.0.get()).ok()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BrowserTicket {
    owner: WindowId,
    serial: NonZeroU64,
}

impl BrowserTicket {
    pub(crate) fn belongs_to(self, owner: WindowId) -> bool {
        self.owner == owner
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Shutdown {
    Normal,
    StartupFailed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Startup {
    #[default]
    Unreserved,
    Waiting(WindowId),
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WindowPhase {
    Reserved,
    Created,
    Installed,
    Failed,
    Draining,
    Destroyed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BrowserPhase {
    Pending,
    Bound(NonZeroI32),
}

struct Window {
    phase: WindowPhase,
    browsers: BTreeMap<NonZeroU64, BrowserPhase>,
}

impl Window {
    fn has_bound_browser(&self) -> bool {
        self.browsers
            .values()
            .any(|phase| matches!(phase, BrowserPhase::Bound(_)))
    }
}

#[derive(Default)]
pub(crate) struct WindowLifetime {
    startup: Startup,
    last_window: u64,
    last_browser: u64,
    windows: BTreeMap<WindowId, Window>,
    shutdown_taken: bool,
}

impl WindowLifetime {
    #[cfg(test)]
    pub(super) fn trace_counts(&self) -> (usize, usize) {
        // Browser receipts include both reserved and bound browsers.
        let browsers = self
            .windows
            .values()
            .map(|window| window.browsers.len())
            .sum();
        (self.windows.len(), browsers)
    }

    /// Reserve the primary slot before asking the native toolkit to create it.
    pub(crate) fn reserve_primary(&mut self) -> Option<WindowId> {
        if self.startup != Startup::Unreserved {
            return None;
        }
        let id = self.reserve()?;
        self.startup = Startup::Waiting(id);
        Some(id)
    }

    pub(crate) fn can_reserve_normal_window(&self, source: WindowId, browser_id: i32) -> bool {
        let Some(browser_id) = positive_id(browser_id) else {
            return false;
        };
        !self.shutdown_taken
            && self.startup == Startup::Ready
            && self.windows.len() < NORMAL_WINDOW_LIMIT
            && self.windows.get(&source).is_some_and(|window| {
                window.phase == WindowPhase::Installed
                    && window
                        .browsers
                        .values()
                        .any(|phase| *phase == BrowserPhase::Bound(browser_id))
            })
    }

    #[cfg(test)]
    pub(crate) fn is_reserved_for_context_fixture(&self, id: WindowId) -> bool {
        self.windows.get(&id).is_some_and(|window| {
            window.phase == WindowPhase::Reserved && window.browsers.is_empty()
        })
    }

    /// A pending or draining native slot counts against the product cap until
    /// genuine collection, even if it has never become a visible window.
    pub(crate) fn reserve_normal_window(
        &mut self,
        source: WindowId,
        browser_id: i32,
    ) -> Option<WindowId> {
        if !self.can_reserve_normal_window(source, browser_id) {
            return None;
        }
        self.reserve()
    }

    /// Fixture reservation is independent of the normal product action gate.
    #[cfg(test)]
    pub(crate) fn reserve_secondary(&mut self, source: WindowId) -> Option<WindowId> {
        if self.startup != Startup::Ready || !self.is_usable(source) {
            return None;
        }
        self.reserve()
    }

    fn reserve(&mut self) -> Option<WindowId> {
        if self.shutdown_taken || self.windows.len() >= MAX_WINDOWS {
            return None;
        }
        let id = WindowId(next(&mut self.last_window)?);
        self.windows.insert(
            id,
            Window {
                phase: WindowPhase::Reserved,
                browsers: BTreeMap::new(),
            },
        );
        Some(id)
    }

    pub(crate) fn window_created(&mut self, id: WindowId) -> bool {
        self.change_window(id, WindowPhase::Reserved, WindowPhase::Created)
    }

    /// Use only for a native create failure acknowledged before any window
    /// callback. A created window still needs its actual destruction receipt.
    pub(crate) fn window_create_aborted(&mut self, id: WindowId) -> bool {
        if !self
            .windows
            .get(&id)
            .is_some_and(|window| window.phase == WindowPhase::Reserved)
        {
            return false;
        }
        self.windows.remove(&id);
        self.fail_startup(id);
        true
    }

    /// A native install can finish with the first browser still pending. The
    /// primary is not ready until both installation and a real browser bind.
    pub(crate) fn window_installed(&mut self, id: WindowId) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            return false;
        };
        if window.phase != WindowPhase::Created || window.browsers.is_empty() {
            return false;
        }
        window.phase = WindowPhase::Installed;
        self.note_ready(id);
        true
    }

    /// Chrome installation failed after creation, so close normally and wait
    /// for window and any browser receipts. This never closes another owner.
    pub(crate) fn window_install_failed(&mut self, id: WindowId) -> bool {
        if !self.change_window(id, WindowPhase::Created, WindowPhase::Failed) {
            return false;
        }
        self.fail_startup(id);
        true
    }

    /// Retires admission immediately, but keeps the exact window slot around
    /// until every bound browser and every reserved creation has drained.
    pub(crate) fn window_destroyed(&mut self, id: WindowId) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            return false;
        };
        if matches!(window.phase, WindowPhase::Reserved | WindowPhase::Destroyed) {
            return false;
        }
        window.phase = WindowPhase::Destroyed;
        self.fail_startup(id);
        self.collect(id);
        true
    }

    pub(crate) fn is_usable(&self, id: WindowId) -> bool {
        self.windows.get(&id).is_some_and(|window| {
            window.phase == WindowPhase::Installed && window.has_bound_browser()
        })
    }

    /// Callers can release their per-window owner only once this is false.
    pub(crate) fn retains_window(&self, id: WindowId) -> bool {
        self.windows.contains_key(&id)
    }

    /// Reserve before attaching a native browser view: creation may callback
    /// synchronously or after the parent was destroyed.
    pub(crate) fn reserve_browser(&mut self, owner: WindowId) -> Option<BrowserTicket> {
        let window = self.windows.get_mut(&owner)?;
        if !matches!(window.phase, WindowPhase::Created | WindowPhase::Installed)
            || window.browsers.len() >= MAX_BROWSERS_PER_WINDOW
        {
            return None;
        }
        let serial = next(&mut self.last_browser)?;
        window.browsers.insert(serial, BrowserPhase::Pending);
        Some(BrowserTicket { owner, serial })
    }

    pub(crate) fn browser_created(&mut self, ticket: BrowserTicket, native_id: i32) -> bool {
        let Some(native_id) = positive_id(native_id) else {
            return false;
        };
        // Even the right ticket cannot bind a browser already owned elsewhere.
        if self.windows.values().any(|window| {
            window
                .browsers
                .values()
                .any(|phase| *phase == BrowserPhase::Bound(native_id))
        }) {
            return false;
        }
        let Some(phase) = self
            .windows
            .get_mut(&ticket.owner)
            .and_then(|window| window.browsers.get_mut(&ticket.serial))
        else {
            return false;
        };
        if *phase != BrowserPhase::Pending {
            return false;
        }
        *phase = BrowserPhase::Bound(native_id);
        self.note_ready(ticket.owner);
        true
    }

    pub(crate) fn retains_browser(&self, ticket: BrowserTicket) -> bool {
        self.windows
            .get(&ticket.owner)
            .is_some_and(|window| window.browsers.contains_key(&ticket.serial))
    }

    pub(crate) fn browser_is_bound(&self, ticket: BrowserTicket, native_id: i32) -> bool {
        let Some(native_id) = positive_id(native_id) else {
            return false;
        };
        self.windows
            .get(&ticket.owner)
            .and_then(|window| window.browsers.get(&ticket.serial))
            == Some(&BrowserPhase::Bound(native_id))
    }

    /// Read-only source proof for a future native two-tab admission. Exact
    /// tickets follow the requested browser order, not registry storage order.
    /// The caller must separately verify live mounted views and close intent.
    /// Recheck both returned tickets: a bare native ID can be reused.
    #[cfg(test)]
    pub(crate) fn installed_pair_tickets(
        &self,
        owner: WindowId,
        browser_ids: [i32; 2],
    ) -> Option<[BrowserTicket; 2]> {
        let [first, second] = browser_ids.map(positive_id);
        let (first, second) = (first?, second?);
        if first == second || self.shutdown_taken {
            return None;
        }
        let window = self.windows.get(&owner)?;
        if window.phase != WindowPhase::Installed || window.browsers.len() != 2 {
            return None;
        }
        let ticket = |browser_id| {
            let serial = window.browsers.iter().find_map(|(&serial, &phase)| {
                (phase == BrowserPhase::Bound(browser_id)).then_some(serial)
            })?;
            Some(BrowserTicket { owner, serial })
        };
        Some([ticket(first)?, ticket(second)?])
    }

    /// Only the creator can acknowledge that an exact pending browser will
    /// never arrive. A bound browser requires its actual native close instead.
    pub(crate) fn browser_create_aborted(&mut self, ticket: BrowserTicket) -> bool {
        self.retire_browser(ticket, BrowserPhase::Pending)
    }

    pub(crate) fn browser_closed(&mut self, ticket: BrowserTicket, native_id: i32) -> bool {
        positive_id(native_id)
            .is_some_and(|native_id| self.retire_browser(ticket, BrowserPhase::Bound(native_id)))
    }

    /// Take at most once, after every window and browser receipt has drained.
    /// An unstarted process is not a completed startup.
    pub(crate) fn take_shutdown(&mut self) -> Option<Shutdown> {
        if self.shutdown_taken || !self.windows.is_empty() {
            return None;
        }
        let receipt = match self.startup {
            Startup::Ready => Shutdown::Normal,
            Startup::Failed => Shutdown::StartupFailed,
            Startup::Unreserved | Startup::Waiting(_) => return None,
        };
        self.shutdown_taken = true;
        Some(receipt)
    }

    fn change_window(&mut self, id: WindowId, from: WindowPhase, to: WindowPhase) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            return false;
        };
        if window.phase != from {
            return false;
        }
        window.phase = to;
        true
    }

    fn note_ready(&mut self, owner: WindowId) {
        if self.startup == Startup::Waiting(owner) && self.is_usable(owner) {
            self.startup = Startup::Ready;
        }
    }

    fn fail_startup(&mut self, owner: WindowId) {
        if self.startup == Startup::Waiting(owner) {
            self.startup = Startup::Failed;
        }
    }

    fn retire_browser(&mut self, ticket: BrowserTicket, exact_phase: BrowserPhase) -> bool {
        let Some(window) = self.windows.get_mut(&ticket.owner) else {
            return false;
        };
        if window.browsers.get(&ticket.serial) != Some(&exact_phase) {
            return false;
        }
        window.browsers.remove(&ticket.serial);
        if window.phase == WindowPhase::Installed && window.browsers.is_empty() {
            window.phase = WindowPhase::Draining;
            self.fail_startup(ticket.owner);
        }
        self.collect(ticket.owner);
        true
    }

    fn collect(&mut self, id: WindowId) {
        if self.windows.get(&id).is_some_and(|window| {
            window.phase == WindowPhase::Destroyed && window.browsers.is_empty()
        }) {
            self.windows.remove(&id);
        }
    }
}

fn next(counter: &mut u64) -> Option<NonZeroU64> {
    let id = NonZeroU64::new(counter.checked_add(1)?)?;
    *counter = id.get();
    Some(id)
}

fn positive_id(id: i32) -> Option<NonZeroI32> {
    if id > 0 { NonZeroI32::new(id) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install(registry: &mut WindowLifetime, id: WindowId, native_id: i32) -> BrowserTicket {
        assert!(registry.window_created(id));
        let browser = registry.reserve_browser(id).unwrap();
        assert!(registry.browser_created(browser, native_id));
        assert!(registry.window_installed(id));
        assert!(registry.is_usable(id));
        browser
    }

    #[test]
    fn installed_pair_observation_returns_exact_tickets_in_request_order() {
        let mut registry = WindowLifetime::default();
        let owner = registry.reserve_primary().unwrap();
        let first = install(&mut registry, owner, 20);
        let second = registry.reserve_browser(owner).unwrap();
        assert_eq!(registry.installed_pair_tickets(owner, [20, 10]), None);
        assert!(registry.browser_created(second, 10));
        for _ in 0..2 {
            assert_eq!(
                registry.installed_pair_tickets(owner, [20, 10]),
                Some([first, second])
            );
            assert_eq!(
                registry.installed_pair_tickets(owner, [10, 20]),
                Some([second, first])
            );
        }
        for ids in [[20, 20], [20, 0], [-1, 10], [20, 30]] {
            assert_eq!(registry.installed_pair_tickets(owner, ids), None);
        }
        let third = registry.reserve_browser(owner).unwrap();
        assert_eq!(registry.installed_pair_tickets(owner, [20, 10]), None);
        assert!(registry.browser_created(third, 30));
        assert_eq!(registry.installed_pair_tickets(owner, [20, 10]), None);
        assert!(registry.browser_closed(third, 30));
        assert_eq!(
            registry.installed_pair_tickets(owner, [20, 10]),
            Some([first, second])
        );
    }

    #[test]
    fn installed_pair_cannot_borrow_a_browser_from_another_or_destroyed_owner() {
        let mut registry = WindowLifetime::default();
        let primary = registry.reserve_primary().unwrap();
        let first = install(&mut registry, primary, 1);
        let other = registry.reserve_secondary(primary).unwrap();
        let other_browser = install(&mut registry, other, 2);
        assert_eq!(registry.installed_pair_tickets(primary, [1, 2]), None);
        assert_eq!(registry.installed_pair_tickets(other, [1, 2]), None);
        let second = registry.reserve_browser(primary).unwrap();
        assert!(!registry.browser_created(second, 2));
        assert!(registry.browser_created(second, 3));
        assert_eq!(registry.installed_pair_tickets(primary, [2, 3]), None);
        assert_eq!(
            registry.installed_pair_tickets(primary, [1, 3]),
            Some([first, second])
        );

        let other_second = registry.reserve_browser(other).unwrap();
        assert!(registry.browser_created(other_second, 4));
        assert_eq!(
            registry.installed_pair_tickets(other, [4, 2]),
            Some([other_second, other_browser])
        );
        assert!(registry.window_destroyed(primary));
        assert!(registry.browser_is_bound(first, 1));
        assert!(registry.browser_is_bound(second, 3));
        assert_eq!(registry.installed_pair_tickets(primary, [1, 3]), None);
        assert!(registry.browser_closed(first, 1));
        assert!(registry.browser_closed(second, 3));
        assert!(!registry.retains_window(primary));
        assert_eq!(
            registry.installed_pair_tickets(other, [4, 2]),
            Some([other_second, other_browser])
        );
        assert_eq!(registry.installed_pair_tickets(primary, [1, 3]), None);
    }

    #[test]
    fn created_failed_or_draining_windows_never_return_pair_evidence() {
        let mut registry = WindowLifetime::default();
        let owner = registry.reserve_primary().unwrap();
        assert_eq!(registry.installed_pair_tickets(owner, [1, 2]), None);
        assert!(registry.window_created(owner));
        let first = registry.reserve_browser(owner).unwrap();
        let second = registry.reserve_browser(owner).unwrap();
        assert!(registry.browser_created(first, 1));
        assert!(registry.browser_created(second, 2));
        assert_eq!(registry.installed_pair_tickets(owner, [1, 2]), None);
        assert!(registry.window_install_failed(owner));
        assert_eq!(registry.installed_pair_tickets(owner, [1, 2]), None);

        let mut registry = WindowLifetime::default();
        let owner = registry.reserve_primary().unwrap();
        let first = install(&mut registry, owner, 1);
        let second = registry.reserve_browser(owner).unwrap();
        assert!(registry.browser_created(second, 2));
        assert!(registry.browser_closed(first, 1));
        assert!(registry.browser_closed(second, 2));
        assert_eq!(
            registry.windows.get(&owner).unwrap().phase,
            WindowPhase::Draining
        );
        assert_eq!(registry.installed_pair_tickets(owner, [1, 2]), None);
    }

    #[test]
    fn a_reused_native_number_never_restores_an_older_pair_ticket() {
        let mut registry = WindowLifetime::default();
        let owner = registry.reserve_primary().unwrap();
        let first = install(&mut registry, owner, 1);
        let old = registry.reserve_browser(owner).unwrap();
        assert!(registry.browser_created(old, 2));
        let admitted = registry.installed_pair_tickets(owner, [1, 2]).unwrap();
        assert_eq!(admitted, [first, old]);
        assert!(registry.browser_closed(old, 2));
        assert_eq!(registry.installed_pair_tickets(owner, [1, 2]), None);
        let fresh = registry.reserve_browser(owner).unwrap();
        assert!(registry.browser_created(fresh, 2));
        assert!(!registry.browser_is_bound(old, 2));
        assert_eq!(
            registry.installed_pair_tickets(owner, [1, 2]),
            Some([first, fresh])
        );
        assert_ne!(
            registry.installed_pair_tickets(owner, [1, 2]),
            Some(admitted)
        );
    }

    #[test]
    fn no_primary_is_distinct_from_an_exact_native_create_failure() {
        let mut registry = WindowLifetime::default();
        assert_eq!(registry.take_shutdown(), None);
        let first = registry.reserve_primary().unwrap();
        assert_eq!(registry.reserve_primary(), None);
        assert!(!registry.window_destroyed(first));
        assert_eq!(registry.reserve_browser(first), None);
        assert!(registry.window_create_aborted(first));
        assert!(!registry.window_created(first));
        assert_eq!(registry.take_shutdown(), Some(Shutdown::StartupFailed));
        assert_eq!(registry.take_shutdown(), None);
        assert_eq!(registry.reserve_primary(), None);
    }

    #[test]
    fn ordinary_new_window_requires_exact_source_and_caps_pending_or_draining_slots() {
        let mut registry = WindowLifetime::default();
        let first = registry.reserve_primary().unwrap();
        assert!(!registry.can_reserve_normal_window(first, 10));
        let first_tab = install(&mut registry, first, 10);
        assert!(!registry.can_reserve_normal_window(first, 11));

        let failed = registry.reserve_normal_window(first, 10).unwrap();
        assert!(registry.reserve_normal_window(first, 10).is_none());
        assert!(registry.window_create_aborted(failed));
        assert_eq!(registry.take_shutdown(), None);
        assert!(registry.can_reserve_normal_window(first, 10));

        let second = registry.reserve_normal_window(first, 10).unwrap();
        assert_ne!(failed, second);
        let second_tab = install(&mut registry, second, 20);
        assert!(registry.reserve_normal_window(second, 20).is_none());
        assert!(registry.window_destroyed(first));
        assert!(registry.reserve_normal_window(second, 20).is_none());
        assert!(registry.browser_closed(first_tab, 10));
        assert!(!registry.can_reserve_normal_window(first, 10));
        assert!(!registry.can_reserve_normal_window(second, 10));
        assert!(registry.can_reserve_normal_window(second, 20));
        assert_eq!(registry.take_shutdown(), None);
        assert!(registry.browser_closed(second_tab, 20));
        assert!(registry.window_destroyed(second));
        assert_eq!(registry.take_shutdown(), Some(Shutdown::Normal));
    }

    #[test]
    fn primary_install_failure_drains_a_created_native_window() {
        let mut registry = WindowLifetime::default();
        let first = registry.reserve_primary().unwrap();
        assert!(registry.window_created(first));
        let browser = registry.reserve_browser(first).unwrap();
        assert!(registry.browser_created(browser, 1));
        assert!(registry.window_install_failed(first));
        assert!(!registry.window_create_aborted(first));
        assert!(!registry.window_installed(first));
        assert_eq!(registry.reserve_browser(first), None);
        assert!(registry.window_destroyed(first));
        assert_eq!(registry.take_shutdown(), None);
        assert!(registry.browser_closed(browser, 1));
        assert_eq!(registry.take_shutdown(), Some(Shutdown::StartupFailed));
    }

    #[test]
    fn installed_primary_is_not_ready_until_a_pending_browser_binds() {
        let mut registry = WindowLifetime::default();
        let first = registry.reserve_primary().unwrap();
        assert!(registry.window_created(first));
        assert!(!registry.window_installed(first));
        let browser = registry.reserve_browser(first).unwrap();
        assert!(registry.window_installed(first));
        assert!(!registry.is_usable(first));
        assert_eq!(registry.reserve_secondary(first), None);
        assert!(registry.browser_created(browser, 1));
        assert!(registry.is_usable(first));
        assert!(registry.reserve_secondary(first).is_some());
    }

    #[test]
    fn aborted_first_browser_after_install_is_a_startup_failure() {
        let mut registry = WindowLifetime::default();
        let first = registry.reserve_primary().unwrap();
        assert!(registry.window_created(first));
        let browser = registry.reserve_browser(first).unwrap();
        assert!(registry.window_installed(first));
        assert!(registry.browser_create_aborted(browser));
        assert!(!registry.browser_created(browser, 1));
        assert_eq!(registry.reserve_browser(first), None);
        assert_eq!(registry.take_shutdown(), None);
        assert!(registry.window_destroyed(first));
        assert_eq!(registry.take_shutdown(), Some(Shutdown::StartupFailed));
    }

    #[test]
    fn either_window_and_callback_order_leaves_the_other_owner_usable() {
        for primary_first in [false, true] {
            for window_first in [false, true] {
                let mut registry = WindowLifetime::default();
                let first = registry.reserve_primary().unwrap();
                let browser_1 = install(&mut registry, first, 1);
                let second = registry.reserve_secondary(first).unwrap();
                let browser_2 = install(&mut registry, second, 2);
                let ((closed, browser, native), (survivor, other, other_native)) = if primary_first
                {
                    ((first, browser_1, 1), (second, browser_2, 2))
                } else {
                    ((second, browser_2, 2), (first, browser_1, 1))
                };
                if window_first {
                    assert!(registry.window_destroyed(closed));
                    assert!(registry.retains_window(closed));
                    assert!(registry.browser_closed(browser, native));
                } else {
                    assert!(registry.browser_closed(browser, native));
                    assert!(registry.retains_window(closed));
                    assert!(registry.window_destroyed(closed));
                }
                assert!(!registry.retains_window(closed));
                assert_eq!(registry.take_shutdown(), None);
                assert!(registry.is_usable(survivor));
                assert!(!registry.is_usable(closed));
                assert_eq!(registry.reserve_secondary(closed), None);

                let new = registry.reserve_browser(survivor).unwrap();
                assert!(registry.browser_created(new, 3));
                assert!(registry.window_destroyed(survivor));
                assert!(registry.browser_closed(other, other_native));
                assert_eq!(registry.take_shutdown(), None);
                assert!(registry.browser_closed(new, 3));
                assert_eq!(registry.take_shutdown(), Some(Shutdown::Normal));
                assert_eq!(registry.take_shutdown(), None);
            }
        }
    }

    #[test]
    fn a_pending_browser_can_bind_after_destroy_or_abort_exactly() {
        for late_created in [false, true] {
            let mut registry = WindowLifetime::default();
            let first = registry.reserve_primary().unwrap();
            let browser = install(&mut registry, first, 1);
            let child = registry.reserve_secondary(first).unwrap();
            assert!(registry.window_created(child));
            let pending = registry.reserve_browser(child).unwrap();
            assert!(registry.window_destroyed(child));
            assert!(registry.window_destroyed(first));
            assert!(registry.browser_closed(browser, 1));
            assert!(!registry.window_destroyed(child));
            assert!(registry.retains_window(child));
            assert_eq!(registry.reserve_browser(child), None);
            assert_eq!(registry.take_shutdown(), None);
            if late_created {
                assert!(registry.browser_created(pending, 2));
                assert!(!registry.browser_create_aborted(pending));
                assert_eq!(registry.take_shutdown(), None);
                assert!(registry.browser_closed(pending, 2));
            } else {
                assert!(registry.browser_create_aborted(pending));
                assert!(!registry.browser_created(pending, 2));
            }
            assert!(!registry.retains_window(child));
            assert_eq!(registry.take_shutdown(), Some(Shutdown::Normal));
        }
    }

    #[test]
    fn failed_secondary_cannot_stop_or_reuse_a_live_owner() {
        let mut registry = WindowLifetime::default();
        let first = registry.reserve_primary().unwrap();
        install(&mut registry, first, 1);
        let uncreated = registry.reserve_secondary(first).unwrap();
        assert!(registry.window_create_aborted(uncreated));
        let created = registry.reserve_secondary(first).unwrap();
        assert_ne!(uncreated, created);
        assert!(registry.window_created(created));
        let failed_browser = registry.reserve_browser(created).unwrap();
        assert!(registry.window_install_failed(created));
        assert!(registry.browser_create_aborted(failed_browser));
        assert!(registry.window_destroyed(created));
        assert!(registry.is_usable(first));
        assert_eq!(registry.take_shutdown(), None);
    }

    #[test]
    fn an_unresolved_secondary_prevents_exit_after_the_last_live_window() {
        let mut registry = WindowLifetime::default();
        let first = registry.reserve_primary().unwrap();
        let browser = install(&mut registry, first, 1);
        let unresolved = registry.reserve_secondary(first).unwrap();
        assert!(registry.browser_closed(browser, 1));
        assert_eq!(registry.reserve_browser(first), None);
        assert!(registry.window_destroyed(first));
        assert_eq!(registry.reserve_secondary(first), None);
        assert_eq!(registry.take_shutdown(), None);
        assert!(registry.window_create_aborted(unresolved));
        assert_eq!(registry.take_shutdown(), Some(Shutdown::Normal));
        assert_eq!(registry.take_shutdown(), None);
    }

    #[test]
    fn duplicate_foreign_and_late_callbacks_are_inert() {
        let mut registry = WindowLifetime::default();
        let first = registry.reserve_primary().unwrap();
        let first_browser = install(&mut registry, first, 1);
        let second = registry.reserve_secondary(first).unwrap();
        assert!(registry.window_created(second));
        assert!(!registry.window_created(second));
        let second_browser = registry.reserve_browser(second).unwrap();
        let forged = BrowserTicket {
            owner: second,
            ..first_browser
        };
        assert!(!registry.browser_created(forged, 2));
        assert!(!registry.browser_closed(second_browser, 2));
        for bad_id in [-1, 0, 1] {
            assert!(!registry.browser_created(second_browser, bad_id));
        }
        assert!(registry.browser_created(second_browser, 2));
        assert!(!registry.browser_created(second_browser, 3));
        assert!(!registry.browser_closed(second_browser, 1));
        assert!(!registry.browser_create_aborted(second_browser));
        assert!(registry.window_installed(second));
        assert!(second_browser.belongs_to(second));
        assert!(!second_browser.belongs_to(first));
        assert_ne!(first.native_view_id(), second.native_view_id());
        assert!(registry.retains_browser(second_browser));
        assert!(!registry.retains_browser(forged));
        assert!(registry.browser_is_bound(second_browser, 2));
        assert!(!registry.browser_is_bound(second_browser, 1));
        assert!(!registry.browser_is_bound(forged, 2));
        assert!(registry.browser_closed(first_browser, 1));
        assert!(!registry.browser_is_bound(first_browser, 1));
        assert!(!registry.browser_closed(first_browser, 1));
        assert!(!registry.browser_created(first_browser, 1));
        assert!(registry.window_destroyed(first));
        assert!(registry.is_usable(second));
        assert_eq!(registry.take_shutdown(), None);
    }

    #[test]
    fn reservations_are_bounded_and_counters_never_wrap() {
        let mut registry = WindowLifetime::default();
        let first = registry.reserve_primary().unwrap();
        install(&mut registry, first, 1);
        let windows: Vec<_> = (1..MAX_WINDOWS)
            .map(|_| registry.reserve_secondary(first).unwrap())
            .collect();
        assert_eq!(registry.reserve_secondary(first), None);
        for window in windows {
            assert!(registry.window_create_aborted(window));
        }
        let pending: Vec<_> = (1..MAX_BROWSERS_PER_WINDOW)
            .map(|_| registry.reserve_browser(first).unwrap())
            .collect();
        assert_eq!(registry.reserve_browser(first), None);
        for browser in pending {
            assert!(registry.browser_create_aborted(browser));
        }

        registry.last_window = u64::MAX - 1;
        let final_window = registry.reserve_secondary(first).unwrap();
        assert!(registry.window_create_aborted(final_window));
        assert_eq!(registry.reserve_secondary(first), None);
        registry.last_browser = u64::MAX - 1;
        let final_browser = registry.reserve_browser(first).unwrap();
        assert!(registry.browser_create_aborted(final_browser));
        assert_eq!(registry.reserve_browser(first), None);
    }
}
