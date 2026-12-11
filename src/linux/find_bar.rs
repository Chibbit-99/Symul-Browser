//! Native find controls; no content extraction, renderer messages, or storage.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
};

use cef::*;

use super::{navigation::ACTIVE_VIEW_ID, tabs::Tabs};

pub(super) const OPEN_FIND: i32 = 131;
const KEY_F: i32 = 70;
const KEY_G: i32 = 71;
const KEY_RETURN: i32 = 13;
const KEY_ESCAPE: i32 = 27;
const KEY_F3: i32 = 114;
const FIELD_ID: i32 = 132;
const STATUS_ID: i32 = 133;
const NEXT_ID: i32 = 134;
const PREVIOUS_ID: i32 = 135;
const CLOSE_ID: i32 = 136;
const PANEL_ID: i32 = 137;
pub(super) const OPEN_FIND_CASE: i32 = 138;
const CASE_BUTTON_ID: i32 = 139;
const CLEAR_BUTTON_ID: i32 = 140;
const UNDO_CLEAR_BUTTON_ID: i32 = 952;
const CASE_WIDTH: i32 = 144;
const OPTION_HEIGHT: i32 = 24;
const CLEAR_WIDTH: i32 = 96;
// 144 + 96 + 52 + two 6px gaps + two 8px insets = 320px.
const UNDO_CLEAR_WIDTH: i32 = 52;
const UNDO_CLEAR_MIN_WIDTH: i32 = CASE_WIDTH + CLEAR_WIDTH + UNDO_CLEAR_WIDTH + 12 + 16;
const MAX_QUERY_CHARS: usize = 256;

fn live_step_key(kind: KeyEventType, key: i32, modifiers: u32, system: i32) -> Option<bool> {
    use sys::cef_event_flags_t as Flag;
    const SHIFT: u32 = Flag::CEF_EVENTFLAG_SHIFT_DOWN.0;
    const CTRL: u32 = Flag::CEF_EVENTFLAG_CONTROL_DOWN.0;
    const ALLOWED: u32 = SHIFT
        | CTRL
        | Flag::CEF_EVENTFLAG_CAPS_LOCK_ON.0
        | Flag::CEF_EVENTFLAG_NUM_LOCK_ON.0
        | Flag::CEF_EVENTFLAG_SCROLL_LOCK_ON.0;
    // The native Find textfield accepts one press, not releases or repeats.
    if kind != KeyEventType::RAWKEYDOWN || system != 0 || modifiers & !ALLOWED != 0 {
        return None;
    }
    match (key, modifiers & CTRL) {
        (KEY_F3, 0) | (KEY_G, CTRL) => Some(modifiers & SHIFT == 0),
        _ => None,
    }
}

