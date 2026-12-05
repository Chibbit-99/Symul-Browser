//! Fixture-first controller for the browser's top-level window, not DOM fullscreen.
//!
//! The CEF callback on Linux confirms handling of SetFullscreen, not completion
//! by the window manager. Completing a transition also requires an independent
//! native mode and client-geometry witness for the exact registered window.
//! Never resize, activate, focus, navigate, or submit any editor here.

use std::{cell::Cell, num::NonZeroI32};

use cef::sys::cef_event_flags_t as EventFlags;
use cef::*;

use super::navigation::ACTIVE_VIEW_ID;

const KEY_F11: i32 = 0x7a;
const MODIFIERS: u32 = EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
    | EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0
    | EventFlags::CEF_EVENTFLAG_ALT_DOWN.0
    | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
    | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Bounds {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Bounds {
    fn checked(rect: &Rect) -> Option<Self> {
        (rect.width > 0 && rect.height > 0).then_some(Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct TransitionTicket {
    owner: NonZeroI32,
    serial: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Transition {
    ticket: TransitionTicket,
    browser: NonZeroI32,
    normal: Bounds,
    expected: Bounds,
    entering: bool,
    cef_completed: bool,
}

#[derive(Default)]
struct TransitionState {
    serial: u64,
    restored_from: Option<Bounds>,
    pending: Option<Transition>,
    disabled: bool,
}

impl TransitionState {
    fn begin(
        &mut self,
        owner: NonZeroI32,
        browser: NonZeroI32,
        fullscreen: bool,
        current: Bounds,
        monitor: Bounds,
    ) -> Option<Transition> {
        if self.disabled || self.pending.is_some() {
            return None;
        }
        let (normal, expected) = if fullscreen {
            // The test owns only a mode that it entered itself.
            let normal = self.restored_from?;
            (normal, normal)
        } else {
            if self.restored_from.is_some() || current == monitor {
                return None;
            }
            (current, monitor)
        };
        if current == expected {
            return None;
        }
        self.serial = self.serial.checked_add(1)?;
        let transition = Transition {
            ticket: TransitionTicket {
                owner,
                serial: self.serial,
            },
            browser,
            normal,
            expected,
            entering: !fullscreen,
            cef_completed: false,
        };
        self.pending = Some(transition);
        Some(transition)
    }

    fn note_cef(&mut self, in_call: TransitionTicket) {
        if let Some(pending) = self
            .pending
            .as_mut()
            .filter(|pending| pending.ticket == in_call)
        {
            pending.cef_completed = true;
        }
    }

    fn confirm(
        &mut self,
        ticket: TransitionTicket,
        browser: NonZeroI32,
        fullscreen: bool,
        bounds: Bounds,
    ) -> bool {
        let Some(pending) = self.pending else {
            return false;
        };
        if pending.ticket != ticket
            || pending.browser != browser
            || !pending.cef_completed
            || pending.entering != fullscreen
            || pending.expected != bounds
        {
            return false;
        }
        self.pending = None;
        self.restored_from = fullscreen.then_some(pending.normal);
        true
    }

    fn expire(&mut self, ticket: TransitionTicket) {
        if self.pending.is_some_and(|pending| pending.ticket == ticket) {
            self.pending = None;
            // Native events are untagged; never launch a replacement request
            // after timing out and accidentally attribute a late native event.
            self.disabled = true;
        }
    }
}

/// Store alongside the sole native window delegate, not globally. The marker
/// must be assigned by that delegate, unique for the lifetime of the process.
pub(super) struct WindowFullscreen {
    owner: NonZeroI32,
    in_cef_call: Cell<Option<TransitionTicket>>,
    state: Cell<TransitionState>,
}

impl WindowFullscreen {
    pub(super) fn new(owner: NonZeroI32) -> Option<Self> {
        (owner.get() > 0).then(|| Self {
            owner,
            in_cef_call: Cell::new(None),
            state: Cell::default(),
        })
    }

    /// First slice is a page-scoped F11. The caller must attest that no native
    /// panel, menu, or editor owns input; it must schedule a bounded native
    /// witness or expire this ticket. No mutable state borrow crosses CEF.
    pub(super) fn request(
        &self,
        registered: &Window,
        recipient: &Window,
        origin: &mut Browser,
        event: &KeyboardInputEvent,
        page_controls_clear: bool,
    ) -> Option<TransitionTicket> {
        if !page_controls_clear
            || !fresh_f11(event)
            || !self.owns(registered, recipient)
            || recipient.is_active() == 0
            || recipient.is_minimized() != 0
            || recipient.is_maximized() != 0
            || self.in_cef_call.get().is_some()
        {
            return None;
        }
        let browser = focused_page(recipient, origin)?;
        let current = Bounds::checked(&recipient.client_area_bounds_in_screen())?;
        let monitor = Bounds::checked(&recipient.display()?.bounds())?;
        let fullscreen = recipient.is_fullscreen() != 0;
        let mut state = self.state.take();
        let transition = state.begin(self.owner, browser, fullscreen, current, monitor);
        self.state.set(state);
        let transition = transition?;

        self.in_cef_call.set(Some(transition.ticket));
        recipient.set_fullscreen(i32::from(transition.entering));
        self.in_cef_call.set(None);
        Some(transition.ticket)
    }

    /// Call only from WindowDelegate's fullscreen callback. On the pinned
    /// Linux Alloy path it must execute inside the exact SetFullscreen call.
    pub(super) fn on_cef_transition(
        &self,
        registered: &Window,
        callback_window: &Window,
        completed: bool,
    ) {
        if !completed || !self.owns(registered, callback_window) {
            return;
        }
        let Some(ticket) = self.in_cef_call.get() else {
            return;
        };
        let mut state = self.state.take();
        state.note_cef(ticket);
        self.state.set(state);
    }

    /// The fixture supplies the observed native fullscreen bit and exact
    /// client bounds, converted to the same DIP coordinates, from the
    /// registered window's native handle. A CEF-only resize is not evidence.
    pub(super) fn confirm_native(
        &self,
        registered: &Window,
        observed_window: &Window,
        origin: &mut Browser,
        ticket: TransitionTicket,
        native_fullscreen: bool,
        client_bounds: &Rect,
    ) -> bool {
        if self.in_cef_call.get().is_some()
            || !self.owns(registered, observed_window)
            || observed_window.is_active() == 0
            || (observed_window.is_fullscreen() != 0) != native_fullscreen
        {
            return false;
        }
        let Some(bounds) = Bounds::checked(client_bounds) else {
            return false;
        };
        if Bounds::checked(&observed_window.client_area_bounds_in_screen()) != Some(bounds) {
            return false;
        }
        let Some(browser) = focused_page(observed_window, origin) else {
            return false;
        };
        let mut state = self.state.take();
        let accepted = state.confirm(ticket, browser, native_fullscreen, bounds);
        self.state.set(state);
        accepted
    }

    pub(super) fn expire(&self, ticket: TransitionTicket) {
        let mut state = self.state.take();
        state.expire(ticket);
        self.state.set(state);
    }

    fn owns(&self, registered: &Window, candidate: &Window) -> bool {
        currently_on(ThreadId::UI) != 0
            && registered.is_valid() != 0
            && candidate.is_valid() != 0
            && registered.is_closed() == 0
            && candidate.is_closed() == 0
            && registered.id() == self.owner.get()
            && candidate.id() == self.owner.get()
            && same_window(registered, candidate)
    }
}

fn focused_page(window: &Window, origin: &mut Browser) -> Option<NonZeroI32> {
    let source = window.view_for_id(ACTIVE_VIEW_ID)?.as_browser_view()?;
    if source.is_valid() == 0
        || source.is_attached() == 0
        || source.is_drawn() == 0
        || source.has_focus() == 0
        || source.runtime_style() != RuntimeStyle::ALLOY
        || !same_window(window, &source.window()?)
    {
        return None;
    }
    let browser = source.browser()?;
    let identifier = browser.identifier();
    if origin.is_valid() == 0
        || browser.is_valid() == 0
        || identifier <= 0
        || identifier != origin.identifier()
        || browser.is_same(Some(origin)) == 0
    {
        return None;
    }
    NonZeroI32::new(identifier)
}

fn fresh_f11(event: &KeyboardInputEvent) -> bool {
    event.type_ == KeyEventType::RAWKEYDOWN
        && event.windows_key_code == KEY_F11
        && event.is_system_key == 0
        && event.modifiers & (MODIFIERS | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0) == 0
}

fn same_window(left: &Window, right: &Window) -> bool {
    left.is_same(Some(&mut View::from(right))) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL: Bounds = Bounds {
        x: 30,
        y: 40,
        width: 700,
        height: 500,
    };
    const MONITOR: Bounds = Bounds {
        x: 0,
        y: 0,
        width: 1024,
        height: 768,
    };

    fn owner(id: i32) -> NonZeroI32 {
        NonZeroI32::new(id).unwrap()
    }

    #[test]
    fn both_receipts_gate_entry_and_exit_to_original_bounds() {
        let mut state = TransitionState::default();
        let entry = state
            .begin(owner(1), owner(17), false, NORMAL, MONITOR)
            .unwrap();
        assert!(!state.confirm(entry.ticket, owner(17), true, MONITOR));
        state.note_cef(entry.ticket);
        assert!(!state.confirm(entry.ticket, owner(17), true, NORMAL));
        assert!(!state.confirm(entry.ticket, owner(17), false, MONITOR));
        assert!(state.confirm(entry.ticket, owner(17), true, MONITOR));
        let exit = state
            .begin(owner(1), owner(17), true, MONITOR, MONITOR)
            .unwrap();
        assert_ne!(entry.ticket, exit.ticket);
        state.note_cef(exit.ticket);
        assert!(!state.confirm(exit.ticket, owner(17), false, MONITOR));
        assert!(state.confirm(exit.ticket, owner(17), false, NORMAL));
    }

    #[test]
    fn exact_owner_rejects_foreign_and_stale_receipts_and_reentry() {
        let mut state = TransitionState::default();
        let entry = state
            .begin(owner(1), owner(17), false, NORMAL, MONITOR)
            .unwrap();
        let foreign = TransitionTicket {
            owner: owner(2),
            ..entry.ticket
        };
        assert!(
            state
                .begin(owner(1), owner(17), false, NORMAL, MONITOR)
                .is_none()
        );
        state.note_cef(foreign);
        assert!(!state.confirm(entry.ticket, owner(17), true, MONITOR));
        state.note_cef(entry.ticket);
        assert!(!state.confirm(foreign, owner(17), true, MONITOR));
        assert!(!state.confirm(entry.ticket, owner(18), true, MONITOR));
        assert!(state.confirm(entry.ticket, owner(17), true, MONITOR));
        assert!(!state.confirm(entry.ticket, owner(17), true, MONITOR));
    }

    #[test]
    fn timeout_does_not_turn_a_late_event_into_a_receipt() {
        let mut state = TransitionState::default();
        let entry = state
            .begin(owner(1), owner(17), false, NORMAL, MONITOR)
            .unwrap();
        state.expire(entry.ticket);
        state.note_cef(entry.ticket);
        assert!(!state.confirm(entry.ticket, owner(17), true, MONITOR));
        assert!(
            state
                .begin(owner(1), owner(17), false, NORMAL, MONITOR)
                .is_none()
        );
    }

    #[test]
    fn refuses_external_fullscreen_and_geometry_already_at_monitor_size() {
        let mut state = TransitionState::default();
        assert!(
            state
                .begin(owner(1), owner(17), true, MONITOR, MONITOR)
                .is_none()
        );
        assert!(
            state
                .begin(owner(1), owner(17), false, MONITOR, MONITOR)
                .is_none()
        );
    }

    #[test]
    fn f11_requires_fresh_plain_browser_keydown() {
        let mut event = KeyboardInputEvent {
            type_: KeyEventType::RAWKEYDOWN,
            windows_key_code: KEY_F11,
            ..KeyboardInputEvent::default()
        };
        assert!(fresh_f11(&event));
        for modifiers in [
            EventFlags::CEF_EVENTFLAG_IS_REPEAT.0,
            EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0,
            EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0,
            EventFlags::CEF_EVENTFLAG_ALT_DOWN.0,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0,
        ] {
            event.modifiers = modifiers;
            assert!(!fresh_f11(&event));
        }
        event.modifiers = 0;
        event.is_system_key = 1;
        assert!(!fresh_f11(&event));
        event.is_system_key = 0;
        event.type_ = KeyEventType::KEYUP;
        assert!(!fresh_f11(&event));
    }
}
