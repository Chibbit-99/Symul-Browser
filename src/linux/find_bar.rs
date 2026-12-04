//! Native find controls; no content extraction, renderer messages, or storage.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
};

use cef::*;

use super::navigation::ACTIVE_VIEW_ID;

pub(super) const OPEN_FIND: i32 = 131;
const KEY_F: i32 = 70;
const FIELD_ID: i32 = 132;
const STATUS_ID: i32 = 133;
const NEXT_ID: i32 = 134;
const PREVIOUS_ID: i32 = 135;
const CLOSE_ID: i32 = 136;
const PANEL_ID: i32 = 137;
const MAX_QUERY_CHARS: usize = 256;

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Find {
        text: String,
        forward: bool,
        next: bool,
    },
    Stop,
}

#[derive(Debug, Default, PartialEq, Eq)]
enum Badge {
    #[default]
    Blank,
    Pending,
    Unavailable,
    Matches {
        count: i32,
        ordinal: Option<i32>,
    },
}

impl Badge {
    fn label(&self) -> String {
        match self {
            Self::Blank => String::new(),
            Self::Pending => "Finding…".into(),
            Self::Unavailable => "Count unavailable".into(),
            Self::Matches { count: 0, .. } => "No matches".into(),
            Self::Matches {
                count,
                ordinal: Some(ordinal),
            } => format!("{ordinal} of {count}"),
            Self::Matches {
                count,
                ordinal: None,
            } => format!("{count} matches"),
        }
    }

    fn can_step(&self) -> bool {
        matches!(self, Self::Matches { count, .. } if *count > 0)
            || matches!(self, Self::Unavailable)
    }
}

#[derive(Debug)]
struct Pending {
    text: String,
    observed_id: Option<i32>,
}

#[derive(Debug)]
struct Session {
    browser: i32,
    desired: String,
    badge: Badge,
    pending: Option<Pending>,
}

#[derive(Debug, Default)]
struct Correlation {
    last_completed: Option<i32>,
    // Find() does not return its CEF identifier. An interrupted request may
    // still reply later with an identifier we've never observed. Don't show
    // counts again for that browser after losing unambiguous correlation.
    unavailable: bool,
}

#[derive(Debug, Default)]
struct FindState {
    session: Option<Session>,
    correlation: HashMap<i32, Correlation>,
}

impl FindState {
    fn open(&mut self, browser: i32) -> bool {
        match &self.session {
            Some(session) => session.browser == browser,
            None => {
                self.session = Some(Session {
                    browser,
                    desired: String::new(),
                    badge: Badge::Blank,
                    pending: None,
                });
                true
            }
        }
    }

    fn abandon(session: &mut Session, track: &mut Correlation) {
        if session.pending.take().is_some() {
            track.unavailable = true;
        }
        session.badge = Badge::Blank;
    }

    fn close(&mut self) -> Option<i32> {
        let mut session = self.session.take()?;
        let browser = session.browser;
        Self::abandon(&mut session, self.correlation.entry(browser).or_default());
        Some(browser)
    }

    fn retire(&mut self, browser: i32) -> bool {
        let was_searching = self
            .session
            .as_ref()
            .is_some_and(|session| session.browser == browser);
        if was_searching {
            let _ = self.close();
        }
        self.correlation.remove(&browser);
        was_searching
    }

    fn start(session: &mut Session, track: &Correlation, forward: bool, next: bool) -> Command {
        let text = session.desired.clone();
        if track.unavailable {
            session.badge = Badge::Unavailable;
        } else {
            session.badge = Badge::Pending;
            session.pending = Some(Pending {
                text: text.clone(),
                observed_id: None,
            });
        }
        Command::Find {
            text,
            forward,
            next,
        }
    }

    fn edit(&mut self, browser: i32, text: String) -> Option<Command> {
        let session = self.session.as_mut().filter(|s| s.browser == browser)?;
        if session.desired == text {
            return None;
        }
        session.desired = text;
        let track = self.correlation.entry(browser).or_default();
        if session.desired.is_empty() {
            Self::abandon(session, track);
            return Some(Command::Stop);
        }
        if session.pending.is_some() {
            return None; // Coalesce edits until the outstanding request finishes.
        }
        Some(Self::start(session, track, true, false))
    }

