//! Dedicated CEF fixture for offline local-file control and HTTP probe checks.
//! Never enabled in product builds or outside the dedicated test executable.

use std::cell::{Cell, RefCell};
use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::rc::Rc;

use cef::*;
use symul::launch;
use url::Url;

use super::{navigation, tabs::Tabs};

const MODE_ENV: &str = "SYMUL_TEST_OFFLINE_SAVE_MODE";
const PORT_ENV: &str = "SYMUL_TEST_OFFLINE_SAVE_LOOPBACK_PORT";
const CONTROL_FILE_ENV: &str = "SYMUL_TEST_OFFLINE_SAVE_CONTROL_FILE";
const HTTP_FILE_ENV: &str = "SYMUL_TEST_OFFLINE_SAVE_HTTP_FILE";
const BUNDLE_HTML_ENV: &str = "SYMUL_TEST_OFFLINE_SAVE_BUNDLE_HTML";
const FIXTURE_BUTTON: i32 = 9_081;
const EXPECTED_COLOR: &str = "rgb(12, 34, 56)";
const EXPECTED_NESTED_BG: &str = "rgb(21, 43, 65)";

const PROBE_SCRIPT: &str = r#"(() => {
  const target = document.getElementById('saved-archive');
  const nested = document.getElementById('nested-card');
  const img = document.getElementById('bundle-img');
  return {
    href: location.href,
    baseURI: document.baseURI,
    protocol: location.protocol,
    readyState: document.readyState,
    title: document.title,
    targetPresent: !!target,
    color: target ? getComputedStyle(target).color : null,
    nestedBgColor: nested ? getComputedStyle(nested).backgroundColor : null,
    nestedBgImage: nested ? getComputedStyle(nested).backgroundImage : null,
    imageLoaded: !!(img && img.complete && img.naturalWidth === 24),
    scriptCount: document.scripts.length,
    noScripts: document.scripts.length === 0,
    activeScriptRan: !!(
      window.__activeScriptRan ||
      window.__inlineHandlerRan ||
      window.__jsHrefRan ||
      window.__svgScriptRan
    ),
    stylesheets: Array.from(
      document.querySelectorAll('link[rel~="stylesheet"]'),
      link => ({
        attribute: link.getAttribute('href'),
        resolved: link.href
      })
    ),
    probeScriptPresent: Array.from(document.scripts)
      .some(script => script.textContent.includes('Complete HTML offline'))
  };
})()"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    DirectControl,
    MovedBundle,
    LiveHttp,
    AddressBarReopen,
    LoadControlFile,
    CefFrameReopenControl,
    LoadUnrewrittenFile,
    CefFrameUnrewritten,
    Done,
}

