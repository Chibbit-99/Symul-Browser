//! Standalone synthetic Linux test for the dedicated CEF Reader adapter.
use std::{io, process::ExitCode};

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
#[path = "linux/reader_native_route.rs"]
mod reader_native_route;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
mod fixture {
    use std::{
        cell::{Cell, RefCell},
        env,
        fs::File,
        io::Read,
        num::NonZeroU64,
        path::{Path, PathBuf},
        ptr,
        rc::Rc,
        sync::Arc,
    };

    use cef::*;
    use symul_content_primitives::{
        reader_preferences::{ReaderPreferences, WindowContrast},
        reader_view::{ReaderDocument, ReaderViewer},
    };

    use crate::reader_native_route::{self as route, ReaderGate};

    const READY: &str = "Reader isolated fixture ready";
    const PROBE: &str = "Reader normal fixture ready";
    const PAINT: &str = "Reader article fixture ready";
    const ARM: i32 = 741;
    const REPLAY: i32 = 742;
    const FOREIGN: i32 = 743;

    #[derive(Clone, Copy, Eq, PartialEq)]
    enum Role {
        Isolated,
        Normal,
    }

    impl Role {
        fn index(self) -> usize {
            match self {
                Self::Isolated => 0,
                Self::Normal => 1,
            }
        }

        fn marker(self) -> i32 {
            910 + self.index() as i32
        }
    }

    struct Mounted {
        window: Window,
        view: BrowserView,
        browser: Browser,
        context: RequestContext,
    }

    #[derive(Default)]
    struct Slot {
        mount: Option<Mounted>,
        browser_id: Option<i32>,
        before_close: bool,
        destroyed: bool,
    }

    struct Fixture {
        nonce: [u8; 16],
        port: u16,
        isolated: Arc<ReaderGate>,
        normal: Arc<ReaderGate>,
        pending: RefCell<Option<RequestContext>>,
        slots: [RefCell<Slot>; 2],
        issued_route: RefCell<Option<String>>,
        painted: Cell<bool>,
        failed: Cell<bool>,
        drained: Cell<bool>,
        replay_attempted: Cell<bool>,
        foreign_attempted: Cell<bool>,
        network_attempted: Cell<bool>,
        verified_actions: Cell<bool>,
    }

    thread_local! {
        static FIXTURE: RefCell<Option<Rc<Fixture>>> = const { RefCell::new(None) };
        static REGISTERED: Cell<bool> = const { Cell::new(false) };
    }

    fn scoped(f: impl FnOnce(&Fixture)) {
        let fixture = FIXTURE.with(|slot| slot.borrow().clone());
        if let Some(fixture) = fixture {
            f(&fixture);
        }
    }

    fn same(a: &RequestContext, b: &RequestContext) -> bool {
        a.is_same(Some(&mut b.clone())) != 0 && b.is_same(Some(&mut a.clone())) != 0
    }

    fn verified_scope(role: Role, a: &RequestContext) -> bool {
        let Some(global) = request_context_get_global_context() else {
            return false;
        };
        match role {
            Role::Normal => a.is_global() != 0 && same(a, &global),
            Role::Isolated => {
                a.is_global() == 0
                    && CefString::from(&a.cache_path()).to_string().is_empty()
                    && a.is_same(Some(&mut global.clone())) == 0
                    && global.is_same(Some(&mut a.clone())) == 0
                    && a.is_sharing_with(Some(&mut global.clone())) == 0
                    && global.is_sharing_with(Some(&mut a.clone())) == 0
            }
        }
    }

    impl Fixture {
        fn fail(&self, reason: &'static str) {
            if !self.failed.replace(true) {
                eprintln!("Reader fixture failed: {reason}");
                self.isolated.close();
                self.normal.close();
            }
        }

        fn slot(&self, role: Role) -> &RefCell<Slot> {
            &self.slots[role.index()]
        }

        fn start(&self) {
            if !REGISTERED.with(Cell::get) {
                self.fail("browser registration missing");
                return;
            }
            let Some(global) = request_context_get_global_context() else {
                self.fail("global context missing");
                return;
            };
            if !self.open(Role::Normal, global) {
                self.fail("normal test window could not start");
                return;
            }
            let mut ready = ContextReady::new();
            let isolated = request_context_create_context(
                Some(&RequestContextSettings::default()),
                Some(&mut ready),
            );
            if isolated.is_none() {
                self.fail("isolated context factory failed");
                return;
            }
            self.pending.replace(isolated);
        }