pub(super) fn find_button_escape(kind: KeyEventType, key: i32, flags: u32, system: i32) -> bool {
    use sys::cef_event_flags_t as Flag;
    const ALLOWED: u32 = Flag::CEF_EVENTFLAG_CAPS_LOCK_ON.0
        | Flag::CEF_EVENTFLAG_NUM_LOCK_ON.0
        | Flag::CEF_EVENTFLAG_SCROLL_LOCK_ON.0;
    // Native non-editor controls use the window's post-target callback.
    // Do not intercept alternate shortcuts, repeats or release/char events.
    kind == KeyEventType::RAWKEYDOWN && key == KEY_ESCAPE && system == 0 && flags & !ALLOWED == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FindEnter {
    Pass,
    Consume,
    Step(bool),
}

fn find_enter(kind: KeyEventType, modifiers: u32, system: i32) -> FindEnter {
    use sys::cef_event_flags_t as Flag;
    const SHIFT: u32 = Flag::CEF_EVENTFLAG_SHIFT_DOWN.0;
    const REPEAT: u32 = Flag::CEF_EVENTFLAG_IS_REPEAT.0;
    const ALLOWED: u32 = SHIFT
        | REPEAT
        | Flag::CEF_EVENTFLAG_IS_KEY_PAD.0
        | Flag::CEF_EVENTFLAG_CAPS_LOCK_ON.0
        | Flag::CEF_EVENTFLAG_NUM_LOCK_ON.0
        | Flag::CEF_EVENTFLAG_SCROLL_LOCK_ON.0;
    if system != 0 || modifiers & !ALLOWED != 0 {
        return FindEnter::Pass;
    }
    match kind {
        KeyEventType::RAWKEYDOWN if modifiers & REPEAT == 0 => {
            FindEnter::Step(modifiers & SHIFT == 0)
        }
        // A translated keydown or repetition must not step or fall through
        // to a native default after the physical press has been handled.
        KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN => FindEnter::Consume,
        _ => FindEnter::Pass,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    IgnoreCase,
    MatchCase,
}

impl Mode {
    fn toggled(self) -> Self {
        match self {
            Self::IgnoreCase => Self::MatchCase,
            Self::MatchCase => Self::IgnoreCase,
        }
    }

    fn option_labels(self) -> (&'static str, &'static str) {
        match self {
            Self::IgnoreCase => ("Match case: Off", "Match case is off. Enable match case."),
            Self::MatchCase => ("Match case: On", "Match case is on. Disable match case."),
        }
    }

    fn field_name(self) -> &'static str {
        match self {
            Self::IgnoreCase => "Find on this page",
            Self::MatchCase => "Find (match case)",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Find {
        text: String,
        mode: Mode,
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

    fn captions(&self, mode: Mode) -> (String, String) {
        let full = self.label();
        if mode == Mode::IgnoreCase {
            return (full.clone(), full);
        }
        let visible = match self {
            Self::Blank => "Aa".into(),
            Self::Pending => "Aa …".into(),
            Self::Unavailable => "Aa ?".into(),
            Self::Matches { count, .. } if *count > 999 => "Aa 999+".into(),
            Self::Matches {
                count,
                ordinal: Some(ordinal),
            } => format!("Aa {ordinal}/{count}"),
            Self::Matches { count, .. } => format!("Aa {count}"),
        };
        let accessible = if full.is_empty() {
            "Match case".into()
        } else {
            format!("Match case, {full}")
        };
        (visible, accessible)
    }

    fn can_step(&self) -> bool {
        matches!(self, Self::Matches { count, .. } if *count > 0)
            || matches!(self, Self::Unavailable)
    }
}

#[derive(Debug)]
struct Pending {
    text: String,
    mode: Mode,
    observed_id: Option<i32>,
    // Hold replies until the restored text and focus reach the exact field.
    undo_dispatch: Option<Rc<()>>,
}

#[derive(Debug)]
struct Session {
    browser: i32,
    desired: String,
    mode: Mode,
    badge: Badge,
    pending: Option<Pending>,
    // Only a deliberate Clear of an exact settled query may fill this slot.
    cleared_query: Option<String>,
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
    fn open(&mut self, browser: i32, mode: Mode) -> Result<Option<Command>, ()> {
        let Some(session) = &mut self.session else {
            self.session = Some(Session {
                browser,
                desired: String::new(),
                mode,
                badge: Badge::Blank,
                pending: None,
                cleared_query: None,
            });
            return Ok(None);
        };
        if session.browser != browser {
            return Err(());
        }
        if session.mode == mode {
            return Ok(None); // Repeating an explicit mode neither toggles it nor repeats Find.
        }
        session.mode = mode;
        session.cleared_query = None;
        if session.desired.is_empty() || session.pending.is_some() {
            return Ok(None);
        }
        let track = self.correlation.entry(browser).or_default();
        Ok(Some(Self::start(session, track, true, false)))
    }

    fn replacement_end(&self, browser: i32, mode: Mode, displayed: &str) -> Option<u32> {
        let session = self.session.as_ref()?;
        if session.mode != mode
            || session.browser != browser
            || displayed.is_empty()
            || displayed.contains('\u{fffd}')
            || session.desired != displayed
        {
            return None;
        }
        u32::try_from(displayed.encode_utf16().count()).ok()
    }

    fn toggle_mode(&mut self, browser: i32) -> Result<(Mode, Option<Command>), ()> {
        let session = self
            .session
            .as_ref()
            .filter(|s| s.browser == browser)
            .ok_or(())?;
        let mode = session.mode.toggled();
        Ok((mode, self.open(browser, mode)?))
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
                mode: session.mode,
                observed_id: None,
                undo_dispatch: None,
            });
        }
        Command::Find {
            text,
            mode: session.mode,
            forward,
            next,
        }
    }

    fn edit(&mut self, browser: i32, text: String) -> Option<Command> {
        let session = self.session.as_mut().filter(|s| s.browser == browser)?;
        if session.desired == text {
            return None;
        }
        session.cleared_query = None;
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

    fn clear_visible(&mut self, browser: i32, displayed: &str) -> Option<Command> {
        let session = self.session.as_ref()?;
        if session.browser != browser || displayed.is_empty() || session.desired != displayed {
            return None;
        }
        let settled = session.pending.is_none() && matches!(session.badge, Badge::Matches { .. });
        let command = self.edit(browser, String::new())?;
        if settled {
            self.session.as_mut()?.cleared_query = Some(displayed.to_owned());
        }
        Some(command)
    }

    fn undo_clear_visible(
        &mut self,
        browser: i32,
        displayed: &str,
    ) -> Option<(String, Command, Rc<()>)> {
        if self
            .correlation
            .get(&browser)
            .is_none_or(|track| track.unavailable)
        {
            return None;
        }
        let session = self.session.as_mut()?;
        if session.browser != browser
            || !displayed.is_empty()
            || !session.desired.is_empty()
            || session.pending.is_some()
            || session.badge != Badge::Blank
        {
            return None;
        }
        let text = session.cleared_query.take()?;
        let command = self.edit(browser, text.clone())?;
        let pending = self.session.as_mut()?.pending.as_mut()?;
        let token = Rc::new(());
        pending.undo_dispatch = Some(Rc::clone(&token));
        Some((text, command, token))
    }

    fn finish_undo_dispatch(
        &mut self,
        browser: i32,
        text: &str,
        token: &Rc<()>,
        ready: bool,
    ) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        let Some(pending) = &mut session.pending else {
            return false;
        };
        if session.browser != browser
            || session.desired != text
            || session.mode != pending.mode
            || pending.text != text
            || pending.observed_id.is_some()
            || !pending
                .undo_dispatch
                .as_ref()
                .is_some_and(|current| Rc::ptr_eq(current, token))
        {
            return false;
        }
        if ready {
            pending.undo_dispatch = None;
        } else {
            // No Find was sent. Don't leave a phantom outstanding request.
            session.pending = None;
            session.badge = Badge::Blank;
        }
        ready
    }

    fn step_visible(&mut self, browser: i32, displayed: &str, forward: bool) -> Option<Command> {
        let session = self.session.as_ref()?;
        if session.browser != browser
            || session.desired != displayed
            || session.pending.is_some()
            || !matches!(session.badge, Badge::Matches { count, .. } if count > 0)
        {
            return None;
        }
        self.step(browser, forward)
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
        if pending.undo_dispatch.is_some() {
            return None;
        }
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
        let superseded = pending.text != session.desired || pending.mode != session.mode;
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
    pub(super) fn build(tabs: Weak<Tabs>) -> Option<Self> {
        let state = Rc::new(RefCell::new(FindState::default()));
        let panel = panel_create(None)?;
        panel.set_id(PANEL_ID);
        panel.set_visible(0);
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;

        // The option consumes height only while Find is visible. Retain the
        // exact original search/count/arrows/close row and its full width.
        let options = panel_create(None)?;
        options.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            inside_border_insets: Insets {
                left: 8,
                right: 8,
                ..Insets::default()
            },
            ..BoxLayoutSettings::default()
        }))?;
        let mut case_delegate = FindOptionButton::new(Rc::downgrade(&state), CASE_BUTTON_ID);
        let case_button = label_button_create(
            Some(&mut case_delegate),
            Some(&CefString::from(Mode::IgnoreCase.option_labels().0)),
        )?;
        case_button.set_id(CASE_BUTTON_ID);
        case_button.set_focusable(1);
        show_case_option(&case_button, None);
        options.add_child_view(Some(&mut View::from(&case_button)));
        let mut clear_delegate = FindOptionButton::new(Rc::downgrade(&state), CLEAR_BUTTON_ID);
        let clear = label_button_create(
            Some(&mut clear_delegate),
            Some(&CefString::from("Clear query")),
        )?;
        let clear_name = CefString::from("Clear Find query");
        clear.set_id(CLEAR_BUTTON_ID);
        clear.set_accessible_name(Some(&clear_name));
        clear.set_tooltip_text(Some(&clear_name));
        clear.set_enabled(0);
        clear.set_focusable(1);
        options.add_child_view(Some(&mut View::from(&clear)));
        let mut undo_delegate = FindOptionButton::new(Rc::downgrade(&state), UNDO_CLEAR_BUTTON_ID);
        let undo = label_button_create(Some(&mut undo_delegate), Some(&CefString::from("Undo")))?;
        let undo_name = CefString::from("Undo Clear Find query");
        undo.set_id(UNDO_CLEAR_BUTTON_ID);
        undo.set_accessible_name(Some(&undo_name));
        undo.set_tooltip_text(Some(&undo_name));
        undo.set_enabled(0);
        undo.set_visible(0);
        undo.set_focusable(1);
        options.add_child_view(Some(&mut View::from(&undo)));
        panel.add_child_view(Some(&mut View::from(&options)));

        let search_row = panel_create(None)?;
        let row = search_row.set_to_box_layout(Some(&BoxLayoutSettings {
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

        let mut editor = FindEditor::new(Rc::downgrade(&state), tabs);
        let input = textfield_create(Some(&mut editor))?;
        input.set_id(FIELD_ID);
        set_field_mode(&input, Mode::IgnoreCase);
        let mut view = View::from(&input);
        search_row.add_child_view(Some(&mut view));
        row.set_flex_for_view(Some(&mut view), 1);

        let mut status_delegate = FindStatus::new();
        let status = label_button_create(Some(&mut status_delegate), Some(&CefString::from("")))?;
        status.set_id(STATUS_ID);
        status.set_focusable(0);
        status.set_enabled(0);
        search_row.add_child_view(Some(&mut View::from(&status)));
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
            search_row.add_child_view(Some(&mut View::from(&button)));
        }
        panel.add_child_view(Some(&mut View::from(&search_row)));
        Some(Self { panel, state })
    }

    /// Attach above the main page deck in the existing window.
    pub(super) fn attach(&self, window: &Window) {
        window.add_child_view(Some(&mut View::from(&self.panel)));
        window.set_accelerator(OPEN_FIND, KEY_F, 0, 1, 0, 1);
        window.set_accelerator(OPEN_FIND_CASE, KEY_F, 1, 1, 0, 1);
    }

    /// The host also keeps this shortcut out of the title switcher's controls.
    pub(super) fn open(&self, window: &Window, mode: Mode) -> bool {
        if window
            .focused_view()
            .is_some_and(|view| view.id() != FIELD_ID && view.as_textfield().is_some())
        {
            // Allow native text editing (especially uncommitted address drafts).
            return false;
        }
        let Some((view, browser)) = active(window).filter(|(_, browser)| browser.is_valid() != 0)
        else {
            return false;
        };
        let Some(field) = input(window) else {
            return false;
        };
        if self.select_visible_query(window, &view, &browser, &field, mode) {
            return true;
        }
        let Ok(change) = self.state.borrow_mut().open(browser.identifier(), mode) else {
            return false;
        };
        set_field_mode(&field, mode);
        if self.panel.is_visible() == 0 {
            self.panel.set_visible(1);
            window.layout();
        }
        sync_controls(window, &self.state);
        if field.has_focus() == 0 {
            field.request_focus();
        }
        dispatch(&browser, change);
        true
    }

    fn select_visible_query(
        &self,
        window: &Window,
        view: &BrowserView,
        browser: &Browser,
        field: &Textfield,
        mode: Mode,
    ) -> bool {
        if currently_on(ThreadId::UI) == 0
            || window.is_active() == 0
            || window.is_closed() != 0
            || view.is_valid() == 0
            || view.is_attached() == 0
            || view.is_drawn() == 0
            || self.panel.is_valid() == 0
            || self.panel.is_drawn() == 0
            || field.is_valid() == 0
            || field.is_drawn() == 0
            || field.is_enabled() == 0
            || field.has_focus() == 0
        {
            return false;
        }
        let (Some(mut focused), Some(mut panel), Some(mut field_panel)) = (
            window.focused_view(),
            window.view_for_id(PANEL_ID),
            field.parent_view().and_then(|row| row.parent_view()),
        ) else {
            return false;
        };
        if field.is_same(Some(&mut focused)) == 0
            || self.panel.is_same(Some(&mut panel)) == 0
            || self.panel.is_same(Some(&mut field_panel)) == 0
        {
            return false;
        }

        let browser_id = browser.identifier();
        let text = CefString::from(&field.text()).to_string();
        let end = self
            .state
            .try_borrow()
            .ok()
            .and_then(|state| state.replacement_end(browser_id, mode, &text));
        let Some(end) = end else {
            return false;
        };
        // Views SetSelectedRange changes selection without writing to the
        // primary-selection clipboard. Do not call Find, change focus, or
        // hold the state borrow through this native operation.
        field.select_range(Some(&Range { from: 0, to: end }));
        true
    }

    pub(super) fn step_from_shortcut(
        &self,
        window: &Window,
        browser: &Browser,
        emitter: &Textfield,
        forward: bool,
    ) -> Option<()> {
        let mut panel = window.view_for_id(PANEL_ID)?;
        let mut focused = window.focused_view()?;
        let field = input(window)?;
        let mut row = field.parent_view()?;
        let mut field_panel = row.parent_view()?;
        let direction = if forward { NEXT_ID } else { PREVIOUS_ID };
        let button = window.view_for_id(direction)?;
        let button_row = button.parent_view()?;
        if self.panel.is_drawn() == 0
            || self.panel.is_same(Some(&mut panel)) == 0
            || self.panel.is_same(Some(&mut field_panel)) == 0
            || field.is_valid() == 0
            || field.is_drawn() == 0
            || field.is_enabled() == 0
            || field.has_focus() == 0
            || field.is_same(Some(&mut focused)) == 0
            || field.is_same(Some(&mut View::from(emitter))) == 0
            || button.as_button().is_none()
            || button.is_valid() == 0
            || button.is_attached() == 0
            || button.is_drawn() == 0
            || button.is_enabled() == 0
            || button_row.is_same(Some(&mut row)) == 0
        {
            return None;
        }
        let displayed = CefString::from(&field.text()).to_string();
        let change = self.state.try_borrow_mut().ok()?.step_visible(
            browser.identifier(),
            &displayed,
            forward,
        )?;
        dispatch(browser, Some(change));
        sync_controls(window, &self.state);
        Some(())
    }

    pub(super) fn is_open(&self) -> bool {
        self.panel.is_visible() != 0
    }

    /// Dismiss before switching/hiding the owner browser, not after.
    pub(super) fn dismiss(&self, window: &Window, restore_page_focus: bool) -> bool {
        dismiss(window, &self.state, restore_page_focus)
    }

    pub(super) fn dismiss_from_focused_button(&self, window: &Window) -> bool {
        let owned_browser = || -> Option<Browser> {
            if currently_on(ThreadId::UI) == 0 || self.panel.is_drawn() == 0 {
                return None;
            }
            let mut panel = window.view_for_id(PANEL_ID)?;
            let focused = window.focused_view()?.as_button()?;
            let id = focused.id();
            if !matches!(
                id,
                PREVIOUS_ID
                    | NEXT_ID
                    | CLOSE_ID
                    | CASE_BUTTON_ID
                    | CLEAR_BUTTON_ID
                    | UNDO_CLEAR_BUTTON_ID
            ) || self.panel.is_same(Some(&mut panel)) == 0
                || focused.is_valid() == 0
                || focused.is_attached() == 0
                || focused.is_drawn() == 0
                || focused.is_enabled() == 0
                || focused.has_focus() == 0
            {
                return None;
            }
            option_owner(window, &focused, id)
        };
        let Some(browser) = owned_browser() else {
            return false;
        };
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return false;
        };
        let owner = browser.identifier();
        if state
            .session
            .as_ref()
            .is_none_or(|session| session.browser != owner)
        {
            return false;
        }
        let Some(closed) = state.close() else {
            return false;
        };
        drop(state);
        if let Some(view) = finish_dismiss(window, &self.state, closed)
            && window.is_active() != 0
            && view.is_drawn() != 0
            && window
                .view_for_id(ACTIVE_VIEW_ID)
                .is_some_and(|mut current| view.is_same(Some(&mut current)) != 0)
        {
            view.request_focus();
        }
        true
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

fn set_field_mode(field: &Textfield, mode: Mode) {
    let name = CefString::from(mode.field_name());
    field.set_accessible_name(Some(&name));
    field.set_placeholder_text(Some(&name));
}

fn show_case_option(button: &LabelButton, mode: Option<Mode>) {
    let (caption, name) = mode.unwrap_or_default().option_labels();
    if CefString::from(&button.text()).to_string() != caption {
        button.set_text(Some(&CefString::from(caption)));
    }
    let name = CefString::from(name);
    button.set_accessible_name(Some(&name));
    button.set_tooltip_text(Some(&name));
    button.set_enabled(i32::from(mode.is_some()));
}

fn sync_controls(window: &Window, state: &RefCell<FindState>) {
    let ((label, accessible), step, mode, can_clear, can_undo) = {
        let state = state.borrow();
        state.session.as_ref().map_or_else(
            || {
                (
                    Badge::Blank.captions(Mode::IgnoreCase),
                    false,
                    None,
                    false,
                    false,
                )
            },
            |session| {
                (
                    session.badge.captions(session.mode),
                    session.badge.can_step(),
                    Some(session.mode),
                    !session.desired.is_empty(),
                    session.cleared_query.is_some(),
                )
            },
        )
    };
    if let Some(status) = window
        .view_for_id(STATUS_ID)
        .and_then(|view| view.as_button())
        .and_then(|button| button.as_label_button())
    {
        if CefString::from(&status.text()).to_string() != label {
            status.set_text(Some(&CefString::from(label.as_str())));
        }
        let accessible = CefString::from(accessible.as_str());
        status.set_accessible_name(Some(&accessible));
        status.set_tooltip_text(Some(&accessible));
    }
    if let Some(option) = window
        .view_for_id(CASE_BUTTON_ID)
        .and_then(|view| view.as_button())
        .and_then(|button| button.as_label_button())
    {
        show_case_option(&option, mode);
    }
    if let Some(button) = window.view_for_id(CLEAR_BUTTON_ID) {
        button.set_enabled(i32::from(can_clear));
    }
    for id in [PREVIOUS_ID, NEXT_ID] {
        if let Some(button) = window.view_for_id(id) {
            button.set_enabled(i32::from(step));
        }
    }
    if let Some(button) = window.view_for_id(UNDO_CLEAR_BUTTON_ID) {
        let enabled = i32::from(
            can_undo && window.client_area_bounds_in_screen().width >= UNDO_CLEAR_MIN_WIDTH,
        );
        if button.is_visible() != enabled {
            button.set_enabled(enabled);
            button.set_visible(enabled);
            window.layout();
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
            mode,
            forward,
            next,
        } => {
            let query = CefString::from(text.as_str());
            host.find(
                Some(&query),
                i32::from(forward),
                i32::from(mode == Mode::MatchCase),
                i32::from(next),
            );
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
    if let Some(view) = finish_dismiss(window, state, owner)
        && restore_page_focus
    {
        view.request_focus();
    }
    true
}

fn finish_dismiss(window: &Window, state: &RefCell<FindState>, owner: i32) -> Option<BrowserView> {
    hide(window, state);
    let (view, browser) = active(window).filter(|(_, browser)| browser.identifier() == owner)?;
    dispatch(&browser, Some(Command::Stop));
    Some(view)
}

fn hide(window: &Window, state: &RefCell<FindState>) {
    if let Some(field) = input(window) {
        field.set_text(Some(&CefString::from("")));
        set_field_mode(&field, Mode::IgnoreCase);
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
        tabs: Weak<Tabs>,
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
            if event.windows_key_code == KEY_RETURN {
                return match find_enter(event.type_, event.modifiers, event.is_system_key) {
                    FindEnter::Pass => 0,
                    FindEnter::Consume => 1,
                    FindEnter::Step(forward) => {
                        if let Some(tabs) = self.tabs.upgrade() {
                            tabs.step_live_find(&window, field, forward);
                        }
                        1
                    }
                };
            }
            if let Some(forward) = live_step_key(event.type_, event.windows_key_code, event.modifiers, event.is_system_key) {
                return i32::from(self.tabs.upgrade().is_some_and(|tabs| {
                    tabs.step_live_find(&window, field, forward)
                }));
            }
            use sys::cef_event_flags_t as Flag;
            let unsupported = Flag::EVENTFLAG_CONTROL_DOWN.0
                | Flag::EVENTFLAG_ALT_DOWN.0
                | Flag::EVENTFLAG_COMMAND_DOWN.0;
            if event.modifiers & unsupported != 0 {
                return 0;
            }
            match event.windows_key_code {
                KEY_ESCAPE => i32::from(dismiss(&window, &state, true)),
                _ => 0,
            }
        }
    }
}

fn option_owner(window: &Window, button: &Button, id: i32) -> Option<Browser> {
    if window.is_valid() == 0 || window.is_closed() != 0 || window.is_active() == 0 {
        return None;
    }
    let panel = window.view_for_id(PANEL_ID)?;
    let mut option_row_parent = button.parent_view()?.parent_view()?;
    if panel.is_drawn() == 0
        || panel.is_same(Some(&mut option_row_parent)) == 0
        || window
            .view_for_id(id)?
            .is_same(Some(&mut View::from(button)))
            == 0
    {
        return None;
    }
    let (view, mut browser) = active(window)?;
    if view.is_valid() == 0
        || view.is_attached() == 0
        || view.is_drawn() == 0
        || browser.is_valid() == 0
        || browser_view_get_for_browser(Some(&mut browser))?.is_same(Some(&mut View::from(&view)))
            == 0
    {
        return None;
    }
    let owner = view.window()?;
    (owner.is_same(Some(&mut View::from(window))) != 0).then_some(browser)
}

fn field_is_live(window: &Window, field: &Textfield) -> bool {
    let view = View::from(field);
    view.is_valid() != 0
        && view.is_drawn() != 0
        && view.is_enabled() != 0
        && view
            .parent_view()
            .and_then(|parent| parent.parent_view())
            .is_some_and(|mut parent| {
                window
                    .view_for_id(PANEL_ID)
                    .is_some_and(|panel| panel.is_same(Some(&mut parent)) != 0)
            })
}

fn clear_query(
    window: &Window,
    button: &Button,
    browser: &Browser,
    field: &Textfield,
    state: &RefCell<FindState>,
) {
    if !field_is_live(window, field) {
        return;
    }
    let displayed = CefString::from(&field.text()).to_string();
    let Some(stop) = state
        .borrow_mut()
        .clear_visible(browser.identifier(), &displayed)
    else {
        return;
    };
    dispatch(browser, Some(stop));
    let still_owned = || {
        field_is_live(window, field)
            && option_owner(window, button, CLEAR_BUTTON_ID)
                .is_some_and(|mut current| browser.is_same(Some(&mut current)) != 0)
            && state.borrow().session.as_ref().is_some_and(|session| {
                session.browser == browser.identifier() && session.desired.is_empty()
            })
    };
    if still_owned() {
        field.set_text(Some(&CefString::from("")));
        if still_owned() {
            // Before disabling the now-empty Clear control, restore input focus.
            field.request_focus();
            if still_owned() {
                sync_controls(window, state);
            }
        }
    }
}

fn undo_clear_query(
    window: &Window,
    button: &Button,
    browser: &Browser,
    field: &Textfield,
    state: &RefCell<FindState>,
) {
    if window.client_area_bounds_in_screen().width < UNDO_CLEAR_MIN_WIDTH
        || !field_is_live(window, field)
        || !option_owner(window, button, UNDO_CLEAR_BUTTON_ID)
            .is_some_and(|mut current| browser.is_same(Some(&mut current)) != 0)
    {
        return;
    }
    let displayed = CefString::from(&field.text()).to_string();
    let Some((restored, command, token)) = state
        .borrow_mut()
        .undo_clear_visible(browser.identifier(), &displayed)
    else {
        return;
    };
    let owns_field = || {
        if window.is_valid() == 0
            || window.is_closed() != 0
            || window.is_active() == 0
            || !field_is_live(window, field)
            || window
                .view_for_id(FIELD_ID)
                .is_none_or(|mut current| field.is_same(Some(&mut current)) == 0)
        {
            return false;
        }
        let Some((view, mut current)) = active(window) else {
            return false;
        };
        view.is_valid() != 0
            && view.is_attached() != 0
            && view.is_drawn() != 0
            && current.is_valid() != 0
            && browser.is_same(Some(&mut current)) != 0
            && view
                .window()
                .is_some_and(|owner| owner.is_same(Some(&mut View::from(window))) != 0)
    };
    let ready = (|| {
        if !owns_field() {
            return false;
        }
        field.set_text(Some(&CefString::from(restored.as_str())));
        if !owns_field() || CefString::from(&field.text()).to_string() != restored {
            return false;
        }
        // Keep the editor focused before sync hides the single-use button.
        field.request_focus();
        sync_controls(window, state);
        // The retired action is no longer authority.
        owns_field()
            && field.has_focus() != 0
            && window
                .focused_view()
                .is_some_and(|mut current| field.is_same(Some(&mut current)) != 0)
            && CefString::from(&field.text()).to_string() == restored
    })();
    let browser_id = browser.identifier();
    let dispatch_owned = state
        .borrow_mut()
        .finish_undo_dispatch(browser_id, &restored, &token, ready);
    if dispatch_owned {
        dispatch(browser, Some(command));
    } else if !ready && owns_field() {
        sync_controls(window, state);
    }
}

wrap_button_delegate! {
    struct FindOptionButton {
        state: Weak<RefCell<FindState>>,
        id: i32,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size {
                width: match self.id {
                    CLEAR_BUTTON_ID => CLEAR_WIDTH,
                    UNDO_CLEAR_BUTTON_ID => UNDO_CLEAR_WIDTH,
                    _ => CASE_WIDTH,
                },
                height: OPTION_HEIGHT,
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let (Some(state), Some(button)) = (self.state.upgrade(), button) else { return };
            if button.is_valid() == 0 || button.is_enabled() == 0 || button.is_drawn() == 0 {
                return;
            }
            let Some(window) = button.window() else { return };
            let (Some(browser), Some(field)) =
                (option_owner(&window, button, self.id), input(&window))
            else { return };
            match self.id {
                CLEAR_BUTTON_ID => {
                    clear_query(&window, button, &browser, &field, &state);
                    return;
                }
                UNDO_CLEAR_BUTTON_ID => {
                    undo_clear_query(&window, button, &browser, &field, &state);
                    return;
                }
                _ => {}
            }
            let Ok((mode, command)) = state.borrow_mut().toggle_mode(browser.identifier())
            else { return };
            set_field_mode(&field, mode);
            sync_controls(&window, &state);
            // Return to the existing input without replacing its text or selection.
            field.request_focus();
            dispatch(&browser, command);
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

    #[test]
    fn window_find_escape_accepts_only_plain_initial_escape() {
        use sys::cef_event_flags_t as Flag;
        let down = KeyEventType::RAWKEYDOWN;
        let locks = Flag::CEF_EVENTFLAG_CAPS_LOCK_ON.0
            | Flag::CEF_EVENTFLAG_NUM_LOCK_ON.0
            | Flag::CEF_EVENTFLAG_SCROLL_LOCK_ON.0;
        assert!(find_button_escape(down, KEY_ESCAPE, 0, 0));
        assert!(find_button_escape(down, KEY_ESCAPE, locks, 0));
        assert!(!find_button_escape(down, KEY_RETURN, 0, 0));
        assert!(!find_button_escape(down, KEY_ESCAPE, 0, 1));
        for event in [
            KeyEventType::KEYDOWN,
            KeyEventType::KEYUP,
            KeyEventType::CHAR,
        ] {
            assert!(!find_button_escape(event, KEY_ESCAPE, 0, 0));
        }
        for flag in [
            Flag::CEF_EVENTFLAG_SHIFT_DOWN,
            Flag::CEF_EVENTFLAG_CONTROL_DOWN,
            Flag::CEF_EVENTFLAG_ALT_DOWN,
            Flag::CEF_EVENTFLAG_COMMAND_DOWN,
            Flag::CEF_EVENTFLAG_ALTGR_DOWN,
            Flag::CEF_EVENTFLAG_IS_KEY_PAD,
            Flag::CEF_EVENTFLAG_IS_REPEAT,
        ] {
            assert!(!find_button_escape(down, KEY_ESCAPE, locks | flag.0, 0));
        }
    }

    fn find(text: &str, forward: bool, next: bool) -> Command {
        Command::Find {
            text: text.into(),
            mode: Mode::IgnoreCase,
            forward,
            next,
        }
    }

    #[test]
    fn live_step_key_accepts_only_one_bare_or_shift_f3() {
        use sys::cef_event_flags_t as Flag;
        let raw = KeyEventType::RAWKEYDOWN;
        let shift = Flag::CEF_EVENTFLAG_SHIFT_DOWN.0;
        assert_eq!(live_step_key(raw, KEY_F3, 0, 0), Some(true));
        assert_eq!(live_step_key(raw, KEY_F3, shift, 0), Some(false));
        for flag in [
            Flag::CEF_EVENTFLAG_CONTROL_DOWN,
            Flag::CEF_EVENTFLAG_ALT_DOWN,
            Flag::CEF_EVENTFLAG_ALTGR_DOWN,
            Flag::CEF_EVENTFLAG_COMMAND_DOWN,
            Flag::CEF_EVENTFLAG_IS_KEY_PAD,
            Flag::CEF_EVENTFLAG_IS_REPEAT,
        ] {
            assert_eq!(live_step_key(raw, KEY_F3, flag.0 | shift, 0), None);
        }
        for event in [
            KeyEventType::CHAR,
            KeyEventType::KEYUP,
            KeyEventType::KEYDOWN,
        ] {
            assert_eq!(live_step_key(event, KEY_F3, 0, 0), None);
        }
        assert_eq!(live_step_key(raw, KEY_F3, 0, 1), None);
        assert_eq!(live_step_key(raw, 13, 0, 0), None);
    }

    #[test]
    fn live_step_key_accepts_control_g_only_for_a_nonrepeating_raw_press() {
        use sys::cef_event_flags_t as Flag;
        let raw = KeyEventType::RAWKEYDOWN;
        let ctrl = Flag::CEF_EVENTFLAG_CONTROL_DOWN.0;
        let shift = Flag::CEF_EVENTFLAG_SHIFT_DOWN.0;
        let locks = Flag::CEF_EVENTFLAG_CAPS_LOCK_ON.0
            | Flag::CEF_EVENTFLAG_NUM_LOCK_ON.0
            | Flag::CEF_EVENTFLAG_SCROLL_LOCK_ON.0;
        assert_eq!(live_step_key(raw, KEY_G, ctrl, 0), Some(true));
        assert_eq!(live_step_key(raw, KEY_G, ctrl | shift, 0), Some(false));
        assert_eq!(live_step_key(raw, KEY_G, ctrl | locks, 0), Some(true));
        assert_eq!(live_step_key(raw, KEY_G, 0, 0), None);
        assert_eq!(live_step_key(raw, KEY_G, shift, 0), None);
        assert_eq!(live_step_key(raw, KEY_G, ctrl, 1), None);
        for flag in [
            Flag::CEF_EVENTFLAG_ALT_DOWN,
            Flag::CEF_EVENTFLAG_ALTGR_DOWN,
            Flag::CEF_EVENTFLAG_COMMAND_DOWN,
            Flag::CEF_EVENTFLAG_IS_KEY_PAD,
            Flag::CEF_EVENTFLAG_IS_REPEAT,
        ] {
            assert_eq!(live_step_key(raw, KEY_G, ctrl | flag.0, 0), None);
        }
        for event in [
            KeyEventType::CHAR,
            KeyEventType::KEYUP,
            KeyEventType::KEYDOWN,
        ] {
            assert_eq!(live_step_key(event, KEY_G, ctrl, 0), None);
        }
    }

    #[test]
    fn find_enter_steps_once_per_owned_physical_press_including_keypad() {
        use sys::cef_event_flags_t as Flag;
        let raw = KeyEventType::RAWKEYDOWN;
        let shift = Flag::CEF_EVENTFLAG_SHIFT_DOWN.0;
        let repeat = Flag::CEF_EVENTFLAG_IS_REPEAT.0;
        let locks = Flag::CEF_EVENTFLAG_CAPS_LOCK_ON.0
            | Flag::CEF_EVENTFLAG_NUM_LOCK_ON.0
            | Flag::CEF_EVENTFLAG_SCROLL_LOCK_ON.0;
        for permitted in [0, Flag::CEF_EVENTFLAG_IS_KEY_PAD.0, locks] {
            assert_eq!(find_enter(raw, permitted, 0), FindEnter::Step(true));
            assert_eq!(
                find_enter(raw, permitted | shift, 0),
                FindEnter::Step(false)
            );
            assert_eq!(find_enter(raw, permitted | repeat, 0), FindEnter::Consume);
            assert_eq!(
                find_enter(raw, permitted | shift | repeat, 0),
                FindEnter::Consume
            );
            assert_eq!(
                find_enter(KeyEventType::KEYDOWN, permitted | shift, 0),
                FindEnter::Consume
            );
            assert_eq!(
                find_enter(KeyEventType::KEYUP, permitted, 0),
                FindEnter::Pass
            );
            assert_eq!(
                find_enter(KeyEventType::CHAR, permitted, 0),
                FindEnter::Pass
            );
        }
        assert_eq!(find_enter(raw, 0, 1), FindEnter::Pass);
        for modifier in [
            Flag::CEF_EVENTFLAG_CONTROL_DOWN,
            Flag::CEF_EVENTFLAG_ALT_DOWN,
            Flag::CEF_EVENTFLAG_ALTGR_DOWN,
            Flag::CEF_EVENTFLAG_COMMAND_DOWN,
        ] {
            assert_eq!(find_enter(raw, modifier.0, 0), FindEnter::Pass);
        }
    }

    #[test]
    fn live_step_only_uses_the_exact_visible_ready_query() {
        let mut state = FindState::default();
        assert_eq!(state.step_visible(7, "amber", true), None);
        state.open(7, Mode::MatchCase).unwrap();
        assert_eq!(state.step_visible(7, "", true), None);
        assert!(state.edit(7, "amber".into()).is_some());
        assert_eq!(state.step_visible(7, "amber", true), None);
        assert_eq!(state.result(7, 10, 3, 2, true), None);
        assert_eq!(state.step_visible(8, "amber", true), None);
        assert_eq!(state.step_visible(7, "Amber", true), None);
        assert_eq!(
            state.step_visible(7, "amber", false),
            Some(Command::Find {
                text: "amber".into(),
                mode: Mode::MatchCase,
                forward: false,
                next: true,
            })
        );
        assert_eq!(state.step_visible(7, "amber", false), None);
        assert_eq!(state.result(7, 11, 0, 0, true), None);
        assert_eq!(state.step_visible(7, "amber", true), None);
        assert_eq!(state.close(), Some(7));
        assert_eq!(state.step_visible(7, "amber", true), None);
    }

    #[test]
    fn clear_visible_keeps_mode_and_rejects_stale_owner_query_and_result() {
        let mut state = FindState::default();
        assert_eq!(state.open(7, Mode::MatchCase), Ok(None));
        assert_eq!(state.clear_visible(7, ""), None);
        assert!(state.edit(7, "AMBER".into()).is_some());
        assert_eq!(state.result(7, 10, 1, 1, false), None);
        assert_eq!(state.clear_visible(8, "AMBER"), None);
        assert_eq!(state.clear_visible(7, "amber"), None);
        assert_eq!(state.clear_visible(7, "AMBER"), Some(Command::Stop));
        assert_eq!(badge(&state), &Badge::Blank);
        assert_eq!(state.result(7, 10, 1, 1, true), None);
        assert_eq!(badge(&state), &Badge::Blank);
        assert_eq!(state.clear_visible(7, ""), None);
        assert_eq!(
            state.edit(7, "AMBER".into()),
            Some(Command::Find {
                text: "AMBER".into(),
                mode: Mode::MatchCase,
                forward: true,
                next: false,
            })
        );
    }

    fn settled_case() -> FindState {
        let mut state = FindState::default();
        assert_eq!(state.open(7, Mode::MatchCase), Ok(None));
        assert!(state.edit(7, "É🎈".into()).is_some());
        assert_eq!(state.result(7, 10, 1, 1, true), None);
        assert_eq!(
            badge(&state),
            &Badge::Matches {
                count: 1,
                ordinal: Some(1),
            }
        );
        state
    }

    #[test]
    fn undo_clear_is_single_use_and_reissues_exact_settled_query_in_same_mode() {
        let mut state = settled_case();
        assert_eq!(state.clear_visible(7, "É🎈"), Some(Command::Stop));
        assert_eq!(state.undo_clear_visible(8, ""), None);
        assert_eq!(state.undo_clear_visible(7, "new draft"), None);
        assert_eq!(state.result(7, 10, 3, 3, true), None);
        assert_eq!(badge(&state), &Badge::Blank);
        let (text, command, token) = state.undo_clear_visible(7, "").unwrap();
        assert_eq!(text, "É🎈");
        assert_eq!(
            command,
            Command::Find {
                text: "É🎈".into(),
                mode: Mode::MatchCase,
                forward: true,
                next: false,
            }
        );
        assert_eq!(state.undo_clear_visible(7, ""), None);
        assert_eq!(state.result(7, 11, 1, 1, true), None); // Not dispatched yet.
        assert!(!state.finish_undo_dispatch(8, &text, &token, true));
        assert!(!state.finish_undo_dispatch(7, "wrong text", &token, true));
        assert!(!state.finish_undo_dispatch(7, &text, &Rc::new(()), true));
        assert!(state.finish_undo_dispatch(7, &text, &token, true));
        assert!(!state.finish_undo_dispatch(7, &text, &token, true));
        assert_eq!(state.result(7, 10, 3, 3, true), None);
        assert_eq!(badge(&state), &Badge::Pending);
        assert_eq!(state.result(7, 11, 1, 1, true), None);
        assert_eq!(
            badge(&state),
            &Badge::Matches {
                count: 1,
                ordinal: Some(1),
            }
        );
    }

    #[test]
    fn undo_clear_does_not_survive_edit_mode_close_or_unsettled_queries() {
        let mut typed = settled_case();
        assert_eq!(typed.clear_visible(7, "É🎈"), Some(Command::Stop));
        assert!(typed.edit(7, "replacement".into()).is_some());
        assert_eq!(typed.edit(7, String::new()), Some(Command::Stop));
        assert_eq!(typed.undo_clear_visible(7, ""), None);

        let mut mode = settled_case();
        assert_eq!(mode.clear_visible(7, "É🎈"), Some(Command::Stop));
        assert_eq!(mode.open(7, Mode::IgnoreCase), Ok(None));
        assert_eq!(mode.undo_clear_visible(7, ""), None);

        let mut closed = settled_case();
        assert_eq!(closed.clear_visible(7, "É🎈"), Some(Command::Stop));
        assert_eq!(closed.close(), Some(7));
        assert_eq!(closed.open(7, Mode::MatchCase), Ok(None));
        assert_eq!(closed.undo_clear_visible(7, ""), None);

        let mut abandoned = settled_case();
        assert_eq!(abandoned.clear_visible(7, "É🎈"), Some(Command::Stop));
        let (text, _, token) = abandoned.undo_clear_visible(7, "").unwrap();
        assert!(!abandoned.finish_undo_dispatch(7, &text, &token, false));
        assert!(!abandoned.finish_undo_dispatch(7, &text, &token, true));
        assert_eq!(badge(&abandoned), &Badge::Blank);
        assert!(abandoned.edit(7, "new query".into()).is_some());

        let mut unsettled = FindState::default();
        assert_eq!(unsettled.open(7, Mode::MatchCase), Ok(None));
        assert!(unsettled.edit(7, "É🎈".into()).is_some());
        assert_eq!(unsettled.clear_visible(7, "É🎈"), Some(Command::Stop));
        assert_eq!(unsettled.undo_clear_visible(7, ""), None);
    }

    fn badge(state: &FindState) -> &Badge {
        &state.session.as_ref().unwrap().badge
    }

    #[test]
    fn replacement_range_requires_the_same_browser_and_mode_and_uses_utf16() {
        let mut state = FindState::default();
        assert_eq!(state.open(7, Mode::IgnoreCase), Ok(None));
        assert_eq!(state.replacement_end(7, Mode::IgnoreCase, ""), None);
        assert!(state.edit(7, "é🎈".to_owned()).is_some());
        assert_eq!(state.replacement_end(7, Mode::IgnoreCase, "é🎈"), Some(3));
        assert_eq!(state.replacement_end(8, Mode::IgnoreCase, "é🎈"), None);
        assert_eq!(state.replacement_end(7, Mode::MatchCase, "é🎈"), None);
        assert_eq!(state.replacement_end(7, Mode::IgnoreCase, "é"), None);
        assert_eq!(state.edit(7, "é🎈".to_owned()), None);
        assert_eq!(state.open(7, Mode::MatchCase), Ok(None));
        assert_eq!(state.replacement_end(7, Mode::IgnoreCase, "é🎈"), None);
        assert_eq!(state.replacement_end(7, Mode::MatchCase, "é🎈"), Some(3));
        assert_eq!(state.replacement_end(8, Mode::MatchCase, "é🎈"), None);
        assert_eq!(state.replacement_end(7, Mode::MatchCase, "É🎈"), None);
        assert_eq!(state.replacement_end(7, Mode::MatchCase, "é\u{fffd}"), None);
        assert_eq!(state.close(), Some(7));
        assert_eq!(state.replacement_end(7, Mode::MatchCase, "é🎈"), None);
    }

    #[test]
    fn closing_a_background_browser_does_not_clear_the_visible_search() {
        let mut state = FindState::default();
        assert!(state.open(10, Mode::IgnoreCase).is_ok());
        assert_eq!(
            state.edit(10, "previous".into()),
            Some(find("previous", true, false))
        );
        assert_eq!(state.close(), Some(10));
        assert!(state.open(20, Mode::IgnoreCase).is_ok());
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
        assert!(state.open(10, Mode::IgnoreCase).is_ok());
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
        assert!(state.open(10, Mode::IgnoreCase).is_ok());
        let _ = state.edit(10, "old".into());
        assert_eq!(state.close(), Some(10));
        assert_eq!(state.result(10, 7, 12, 1, true), None);
        assert!(state.open(10, Mode::IgnoreCase).is_ok());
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
        assert!(state.open(11, Mode::IgnoreCase).is_ok());
        assert!(state.open(99, Mode::IgnoreCase).is_err());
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
        assert!(state.open(12, Mode::IgnoreCase).is_ok());
        let _ = state.edit(12, "page".into());
        let _ = state.result(12, 9, 4, 0, false);
        let _ = state.result(12, 10, 3, 1, true);
        assert_eq!(badge(&state), &Badge::Unavailable);
        let _ = state.close();
        assert!(state.open(13, Mode::IgnoreCase).is_ok());
        let _ = state.edit(13, "page".into());
        let _ = state.result(13, 11, -1, -1, true);
        assert_eq!(badge(&state), &Badge::Unavailable);
    }

    #[test]
    fn changing_case_with_pending_text_discards_old_counts_and_starts_fresh() {
        let mut state = FindState::default();
        assert_eq!(state.open(7, Mode::IgnoreCase), Ok(None));
        assert_eq!(
            state.edit(7, "amber".into()),
            Some(find("amber", true, false))
        );
        assert_eq!(state.result(7, 1, 3, 3, false), None);
        assert_eq!(state.open(7, Mode::MatchCase), Ok(None));
        assert_eq!(state.open(7, Mode::MatchCase), Ok(None));
        assert_eq!(badge(&state), &Badge::Pending);
        assert_eq!(
            state.result(7, 1, 3, 3, true),
            Some(Command::Find {
                text: "amber".into(),
                mode: Mode::MatchCase,
                forward: true,
                next: false,
            })
        );
        assert_eq!(state.result(7, 1, 9, 1, true), None);
        assert_eq!(badge(&state), &Badge::Pending);
        assert_eq!(state.result(7, 2, 2, 1, true), None);
        assert_eq!(
            badge(&state).captions(Mode::MatchCase),
            ("Aa 1/2".into(), "Match case, 1 of 2".into())
        );
        assert_eq!(state.open(7, Mode::MatchCase), Ok(None));
        assert_eq!(
            state.open(7, Mode::IgnoreCase),
            Ok(Some(find("amber", true, false)))
        );
    }

    #[test]
    fn case_mode_is_per_session_and_steps_keep_the_current_mode() {
        let mut state = FindState::default();
        assert_eq!(state.open(7, Mode::MatchCase), Ok(None));
        assert_eq!(
            badge(&state).captions(Mode::MatchCase),
            ("Aa".into(), "Match case".into())
        );
        let _ = state.edit(7, "AMBER".into());
        let _ = state.result(7, 2, 1, 1, true);
        assert_eq!(
            state.step(7, false),
            Some(Command::Find {
                text: "AMBER".into(),
                mode: Mode::MatchCase,
                forward: false,
                next: true,
            })
        );
        assert_eq!(state.close(), Some(7));
        assert_eq!(state.open(7, Mode::IgnoreCase), Ok(None));
        assert_eq!(
            badge(&state).captions(Mode::IgnoreCase),
            (String::new(), String::new())
        );
    }

    #[test]
    fn visible_case_changes_only_the_open_owner_and_preserves_the_query() {
        let mut state = FindState::default();
        assert_eq!(state.toggle_mode(7), Err(()));
        assert_eq!(state.open(7, Mode::IgnoreCase), Ok(None));
        let _ = state.edit(7, "amber".into());
        let _ = state.result(7, 1, 3, 1, true);
        assert_eq!(state.toggle_mode(8), Err(()));
        assert_eq!(
            state.toggle_mode(7),
            Ok((
                Mode::MatchCase,
                Some(Command::Find {
                    text: "amber".into(),
                    mode: Mode::MatchCase,
                    forward: true,
                    next: false,
                })
            ))
        );
        assert_eq!(
            Mode::MatchCase.option_labels(),
            ("Match case: On", "Match case is on. Disable match case.")
        );
        assert_eq!(
            Mode::IgnoreCase.option_labels(),
            ("Match case: Off", "Match case is off. Enable match case.")
        );
        assert_eq!(state.close(), Some(7));
        assert_eq!(state.toggle_mode(7), Err(()));
    }

    #[test]
    fn query_cap_drops_controls_and_keeps_whole_unicode_scalars() {
        assert_eq!(bounded_query("a\nb\u{7}"), "ab");
        let query = bounded_query(&"🚀".repeat(MAX_QUERY_CHARS + 10));
        assert_eq!(query.chars().count(), MAX_QUERY_CHARS);
        assert_eq!(query, "🚀".repeat(MAX_QUERY_CHARS));
    }
}