impl Step {
    fn label(self) -> &'static str {
        match self {
            Self::DirectControl => "direct-control",
            Self::MovedBundle => "moved-bundle",
            Self::LiveHttp => "live-http",
            Self::AddressBarReopen => "address-bar-reopen",
            Self::LoadControlFile => "load-control-file",
            Self::CefFrameReopenControl => "cef-frame-reopen-control",
            Self::LoadUnrewrittenFile => "load-unrewritten-file",
            Self::CefFrameUnrewritten => "cef-frame-unrewritten-negative-control",
            Self::Done => "done",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Running,
    Failed,
    Verified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ShutdownProof {
    Pending,
    CleanBeforeShutdown,
    Complete,
    Failed,
}

impl ShutdownProof {
    fn before(&mut self, clean: bool) {
        *self = if *self == Self::Pending && clean {
            Self::CleanBeforeShutdown
        } else {
            Self::Failed
        };
    }

    fn returned(&mut self) {
        *self = if *self == Self::CleanBeforeShutdown {
            Self::Complete
        } else {
            Self::Failed
        };
    }
}

struct Config {
    port: Option<u16>,
    control_url: String,
    control_css_url: String,
    unrewritten_url: Option<String>,
    assets_url_prefix: Option<String>,
}

struct PendingProbe {
    id: i32,
    step: Step,
    window_title: String,
    cef_url: String,
    address_bar: String,
}

struct Primary {
    config: Config,
    attached: bool,
    closed: bool,
    step: Step,
    verdict: Verdict,
    shutdown: ShutdownProof,
    next_message_id: i32,
    pending: Option<PendingProbe>,
}

enum Phase {
    Off,
    Dispatching,
    Primary(Primary),
}

struct Observation {
    href: String,
    base_uri: String,
    protocol: String,
    ready_state: String,
    title: String,
    target_present: bool,
    color: Option<String>,
    nested_bg_color: Option<String>,
    nested_bg_image: Option<String>,
    image_loaded: bool,
    no_scripts: bool,
    active_script_ran: bool,
    stylesheets: Vec<(String, String)>,
    probe_script_present: bool,
}

thread_local! {
    static STATE: RefCell<Phase> = const { RefCell::new(Phase::Off) };
    static REGISTRATION: RefCell<Option<Registration>> = const { RefCell::new(None) };
    static IN_RUN: Cell<bool> = const { Cell::new(false) };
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
    if IN_RUN.with(Cell::get) {
        return Exit::Failed;
    }
    IN_RUN.with(|flag| flag.set(true));
    STATE.with(|state| *state.borrow_mut() = Phase::Dispatching);
    let outcome = super::run();
    if !registration_is_empty() {
        // Never release a foreign reference here: the host may already
        // have called cef_shutdown. A failed process is not a close receipt.
        eprintln!("OFFLINE_SAVE_LIFECYCLE retained-after-host-return");
        std::process::exit(1);
    }
    let phase = STATE.with(|state| {
        let mut guard = state.borrow_mut();
        std::mem::replace(&mut *guard, Phase::Off)
    });
    IN_RUN.with(|flag| flag.set(false));
    match (outcome, phase) {
        (Ok(code), Phase::Dispatching) => Exit::Helper(code),
        (
            Ok(0),
            Phase::Primary(Primary {
                attached: true,
                closed: true,
                step: Step::Done,
                verdict: Verdict::Verified,
                shutdown: ShutdownProof::Complete,
                pending: None,
                ..
            }),
        ) => Exit::Verified,
        _ => Exit::Failed,
    }
}

fn input_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "Invalid offline save fixture setup",
    )
}

fn canonical_html_and_css(var: &str) -> io::Result<(String, String)> {
    let raw = env::var_os(var).ok_or_else(input_error)?;
    let html = PathBuf::from(raw).canonicalize()?;
    if !html.is_file() {
        return Err(input_error());
    }
    let parent = html.parent().ok_or_else(input_error)?;
    let css = parent.join("saved.css").canonicalize()?;
    if !css.is_file() {
        return Err(input_error());
    }
    let html_url = Url::from_file_path(&html).map_err(|()| input_error())?;
    let css_url = Url::from_file_path(&css).map_err(|()| input_error())?;
    Ok((html_url.into(), css_url.into()))
}

fn canonical_bundle_entry(var: &str) -> io::Result<(String, String, String)> {
    let raw = env::var_os(var).ok_or_else(input_error)?;
    let html = PathBuf::from(raw).canonicalize()?;
    if !html.is_file() {
        return Err(input_error());
    }
    let parent = html.parent().ok_or_else(input_error)?;
    let assets_dir = parent.join("assets").canonicalize()?;
    if !assets_dir.is_dir() {
        return Err(input_error());
    }
    let main_css = assets_dir.join("res-0001.css").canonicalize()?;
    if !main_css.is_file() {
        return Err(input_error());
    }
    let html_url = Url::from_file_path(&html).map_err(|()| input_error())?;
    let css_url = Url::from_file_path(&main_css).map_err(|()| input_error())?;
    let dir = &assets_dir;
    let dir_url = Url::from_directory_path(dir).map_err(|()| input_error())?;
    let prefix = format!("{dir_url}res-");
    Ok((html_url.into(), css_url.into(), prefix))
}

fn parse_port() -> io::Result<u16> {
    let raw = env::var(PORT_ENV).map_err(|_| input_error())?;
    if raw.len() > 5 {
        return Err(input_error());
    }
    let port = raw.parse::<u16>().map_err(|_| input_error())?;
    if port == 0 || port.to_string() != raw {
        return Err(input_error());
    }
    Ok(port)
}