        fn context_ready(&self, actual: Option<&mut RequestContext>) {
            let pending = self.pending.borrow_mut().take();
            let Some(context) = pending.filter(|context| {
                actual.is_some_and(|actual| same(actual, context))
                    && currently_on(ThreadId::UI) != 0
                    && verified_scope(Role::Isolated, context)
                    && route::register_deny_factory(context)
                    && !self.failed.get()
            }) else {
                self.fail("no coherent posted isolated context receipt");
                return;
            };
            if !self.open(Role::Isolated, context) {
                self.fail("isolated test window could not start");
            }
        }

        fn open(&self, role: Role, context: RequestContext) -> bool {
            let mut delegate = FixtureWindow::new(role, context);
            window_create_top_level(Some(&mut delegate)).is_some()
        }

        fn attach(&self, role: Role, supplied: &RequestContext, window: &Window) -> Option<()> {
            let gate = if role == Role::Isolated {
                &self.isolated
            } else {
                &self.normal
            };
            let mut client = FixtureClient::new(role, Arc::clone(gate));
            let mut view_delegate = FixturePage::new();
            let mut context = supplied.clone();
            if window.is_visible() != 0 || !verified_scope(role, &context) {
                return None;
            }
            window.set_id(role.marker());
            window.set_to_fill_layout()?;
            let view = browser_view_create(
                Some(&mut client),
                Some(&CefString::from("about:blank")),
                Some(&BrowserSettings::default()),
                None,
                Some(&mut context),
                Some(&mut view_delegate),
            )?;
            window.add_child_view(Some(&mut View::from(&view)));
            let browser = view.browser()?;
            let host = browser.host()?;
            let mut root = host.browser()?;
            let attached = host.request_context()?;
            let reverse = browser_view_get_for_browser(Some(&mut root))?;
            if browser.is_valid() == 0
                || browser.is_same(Some(&mut root)) == 0
                || reverse.is_same(Some(&mut View::from(&view))) == 0
                || window.child_view_count() != 1
                || view.parent_view()?.is_same(Some(&mut View::from(window))) == 0
                || view.window()?.is_same(Some(&mut View::from(window))) == 0
                || !same(supplied, &attached)
                || !verified_scope(role, &attached)
                || window.is_visible() != 0
            {
                return None;
            }
            let mut slot = self.slot(role).borrow_mut();
            slot.browser_id = Some(browser.identifier());
            slot.mount = Some(Mounted {
                window: window.clone(),
                view,
                browser,
                context: attached,
            });
            drop(slot);
            let title = if role == Role::Isolated { READY } else { PROBE };
            window.set_title(Some(&CefString::from(title)));
            window.set_accelerator(ARM, 70, 0, 0, 1, 1); // Alt+F
            window.set_accelerator(REPLAY, 82, 0, 0, 1, 1); // Alt+R
            window.set_accelerator(FOREIGN, 117, 0, 0, 1, 1); // Alt+F6
            window.show();
            Some(())
        }

        fn live(&self, role: Role, window: Option<&Window>) -> Option<(Browser, Frame)> {
            let slot = self.slot(role).try_borrow().ok()?;
            let mount = slot.mount.as_ref()?;
            let (actual, view, browser, context) = (
                mount.window.clone(),
                mount.view.clone(),
                mount.browser.clone(),
                mount.context.clone(),
            );
            drop(slot);
            let mut view_window = View::from(&actual);
            if actual.is_closed() != 0
                || browser.is_valid() == 0
                || view.is_drawn() == 0
                || browser.is_same(Some(&mut view.browser()?)) == 0
                || window.is_some_and(|window| {
                    window.is_active() == 0 || window.is_same(Some(&mut view_window)) == 0
                })
                || !same(&browser.host()?.request_context()?, &context)
                || !verified_scope(role, &context)
            {
                return None;
            }
            let frame = browser.main_frame()?;
            (frame.is_valid() != 0 && frame.is_main() != 0).then_some((browser, frame))
        }

