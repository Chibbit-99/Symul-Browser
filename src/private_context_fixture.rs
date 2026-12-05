//! Synthetic-only CEF fixture. Separate storage ownership, not product UI.

use std::{
    cell::{Cell, RefCell},
    env,
    path::PathBuf,
    ptr,
    rc::{Rc, Weak},
};

use cef::*;

const PORT_ENV: &str = "SYMUL_TEST_PRIVATE_CONTEXT_LOOPBACK_PORT";
const FIXTURE_TITLE: &str = "Symul synthetic storage fixture";
const DOCUMENT_FAILURE: &str = "Fixture storage mismatch";

const CASES: [Case; 8] = [
    Case::NormalWrite,
    Case::PrivateEmpty,
    Case::PrivateWrite,
    Case::NormalAfter,
    Case::ControlRead,
    Case::PeerRead,
    Case::FreshEmpty,
    Case::NormalFinal,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Case {
    NormalWrite,
    PrivateEmpty,
    PrivateWrite,
    NormalAfter,
    ControlRead,
    PeerRead,
    FreshEmpty,
    NormalFinal,
}

impl Case {
    fn name(self) -> &'static str {
        match self {
            Self::NormalWrite => "normal-write",
            Self::PrivateEmpty => "private-empty",
            Self::PrivateWrite => "private-write",
            Self::NormalAfter => "normal-after",
            Self::ControlRead => "control-read",
            Self::PeerRead => "peer-read",
            Self::FreshEmpty => "fresh-empty",
            Self::NormalFinal => "normal-final",
        }
    }

    fn slot(self) -> Slot {
        match self {
            Self::NormalWrite | Self::NormalAfter | Self::NormalFinal => Slot::Normal,
            Self::PrivateEmpty | Self::PrivateWrite => Slot::Private,
            Self::ControlRead => Slot::Control,
            Self::PeerRead => Slot::Peer,
            Self::FreshEmpty => Slot::Fresh,
        }
    }

    fn url(self, port: u16) -> String {
        format!("http://127.0.0.1:{port}/{}", self.name())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Slot {
    Normal,
    Private,
    Control,
    Peer,
    Fresh,
}

impl Slot {
    fn view_id(self) -> i32 {
        match self {
            Self::Normal => 9101,
            Self::Private => 9102,
            Self::Control => 9103,
            Self::Peer => 9104,
            Self::Fresh => 9105,
        }
    }

    fn global(self) -> bool {
        matches!(self, Self::Normal | Self::Control)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Page(Case),
    ClosePrivate,
    CloseAll,
    Complete,
}

const PRIVATE_SLOTS: &[Slot] = &[Slot::Private, Slot::Peer];
const FINAL_SLOTS: &[Slot] = &[Slot::Normal, Slot::Control, Slot::Fresh];

struct Mount {
    slot: Slot,
    window: Window,
    view: BrowserView,
    witnessed_browser: Option<i32>,
    browser_closed: bool,
    window_destroyed: bool,
}

struct State {
    port: u16,
    phase: Cell<Phase>,
    mounts: RefCell<Vec<Mount>>,
    private: RefCell<Option<RequestContext>>,
    fresh: RefCell<Option<RequestContext>>,
    queued_page: Cell<bool>,
    failed: Cell<bool>,
}

impl State {
    fn fail(&self, message: &'static str) {
        if !self.failed.replace(true) {
            eprintln!("Private context fixture rejected: {message}");
        }
        // The shell owns bounded failure teardown. Do not call CEF shutdown
        // while a failed check may have left an attached browser alive.
        if self.mounts.borrow().is_empty() {
            quit_message_loop();
        }
    }

    fn close_slots(&self) -> &'static [Slot] {
        match self.phase.get() {
            Phase::ClosePrivate => PRIVATE_SLOTS,
            Phase::CloseAll => FINAL_SLOTS,
            _ => &[],
        }
    }

    fn windows(&self, slots: &[Slot]) -> Option<Vec<Window>> {
        let mounts = self.mounts.borrow();
        slots
            .iter()
            .map(|slot| {
                let mount = mounts.iter().find(|mount| mount.slot == *slot)?;
                mount.witnessed_browser?;
                Some(mount.window.clone())
            })
            .collect()
    }

    fn make_memory_context() -> Option<RequestContext> {
        let context =
            request_context_create_context(Some(&RequestContextSettings::default()), None)?;
        let mut global = request_context_get_global_context()?;
        if context.is_global() != 0
            || !CefString::from(&context.cache_path()).to_string().is_empty()
            || context.is_same(Some(&mut global)) != 0
            || sharing(&context, &global)
        {
            return None;
        }
        Some(context)
    }

    fn navigate(self: &Rc<Self>, case: Case) -> Option<()> {
        if self.failed.get() || currently_on(ThreadId::UI) == 0 {
            return None;
        }
        self.phase.set(Phase::Page(case));
        self.queued_page.set(false);

        let current = self
            .mounts
            .borrow()
            .iter()
            .find(|entry| entry.slot == case.slot())
            .map(|entry| entry.view.clone());
        if let Some(view) = current {
            let browser = view.browser()?;
            let frame = browser.main_frame()?;
            if browser.is_valid() == 0 || frame.is_valid() == 0 || frame.is_main() == 0 {
                return None;
            }
            frame.load_url(Some(&CefString::from(case.url(self.port).as_str())));
        } else {
            if case == Case::PrivateEmpty {
                *self.private.borrow_mut() = Some(Self::make_memory_context()?);
            } else if case == Case::FreshEmpty {
                if self.private.borrow().is_some() {
                    return None;
                }
                *self.fresh.borrow_mut() = Some(Self::make_memory_context()?);
            }
            let mut window = FixtureWindow::new(Rc::downgrade(self), case);
            window_create_top_level(Some(&mut window))?;
        }
        Some(())
    }

    fn expected_context(&self, slot: Slot) -> Option<RequestContext> {
        match slot {
            Slot::Normal | Slot::Control => request_context_get_global_context(),
            Slot::Private | Slot::Peer => self.private.borrow().clone(),
            Slot::Fresh => self.fresh.borrow().clone(),
        }
    }

    fn attach(self: &Rc<Self>, window: &Window, case: Case) -> Option<()> {
        if self.phase.get() != Phase::Page(case)
            || self
                .mounts
                .borrow()
                .iter()
                .any(|entry| entry.slot == case.slot())
            || window.is_valid() == 0
        {
            return None;
        }
        let slot = case.slot();
        let mut selected_context = if slot.global() {
            None
        } else {
            Some(self.expected_context(slot)?)
        };
        let mut delegate = FixtureView::new();
        let mut client = FixtureClient::new(Rc::downgrade(self), slot, self.port);
        let layout = window.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..Default::default()
        }))?;
        let view = browser_view_create(
            Some(&mut client),
            Some(&CefString::from(case.url(self.port).as_str())),
            Some(&BrowserSettings::default()),
            None,
            selected_context.as_mut(),
            Some(&mut delegate),
        )?;
        view.set_id(slot.view_id());
        self.mounts.borrow_mut().push(Mount {
            slot,
            window: window.clone(),
            view: view.clone(),
            witnessed_browser: None,
            browser_closed: false,
            window_destroyed: false,
        });
        let mut view = View::from(&view);
        window.add_child_view(Some(&mut view));
        layout.set_flex_for_view(Some(&mut view), 1);
        window.set_title(Some(&CefString::from(FIXTURE_TITLE)));
        window.show();
        window.layout();
        Some(())
    }

    fn bound_context(&self, case: Case, browser: &mut Browser) -> Option<RequestContext> {
        let slot = case.slot();
        let (window, view) = {
            let mounts = self.mounts.borrow();
            let entry = mounts.iter().find(|entry| entry.slot == slot)?;
            (entry.window.clone(), entry.view.clone())
        };
        let frame = browser.main_frame()?;
        if browser.is_valid() == 0
            || frame.is_valid() == 0
            || frame.is_main() == 0
            || CefString::from(&frame.url()).to_string() != case.url(self.port)
            || view.is_attached() == 0
            || window.is_valid() == 0
            || window.is_closed() != 0
        {
            return None;
        }
        let mut owned = view.browser()?;
        let mapped = browser_view_get_for_browser(Some(&mut *browser))?;
        let mounted = window.view_for_id(slot.view_id())?.as_browser_view()?;
        if browser.identifier() != owned.identifier()
            || browser.is_same(Some(&mut owned)) == 0
            || mapped.is_same(Some(&mut View::from(&view))) == 0
            || mounted.is_same(Some(&mut View::from(&view))) == 0
        {
            return None;
        }
        browser.host()?.request_context()
    }

    fn context_for_slot(&self, slot: Slot) -> Option<RequestContext> {
        let view = self
            .mounts
            .borrow()
            .iter()
            .find(|entry| entry.slot == slot && !entry.browser_closed)?
            .view
            .clone();
        let browser = view.browser()?;
        if browser.is_valid() == 0 {
            return None;
        }
        browser.host()?.request_context()
    }

    fn verify_context(&self, case: Case, browser: &mut Browser) -> Option<()> {
        let slot = case.slot();
        let actual = self.bound_context(case, browser)?;
        let expected = self.expected_context(slot)?;
        if (actual.is_global() != 0) != slot.global() || !same_and_sharing(&actual, &expected) {
            return None;
        }
        let global = request_context_get_global_context()?;
        if !slot.global() {
            let normal = self.context_for_slot(Slot::Normal)?;
            if normal.is_global() == 0
                || !same_and_sharing(&normal, &global)
                || !nonsharing(&actual, &normal)
                || !CefString::from(&actual.cache_path()).to_string().is_empty()
            {
                return None;
            }
            if slot == Slot::Peer
                && !same_and_sharing(&actual, &self.context_for_slot(Slot::Private)?)
            {
                return None;
            }
        } else if slot == Slot::Control {
            let normal = self.context_for_slot(Slot::Normal)?;
            if !same_and_sharing(&actual, &normal) {
                return None;
            }
        }
        let identifier = browser.identifier();
        let mut mounts = self.mounts.borrow_mut();
        if identifier <= 0
            || mounts
                .iter()
                .any(|m| m.slot != slot && m.witnessed_browser == Some(identifier))
        {
            return None;
        }
        let own = mounts.iter_mut().find(|m| m.slot == slot)?;
        if own.witnessed_browser.is_some_and(|prior| prior != identifier) {
            return None;
        }
        own.witnessed_browser = Some(identifier);
        Some(())
    }

    fn on_title(self: &Rc<Self>, slot: Slot, browser: &mut Browser, title: &CefString) {
        let Phase::Page(case) = self.phase.get() else { return };
        if slot != case.slot() || self.failed.get() || self.queued_page.get() {
            return;
        }
        let title = title.to_string();
        if title == DOCUMENT_FAILURE {
            self.fail("synthetic cookie or localStorage mismatch");
            return;
        }
        if title != format!("Fixture storage passed: {}", case.name()) {
            return;
        }
        if self.verify_context(case, browser).is_none() {
            self.fail("actual BrowserHost context or mounted identity did not match");
            return;
        }
        self.queued_page.set(true);
        self.post(Work::Page(case));
    }

    fn post(self: &Rc<Self>, work: Work) {
        let mut task = FixtureTask::new(Rc::downgrade(self), work);
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            self.fail("could not post the fixture transition");
        }
    }

    fn begin_close(self: &Rc<Self>, phase: Phase) -> Option<()> {
        self.phase.set(phase);
        let windows = self.windows(self.close_slots())?;
        for window in windows {
            window.close();
        }
        Some(())
    }

    fn after_page(self: &Rc<Self>, case: Case) -> Option<()> {
        if self.phase.get() != Phase::Page(case) || !self.queued_page.replace(false) {
            return None;
        }
        match case {
            Case::NormalWrite => self.navigate(Case::PrivateEmpty),
            Case::PrivateEmpty => self.navigate(Case::PrivateWrite),
            Case::PrivateWrite => self.navigate(Case::NormalAfter),
            Case::NormalAfter => self.navigate(Case::ControlRead),
            Case::ControlRead => self.navigate(Case::PeerRead),
            Case::PeerRead => self.begin_close(Phase::ClosePrivate),
            Case::FreshEmpty => self.navigate(Case::NormalFinal),
            Case::NormalFinal => self.begin_close(Phase::CloseAll),
        }
    }

    fn may_close(&self, slot: Slot) -> bool {
        if !self.close_slots().contains(&slot) {
            return false;
        }
        let Some((closed, view)) = self
            .mounts
            .borrow()
            .iter()
            .find(|mount| mount.slot == slot)
            .map(|mount| (mount.browser_closed, mount.view.clone()))
        else {
            return false;
        };
        closed
            || view
                .browser()
                .and_then(|browser| browser.host())
                .is_some_and(|host| host.try_close_browser() != 0)
    }

    fn note_browser_close(self: &Rc<Self>, slot: Slot, browser: Option<&mut Browser>) {
        let identifier = browser.map(|browser| browser.identifier());
        let accepted = {
            let mut mounts = self.mounts.borrow_mut();
            mounts
                .iter_mut()
                .find(|m| m.slot == slot)
                .is_some_and(|m| {
                    if !self.close_slots().contains(&slot)
                        || m.browser_closed
                        || identifier.is_none()
                        || identifier != m.witnessed_browser
                    {
                        return false;
                    }
                    m.browser_closed = true;
                    true
                })
        };
        if accepted {
            self.post(Work::Drain);
        } else {
            self.fail("unexpected browser close acknowledgment");
        }
    }

    fn note_window_destroyed(self: &Rc<Self>, slot: Slot, window: Option<&mut Window>) {
        let accepted = {
            let mut mounts = self.mounts.borrow_mut();
            mounts
                .iter_mut()
                .find(|m| m.slot == slot)
                .is_some_and(|m| {
                    if !self.close_slots().contains(&slot)
                        || m.window_destroyed
                        || !window.is_some_and(|window| {
                            window.is_same(Some(&mut View::from(&m.window))) != 0
                        })
                    {
                        return false;
                    }
                    m.window_destroyed = true;
                    true
                })
        };
        if accepted {
            self.post(Work::Drain);
        } else {
            self.fail("unexpected native window close acknowledgment");
        }
    }

    fn drain(self: &Rc<Self>) -> Option<()> {
        let phase = self.phase.get();
        let slots = self.close_slots();
        if slots.is_empty() {
            return Some(());
        }
        let closed = {
            let mut mounts = self.mounts.borrow_mut();
            if !slots.iter().all(|slot| {
                mounts
                    .iter()
                    .any(|m| m.slot == *slot && m.browser_closed && m.window_destroyed)
            }) {
                return Some(());
            }
            let (closed, remaining): (Vec<_>, Vec<_>) = std::mem::take(&mut *mounts)
                .into_iter()
                .partition(|m| slots.contains(&m.slot));
            *mounts = remaining;
            closed
        };
        // Drop native refs outside the state borrow and after both callbacks.
        drop(closed);
        match phase {
            Phase::ClosePrivate => {
                self.private.borrow_mut().take()?;
                self.context_for_slot(Slot::Normal)?;
                self.navigate(Case::FreshEmpty)
            }
            Phase::CloseAll => {
                if !self.mounts.borrow().is_empty() || self.private.borrow().is_some() {
                    return None;
                }
                self.fresh.borrow_mut().take()?;
                self.phase.set(Phase::Complete);
                quit_message_loop();
                Some(())
            }
            _ => None,
        }
    }
}