/// Called by the shared entry only after CEF identifies the browser process.
pub(super) fn prepare_primary() -> io::Result<Option<String>> {
    STATE.with(|state| {
        let mut guard = state.borrow_mut();
        match &*guard {
            Phase::Off => return Ok(None),
            Phase::Dispatching => {}
            Phase::Primary(_) => return Err(input_error()),
        }
        if env::args_os().nth(1).is_some() {
            return Err(input_error());
        }
        let mode = env::var(MODE_ENV).map_err(|_| input_error())?;
        let (initial, config, step) = match mode.as_str() {
            "direct-control" => {
                let (control_url, control_css_url) = canonical_html_and_css(CONTROL_FILE_ENV)?;
                let initial = control_url.clone();
                let config = Config {
                    port: None,
                    control_url,
                    control_css_url,
                    unrewritten_url: None,
                    assets_url_prefix: None,
                };
                (initial, config, Step::DirectControl)
            }
            "moved-bundle" => {
                let (control_url, control_css_url, prefix) =
                    canonical_bundle_entry(BUNDLE_HTML_ENV)?;
                let initial = control_url.clone();
                let config = Config {
                    port: None,
                    control_url,
                    control_css_url,
                    unrewritten_url: None,
                    assets_url_prefix: Some(prefix),
                };
                (initial, config, Step::MovedBundle)
            }
            "http-and-reopen" => {
                let port = parse_port()?;
                let (control_url, control_css_url) = canonical_html_and_css(CONTROL_FILE_ENV)?;
                let (unrewritten_url, _) = canonical_html_and_css(HTTP_FILE_ENV)?;
                let empty: [&str; 0] = [];
                let initial = launch::destination(empty).map_err(|_| input_error())?;
                let config = Config {
                    port: Some(port),
                    control_url,
                    control_css_url,
                    unrewritten_url: Some(unrewritten_url),
                    assets_url_prefix: None,
                };
                (initial, config, Step::LiveHttp)
            }
            _ => return Err(input_error()),
        };
        *guard = Phase::Primary(Primary {
            config,
            attached: false,
            closed: false,
            step,
            verdict: Verdict::Running,
            shutdown: ShutdownProof::Pending,
            next_message_id: 1,
            pending: None,
        });
        Ok(Some(initial))
    })
}

pub(super) fn attach(window: &Window, _tabs: &Rc<Tabs>) -> bool {
    let should_attach = STATE.with(|state| match &*state.borrow() {
        Phase::Off => Ok(false),
        Phase::Dispatching => Err(()),
        Phase::Primary(primary) if primary.attached || primary.closed => Err(()),
        Phase::Primary(_) => Ok(true),
    });
    match should_attach {
        Ok(false) => return true,
        Err(()) => return false,
        Ok(true) => {}
    }
    if currently_on(ThreadId::UI) == 0
        || window.is_valid() == 0
        || window.view_for_id(FIXTURE_BUTTON).is_some()
    {
        return false;
    }
    let mut delegate = ProbeButton::new();
    let caption = CefString::from("Probe offline save fixture");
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
    STATE.with(|state| {
        if let Phase::Primary(primary) = &mut *state.borrow_mut() {
            primary.attached = true;
        }
    });
    true
}

fn registration_is_empty() -> bool {
    REGISTRATION.with(|slot| slot.borrow().is_none())
}

fn retire_slot<T>(slot: &RefCell<Option<T>>) -> bool {
    let registration = slot.borrow_mut().take();
    let had_registration = registration.is_some();
    // Native release can re-enter a callback. Do not hold the slot borrow.
    drop(registration);
    had_registration
}

fn retire_registration() -> bool {
    REGISTRATION.with(retire_slot)
}

fn emit_lifecycle(milestone: &'static str) {
    println!("OFFLINE_SAVE_LIFECYCLE {milestone}");
    let _ = io::stdout().flush();
}

pub(super) fn note_window_destroyed() {
    if currently_on(ThreadId::UI) == 0 {
        return;
    }
    let closed = STATE.with(|state| {
        if let Phase::Primary(primary) = &mut *state.borrow_mut()
            && primary.attached
            && !primary.closed
        {
            if primary.pending.take().is_some() {
                primary.verdict = Verdict::Failed;
            }
            primary.closed = true;
            return true;
        }
        false
    });
    if closed {
        if retire_registration() {
            fail_state();
            emit_lifecycle("observer-retired-on-close");
        }
        emit_lifecycle("window-destroyed");
    }
}