    fn step(&mut self, browser: i32, forward: bool) -> Option<Command> {
        let session = self.session.as_mut().filter(|s| s.browser == browser)?;
        if session.desired.is_empty() || !session.badge.can_step() {
            return None;
        }
        let track = self.correlation.entry(browser).or_default();
        Some(Self::start(session, track, forward, true))
    }

    fn result(
        &mut self,
        browser: i32,
        identifier: i32,
        count: i32,
        ordinal: i32,
        final_update: bool,
    ) -> Option<Command> {
        let session = self.session.as_mut().filter(|s| s.browser == browser)?;
        let track = self.correlation.entry(browser).or_default();
        if track.unavailable
            || identifier < 0
            || track.last_completed.is_some_and(|last| identifier <= last)
        {
            return None;
        }
        let pending = session.pending.as_mut()?;
        if pending
            .observed_id
            .is_some_and(|observed| observed != identifier)
        {
            // The API gives no mapping for unexpected concurrent identities.
            // Be honest rather than assigning a result to the current text.
            session.pending = None;
            track.unavailable = true;
            session.badge = Badge::Unavailable;
            return None;
        }
        pending.observed_id = Some(identifier);
        if !final_update {
            return None;
        }
        let superseded = pending.text != session.desired;
        session.pending = None;
        track.last_completed = Some(identifier);
        if superseded {
            return Some(Self::start(session, track, true, false));
        }
        session.badge = if count < 0 {
            Badge::Unavailable
        } else {
            Badge::Matches {
                count,
                ordinal: (1..=count).contains(&ordinal).then_some(ordinal),
            }
        };
        None
    }
}

/// A single hidden panel until the trusted host invokes the keyboard command.
#[derive(Clone)]
pub(super) struct FindBar {
    panel: Panel,
    state: Rc<RefCell<FindState>>,
}

