//! Test-only stock CEF Textfields, same process and request context.

use std::{
    cell::{Cell, RefCell},
    env,
    path::PathBuf,
    ptr,
    rc::{Rc, Weak},
};

use cef::sys::{cef_color_id_t as Color, cef_event_flags_t as Flags};
use cef::*;

#[path = "stock_html_editor_fixture.rs"]
mod html;

const BG: u32 = 0xff161616;
const INK: u32 = 0xffe8eaed;
const SHELL: u32 = 0xff35363a;
const VALUE: &str = "MMMM HHHH";
const COLORS: [Color; 7] = [
    Color::CEF_ColorTextfieldForeground,
    Color::CEF_ColorTextfieldForegroundPlaceholder,
    Color::CEF_ColorTextfieldSelectionForeground,
    Color::CEF_ColorTextfieldSelectionBackground,
    Color::CEF_ColorTextfieldOutline,
    Color::CEF_ColorFocusableBorderFocused,
    Color::CEF_ColorTextfieldBackground,
];
// Read-only reference roles for a possible instance-local CEF adapter.
const REFERENCE_ROLES: [Color; 4] = [
    Color::CEF_ColorRefNeutral0,
    Color::CEF_ColorRefNeutral80,
    Color::CEF_ColorRefNeutral90,
    Color::CEF_ColorRefPrimary80,
];
const MODS: u32 = Flags::CEF_EVENTFLAG_SHIFT_DOWN.0
    | Flags::CEF_EVENTFLAG_CONTROL_DOWN.0
    | Flags::CEF_EVENTFLAG_ALT_DOWN.0
    | Flags::CEF_EVENTFLAG_COMMAND_DOWN.0
    | Flags::CEF_EVENTFLAG_ALTGR_DOWN.0;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Side {
    Probe,
    Peer,
}

impl Side {
    fn key(self) -> &'static str {
        match self {
            Self::Probe => "probe",
            Self::Peer => "peer",
        }
    }

    fn id(self) -> i32 {
        match self {
            Self::Probe => 8901,
            Self::Peer => 8902,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Probe => "Symul native palette probe",
            Self::Peer => "Symul native palette peer",
        }
    }

    fn url(self, port: u16) -> String {
        format!("http://127.0.0.1:{port}/{}", self.key())
    }
}

struct Mount {
    side: Side,
    window: Window,
    field: Textfield,
    view: BrowserView,
    alternate: Option<html::Bound>,
    browser_id: Option<i32>,
    browser_closed: bool,
    window_destroyed: bool,
}

struct State {
    port: u16,
    hint: &'static str,
    stock_readback: bool,
    html_plan: Option<html::Plan>,
    mounts: RefCell<Vec<Mount>>,
    mode: Cell<u8>,
    theme_calls: Cell<u32>,
    snapshot: Cell<u32>,
    closed: Cell<u8>,
    failed: Cell<bool>,
}

impl State {
    fn reject(&self, reason: &'static str) {
        if !self.failed.replace(true) {
            eprintln!("PALETTE_REJECT {reason}");
        }
    }