// The existing runtime calls this after its loop and all owned browser/window
// receipts drain, on the initializing thread, before cef_shutdown.
pub(super) fn note_before_shutdown() {
    if !STATE.with(|state| matches!(*state.borrow(), Phase::Primary(_))) {
        return;
    }
    let on_ui = currently_on(ThreadId::UI) != 0;
    if !on_ui && !registration_is_empty() {
        // Do not release on the wrong thread, pass the safety gate, or
        // allow thread-local destructors to release after host shutdown.
        eprintln!("OFFLINE_SAVE_LIFECYCLE wrong-thread-with-observer");
        std::process::exit(1);
    }
    let compensated = on_ui && retire_registration();
    let clean = STATE.with(|state| match &mut *state.borrow_mut() {
        Phase::Primary(primary) => {
            let clean = on_ui && !compensated && primary.closed && primary.pending.is_none();
            primary.shutdown.before(clean);
            primary.shutdown == ShutdownProof::CleanBeforeShutdown
        }
        _ => false,
    });
    emit_lifecycle(if clean {
        "before-shutdown-clean"
    } else {
        "before-shutdown-failed"
    });
}

// No CEF access here. A return by itself cannot turn failed cleanup into proof.
pub(super) fn note_shutdown_returned() {
    let primary_returned = STATE.with(|state| {
        if let Phase::Primary(primary) = &mut *state.borrow_mut() {
            primary.shutdown.returned();
            return true;
        }
        false
    });
    if primary_returned {
        emit_lifecycle("shutdown-returned");
    }
}

pub(super) fn note_console_message(
    _browser: Option<&mut Browser>,
    level: LogSeverity,
    message: Option<&CefString>,
    source: Option<&CefString>,
    line: i32,
) {
    let active = STATE.with(|state| matches!(*state.borrow(), Phase::Primary(_)));
    if !active {
        return;
    }
    let severity = if level == LogSeverity::ERROR || level == LogSeverity::FATAL {
        "error"
    } else if level == LogSeverity::WARNING {
        "warning"
    } else {
        "info"
    };
    let text = message.map(ToString::to_string).unwrap_or_default();
    let origin = source.map(ToString::to_string).unwrap_or_default();
    let info = format!("level={severity} source={origin:?} line={line}");
    println!("OFFLINE_SAVE_CONSOLE {info} message={text:?}");
    let _ = io::stdout().flush();
}

fn active_browser(window: &Window) -> Option<Browser> {
    let view = window.view_for_id(navigation::ACTIVE_VIEW_ID)?;
    let browser_view = view.as_browser_view()?;
    let browser = browser_view.browser()?;
    (browser.is_valid() != 0 && browser.is_loading() == 0).then_some(browser)
}

fn read_address_bar(window: &Window) -> String {
    let Some(view) = window.view_for_id(navigation::ADDRESS) else {
        return String::new();
    };
    let Some(field) = view.as_textfield() else {
        return String::new();
    };
    CefString::from(&field.text()).to_string()
}

fn fail_state() {
    STATE.with(|state| {
        if let Phase::Primary(primary) = &mut *state.borrow_mut() {
            primary.verdict = Verdict::Failed;
            primary.pending = None;
        }
    });
}

fn emit_ready(label: &'static str) {
    println!("OFFLINE_SAVE_READY step={label}");
    let _ = io::stdout().flush();
}