impl FindBar {
    pub(super) fn build() -> Option<Self> {
        let state = Rc::new(RefCell::new(FindState::default()));
        let panel = panel_create(None)?;
        panel.set_id(PANEL_ID);
        panel.set_visible(0);
        let row = panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            inside_border_insets: Insets {
                top: 4,
                left: 8,
                bottom: 4,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;

        let mut editor = FindEditor::new(Rc::downgrade(&state));
        let input = textfield_create(Some(&mut editor))?;
        input.set_id(FIELD_ID);
        input.set_accessible_name(Some(&CefString::from("Find on this page")));
        input.set_placeholder_text(Some(&CefString::from("Find on this page")));
        let mut view = View::from(&input);
        panel.add_child_view(Some(&mut view));
        row.set_flex_for_view(Some(&mut view), 1);

        let mut status_delegate = FindStatus::new();
        let status = label_button_create(Some(&mut status_delegate), Some(&CefString::from("")))?;
        status.set_id(STATUS_ID);
        status.set_focusable(0);
        status.set_enabled(0);
        panel.add_child_view(Some(&mut View::from(&status)));
        for (id, caption, name) in [
            (PREVIOUS_ID, "↑", "Previous match"),
            (NEXT_ID, "↓", "Next match"),
            (CLOSE_ID, "×", "Close find"),
        ] {
            let mut delegate = FindButton::new(Rc::downgrade(&state));
            let button = label_button_create(Some(&mut delegate), Some(&CefString::from(caption)))?;
            button.set_id(id);
            button.set_accessible_name(Some(&CefString::from(name)));
            button.set_enabled(i32::from(id == CLOSE_ID));
            panel.add_child_view(Some(&mut View::from(&button)));
        }
        Some(Self { panel, state })
    }

    /// Attach above the main page deck in the existing window.
    pub(super) fn attach(&self, window: &Window) {
        window.add_child_view(Some(&mut View::from(&self.panel)));
        window.set_accelerator(OPEN_FIND, KEY_F, 0, 1, 0, 1);
    }

    /// The host also keeps this shortcut out of the title switcher's controls.
    pub(super) fn open(&self, window: &Window) -> bool {
        if window
            .focused_view()
            .is_some_and(|view| view.id() != FIELD_ID && view.as_textfield().is_some())
        {
            // Allow native text editing (especially uncommitted address drafts).
            return false;
        }
        let Some((_, browser)) = active(window) else {
            return false;
        };
        let Some(field) = input(window) else {
            return false;
        };
        if !self.state.borrow_mut().open(browser.identifier()) {
            return false;
        }
        self.panel.set_visible(1);
        window.layout();
        sync_controls(window, &self.state);
        field.request_focus();
        true
    }

    /// Dismiss before switching/hiding the owner browser, not after.
    pub(super) fn dismiss(&self, window: &Window, restore_page_focus: bool) -> bool {
        dismiss(window, &self.state, restore_page_focus)
    }

    pub(super) fn handler(&self) -> FindHandler {
        NativeFindResults::new(Rc::downgrade(&self.state))
    }

    /// An active-document commit (also a same-document URL change) invalidates the view.
    pub(super) fn document_changed(&self, browser: &mut Browser) {
        let owner = browser.identifier();
        let was_searching = self
            .state
            .borrow()
            .session
            .as_ref()
            .is_some_and(|session| session.browser == owner);
        if was_searching && let Some(window) = super::navigation::window_for_browser(Some(browser))
        {
            self.dismiss(&window, false);
        }
    }

    /// OnBeforeClose must not send Find or StopFinding to a closing browser.
    pub(super) fn browser_closed(&self, browser: i32, window: Option<&Window>) {
        let was_searching = self.state.borrow_mut().retire(browser);
        if was_searching && let Some(window) = window {
            hide(window, &self.state);
        }
    }
}

fn active(window: &Window) -> Option<(BrowserView, Browser)> {
    let view = window.view_for_id(ACTIVE_VIEW_ID)?.as_browser_view()?;
    let browser = view.browser()?;
    Some((view, browser))
}

fn input(window: &Window) -> Option<Textfield> {
    window.view_for_id(FIELD_ID)?.as_textfield()
}

fn sync_controls(window: &Window, state: &RefCell<FindState>) {
    let (label, step) = {
        let state = state.borrow();
        state
            .session
            .as_ref()
            .map_or((String::new(), false), |session| {
                (session.badge.label(), session.badge.can_step())
            })
    };
    if let Some(status) = window
        .view_for_id(STATUS_ID)
        .and_then(|view| view.as_button())
        .and_then(|button| button.as_label_button())
    {
        let label = CefString::from(label.as_str());
        status.set_text(Some(&label));
        status.set_accessible_name(Some(&label));
    }
    for id in [PREVIOUS_ID, NEXT_ID] {
        if let Some(button) = window.view_for_id(id) {
            button.set_enabled(i32::from(step));
        }
    }
}

fn dispatch(browser: &Browser, command: Option<Command>) {
    let (Some(host), Some(command)) = (browser.host(), command) else {
        return;
    };
    match command {
        Command::Find {
            text,
            forward,
            next,
        } => {
            let query = CefString::from(text.as_str());
            host.find(Some(&query), i32::from(forward), 0, i32::from(next));
        }
        Command::Stop => host.stop_finding(1),
    }
}

fn step(window: &Window, state: &RefCell<FindState>, forward: bool) {
    let Some((_, browser)) = active(window) else {
        return;
    };
    let change = state.borrow_mut().step(browser.identifier(), forward);
    sync_controls(window, state);
    dispatch(&browser, change);
}

fn dismiss(window: &Window, state: &RefCell<FindState>, restore_page_focus: bool) -> bool {
    let Some(owner) = state.borrow_mut().close() else {
        return false;
    };
    hide(window, state);
    if let Some((view, browser)) =
        active(window).filter(|(_, browser)| browser.identifier() == owner)
    {
        dispatch(&browser, Some(Command::Stop));
        if restore_page_focus {
            view.request_focus();
        }
    }
    true
}

fn hide(window: &Window, state: &RefCell<FindState>) {
    if let Some(field) = input(window) {
        field.set_text(Some(&CefString::from("")));
    }
    if let Some(panel) = window.view_for_id(PANEL_ID) {
        panel.set_visible(0);
    }
    window.layout();
    sync_controls(window, state);
}

fn bounded_query(raw: &str) -> String {
    raw.chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_QUERY_CHARS)
        .collect()
}