    fn attach(self: &Rc<Self>, side: Side, window: &Window) -> Option<()> {
        let layout = window.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            inside_border_insets: Insets {
                top: 12,
                left: 12,
                bottom: 12,
                right: 12,
            },
            between_child_spacing: 8,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..Default::default()
        }))?;
        let mut delegate = Editor::new(Rc::downgrade(self), side, Cell::new(false));
        let field = textfield_create(Some(&mut delegate))?;
        field.set_id(side.id());
        field.set_placeholder_text(Some(&CefString::from(self.hint)));
        field.set_accessible_name(Some(&CefString::from(self.hint)));
        field.set_font_list(Some(&CefString::from("DejaVu Sans, 20px")));
        let mut anchor_delegate = FocusAnchor::new(Rc::downgrade(self), side);
        let anchor = label_button_create(
            Some(&mut anchor_delegate),
            Some(&CefString::from("Fixture focus anchor")),
        )?;
        anchor.set_id(side.id() + 200);
        anchor.set_focusable(1);
        let mut browser_delegate = WebView::new();
        let mut client = TestClient::new(Rc::downgrade(self), side, self.port);
        let view = browser_view_create(
            Some(&mut client),
            Some(&CefString::from(side.url(self.port).as_str())),
            Some(&BrowserSettings::default()),
            None,
            None,
            Some(&mut browser_delegate),
        )?;
        view.set_id(side.id() + 100);
        let (alternate, row) = if side == Side::Probe {
            match self.html_plan {
                Some(plan) if plan.control => (None, Some(html::spacer(self)?)),
                Some(plan) => {
                    let alternate = html::Bound::new(self, plan)?;
                    let row = alternate.row();
                    (Some(alternate), Some(row))
                }
                None => (None, None),
            }
        } else {
            (None, None)
        };
        self.mounts.borrow_mut().push(Mount {
            side,
            window: window.clone(),
            field: field.clone(),
            view: view.clone(),
            alternate,
            browser_id: None,
            browser_closed: false,
            window_destroyed: false,
        });
        window.set_background_color(SHELL);
        window.add_child_view(Some(&mut View::from(&field)));
        window.add_child_view(Some(&mut View::from(&anchor)));
        let mut browser_view = View::from(&view);
        window.add_child_view(Some(&mut browser_view));
        // Associate the ordinary profile before adding the isolated HTML row.
        if let Some(mut row) = row {
            window.add_child_view_at(Some(&mut row), 2);
        }
        layout.set_flex_for_view(Some(&mut browser_view), 1);
        window.set_title(Some(&CefString::from(side.title())));
        window.show();
        window.layout();
        let xid = window.window_handle();
        if xid == 0 {
            return None;
        }
        println!("PALETTE_WINDOW {} {xid:x}", side.key());
        Some(())
    }

    fn owner(&self, side: Side, field: &Textfield) -> Option<Window> {
        if currently_on(ThreadId::UI) == 0 || self.failed.get() || field.is_valid() == 0 {
            return None;
        }
        let window = field.window()?;
        if window.is_valid() == 0 || window.is_closed() != 0 {
            return None;
        }
        let mounts = self.mounts.borrow();
        let mount = mounts
            .iter()
            .find(|m| m.side == side && !m.window_destroyed)?;
        let owned_field = window.view_for_id(side.id())?.as_textfield()?;
        if field.is_same(Some(&mut View::from(&mount.field))) == 0
            || field.is_same(Some(&mut View::from(&owned_field))) == 0
            || window.is_same(Some(&mut View::from(&mount.window))) == 0
        {
            return None;
        }
        Some(window)
    }

    fn apply(&self, field: &Textfield) {
        let (fill, ink) = if self.mode.get() % 2 == 1 {
            (BG, INK)
        } else {
            (
                read(field, Color::CEF_ColorTextfieldBackground),
                read(field, Color::CEF_ColorTextfieldForeground),
            )
        };
        field.set_background_color(fill);
        field.apply_text_color(ink, Some(&Range { from: 0, to: 0 }));
    }

    fn sample(&self, side: Side, window: &Window, field: &Textfield) -> Option<()> {
        if field.has_focus() == 0 || window.is_active() == 0 {
            return None;
        }
        let text = CefString::from(&field.text()).to_string();
        let value = match text.as_str() {
            "" => "empty",
            VALUE => "draft",
            _ => return None,
        };
        if CefString::from(&field.placeholder_text()).to_string() != self.hint {
            return None;
        }
        let rect = field.bounds_in_screen();
        let client = window.client_area_bounds_in_screen();
        if rect.width < 160
            || rect.height != 44
            || rect.x < client.x
            || rect.y < client.y
            || rect.x + rect.width > client.x + client.width
            || rect.y + rect.height > client.y + client.height
        {
            return None;
        }
        let range = field.selected_range();
        let seq = self.snapshot.get().checked_add(1)?;
        self.snapshot.set(seq);
        let fill = field.background_color();
        print!(
            "PALETTE_SAMPLE {} {seq} {} {} {value} {} {} {} {} {} {} {} {fill:08x}",
            side.key(),
            if side == Side::Probe {
                self.mode.get()
            } else {
                0
            },
            self.theme_calls.get(),
            range.from,
            range.to,
            field.cursor_position(),
            rect.x - client.x,
            rect.y - client.y,
            rect.width,
            rect.height,
        );
        for id in COLORS.into_iter().chain(REFERENCE_ROLES) {
            print!(" {:08x}", read(field, id));
        }
        println!();
        Some(())
    }

    fn page(&self, side: Side, browser: &mut Browser, title: Option<&CefString>) -> Option<()> {
        let frame = browser.main_frame()?;
        if frame.is_main() == 0 || CefString::from(&frame.url()).to_string() != side.url(self.port)
        {
            return None;
        }
        let title = title?.to_string();
        let mut parts = title.split(':');
        if parts.next()? != "Palette" || parts.next()? != side.key() {
            return None;
        }
        let scheme = parts.next()?;
        let forced = parts.next()?;
        let changes = parts.next()?.parse::<u32>().ok()?;
        if !matches!(scheme, "light" | "dark")
            || !matches!(forced, "off" | "on")
            || changes > 99
            || parts.next().is_some()
        {
            return None;
        }
        let mut mounts = self.mounts.borrow_mut();
        let mount = mounts.iter_mut().find(|m| m.side == side)?;
        let id = browser.identifier();
        let mut live = mount.view.browser()?;
        let mapped = browser_view_get_for_browser(Some(&mut *browser))?;
        if id <= 0
            || browser.is_same(Some(&mut live)) == 0
            || mapped.is_same(Some(&mut View::from(&mount.view))) == 0
            || mount.browser_id.is_some_and(|prior| prior != id)
        {
            return None;
        }
        mount.browser_id = Some(id);
        println!("PALETTE_MEDIA {} {scheme} {forced} {changes}", side.key());
        Some(())
    }

    fn permit_close(&self, side: Side) -> bool {
        let browser = {
            let mounts = self.mounts.borrow();
            let Some(mount) = mounts.iter().find(|m| m.side == side) else {
                return false;
            };
            if mount.browser_closed {
                return true;
            }
            mount.view.browser()
        };
        browser
            .and_then(|browser| browser.host())
            .is_some_and(|host| host.try_close_browser() != 0)
    }

    fn queue_drain(self: &Rc<Self>) {
        let mut task = Drain::new(Rc::downgrade(self));
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            self.reject("could not defer owner drain");
        }
    }
}