fn handle_press(button: &mut Button) {
    if currently_on(ThreadId::UI) == 0 {
        return;
    }
    let Some(window) = button.window() else {
        fail_state();
        return;
    };
    let Some(browser) = active_browser(&window) else {
        fail_state();
        return;
    };
    let Some(frame) = browser.main_frame() else {
        fail_state();
        return;
    };
    if frame.is_valid() == 0 || frame.is_main() == 0 {
        fail_state();
        return;
    };

    let action = STATE.with(|state| {
        let mut guard = state.borrow_mut();
        let Phase::Primary(primary) = &mut *guard else {
            return None;
        };
        if !primary.attached
            || primary.closed
            || primary.pending.is_some()
            || primary.verdict == Verdict::Failed
            || primary.step == Step::Done
        {
            return None;
        }
        match primary.step {
            Step::LoadControlFile => {
                let target = primary.config.control_url.clone();
                primary.step = Step::CefFrameReopenControl;
                Some((Step::LoadControlFile, Some(target), 0))
            }
            Step::LoadUnrewrittenFile => {
                let target = primary.config.unrewritten_url.clone()?;
                primary.step = Step::CefFrameUnrewritten;
                Some((Step::LoadUnrewrittenFile, Some(target), 0))
            }
            step => {
                let id = primary.next_message_id;
                primary.next_message_id = primary.next_message_id.saturating_add(1);
                let window_title = CefString::from(&window.title()).to_string();
                let cef_url = CefString::from(&frame.url()).to_string();
                let address_bar = read_address_bar(&window);
                primary.pending = Some(PendingProbe {
                    id,
                    step,
                    window_title,
                    cef_url,
                    address_bar,
                });
                Some((step, None, id))
            }
        }
    });

    let Some((step, navigate_to, message_id)) = action else {
        fail_state();
        button.set_enabled(0);
        return;
    };

    if let Some(url) = navigate_to {
        frame.load_url(Some(&CefString::from(url.as_str())));
        emit_ready(step.label());
        return;
    }

    let Some(host) = browser.host() else {
        fail_state();
        emit_ready(step.label());
        return;
    };
    if !registration_is_empty() {
        fail_state();
        emit_ready(step.label());
        return;
    }
    let mut observer = ProbeObserver::new();
    let Some(registration) = host.add_dev_tools_message_observer(Some(&mut observer)) else {
        fail_state();
        emit_ready(step.label());
        return;
    };
    REGISTRATION.with(|slot| {
        // The UI thread serialized the empty-slot check and registration.
        let previous = slot.replace(Some(registration));
        if previous.is_some() {
            fail_state();
        }
        drop(previous);
    });
    let Some(mut params) = dictionary_value_create() else {
        retire_registration();
        fail_state();
        emit_ready(step.label());
        return;
    };
    let expr_key = CefString::from("expression");
    let expr_val = CefString::from(PROBE_SCRIPT);
    let by_value_key = CefString::from("returnByValue");
    let method = CefString::from("Runtime.evaluate");
    let _ = params.set_string(Some(&expr_key), Some(&expr_val));
    let _ = params.set_bool(Some(&by_value_key), 1);
    let submitted = host.execute_dev_tools_method(message_id, Some(&method), Some(&mut params));
    if submitted != message_id {
        retire_registration();
        fail_state();
        emit_ready(step.label());
    }
}

fn dict_string(dict: &DictionaryValue, key: &str) -> Option<String> {
    let cef_key = CefString::from(key);
    if dict.get_type(Some(&cef_key)) != ValueType::STRING {
        return None;
    }
    Some(CefString::from(&dict.string(Some(&cef_key))).to_string())
}

fn dict_bool(dict: &DictionaryValue, key: &str) -> Option<bool> {
    let cef_key = CefString::from(key);
    if dict.get_type(Some(&cef_key)) != ValueType::BOOL {
        return None;
    }
    Some(dict.bool(Some(&cef_key)) != 0)
}

fn dict_opt_string(dict: &DictionaryValue, key: &str) -> Option<Option<String>> {
    let cef_key = CefString::from(key);
    match dict.get_type(Some(&cef_key)) {
        ValueType::STRING => Some(dict_string(dict, key)),
        ValueType::NULL => Some(None),
        _ => None,
    }
}

fn parse_observation(raw_json: &str) -> Option<Observation> {
    let cef_json = CefString::from(raw_json);
    let root = parse_json(Some(&cef_json), JsonParserOptions::RFC)?;
    let outer = root.dictionary()?;
    let result_key = CefString::from("result");
    let remote = outer.dictionary(Some(&result_key))?;
    let value_key = CefString::from("value");
    let val = remote.dictionary(Some(&value_key))?;

    let href = dict_string(&val, "href")?;
    let base_uri = dict_string(&val, "baseURI")?;
    let protocol = dict_string(&val, "protocol")?;
    let ready_state = dict_string(&val, "readyState")?;
    let title = dict_string(&val, "title")?;
    let target_present = dict_bool(&val, "targetPresent")?;
    let image_loaded = dict_bool(&val, "imageLoaded")?;
    let no_scripts = dict_bool(&val, "noScripts")?;
    let active_script_ran = dict_bool(&val, "activeScriptRan")?;
    let probe_script_present = dict_bool(&val, "probeScriptPresent")?;
    let color = dict_opt_string(&val, "color")?;
    let nested_bg_color = dict_opt_string(&val, "nestedBgColor")?;
    let nested_bg_image = dict_opt_string(&val, "nestedBgImage")?;

    let sheets_key = CefString::from("stylesheets");
    let list = val.list(Some(&sheets_key))?;
    let mut stylesheets = Vec::with_capacity(list.size());
    for index in 0..list.size() {
        let entry = list.dictionary(index)?;
        let attribute = dict_string(&entry, "attribute")?;
        let resolved = dict_string(&entry, "resolved")?;
        stylesheets.push((attribute, resolved));
    }

    Some(Observation {
        href,
        base_uri,
        protocol,
        ready_state,
        title,
        target_present,
        color,
        nested_bg_color,
        nested_bg_image,
        image_loaded,
        no_scripts,
        active_script_ran,
        stylesheets,
        probe_script_present,
    })
}

