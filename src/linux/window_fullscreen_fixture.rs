//! Optional bridge for the dedicated Linux fullscreen fixture.
//! No production launch mode, native key injection, or persistent CEF handle.

use std::{
    cell::{Cell, RefCell},
    env, fs,
    io::{self, Read},
    num::NonZeroI32,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use cef::sys::cef_event_flags_t as EventFlags;
use cef::*;

use super::{
    navigation,
    window_fullscreen::{TransitionTicket, WindowFullscreen},
    window_lifetime_host::WindowOwner,
};

const PORT_ENV: &str = "SYMUL_TEST_FULLSCREEN_PORT";
const WITNESS_ENV: &str = "SYMUL_TEST_FULLSCREEN_DIR";
const KEY_DRAFT_PROBE: i32 = 120; // F9, observation only.
const KEY_CONFIRM: i32 = 121; // F10, for the dedicated binary only.
const KEY_FULLSCREEN: i32 = 122;
const WITNESS_TIMEOUT: Duration = Duration::from_secs(12);
const CEF_MODIFIERS: u32 = EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
    | EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0
    | EventFlags::CEF_EVENTFLAG_ALT_DOWN.0
    | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
    | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0
    | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;

thread_local! {
    static DEDICATED: Cell<bool> = const { Cell::new(false) };
    static CONFIG: RefCell<Option<Config>> = const { RefCell::new(None) };
    static FIXTURE: RefCell<Option<Rc<Fixture>>> = const { RefCell::new(None) };
}

#[derive(Clone)]
struct Config {
    dir: PathBuf,
    draft: String,
}

struct Fixture {
    config: Config,
    marker: i32,
    xid: String,
    adapter: WindowFullscreen,
    pending: Cell<Option<Pending>>,
    stage: Cell<u8>,
    editor_checked: Cell<bool>,
    editor_confirmed: Cell<bool>,
}

#[derive(Clone, Copy)]
struct Pending {
    ticket: TransitionTicket,
    deadline: Instant,
}

pub(crate) fn run(
    start: impl FnOnce() -> Result<i32, Box<dyn std::error::Error>>,
) -> Result<i32, Box<dyn std::error::Error>> {
    if DEDICATED.with(|entry| entry.replace(true)) {
        return Err(io::Error::other("the fullscreen fixture is already running").into());
    }
    let outcome = start();
    CONFIG.with(|slot| drop(slot.take()));
    let undrained = FIXTURE.with(|slot| slot.take().is_some());
    DEDICATED.with(|entry| entry.set(false));
    if outcome.is_ok() && undrained {
        return Err(io::Error::other("the fullscreen fixture did not detach").into());
    }
    outcome
}

pub(super) fn prepare_primary() -> io::Result<Option<String>> {
    if !DEDICATED.with(Cell::get) {
        return Ok(None);
    }
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid fullscreen fixture");
    let port = env::var_os(PORT_ENV).ok_or_else(invalid)?;
    let port = port
        .to_str()
        .and_then(|port| port.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .ok_or_else(invalid)?;
    let dir = PathBuf::from(env::var_os(WITNESS_ENV).ok_or_else(invalid)?);
    if !dir.is_absolute() || !fs::symlink_metadata(&dir)?.is_dir() {
        return Err(invalid());
    }
    let origin = format!("http://127.0.0.1:{port}");
    let config = Config {
        dir,
        draft: format!("{origin}/address-draft-never-submit"),
    };
    CONFIG.with(|slot| slot.replace(Some(config)));
    Ok(Some(format!("{origin}/fullscreen-fixture")))
}

pub(super) fn attach(window: &Window, owner: &WindowOwner) -> bool {
    let Some(config) = CONFIG.with(|slot| slot.borrow().clone()) else {
        return true;
    };
    if !owner.owns(window) {
        return false;
    }
    // Main assigns the marker before installation. Never replace it with
    // fixture state, including for the second normal window path.
    let marker = window.id();
    let Some(adapter) = NonZeroI32::new(marker).and_then(WindowFullscreen::new) else {
        return false;
    };
    let xid = format!("{:x}", window.window_handle());
    if xid == "0" {
        return false;
    }
    let fixture = Fixture {
        config,
        marker,
        xid,
        adapter,
        pending: Cell::new(None),
        stage: Cell::new(0),
        editor_checked: Cell::new(false),
        editor_confirmed: Cell::new(false),
    };
    FIXTURE.with(|slot| {
        if slot.borrow().is_some() {
            return false;
        }
        println!("FULLSCREEN_WINDOW xid={}", fixture.xid);
        slot.replace(Some(Rc::new(fixture)));
        true
    })
}

fn fixture() -> Option<Rc<Fixture>> {
    FIXTURE.with(|slot| slot.borrow().clone())
}

impl Fixture {
    fn owns(&self, window: &Window) -> bool {
        currently_on(ThreadId::UI) != 0
            && window.is_valid() != 0
            && self.marker == window.id()
            && self.xid == format!("{:x}", window.window_handle())
    }

    fn expire_if_needed(&self) {
        if let Some(pending) = self.pending.get()
            && Instant::now() > pending.deadline
        {
            self.adapter.expire(pending.ticket);
            self.pending.set(None);
        }
    }

    fn confirm(&self, window: &Window, browser: &mut Browser) {
        self.expire_if_needed();
        let Some(pending) = self.pending.get() else {
            return;
        };
        let stage = self.stage.get() + 1;
        let Some((native_fullscreen, bounds)) = parse_witness(&self.config, &self.xid, stage)
        else {
            return;
        };
        if self.adapter.confirm_native(
            window,
            window,
            browser,
            pending.ticket,
            native_fullscreen,
            &bounds,
        ) {
            self.stage.set(stage);
            self.pending.set(None);
            println!("FULLSCREEN_NATIVE stage={stage}");
        }
    }
}

/// Called before the ordinary PageInput key dispatch. Editable content stays
/// out of scope. The harness opens no overlay and verifies native focus.
pub(super) fn page_key(browser: &mut Browser, event: &KeyboardInputEvent, editable: bool) -> bool {
    let Some(fixture) = fixture() else {
        return false;
    };
    if editable
        || event.type_ != KeyEventType::RAWKEYDOWN
        || event.is_system_key != 0
        || event.modifiers & CEF_MODIFIERS != 0
        || !matches!(event.windows_key_code, KEY_FULLSCREEN | KEY_CONFIRM)
    {
        return false;
    }
    let Some(window) = navigation::window_for_browser(Some(&mut *browser)) else {
        return false;
    };
    if !fixture.owns(&window) {
        return false;
    }
    if event.windows_key_code == KEY_CONFIRM {
        fixture.confirm(&window, browser);
        return true;
    }
    fixture.expire_if_needed();
    if !fixture.editor_confirmed.get() || fixture.stage.get() >= 2 {
        return true;
    }
    if let Some(ticket) = fixture
        .adapter
        .request(&window, &window, browser, event, true)
    {
        fixture.pending.set(Some(Pending {
            ticket,
            deadline: Instant::now() + WITNESS_TIMEOUT,
        }));
        println!("FULLSCREEN_REQUEST stage={}", fixture.stage.get() + 1);
    }
    true
}

/// Only observes a physical F11 delivered to the native address editor. It
/// does not consume the key, change editor focus, or submit the draft.
pub(super) fn address_key(window: &Window, field: &Textfield, event: &KeyEvent) {
    let Some(fixture) = fixture() else {
        return;
    };
    if fixture.owns(window)
        && field.has_focus() != 0
        && matches!(
            event.type_,
            KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN
        )
        && matches!(event.windows_key_code, KEY_FULLSCREEN | KEY_DRAFT_PROBE)
        && event.modifiers & CEF_MODIFIERS == 0
        && CefString::from(&field.text()).to_string() == fixture.config.draft
    {
        match event.windows_key_code {
            KEY_FULLSCREEN if !fixture.editor_checked.replace(true) => {
                println!("FULLSCREEN_ADDRESS_DRAFT observed");
            }
            KEY_DRAFT_PROBE
                if fixture.editor_checked.get() && !fixture.editor_confirmed.replace(true) =>
            {
                println!("FULLSCREEN_ADDRESS_DRAFT unchanged");
            }
            _ => {}
        }
    }
}

pub(super) fn cef_transition(window: &Window, completed: bool) {
    if let Some(fixture) = fixture().filter(|fixture| fixture.owns(window)) {
        fixture.adapter.on_cef_transition(window, window, completed);
    }
}

pub(super) fn detach(window: &Window) {
    // Pinned CEF nulls widget_ before invoking OnWindowDestroyed, so the
    // former XID is unavailable. The same dedicated delegate's assigned
    // marker still belongs to its View until CEF detaches after the callback.
    if currently_on(ThreadId::UI) == 0
        || window.is_valid() == 0
        || !fixture().is_some_and(|fixture| fixture.marker == window.id())
    {
        return;
    }
    if let Some(fixture) = FIXTURE.with(|slot| slot.take())
        && fixture.stage.get() == 2
        && fixture.pending.get().is_none()
    {
        println!("FULLSCREEN_WINDOW clean-close");
    }
}

fn parse_witness(config: &Config, xid: &str, stage: u8) -> Option<(bool, Rect)> {
    let path = config.dir.join("native-witness");
    if !fs::symlink_metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut raw = String::new();
    fs::File::open(path)
        .ok()?
        .take(129)
        .read_to_string(&mut raw)
        .ok()?;
    decode_witness(&raw, xid, stage)
}

fn decode_witness(raw: &str, xid: &str, stage: u8) -> Option<(bool, Rect)> {
    if raw.len() > 128 || !raw.ends_with('\n') {
        return None;
    }
    let mut fields = raw.split_ascii_whitespace();
    if fields.next()? != xid || fields.next()?.parse::<u8>().ok()? != stage {
        return None;
    }
    let fullscreen = match (stage, fields.next()?) {
        (1, "on") => true,
        (2, "off") => false,
        _ => return None,
    };
    let bounds = Rect {
        x: fields.next()?.parse().ok()?,
        y: fields.next()?.parse().ok()?,
        width: fields.next()?.parse().ok()?,
        height: fields.next()?.parse().ok()?,
    };
    (fields.next().is_none() && bounds.width > 0 && bounds.height > 0)
        .then_some((fullscreen, bounds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedicated_activation_does_not_escape_its_entry() {
        assert!(prepare_primary().unwrap().is_none());
        assert_eq!(
            run(|| {
                assert!(DEDICATED.with(Cell::get));
                assert!(run(|| panic!("nested fixture entry must not start")).is_err());
                Ok(7)
            })
            .unwrap(),
            7
        );
        assert!(prepare_primary().unwrap().is_none());
    }

    #[test]
    fn witness_requires_exact_xid_stage_mode_and_bounds() {
        let (mode, bounds) = decode_witness("400002 1 on 0 0 1024 768\n", "400002", 1).unwrap();
        assert!(mode);
        assert_eq!(
            (bounds.x, bounds.y, bounds.width, bounds.height),
            (0, 0, 1024, 768)
        );
        for raw in [
            "400009 1 on 0 0 1024 768\n",
            "400002 2 on 0 0 1024 768\n",
            "400002 1 off 0 0 1024 768\n",
            "400002 1 on 0 0 1024 0\n",
            "400002 1 on 0 0 1024 768 no\n",
            "400002 1 on 0 0 1024 768",
        ] {
            assert!(decode_witness(raw, "400002", 1).is_none());
        }
    }
}