fn read(field: &Textfield, id: Color) -> u32 {
    field.theme_color(id as i32)
}

wrap_task! {
    struct Drain { state: Weak<State> }

    impl Task {
        fn execute(&self) {
            let Some(state) = self.state.upgrade() else { return };
            let retired = {
                let mut mounts = state.mounts.borrow_mut();
                let (closed, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut *mounts)
                    .into_iter()
                    .partition(|m| {
                        m.browser_closed
                            && m.window_destroyed
                            && m.alternate.as_ref().is_none_or(|aux| aux.closed.get())
                    });
                *mounts = keep;
                closed
            };
            if !retired.is_empty() {
                let count = u8::try_from(retired.len()).unwrap_or(3);
                state.closed.set(state.closed.get() + count);
                for mount in retired {
                    println!("PALETTE_CLOSED {}", mount.side.key());
                    drop(mount);
                }
            }
            if state.closed.get() == 2 && state.mounts.borrow().is_empty() {
                quit_message_loop();
            }
        }
    }
}

wrap_textfield_delegate! {
    struct Editor {
        state: Weak<State>,
        side: Side,
        toggle_down: Cell<bool>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 400, height: 44 }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            let Some(state) = self.state.upgrade() else { return };
            let Some(field) = view.and_then(|view| view.as_textfield()) else { return };
            if self.side == Side::Probe && state.owner(self.side, &field).is_some() {
                state.theme_calls.set(state.theme_calls.get().saturating_add(1));
                if state.mode.get() % 2 == 1 {
                    state.apply(&field);
                }
            }
        }

        fn on_blur(&self, view: Option<&mut View>) {
            self.toggle_down.set(false);
            let Some(state) = self.state.upgrade() else { return };
            let Some(field) = view.and_then(|view| view.as_textfield()) else { return };
            if state.owner(self.side, &field).is_some() {
                println!("PALETTE_BLUR {}", self.side.key());
            }
        }
    }

    impl TextfieldDelegate {
        fn on_key_event(&self, field: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            let (Some(field), Some(event)) = (field, event) else { return 0 };
            let key = event.windows_key_code;
            if !matches!(key, 119 | 120) || event.modifiers & MODS != 0 {
                return 0;
            }
            if event.type_ == KeyEventType::KEYUP {
                if key == 119 {
                    self.toggle_down.set(false);
                }
                return 1;
            }
            if !matches!(event.type_, KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN)
                || event.modifiers & Flags::CEF_EVENTFLAG_IS_REPEAT.0 != 0
            {
                return 1;
            }
            let Some(state) = self.state.upgrade() else { return 0 };
            let Some(window) = state.owner(self.side, field) else { return 0 };
            if field.has_focus() == 0 || window.is_active() == 0 {
                return 0;
            }
            if key == 119 {
                if state.stock_readback {
                    state.reject("stock readback received a forbidden palette toggle");
                    return 1;
                }
                if self.side == Side::Probe && !self.toggle_down.replace(true) {
                    let mode = state.mode.get() + 1;
                    if mode > 3 {
                        state.reject("unexpected per-field switch");
                    } else {
                        state.mode.set(mode);
                        state.apply(field);
                        println!("PALETTE_SWITCH {mode}");
                    }
                }
            } else if state.sample(self.side, &window, field).is_none() {
                state.reject("could not attest the owned editor geometry/state");
            }
            1
        }
    }
}