fn check_step(step: Step, config: &Config, obs: &Observation) -> bool {
    if obs.ready_state != "complete" || !obs.target_present {
        return false;
    }
    if step == Step::MovedBundle {
        let Some(prefix) = config.assets_url_prefix.as_deref() else {
            return false;
        };
        let sheet_attr = "assets/res-0001.css".to_owned();
        let expected_sheet = (sheet_attr, config.control_css_url.clone());
        let bg_ok = obs
            .nested_bg_image
            .as_deref()
            .is_some_and(|bg| bg.contains(prefix) && bg.contains(".svg"));
        return obs.href == config.control_url
            && obs.base_uri == config.control_url
            && obs.protocol == "file:"
            && obs.title == "Moved offline bundle"
            && obs.color.as_deref() == Some(EXPECTED_COLOR)
            && obs.nested_bg_color.as_deref() == Some(EXPECTED_NESTED_BG)
            && bg_ok
            && obs.image_loaded
            && obs.no_scripts
            && !obs.active_script_ran
            && !obs.probe_script_present
            && obs.stylesheets == [expected_sheet];
    }
    if !obs.probe_script_present {
        return false;
    }
    match step {
        Step::DirectControl | Step::CefFrameReopenControl => {
            let expected_sheet = ("saved.css".to_owned(), config.control_css_url.clone());
            obs.href == config.control_url
                && obs.protocol == "file:"
                && obs.title == "Complete HTML offline"
                && obs.color.as_deref() == Some(EXPECTED_COLOR)
                && obs.stylesheets == [expected_sheet]
        }
        Step::LiveHttp | Step::AddressBarReopen => {
            let Some(port) = config.port else {
                return false;
            };
            let expected_href = format!("http://127.0.0.1:{port}/");
            let css_href = format!("http://127.0.0.1:{port}/saved.css");
            let expected_sheet = ("/saved.css".to_owned(), css_href);
            obs.href == expected_href
                && obs.protocol == "http:"
                && obs.title == "Archive snapshot fixture"
                && obs.color.as_deref() == Some(EXPECTED_COLOR)
                && obs.stylesheets == [expected_sheet]
        }
        Step::CefFrameUnrewritten => {
            let Some(unrewritten) = config.unrewritten_url.as_deref() else {
                return false;
            };
            let expected_sheet = ("/saved.css".to_owned(), "file:///saved.css".to_owned());
            obs.href == unrewritten
                && obs.protocol == "file:"
                && obs.title == "Complete HTML missing style"
                && obs.color.as_deref().is_some_and(|c| c != EXPECTED_COLOR)
                && obs.stylesheets == [expected_sheet]
        }
        _ => false,
    }
}