        fn action(&self, role: Role, window: &Window, id: i32) -> Option<()> {
            let (browser, frame) = self.live(role, Some(window))?;
            match (role, id) {
                (Role::Isolated, ARM) => {
                    if self.failed.get() || self.issued_route.borrow().is_some() {
                        return None;
                    }
                    let (_, normal) = self.live(Role::Normal, None)?;
                    if CefString::from(&frame.url()).to_string() != "about:blank" {
                        return None;
                    }
                    let doc = ReaderDocument::from_text(
                        "Reader fixture landmark",
                        &[
                            "Neutral synthetic text.",
                            "<script>fixture refusal</script>",
                        ],
                        ReaderPreferences::default(),
                        WindowContrast::Light,
                    )
                    .ok()?;
                    let target = self.isolated.issue(
                        ReaderViewer {
                            window: NonZeroU64::new(role.marker() as u64)?,
                            tab: NonZeroU64::MIN,
                            browser: NonZeroU64::new(u64::try_from(browser.identifier()).ok()?)?,
                            document: NonZeroU64::MIN,
                        },
                        self.nonce,
                        doc,
                    )?;
                    self.issued_route.replace(Some(target.clone()));
                    // A normal BrowserView concurrently tries a different
                    // inert token. It never learns the live Reader token.
                    normal.load_url(Some(&CefString::from(
                        "symul-reader://view/document/00000000000000000000000000000000",
                    )));
                    frame.load_url(Some(&CefString::from(target.as_str())));
                }
                (Role::Isolated, REPLAY)
                    if self.painted.get() && !self.replay_attempted.replace(true) =>
                {
                    let target = self.issued_route.borrow().clone()?;
                    frame.load_url(Some(&CefString::from(target.as_str())));
                }
                (Role::Normal, FOREIGN)
                    if self.painted.get() && !self.foreign_attempted.replace(true) =>
                {
                    // The normal BrowserView may now see the token: it was
                    // already consumed, and never carried article text.
                    let target = self.issued_route.borrow().clone()?;
                    frame.load_url(Some(&CefString::from(target.as_str())));
                }
                (Role::Isolated, FOREIGN)
                    if self.painted.get() && !self.network_attempted.replace(true) =>
                {
                    let target = format!(
                        "http://127.0.0.1:{}/reader-must-not-reach-network",
                        self.port
                    );
                    frame.load_url(Some(&CefString::from(target.as_str())));
                }
                _ => return None,
            }
            Some(())
        }

        fn title(&self, role: Role, browser: Option<&mut Browser>, title: Option<&CefString>) {
            if role != Role::Isolated
                || title.is_none_or(|title| title.to_string() != "Reader | Symul")
                || self.painted.get()
            {
                return;
            }
            let slot = self.slot(role).borrow();
            let Some(mount) = &slot.mount else {
                return;
            };
            let window = mount.window.clone();
            let matches = browser
                .is_some_and(|browser| browser.is_same(Some(&mut mount.browser.clone())) != 0);
            drop(slot);
            if !matches || self.isolated.receipt().is_none_or(|(sent, _)| !sent) {
                self.fail("title lacked its exact served native request");
                return;
            }
            self.painted.set(true);
            window.set_title(Some(&CefString::from(PAINT)));
            println!("Reader fixture: verified article load");
        }

        fn validate_then_revoke(&self, role: Role) {
            let actions_ok = self.verified_actions.get()
                || (self.painted.get()
                    && self.replay_attempted.get()
                    && self.foreign_attempted.get()
                    && self.network_attempted.get()
                    && self.isolated.receipt().is_some_and(|(sent, denied)| {
                        sent && denied.reader == 1 && denied.http == 1
                    })
                    && self.normal.receipt().is_some_and(|(sent, denied)| {
                        !sent && denied.reader == 2 && denied.http == 0
                    }));
            self.verified_actions.set(actions_ok);
            if role == Role::Isolated {
                self.isolated.close();
            } else {
                self.normal.close();
            }
            if !actions_ok {
                self.fail("native overlap, replay, or loopback denial not observed");
            }
        }

        fn close_browser(&self, role: Role, browser: Option<&mut Browser>) {
            let mut slot = self.slot(role).borrow_mut();
            if browser.map(|browser| browser.identifier()) != slot.browser_id || slot.before_close {
                drop(slot);
                self.fail("browser close did not match the exact owner");
                return;
            }
            slot.before_close = true;
            drop(slot);
            self.maybe_finish();
        }

