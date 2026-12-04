//! Only the dedicated test executable arms this disposable fixture.

use std::{
    cell::Cell,
    env, io,
    rc::{Rc, Weak},
};

use cef::*;
use symul_library_model::tab_history::Snapshot;

use super::{navigation::ACTIVE_VIEW_ID, tab_history::Intent, tabs::Tabs};

const LOOPBACK_PORT: &str = "SYMUL_TEST_HISTORY_LOOPBACK_PORT";
const FIXTURE_BUTTON: i32 = 9_041;
const CURRENT_PATH: &str = "/symul-history-fixture-current";
const URL_ONLY_TOKEN: &str = "unlisted-history-fixture-marker";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    AwaitingInput,
    Failed,
    Matched,
}

#[derive(Clone, Copy)]
struct Primary {
    port: u16,
    attached: bool,
    closed: bool,
    verdict: Verdict,
}

#[derive(Clone, Copy)]
enum Phase {
    Off,
    Dispatching,
    Primary(Primary),
}

thread_local! {
    static PHASE: Cell<Phase> = const { Cell::new(Phase::Off) };
}

pub(crate) enum Exit {
    Helper(i32),
    Verified,
    Failed,
}

impl Exit {
    pub(crate) fn status(&self) -> u8 {
        match self {
            Self::Helper(code) => u8::try_from(*code).unwrap_or(1),
            Self::Verified => 0,
            Self::Failed => 1,
        }
    }
}

pub(crate) fn run() -> Exit {
    if !PHASE.with(|phase| matches!(phase.get(), Phase::Off)) {
        return Exit::Failed;
    }
    // This sets only an in-process test marker. No fixture input, profile,
    // CEF option, or native control is considered before subprocess dispatch.
    PHASE.with(|phase| phase.set(Phase::Dispatching));
    let outcome = super::run();
    let phase = PHASE.with(|phase| phase.replace(Phase::Off));
    match (outcome, phase) {
        (Ok(code), Phase::Dispatching) => Exit::Helper(code),
        (
            Ok(0),
            Phase::Primary(Primary {
                attached: true,
                closed: true,
                verdict: Verdict::Matched,
                ..
            }),
        ) => Exit::Verified,
        _ => Exit::Failed,
    }
}

/// Called by the shared entry only after CEF identifies the browser process.
/// The harness takes no app arguments and the caller forces offline Start.
pub(super) fn prepare_primary() -> io::Result<bool> {
    PHASE.with(|phase| {
        match phase.get() {
            Phase::Off => return Ok(false),
            Phase::Dispatching => {}
            Phase::Primary(_) => return Err(fixture_input_error()),
        }
        if env::args_os().nth(1).is_some() {
            return Err(fixture_input_error());
        }
        let raw = env::var(LOOPBACK_PORT).map_err(|_| fixture_input_error())?;
        if raw.len() > 5 {
            return Err(fixture_input_error());
        }
        let port = raw.parse::<u16>().map_err(|_| fixture_input_error())?;
        if port == 0 || port.to_string() != raw {
            return Err(fixture_input_error());
        }
        phase.set(Phase::Primary(Primary {
            port,
            attached: false,
            closed: false,
            verdict: Verdict::AwaitingInput,
        }));
        Ok(true)
    })
}

fn fixture_input_error() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "Invalid history fixture setup")
}

/// Called after normal Tabs installation, before showing the one host window.
pub(super) fn attach(window: &Window, tabs: &Rc<Tabs>) -> bool {
    let phase = PHASE.with(Cell::get);
    let Phase::Primary(mut active) = phase else {
        return matches!(phase, Phase::Off);
    };
    if active.attached
        || active.closed
        || currently_on(ThreadId::UI) == 0
        || window.is_valid() == 0
        || window.view_for_id(FIXTURE_BUTTON).is_some()
    {
        return false;
    }
    let mut delegate = CaptureButton::new(Rc::downgrade(tabs));
    let caption = CefString::from("Verify fixture history");
    let Some(button) = label_button_create(Some(&mut delegate), Some(&caption)) else {
        return false;
    };
    button.set_id(FIXTURE_BUTTON);
    button.set_accessible_name(Some(&caption));
    button.set_focusable(1);
    window.add_child_view(Some(&mut View::from(&button)));
    let Some(mounted) = window.view_for_id(FIXTURE_BUTTON) else {
        return false;
    };
    if mounted.is_attached() == 0 || mounted.is_same(Some(&mut View::from(&button))) == 0 {
        return false;
    }
    active.attached = true;
    PHASE.with(|phase| phase.set(Phase::Primary(active)));
    true
}