wrap_textfield_delegate! {
    struct FindEditor {
        state: Weak<RefCell<FindState>>,
    }

    impl ViewDelegate {}

    impl TextfieldDelegate {
        fn on_after_user_action(&self, field: Option<&mut Textfield>) {
            let (Some(state), Some(field)) = (self.state.upgrade(), field) else { return };
            let Some(window) = field.window() else { return };
            let Some((_, browser)) = active(&window) else { return };
            let raw = CefString::from(&field.text()).to_string();
            let query = bounded_query(&raw);
            if query != raw {
                field.set_text(Some(&CefString::from(query.as_str())));
            }
            let change = state.borrow_mut().edit(browser.identifier(), query);
            sync_controls(&window, &state);
            dispatch(&browser, change);
        }

        fn on_key_event(&self, field: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            let (Some(state), Some(field), Some(event)) = (self.state.upgrade(), field, event) else { return 0 };
            if field.has_focus() == 0 || !matches!(event.type_, KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN) {
                return 0;
            }
            let Some(window) = field.window() else { return 0 };
            use sys::cef_event_flags_t as Flag;
            let unsupported = Flag::EVENTFLAG_CONTROL_DOWN.0
                | Flag::EVENTFLAG_ALT_DOWN.0
                | Flag::EVENTFLAG_COMMAND_DOWN.0;
            if event.modifiers & unsupported != 0 {
                return 0;
            }
            match event.windows_key_code {
                27 => i32::from(dismiss(&window, &state, true)),
                13 => {
                    let forward = event.modifiers & Flag::EVENTFLAG_SHIFT_DOWN.0 == 0;
                    step(&window, &state, forward);
                    1
                }
                _ => 0,
            }
        }
    }
}

wrap_button_delegate! {
    struct FindStatus {}

    impl ViewDelegate {}
    impl ButtonDelegate {}
}

wrap_button_delegate! {
    struct FindButton {
        state: Weak<RefCell<FindState>>,
    }

    impl ViewDelegate {}

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(state), Some(button)) = (self.state.upgrade(), button) else { return };
            let Some(window) = button.window() else { return };
            match button.id() {
                PREVIOUS_ID => step(&window, &state, false),
                NEXT_ID => step(&window, &state, true),
                CLOSE_ID => { dismiss(&window, &state, true); }
                _ => {}
            }
        }
    }
}