        fn destroy_window(&self, role: Role, window: Option<&Window>) {
            let mut slot = self.slot(role).borrow_mut();
            if window.is_none_or(|window| window.id() != role.marker()) || slot.destroyed {
                drop(slot);
                self.fail("native window destruction owner mismatch");
                return;
            }
            slot.destroyed = true;
            let mount = slot.mount.take();
            drop(slot);
            drop(mount);
            self.maybe_finish();
        }

        fn maybe_finish(&self) {
            if !self.drained.get()
                && self.slots.iter().all(|slot| {
                    let slot = slot.borrow();
                    slot.destroyed && slot.before_close && slot.mount.is_none()
                })
            {
                self.drained.set(true);
                self.isolated.close();
                self.normal.close();
                quit_message_loop();
            }
        }
    }

    wrap_app! {
        struct ReaderApp {}
        impl App {
            fn on_register_custom_schemes(&self, registrar: Option<&mut SchemeRegistrar>) {
                REGISTERED.with(|slot| slot.set(route::register_scheme(registrar)));
            }
            fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
                Some(First::new())
            }
        }
    }

    wrap_browser_process_handler! {
        struct First {}
        impl BrowserProcessHandler {
            fn on_context_initialized(&self) {
                scoped(Fixture::start);
            }
        }
    }

    wrap_request_context_handler! {
        struct ContextReady {}
        impl RequestContextHandler {
            fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
                scoped(|state| state.context_ready(context));
            }
        }
    }

    wrap_browser_view_delegate! {
        struct FixturePage {}
        impl ViewDelegate {}
        impl BrowserViewDelegate {
            fn browser_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }
        }
    }

    wrap_window_delegate! {
        struct FixtureWindow {
            role: Role,
            context: RequestContext,
        }
        impl ViewDelegate {
            fn preferred_size(&self, _view: Option<&mut View>) -> Size {
                Size { width: 540, height: 500 }
            }
        }
        impl PanelDelegate {}
        impl WindowDelegate {
            fn window_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }
            fn on_window_created(&self, window: Option<&mut Window>) {
                scoped(|state| {
                    if window.is_none_or(|window| state.attach(self.role, &self.context, window).is_none()) {
                        state.fail("native BrowserView mount not coherent");
                    }
                });
            }
            fn can_close(&self, window: Option<&mut Window>) -> i32 {
                if window.is_none_or(|window| window.id() != self.role.marker()) {
                    return 0;
                }
                let mut ready = false;
                scoped(|state| {
                    let host = state.slot(self.role).borrow().mount.as_ref().and_then(|mount| mount.browser.host());
                    state.validate_then_revoke(self.role);
                    ready = host.is_some_and(|host| host.try_close_browser() != 0);
                });
                i32::from(ready)
            }
            fn on_accelerator(&self, window: Option<&mut Window>, command: i32) -> i32 {
                scoped(|state| {
                    if window.is_none_or(|window| state.action(self.role, window, command).is_none()) {
                        state.fail("native command did not match its current host");
                    }
                });
                1
            }
            fn on_window_destroyed(&self, window: Option<&mut Window>) {
                scoped(|state| state.destroy_window(self.role, window.as_deref()));
            }
        }
    }

    wrap_client! {
        struct FixtureClient {
            role: Role,
            gate: Arc<ReaderGate>,
        }
        impl Client {
            fn request_handler(&self) -> Option<RequestHandler> { Some(route::request_handler(self.gate.clone())) }
            fn display_handler(&self) -> Option<DisplayHandler> { Some(FixtureTitle::new(self.role)) }
            fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(FixtureLife::new(self.role)) }
            fn download_handler(&self) -> Option<DownloadHandler> { Some(NoDownload::new()) }
        }
    }

    wrap_download_handler! {
        struct NoDownload {}
        impl DownloadHandler {
            fn can_download(
                &self,
                _browser: Option<&mut Browser>,
                _url: Option<&CefString>,
                _request_method: Option<&CefString>,
            ) -> i32 { 0 }
        }
    }

    wrap_display_handler! {
        struct FixtureTitle { role: Role }
        impl DisplayHandler {
            fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
                scoped(|state| state.title(self.role, browser, title));
            }
        }
    }

    wrap_life_span_handler! {
        struct FixtureLife { role: Role }
        impl LifeSpanHandler {
            fn on_before_popup(
                &self,
                _browser: Option<&mut Browser>,
                _frame: Option<&mut Frame>,
                _popup_id: i32,
                _target_url: Option<&CefString>,
                _target_frame_name: Option<&CefString>,
                _target_disposition: WindowOpenDisposition,
                _user_gesture: i32,
                _popup_features: Option<&PopupFeatures>,
                _window_info: Option<&mut WindowInfo>,
                _client: Option<&mut Option<Client>>,
                _settings: Option<&mut BrowserSettings>,
                _extra_info: Option<&mut Option<DictionaryValue>>,
                _no_javascript_access: Option<&mut i32>,
            ) -> i32 { 1 }

            fn on_before_close(&self, browser: Option<&mut Browser>) {
                scoped(|state| state.close_browser(self.role, browser));
            }
        }
    }

    fn path(path: &Path) -> Option<CefString> {
        Some(CefString::from(path.to_str()?))
    }

    pub(super) fn run() -> Option<i32> {
        let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
        let args = args::Args::new();
        let mut app = ReaderApp::new();
        let main_args = args.as_main_args();
        match execute_process(Some(main_args), Some(&mut app), ptr::null_mut()) {
            code if code >= 0 => return Some(code),
            -1 => {}
            _ => return None,
        }
        let port = env::var("SYMUL_READER_FIXTURE_PORT")
            .ok()?
            .parse::<u16>()
            .ok()?;
        if port == 0 {
            return None;
        }
        let mut nonce = [0u8; 16];
        // Fixed native entropy device, never a user file or article source.
        File::open("/dev/urandom")
            .ok()?
            .read_exact(&mut nonce)
            .ok()?;
        if nonce == [0; 16] {
            return None;
        }
        let runtime = PathBuf::from(env::var_os("SYMUL_CEF_RESOURCES")?)
            .canonicalize()
            .ok()?;
        let profile = tempfile::Builder::new()
            .prefix("symul-reader-fixture-")
            .tempdir()
            .ok()?;
        let fixture = Rc::new(Fixture {
            nonce,
            port,
            isolated: ReaderGate::fresh(),
            normal: ReaderGate::fresh(),
            pending: RefCell::new(None),
            slots: [RefCell::default(), RefCell::default()],
            issued_route: RefCell::new(None),
            painted: Cell::new(false),
            failed: Cell::new(false),
            drained: Cell::new(false),
            replay_attempted: Cell::new(false),
            foreign_attempted: Cell::new(false),
            network_attempted: Cell::new(false),
            verified_actions: Cell::new(false),
        });
        FIXTURE.with(|slot| slot.replace(Some(fixture.clone())));
        let settings = Settings {
            no_sandbox: 0,
            command_line_args_disabled: 1,
            root_cache_path: path(profile.path())?,
            resources_dir_path: path(&runtime)?,
            locales_dir_path: path(&runtime.join("locales"))?,
            ..Settings::default()
        };
        if initialize(
            Some(main_args),
            Some(&settings),
            Some(&mut app),
            ptr::null_mut(),
        ) == 0
        {
            FIXTURE.with(|slot| drop(slot.take()));
            return None;
        }
        run_message_loop();
        let success = fixture.drained.get() && !fixture.failed.get();
        FIXTURE.with(|slot| drop(slot.take()));
        drop(fixture);
        shutdown();
        if !success {
            return None;
        }
        println!("Reader fixture: both native owners drained");
        Some(0)
    }
}

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
fn main() -> ExitCode {
    fixture::run()
        .and_then(|code| u8::try_from(code).ok())
        .map_or_else(
            || {
                eprintln!("{}", io::Error::other("Reader fixture did not verify"));
                ExitCode::FAILURE
            },
            ExitCode::from,
        )
}

#[cfg(not(all(test, target_os = "linux", feature = "desktop")))]
fn main() -> ExitCode {
    eprintln!("{}", io::Error::other("Linux desktop fixture required"));
    ExitCode::FAILURE
}