fn finish_probe(message_id: i32, success: bool, result: Option<&[u8]>) {
    if currently_on(ThreadId::UI) == 0 {
        return;
    }
    let decoded = result.and_then(|bytes| std::str::from_utf8(bytes).ok());
    let json = decoded.unwrap_or("{}");
    let step_label = STATE.with(|state| {
        let mut guard = state.borrow_mut();
        let Phase::Primary(primary) = &mut *guard else {
            return None;
        };
        let pending = primary.pending.take()?;
        if pending.id != message_id {
            primary.verdict = Verdict::Failed;
            return None;
        }
        let step = pending.step;
        let label = step.label();
        let win = &pending.window_title;
        let url = &pending.cef_url;
        let bar = &pending.address_bar;
        let meta = format!("window_title={win:?} cef_url={url:?} address_bar={bar:?}");
        println!("OFFLINE_SAVE_OBSERVATION step={label} success={success} {meta} result={json}");
        let _ = io::stdout().flush();

        let valid = match parse_observation(json) {
            Some(obs) => success && check_step(step, &primary.config, &obs),
            None => false,
        };
        if !valid {
            primary.verdict = Verdict::Failed;
            return Some(label);
        }
        match step {
            Step::DirectControl | Step::MovedBundle => {
                primary.step = Step::Done;
                primary.verdict = Verdict::Verified;
            }
            Step::LiveHttp => {
                primary.step = Step::AddressBarReopen;
            }
            Step::AddressBarReopen => {
                primary.step = Step::LoadControlFile;
            }
            Step::CefFrameReopenControl => {
                primary.step = Step::LoadUnrewrittenFile;
            }
            Step::CefFrameUnrewritten => {
                primary.step = Step::Done;
                primary.verdict = Verdict::Verified;
            }
            Step::LoadControlFile | Step::LoadUnrewrittenFile | Step::Done => {
                primary.verdict = Verdict::Failed;
            }
        }
        Some(label)
    });

    let label = step_label.unwrap_or("unknown");
    let mut cleanup = DropRegistration::new(label);
    if post_task(ThreadId::UI, Some(&mut cleanup)) == 0 {
        fail_state();
        emit_ready(label);
    }
}

wrap_task! {
    struct DropRegistration {
        label: &'static str,
    }

    impl Task {
        fn execute(&self) {
            if retire_registration() {
                emit_lifecycle("observer-retired");
            } else {
                fail_state();
            }
            emit_ready(self.label);
        }
    }
}

wrap_dev_tools_message_observer! {
    struct ProbeObserver {}

    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(
            &self,
            _browser: Option<&mut Browser>,
            message_id: i32,
            success: i32,
            result: Option<&[u8]>,
        ) {
            finish_probe(message_id, success != 0, result);
        }
    }
}

wrap_button_delegate! {
    struct ProbeButton {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 220, height: 32 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let Some(button) = button {
                handle_press(button);
            }
        }
    }
}

#[test]
fn dedicated_offline_save_fixture_entry_compiles_without_starting_cef() {
    let _: fn() -> Exit = run;
    assert_eq!(Exit::Helper(7).status(), 7);
    assert_eq!(Exit::Verified.status(), 0);
    assert_eq!(Exit::Failed.status(), 1);
}

#[test]
fn registration_is_taken_before_a_reentrant_drop_and_retires_once() {
    struct Reenters(std::rc::Weak<RefCell<Option<Reenters>>>, Rc<Cell<u32>>);

    impl Drop for Reenters {
        fn drop(&mut self) {
            let slot = self.0.upgrade().unwrap();
            assert!(slot.try_borrow_mut().unwrap().is_none());
            self.1.set(self.1.get() + 1);
        }
    }

    let releases = Rc::new(Cell::new(0));
    let slot = Rc::new(RefCell::new(None));
    *slot.borrow_mut() = Some(Reenters(Rc::downgrade(&slot), Rc::clone(&releases)));
    assert!(retire_slot(&slot));
    assert!(!retire_slot(&slot));
    assert_eq!(releases.get(), 1);
}

#[test]
fn shutdown_receipt_requires_clean_pre_shutdown_and_normal_return() {
    let mut proof = ShutdownProof::Pending;
    proof.before(true);
    assert_eq!(proof, ShutdownProof::CleanBeforeShutdown);
    proof.returned();
    assert_eq!(proof, ShutdownProof::Complete);
    proof.returned();
    assert_eq!(proof, ShutdownProof::Failed);

    let mut compensated = ShutdownProof::Pending;
    compensated.before(false);
    compensated.returned();
    assert_eq!(compensated, ShutdownProof::Failed);

    let mut missing = ShutdownProof::Pending;
    missing.returned();
    assert_eq!(missing, ShutdownProof::Failed);

    let mut repeated = ShutdownProof::Pending;
    repeated.before(true);
    repeated.before(true);
    repeated.returned();
    assert_eq!(repeated, ShutdownProof::Failed);
}