fn sharing(a: &RequestContext, b: &RequestContext) -> bool {
    a.is_sharing_with(Some(&mut b.clone())) != 0 || b.is_sharing_with(Some(&mut a.clone())) != 0
}

fn same_and_sharing(a: &RequestContext, b: &RequestContext) -> bool {
    a.is_same(Some(&mut b.clone())) != 0
        && b.is_same(Some(&mut a.clone())) != 0
        && a.is_sharing_with(Some(&mut b.clone())) != 0
        && b.is_sharing_with(Some(&mut a.clone())) != 0
}

fn nonsharing(a: &RequestContext, b: &RequestContext) -> bool {
    a.is_same(Some(&mut b.clone())) == 0 && b.is_same(Some(&mut a.clone())) == 0 && !sharing(a, b)
}

#[derive(Clone, Copy)]
enum Work {
    Page(Case),
    Drain,
}

wrap_task! {
    struct FixtureTask {
        state: Weak<State>,
        work: Work,
    }

    impl Task {
        fn execute(&self) {
            let Some(state) = self.state.upgrade() else { return };
            if state.failed.get() {
                return;
            }
            let result = match self.work {
                Work::Page(case) => state.after_page(case),
                Work::Drain => state.drain(),
            };
            if result.is_none() {
                state.fail("native fixture transition failed");
            }
        }
    }
}