wrap_button_delegate! {
    struct FocusAnchor {
        state: Weak<State>,
        side: Side,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 400, height: 28 }
        }

        fn on_focus(&self, view: Option<&mut View>) {
            let (Some(state), Some(view)) = (self.state.upgrade(), view) else { return };
            let Some(window) = view.window() else { return };
            let owned = window.view_for_id(self.side.id() + 200);
            if state.mounts.borrow().iter().any(|m| m.side == self.side
                && window.is_same(Some(&mut View::from(&m.window))) != 0)
                && owned.is_some_and(|mut owned| view.is_same(Some(&mut owned)) != 0)
            {
                println!("PALETTE_ANCHOR {}", self.side.key());
            }
        }
    }

    impl ButtonDelegate {}
}

wrap_app! {
    struct AppHost { state: Rc<State> }

    impl App {
        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(Startup::new(Rc::clone(&self.state)))
        }

        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            if let Some(command_line) = command_line {
                command_line.append_switch(Some(&CefString::from("disable-background-networking")));
            }
        }
    }
}

wrap_browser_process_handler! {
    struct Startup { state: Rc<State> }

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            for side in [Side::Probe, Side::Peer] {
                let mut delegate = Host::new(Rc::downgrade(&self.state), side);
                if window_create_top_level(Some(&mut delegate)).is_none() {
                    self.state.reject("could not create the dedicated fixture window");
                }
            }
        }
    }
}

wrap_window_delegate! {
    struct Host { state: Weak<State>, side: Side }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 520, height: 420 }
        }
    }

    impl PanelDelegate {}
    impl WindowDelegate {
        fn window_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }

        fn on_window_created(&self, window: Option<&mut Window>) {
            if let Some(state) = self.state.upgrade()
                && window.and_then(|window| state.attach(self.side, window)).is_none()
            {
                state.reject("could not install the dedicated native controls");
            }
        }

        fn can_resize(&self, _window: Option<&mut Window>) -> i32 {
            // cef-rs supplies a false default; CEF then pins the Linux window to its preferred size.
            i32::from(self.side == Side::Probe
                && self.state.upgrade().is_some_and(|state| state.html_plan.is_some()))
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            i32::from(self.state.upgrade().is_some_and(|state| state.permit_close(self.side)))
        }

        fn on_window_destroyed(&self, window: Option<&mut Window>) {
            let Some(state) = self.state.upgrade() else { return };
            let accepted = state.mounts.borrow_mut().iter_mut()
                .find(|m| m.side == self.side)
                .is_some_and(|mount| {
                    if mount.window_destroyed
                        || !window.is_some_and(|w| w.is_same(Some(&mut View::from(&mount.window))) != 0)
                    {
                        return false;
                    }
                    mount.window_destroyed = true;
                    true
                });
            if accepted {
                state.queue_drain();
            } else {
                state.reject("wrong native destruction receipt");
            }
        }
    }
}