wrap_find_handler! {
    struct NativeFindResults {
        state: Weak<RefCell<FindState>>,
    }

    impl FindHandler {
        fn on_find_result(
            &self,
            browser: Option<&mut Browser>,
            identifier: i32,
            count: i32,
            _selection: Option<&Rect>,
            ordinal: i32,
            final_update: i32,
        ) {
            let (Some(state), Some(browser)) = (self.state.upgrade(), browser) else { return };
            let Some(window) = super::navigation::window_for_browser(Some(browser)) else { return };
            let Some((_, active)) = active(&window) else { return };
            let owner = browser.identifier();
            if active.identifier() != owner {
                return;
            }
            let next = state.borrow_mut().result(owner, identifier, count, ordinal, final_update != 0);
            sync_controls(&window, &state);
            dispatch(&active, next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, forward: bool, next: bool) -> Command {
        Command::Find {
            text: text.into(),
            forward,
            next,
        }
    }

    fn badge(state: &FindState) -> &Badge {
        &state.session.as_ref().unwrap().badge
    }

    #[test]
    fn closing_a_background_browser_does_not_clear_the_visible_search() {
        let mut state = FindState::default();
        assert!(state.open(10));
        assert_eq!(
            state.edit(10, "previous".into()),
            Some(find("previous", true, false))
        );
        assert_eq!(state.close(), Some(10));
        assert!(state.open(20));
        assert_eq!(
            state.edit(20, "visible".into()),
            Some(find("visible", true, false))
        );
        assert!(!state.retire(10));
        assert_eq!(state.result(20, 6, 3, 1, true), None);
        assert_eq!(badge(&state).label(), "1 of 3");
        assert!(state.retire(20));
        assert!(state.session.is_none());
        assert!(state.correlation.is_empty());
    }

    #[test]
    fn rapid_edits_coalesce_and_never_publish_superseded_counts() {
        let mut state = FindState::default();
        assert!(state.open(10));
        assert_eq!(state.edit(10, "a".into()), Some(find("a", true, false)));
        assert_eq!(state.edit(10, "ab".into()), None);
        assert_eq!(state.edit(10, "abc".into()), None);
        assert_eq!(state.result(10, 5, 99, 1, false), None);
        assert_eq!(badge(&state), &Badge::Pending);
        assert_eq!(
            state.result(10, 5, 99, 1, true),
            Some(find("abc", true, false))
        );
        assert_eq!(badge(&state), &Badge::Pending);
        assert_eq!(state.result(10, 5, 77, 1, true), None);
        assert_eq!(badge(&state), &Badge::Pending);
        assert_eq!(state.result(10, 6, 3, 1, true), None);
        assert_eq!(badge(&state).label(), "1 of 3");
    }

    #[test]
    fn stopping_pending_request_suppresses_ambiguous_counts_on_reopen() {
        let mut state = FindState::default();
        assert!(state.open(10));
        let _ = state.edit(10, "old".into());
        assert_eq!(state.close(), Some(10));
        assert_eq!(state.result(10, 7, 12, 1, true), None);
        assert!(state.open(10));
        assert_eq!(state.edit(10, "new".into()), Some(find("new", true, false)));
        assert_eq!(state.result(10, 7, 12, 1, true), None);
        assert_eq!(state.result(10, 8, 2, 1, true), None);
        assert_eq!(badge(&state), &Badge::Unavailable);
        assert_eq!(state.step(10, false), Some(find("new", false, true)));
        assert_eq!(state.edit(10, String::new()), Some(Command::Stop));
        assert_eq!(badge(&state), &Badge::Blank);
    }

    #[test]
    fn results_are_bound_to_the_selected_browser_and_final_update() {
        let mut state = FindState::default();
        assert!(state.open(11));
        assert!(!state.open(99));
        let _ = state.edit(11, "page".into());
        assert_eq!(state.result(99, 1, 30, 1, true), None);
        assert_eq!(state.result(11, 2, 3, -1, false), None);
        assert_eq!(badge(&state), &Badge::Pending);
        assert_eq!(state.result(11, 2, 3, 1, true), None);
        assert_eq!(badge(&state).label(), "1 of 3");
        assert_eq!(state.step(11, false), Some(find("page", false, true)));
        assert_eq!(state.result(11, 3, 3, 3, true), None);
        assert_eq!(badge(&state).label(), "3 of 3");
        assert_eq!(state.step(11, true), Some(find("page", true, true)));
        assert_eq!(state.result(11, 4, 0, 0, true), None);
        assert_eq!(badge(&state).label(), "No matches");
        assert_eq!(state.step(11, true), None);
    }

    #[test]
    fn inconsistent_ids_and_negative_totals_do_not_invent_a_count() {
        let mut state = FindState::default();
        assert!(state.open(12));
        let _ = state.edit(12, "page".into());
        let _ = state.result(12, 9, 4, 0, false);
        let _ = state.result(12, 10, 3, 1, true);
        assert_eq!(badge(&state), &Badge::Unavailable);
        let _ = state.close();
        assert!(state.open(13));
        let _ = state.edit(13, "page".into());
        let _ = state.result(13, 11, -1, -1, true);
        assert_eq!(badge(&state), &Badge::Unavailable);
    }

    #[test]
    fn query_cap_drops_controls_and_keeps_whole_unicode_scalars() {
        assert_eq!(bounded_query("a\nb\u{7}"), "ab");
        let query = bounded_query(&"🚀".repeat(MAX_QUERY_CHARS + 10));
        assert_eq!(query.chars().count(), MAX_QUERY_CHARS);
        assert_eq!(query, "🚀".repeat(MAX_QUERY_CHARS));
    }
}