wrap_app! {
    struct FixtureApp {
        state: Rc<State>,
    }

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
    struct Startup {
        state: Rc<State>,
    }

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            if self.state.navigate(Case::NormalWrite).is_none() {
                self.state.fail("could not create the global control");
            }
        }
    }
}

wrap_window_delegate! {
    struct FixtureWindow {
        state: Weak<State>,
        initial: Case,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 720, height: 480 }
        }
    }

    impl PanelDelegate {}
    impl WindowDelegate {
        fn window_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }

        fn on_window_created(&self, window: Option<&mut Window>) {
            if let Some(state) = self.state.upgrade()
                && window.and_then(|window| state.attach(window, self.initial)).is_none()
            {
                state.fail("could not mount the synthetic browser");
            }
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            i32::from(
                self.state
                    .upgrade()
                    .is_some_and(|state| state.may_close(self.initial.slot())),
            )
        }

        fn on_window_destroyed(&self, window: Option<&mut Window>) {
            if let Some(state) = self.state.upgrade() {
                state.note_window_destroyed(self.initial.slot(), window);
            }
        }
    }
}

wrap_browser_view_delegate! {
    struct FixtureView {}

    impl ViewDelegate {}

    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }
    }
}

wrap_client! {
    struct FixtureClient {
        state: Weak<State>,
        slot: Slot,
        port: u16,
    }

    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(TitleWitness::new(self.state.clone(), self.slot))
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(CloseWitness::new(self.state.clone(), self.slot))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(FixtureRequests::new(self.port))
        }
    }
}