/// One installed window only. The shared lifecycle still owns all teardown.
pub(super) fn note_window_destroyed() {
    if currently_on(ThreadId::UI) == 0 {
        return;
    }
    PHASE.with(|phase| {
        if let Phase::Primary(mut active) = phase.get()
            && active.attached
        {
            active.closed = true;
            phase.set(Phase::Primary(active));
        }
    });
}

fn begin_capture() -> Option<u16> {
    PHASE.with(|phase| {
        let Phase::Primary(mut active) = phase.get() else {
            return None;
        };
        if !active.attached || active.closed || active.verdict != Verdict::AwaitingInput {
            return None;
        }
        // A capture attempt is consumed even if any native proof fails.
        active.verdict = Verdict::Failed;
        phase.set(Phase::Primary(active));
        Some(active.port)
    })
}

fn record_match() {
    PHASE.with(|phase| {
        if let Phase::Primary(mut active) = phase.get()
            && active.attached
            && !active.closed
            && active.verdict == Verdict::Failed
        {
            active.verdict = Verdict::Matched;
            phase.set(Phase::Primary(active));
        }
    });
}

wrap_button_delegate! {
    struct CaptureButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 200, height: 32 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some(button) = button else { return };
            let Some(port) = begin_capture() else { return };
            if self.tabs.upgrade().is_some_and(|tabs| verify_press(&tabs, button, port)) {
                record_match();
            }
            button.set_enabled(0);
        }
    }
}

fn verify_press(tabs: &Tabs, button: &Button, port: u16) -> bool {
    let Some(window) = button.window() else {
        return false;
    };
    let Some(expected) = window
        .view_for_id(FIXTURE_BUTTON)
        .and_then(|view| view.as_button())
    else {
        return false;
    };
    let Some(intent) = Intent::from_button_press(button, &expected) else {
        return false;
    };
    if !is_fixture_current(&window, port) {
        return false;
    }
    intent
        .capture(|owner_window| tabs.history_owner(owner_window))
        .is_some_and(|snapshot| matches_fixture(&snapshot))
}

fn is_fixture_current(window: &Window, port: u16) -> bool {
    let Some(browser) = window
        .view_for_id(ACTIVE_VIEW_ID)
        .and_then(|view| view.as_browser_view())
        .and_then(|view| view.browser())
    else {
        return false;
    };
    if browser.is_valid() == 0 || browser.is_loading() != 0 {
        return false;
    }
    let Some(frame) = browser.main_frame() else {
        return false;
    };
    if frame.is_valid() == 0 || frame.is_main() == 0 {
        return false;
    }
    let expected = format!("http://127.0.0.1:{port}{CURRENT_PATH}");
    let raw = frame.url();
    let raw_data: Option<&sys::_cef_string_utf16_t> = (&raw).into();
    raw_data.is_some_and(|value| value.length == expected.len())
        && CefString::from(&raw).to_string() == expected
}

fn matches_fixture(snapshot: &Snapshot) -> bool {
    let Ok(rows) = snapshot.filter("") else {
        return false;
    };
    let [beta, alpha] = rows.as_slice() else {
        return false;
    };
    beta.site() == "localhost"
        && beta.title() == Some("History Fixture Beta")
        && alpha.site() == "127.0.0.1"
        && alpha.title() == Some("History Fixture Alpha")
        && snapshot
            .filter("fixture current")
            .is_ok_and(|rows| rows.is_empty())
        && snapshot
            .filter(URL_ONLY_TOKEN)
            .is_ok_and(|rows| rows.is_empty())
}

#[test]
fn dedicated_fixture_entry_compiles_without_starting_cef() {
    let _: fn() -> Exit = run;
    assert_eq!(Exit::Helper(7).status(), 7);
    assert_eq!(Exit::Verified.status(), 0);
    assert_eq!(Exit::Failed.status(), 1);
}