wrap_browser_view_delegate! {
    struct WebView {}

    impl ViewDelegate {}
    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }
    }
}

wrap_client! {
    struct TestClient { state: Weak<State>, side: Side, port: u16 }

    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(MediaWitness::new(self.state.clone(), self.side))
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(CloseWitness::new(self.state.clone(), self.side))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(Requests::new(self.side, self.port))
        }
    }
}

wrap_display_handler! {
    struct MediaWitness { state: Weak<State>, side: Side }

    impl DisplayHandler {
        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            if title.is_some_and(|title| title.to_string().starts_with("Palette:"))
                && let Some(state) = self.state.upgrade()
                && browser.and_then(|b| state.page(self.side, b, title)).is_none()
            {
                state.reject("wrong synthetic page or provider media witness");
            }
        }
    }
}

wrap_life_span_handler! {
    struct CloseWitness { state: Weak<State>, side: Side }

    impl LifeSpanHandler {
        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let Some(state) = self.state.upgrade() else { return };
            let id = browser.map(|browser| browser.identifier());
            let accepted = state.mounts.borrow_mut().iter_mut()
                .find(|m| m.side == self.side)
                .is_some_and(|mount| {
                    if id.is_none() || mount.browser_id != id || mount.browser_closed {
                        return false;
                    }
                    mount.browser_closed = true;
                    true
                });
            if accepted {
                state.queue_drain();
            } else {
                state.reject("wrong synthetic browser close acknowledgment");
            }
        }
    }
}

wrap_request_handler! {
    struct Requests { side: Side, port: u16 }

    impl RequestHandler {
        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            Some(Loopback::new(self.side, self.port))
        }
    }
}

wrap_resource_request_handler! {
    struct Loopback { side: Side, port: u16 }

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            let allowed = request.is_some_and(|request| {
                let address = CefString::from(&request.url()).to_string();
                (CefString::from(&request.method()).to_string() == "GET"
                    && address == self.side.url(self.port))
                    || address == "data:,"
            });
            if allowed { ReturnValue::CONTINUE } else { ReturnValue::CANCEL }
        }
    }
}

wrap_app! {
    struct PssRoleApp {}
    impl App {
        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(PssRendererRole::new())
        }
    }
}

wrap_render_process_handler! {
    struct PssRendererRole {}
    impl RenderProcessHandler {
        fn on_web_kit_initialized(&self) {
            if currently_on(ThreadId::RENDERER) != 0 {
                mark_pss_renderer_group_leader();
            }
        }
    }
}

fn mark_pss_renderer_group_leader() {
    use std::ffi::{c_int, c_ulong};

    unsafe extern "C" {
        fn getpid() -> c_int;
        fn gettid() -> c_int;
        fn prctl(option: c_int, ...) -> c_int;
    }

    const PR_SET_NAME: c_int = 15;
    // SAFETY: The fixed NUL-terminated name is shorter than Linux's 16-byte
    // buffer. PR_SET_NAME only changes this task's comm; no flags or access
    // controls change. A missing marker makes the measurement unavailable.
    unsafe {
        if gettid() == getpid() {
            let _ = prctl(
                PR_SET_NAME,
                c"SymulPssRender".as_ptr(),
                0 as c_ulong,
                0 as c_ulong,
                0 as c_ulong,
            );
        }
    }
}