wrap_display_handler! {
    struct TitleWitness {
        state: Weak<State>,
        slot: Slot,
    }

    impl DisplayHandler {
        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            if let (Some(state), Some(browser), Some(title)) =
                (self.state.upgrade(), browser, title)
            {
                state.on_title(self.slot, browser, title);
            }
        }
    }
}

wrap_life_span_handler! {
    struct CloseWitness {
        state: Weak<State>,
        slot: Slot,
    }

    impl LifeSpanHandler {
        fn on_before_close(&self, browser: Option<&mut Browser>) {
            if let Some(state) = self.state.upgrade() {
                state.note_browser_close(self.slot, browser);
            }
        }
    }
}

wrap_request_handler! {
    struct FixtureRequests {
        port: u16,
    }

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
            Some(LoopbackOnly::new(self.port))
        }
    }
}

wrap_resource_request_handler! {
    struct LoopbackOnly {
        port: u16,
    }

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
                CefString::from(&request.method()).to_string() == "GET"
                    && (CASES.iter().any(|case| case.url(self.port) == address)
                        || address == format!("http://127.0.0.1:{}/favicon.ico", self.port))
            });
            if allowed { ReturnValue::CONTINUE } else { ReturnValue::CANCEL }
        }
    }
}

pub(crate) enum Exit {
    Helper(i32),
    Verified,
    Failed,
}

pub(crate) fn run() -> Exit {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let arguments = args::Args::new();
    let main_args = arguments.as_main_args();
    match execute_process(Some(main_args), None, ptr::null_mut()) {
        code if code >= 0 => return Exit::Helper(code),
        -1 => {}
        _ => return Exit::Failed,
    }

    run_primary(main_args).unwrap_or_else(|| {
        eprintln!("Private context fixture setup failed.");
        Exit::Failed
    })
}

fn run_primary(main_args: &MainArgs) -> Option<Exit> {
    if env::args_os().nth(1).is_some() {
        return None;
    }
    let raw = env::var(PORT_ENV).ok()?;
    let port = raw.parse::<u16>().ok()?;
    if port == 0 || port.to_string() != raw {
        return None;
    }
    let runtime = PathBuf::from(env::var_os("SYMUL_CEF_RESOURCES")?).canonicalize().ok()?;
    let locales = runtime.join("locales");
    if !runtime.join("resources.pak").is_file() || !locales.is_dir() {
        return None;
    }
    let scratch = tempfile::Builder::new()
        .prefix("symul-private-context-")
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
        phase: Cell::new(Phase::Page(Case::NormalWrite)),
        mounts: RefCell::new(Vec::new()),
        private: RefCell::new(None),
        fresh: RefCell::new(None),
        queued_page: Cell::new(false),
        failed: Cell::new(false),
    });
    let mut app = FixtureApp::new(Rc::clone(&state));
    if initialize(
        Some(main_args),
        Some(&settings),
        Some(&mut app),
        ptr::null_mut(),
    ) != 1
    {
        return None;
    }
    if !state.failed.get() || !state.mounts.borrow().is_empty() {
        run_message_loop();
    }
    let verified = state.phase.get() == Phase::Complete
        && !state.failed.get()
        && state.mounts.borrow().is_empty()
        && state.private.borrow().is_none()
        && state.fresh.borrow().is_none();
    shutdown();
    drop(app);
    Some(if verified { Exit::Verified } else { Exit::Failed })
}