pub(crate) fn run() -> u8 {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = args::Args::new();
    let main = args.as_main_args();
    let mut role_witness = (env::var_os("SYMUL_TEST_PSS_ROLE_WITNESS").as_deref()
        == Some(std::ffi::OsStr::new("1")))
    .then(PssRoleApp::new);
    match execute_process(Some(main), role_witness.as_mut(), ptr::null_mut()) {
        code if code >= 0 => return u8::try_from(code).unwrap_or(1),
        -1 => {}
        _ => return 1,
    }
    if env::var_os("SYMUL_TEST_HTML_IME").as_deref() == Some(std::ffi::OsStr::new("1")) {
        eprintln!("PALETTE_IME_START primary");
    }
    if run_primary(main).is_some() { 0 } else { 1 }
}

fn run_primary(main: &MainArgs) -> Option<()> {
    if env::args_os().nth(1).is_some() {
        return None;
    }
    let raw = env::var("SYMUL_TEST_PALETTE_PORT").ok()?;
    let port = raw.parse::<u16>().ok()?;
    if port == 0 || port.to_string() != raw {
        return None;
    }
    let (role, hint) = match env::var("SYMUL_TEST_PALETTE_ROLE").ok()?.as_str() {
        "address" => ("address", "Enter a web address"),
        "search" => ("search", "Search titles or sites"),
        _ => return None,
    };
    let (stock_readback, html_plan, receipt) = match env::var("SYMUL_TEST_PALETTE_MODE") {
        Err(env::VarError::NotPresent) => (false, None, "palette"),
        Ok(mode) if mode == "stock-reference-readback" => (true, None, "stock-reference-readback"),
        Ok(mode) if matches!(mode.as_str(), "stock-html-editor" | "stock-html-control") => {
            let theme = match env::var("SYMUL_TEST_HTML_THEME").ok()?.as_str() {
                "light" => "light",
                "dark" => "dark",
                _ => return None,
            };
            let control = mode == "stock-html-control";
            let ime = match env::var("SYMUL_TEST_HTML_IME") {
                Err(env::VarError::NotPresent) => false,
                Ok(value) if value == "1" && !control && theme == "dark" => true,
                _ => return None,
            };
            let receipt = if control {
                "stock-html-control"
            } else {
                "stock-html-editor"
            };
            (
                true,
                Some(html::Plan {
                    role,
                    theme,
                    control,
                    ime,
                }),
                receipt,
            )
        }
        _ => return None,
    };
    let runtime = PathBuf::from(env::var_os("SYMUL_CEF_RESOURCES")?)
        .canonicalize()
        .ok()?;
    let locales = runtime.join("locales");
    if !runtime.join("resources.pak").is_file() || !locales.is_dir() {
        return None;
    }
    let scratch = tempfile::Builder::new()
        .prefix("symul-palette-profile-")
        .tempdir()
        .ok()?;
    let settings = Settings {
        no_sandbox: 0,
        command_line_args_disabled: 1,
        root_cache_path: CefString::from(scratch.path().to_str()?),
        resources_dir_path: CefString::from(runtime.to_str()?),
        locales_dir_path: CefString::from(locales.to_str()?),
        ..Default::default()
    };
    let state = Rc::new(State {
        port,
        hint,
        stock_readback,
        html_plan,
        mounts: RefCell::new(Vec::new()),
        mode: Cell::new(0),
        theme_calls: Cell::new(0),
        snapshot: Cell::new(0),
        closed: Cell::new(0),
        failed: Cell::new(false),
    });
    let mut app = AppHost::new(Rc::clone(&state));
    let ime = html_plan.is_some_and(|plan| plan.ime);
    if ime {
        eprintln!("PALETTE_IME_START initialize");
    }
    if initialize(Some(main), Some(&settings), Some(&mut app), ptr::null_mut()) != 1 {
        return None;
    }
    if ime {
        eprintln!("PALETTE_IME_START message-loop");
    }
    run_message_loop();
    if ime {
        eprintln!("PALETTE_IME_START loop-returned");
    }
    let expected_mode = if stock_readback { 0 } else { 3 };
    let complete = !state.failed.get()
        && state.mounts.borrow().is_empty()
        && state.closed.get() == 2
        && state.mode.get() == expected_mode;
    shutdown();
    if complete {
        println!("PALETTE_DRAINED {receipt}");
        Some(())
    } else {
        None
    }
}
