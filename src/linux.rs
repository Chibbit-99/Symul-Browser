//! Linux CEF host for the first Symul desktop milestone.

use std::{
    env, io,
    path::{Path, PathBuf},
    ptr,
    rc::{Rc, Weak},
};

use cef::*;
use symul::{
    desktop_runtime::{self, Dispatch, DispatchPolicy, SessionError},
    launch,
};
use symul_chrome::TabId;

mod address_suggestions;
mod app_menu;
mod appearance;
mod blocked_attachment;
mod bookmark_arguments;
#[cfg(target_os = "linux")]
mod bookmark_create_intent;
#[cfg(target_os = "linux")]
mod bookmark_create_worker;
#[cfg(target_os = "linux")]
mod bookmark_save_panel;
mod bookmark_startup;
mod built_in_extensions;
mod closed_pages;
mod concept_titlebar;
mod content_deck;
mod downloads_panel;
mod find_bar;
mod focus_owner;
mod focus_timer;
#[cfg(test)]
pub(super) mod history_fixture;
mod history_panel;
mod link_menu;
mod link_shelf;
mod navigation;
#[cfg(test)]
pub(super) mod offline_save_fixture;
mod page_status;
#[cfg(test)]
pub(super) mod private_context_cancel_fixture;
mod profile;
mod site_receipt;
#[cfg(test)]
mod split_focus_fixture;
#[cfg(test)]
pub(super) mod split_geometry_fixture;
#[cfg(test)]
mod split_pointer_fixture;
mod tab_audio;
mod tab_history;
mod tab_switcher;
mod tabs;
mod trial;
mod vertical_tab_rail;
#[cfg(test)]
mod window_fullscreen;
#[cfg(test)]
pub(super) mod window_fullscreen_fixture;
mod window_lifetime;
#[cfg(test)]
pub(super) mod window_lifetime_fixture;
mod window_lifetime_host;

use tabs::Tabs;
use window_lifetime::BrowserTicket;
use window_lifetime_host::{OwnedWindows, ProcessLifetime, WindowOwner, inconsistent};

const APP_NAME: &str = "Symul";
const FIRST_TAB_ERROR: &str = "Could not prepare the first tab";

pub fn run() -> Result<i32, Box<dyn std::error::Error>> {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let mut arguments = bookmark_arguments::LaunchArguments::split(env::args_os())?;

    // Strip private app data before either CEF call. Its other helper
    // arguments remain unchanged; only the browser sentinel permits I/O.
    let dispatched = arguments.with_cef_argv(|argc, argv| {
        let main_args = MainArgs { argc, argv };
        execute_process(Some(&main_args), None, ptr::null_mut())
    })?;
    if let Dispatch::HelperExited(code) =
        desktop_runtime::route_dispatch(DispatchPolicy::CefDisambiguates, dispatched)
            .map_err(|_| io::Error::other("CEF subprocess dispatch failed"))?
    {
        return Ok(code);
    }

    #[cfg(not(test))]
    let destination = launch::destination(env::args_os().skip(1))?;
    #[cfg(test)]
    let destination = if let Some(initial) = window_fullscreen_fixture::prepare_primary()? {
        initial
    } else if let Some(initial) = window_lifetime_fixture::prepare_primary()? {
        initial
    } else if let Some(initial) = private_context_cancel_fixture::prepare_primary()? {
        initial
    } else if let Some(initial) = offline_save_fixture::prepare_primary()? {
        initial
    } else if history_fixture::prepare_primary()? || split_geometry_fixture::prepare_primary()? {
        launch::destination([] as [&str; 0])?
    } else {
        launch::destination(env::args_os().skip(1))?
    };
    // Only the ordinary browser process consumes this one-launch option.
    // A Home target is never passed to the initial destination or CEF setup.
    #[cfg(not(test))]
    let primary_home = launch::configured_home(env::args_os().skip(1))?;
    #[cfg(test)]
    let primary_home = None;
    #[cfg(not(test))]
    let primary_bookmarks = bookmark_startup::load_preview(arguments.take_bookmarks()?.as_deref());
    #[cfg(test)]
    let primary_bookmarks = None;
    #[cfg(not(test))]
    let primary_bookmark_create = arguments
        .take_bookmark_create()?
        .map(bookmark_save_panel::Selection::open);
    #[cfg(test)]
    let primary_bookmark_create = None;
    let runtime = resource_directory()?;
    #[cfg(not(test))]
    let configured_profile = env::var_os("SYMUL_PROFILE_DIR").map(PathBuf::from);
    #[cfg(test)]
    let configured_profile: Option<PathBuf> = None;
    let profile = profile::Profile::open(configured_profile.as_deref())?;
    let trial_socket = if cfg!(test) {
        None
    } else {
        env::var_os("SYMUL_TRIAL_SOCKET")
    };
    let trial = trial_socket
        .map(|socket| trial::Trial::connect(Path::new(&socket), &runtime, profile.cache()))
        .transpose()?
        .map(Rc::new);
    let settings = Settings {
        no_sandbox: 0,
        command_line_args_disabled: 1,
        root_cache_path: cef_path(profile.root())?,
        cache_path: profile
            .cache()
            .map(cef_path)
            .transpose()?
            .unwrap_or_default(),
        resources_dir_path: cef_path(&runtime)?,
        locales_dir_path: cef_path(&runtime.join("locales"))?,
        ..Settings::default()
    };
    let owners = Rc::new(OwnedWindows::default());
    let mut timer_routing = Some(focus_timer::install_routing(&owners));
    let lifetime = Rc::new(ProcessLifetime::new(
        &owners,
        primary_home,
        primary_bookmarks,
        primary_bookmark_create,
        trial.clone(),
    ));
    let mut app = SymulApp::new(destination, Rc::clone(&lifetime));
    let initialized = arguments.with_cef_argv(|argc, argv| {
        let main_args = MainArgs { argc, argv };
        initialize(
            Some(&main_args),
            Some(&settings),
            Some(&mut app),
            ptr::null_mut(),
        )
    })?;
    match desktop_runtime::run_initialized(
        initialized,
        || lifetime.finished(),
        run_message_loop,
        || {
            drop(timer_routing.take());
            #[cfg(test)]
            offline_save_fixture::note_before_shutdown();
            shutdown();
            #[cfg(test)]
            offline_save_fixture::note_shutdown_returned();
        },
    ) {
        Err(SessionError::InitializeRefused) => {
            return Err(
                io::Error::other("Could not initialize CEF with the sandbox enabled").into(),
            );
        }
        Err(SessionError::LoopEndedBeforeDrain) => {
            inconsistent("the CEF loop stopped before the application drained");
        }
        Ok(()) => {}
    }
    drop(app);
    drop(owners);
    drop(profile);
    if let Some(error) = lifetime.error() {
        return Err(io::Error::other(error).into());
    }
    if let Some(trial) = trial {
        trial.stopped()?;
    }
    Ok(0)
}

fn cef_path(path: &Path) -> io::Result<CefString> {
    path.to_str()
        .map(CefString::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "CEF needs a UTF-8 path"))
}

fn has_resources(path: &Path) -> bool {
    path.join("resources.pak").is_file() && path.join("locales").is_dir()
}

fn resource_directory() -> io::Result<PathBuf> {
    if let Some(configured) = env::var_os("SYMUL_CEF_RESOURCES") {
        let configured = PathBuf::from(configured).canonicalize()?;
        return if has_resources(&configured) {
            Ok(configured)
        } else {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                "SYMUL_CEF_RESOURCES must contain resources.pak and locales/",
            ))
        };
    }
    let executable = env::current_exe()?;
    let parent = executable
        .parent()
        .ok_or_else(|| io::Error::other("Could not locate the executable directory"))?;
    [parent.to_path_buf(), parent.join("build")]
        .into_iter()
        .find(|path| has_resources(path))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Could not find CEF resources; set SYMUL_CEF_RESOURCES",
            )
        })
}

wrap_app! {
    struct SymulApp {
        destination: String,
        lifetime: Rc<ProcessLifetime>,
    }

    impl App {
        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(FirstWindow::new(
                self.destination.clone(),
                Rc::clone(&self.lifetime),
            ))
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
    struct FirstWindow {
        destination: String,
        lifetime: Rc<ProcessLifetime>,
    }

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            let owner = self.lifetime.primary();
            let tabs = owner.pin_fresh_tabs();
            #[cfg(test)]
            window_lifetime_fixture::register_primary(owner.fixture_id());
            let mut window_delegate =
                HostWindow::new(self.destination.clone(), Rc::clone(&owner), tabs);
            let window = window_create_top_level(Some(&mut window_delegate));
            if window.is_none() {
                owner.create_aborted();
            }
            #[cfg(test)]
            if let Some(window) = window.as_ref() {
                window_lifetime_fixture::start_secondary(&owner, window);
            }
        }
    }
}

#[cfg(not(test))]
wrap_browser_view_delegate! {
    struct PageViewStyle {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn on_layout_changed(&self, view: Option<&mut View>, _new_bounds: Option<&Rect>) {
            if let (Some(tabs), Some(view)) = (self.tabs.upgrade(), view) {
                tabs.toolbar_content_layout(view);
            }
        }
    }
    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }
    }
}

#[cfg(test)]
wrap_browser_view_delegate! {
    struct PageViewStyle {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn on_layout_changed(&self, view: Option<&mut View>, _new_bounds: Option<&Rect>) {
            if let (Some(tabs), Some(view)) = (self.tabs.upgrade(), view) {
                tabs.toolbar_content_layout(view);
            }
        }

        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            split_geometry_fixture::page_preferred_size().unwrap_or_default()
        }

        fn on_parent_view_changed(&self, _view: Option<&mut View>, _added: i32, _parent: Option<&mut View>) {
            split_geometry_fixture::note_browser_parent_change();
        }
    }
    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }
    }
}

wrap_window_delegate! {
    struct HostWindow {
        destination: String,
        owner: Rc<WindowOwner>,
        tabs: Rc<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 1000, height: 680 }
        }

        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 320, height: 300 }
        }
    }

    impl PanelDelegate {}
    impl WindowDelegate {
        fn window_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }

        fn on_window_created(&self, window: Option<&mut Window>) {
            let Some(window) = window else {
                inconsistent("native window creation omitted its window");
            };
            self.owner.created(window);
            #[cfg(test)]
            private_context_cancel_fixture::window_created();
            let installed = self.tabs.install(window, &self.destination);
            #[cfg(test)]
            let installed = installed.filter(|_| {
                history_fixture::attach(window, &self.tabs)
                    && offline_save_fixture::attach(window, &self.tabs)
                    && split_geometry_fixture::attach(window, &self.tabs)
                    && window_fullscreen_fixture::attach(window, &self.owner)
            });
            if installed.is_none() || !self.owner.installed() {
                self.owner.install_failed(FIRST_TAB_ERROR);
                // Do not close the native window on the creation stack.
                let mut cleanup = CloseFailedFirstWindow::new(window.clone());
                if post_task(ThreadId::UI, Some(&mut cleanup)) == 0 {
                    inconsistent("could not schedule normal close after installation failure");
                }
                return;
            }
            if env::var_os("SYMUL_TRIAL_SOCKET").is_some() {
                trial::set_x11_class(window.window_handle());
            }
            window.show();
            self.tabs.window_resized(window);
            self.owner.report_trial_ready();
        }

        fn on_window_bounds_changed(&self, window: Option<&mut Window>, _bounds: Option<&Rect>) {
            if let Some(window) = window {
                #[cfg(test)]
                split_pointer_fixture::note_bounds_changed(window);
                self.tabs.window_resized(window);
            }
        }

        fn on_accelerator(&self, window: Option<&mut Window>, command: i32) -> i32 {
            let Some(window) = window else { return 0 };
            #[cfg(test)]
            if split_focus_fixture::exclusive(window)
                || split_pointer_fixture::blocks_accelerator(window, command)
            {
                return 1;
            }
            #[cfg(test)]
            if private_context_cancel_fixture::accelerator(&self.owner, &self.tabs, window, command) {
                return 1;
            }
            i32::from(if command == navigation::FOCUS_ADDRESS {
                self.tabs.dismiss_toolbar_panels(window);
                self.tabs.dismiss_focus_timer(window);
                self.tabs.dismiss_history(false);
                self.tabs.dismiss_menu(window);
                self.tabs.dismiss_shelf(window);
                self.tabs.dismiss_find(window);
                self.tabs.dismiss_recent_picker(window);
                let focused = navigation::focus_address(window);
                #[cfg(test)]
                if focused {
                    split_pointer_fixture::note_address_focus(window);
                }
                focused
            } else {
                self.tabs.on_accelerator(window, command)
            })
        }

        fn on_keyboard_event(
            &self,
            window: Option<&mut Window>,
            event: Option<&KeyboardInputEvent>,
        ) -> i32 {
            let (Some(window), Some(event)) = (window, event) else {
                return 0;
            };
            #[cfg(test)]
            if split_focus_fixture::exclusive(window) {
                return 0;
            }
            if let Some(direction) = navigation::toolbar_tab_cycle(window, event)
                && self.owner.owns(window)
            {
                return i32::from(self.tabs.cycle_from_toolbar(window, direction));
            }
            i32::from(
                find_bar::find_button_escape(
                    event.type_,
                    event.windows_key_code,
                    event.modifiers,
                    event.is_system_key,
                ) && self.owner.owns(window)
                    && self.tabs.dismiss_find_from_focused_button(window),
            )
        }

        fn can_resize(&self, _window: Option<&mut Window>) -> i32 {
            1
        }

        fn can_close(&self, window: Option<&mut Window>) -> i32 {
            #[cfg(test)]
            if let Some(window) = window.as_deref() {
                split_pointer_fixture::invalidate_pending(window);
            }
            if let Some(window) = window.as_deref() {
                self.tabs.revoke_settings_on_close(window);
                #[cfg(target_os = "linux")]
                self.tabs.revoke_bookmark_create(window);
                self.tabs.dismiss_work_picker(window);
            }
            self.tabs.clear_attachment_notice(window.as_deref());
            self.tabs.dismiss_history(false);
            i32::from(self.tabs.can_close_window())
        }

        fn on_window_activation_changed(&self, window: Option<&mut Window>, active: i32) {
            if active == 0 {
                #[cfg(test)]
                if let Some(window) = window.as_deref() {
                    split_pointer_fixture::invalidate_pending(window);
                }
                self.tabs.clear_attachment_notice(window.as_deref());
                self.tabs.dismiss_history(false);
                if let Some(window) = window.as_deref() {
                    self.tabs.clear_page_info_identity(window);
                    self.tabs.revoke_open_page_copy(window);
                    self.tabs.dismiss_toolbar_panels(window);
                    self.tabs.dismiss_toolbar_bookmark(window);
                    self.tabs.dismiss_focus_timer(window);
                    self.tabs.dismiss_bookmark_preview(window);
                    #[cfg(target_os = "linux")]
                    self.tabs.dismiss_bookmark_create_review(window);
                    self.tabs.dismiss_work_picker(window);
                    self.tabs.revoke_recent_clear_review(window);
                    self.tabs.revoke_shelf_scope_move(window);
                    self.tabs.dismiss_address_calculation(window);
                }
            }
            if let Some(window) = window {
                self.tabs.sync_toolbar(window);
            }
        }

        #[cfg(test)]
        fn on_window_fullscreen_transition(&self, window: Option<&mut Window>, is_completed: i32) {
            if let Some(window) = window
                && self.owner.owns(window)
            {
                window_fullscreen_fixture::cef_transition(window, is_completed != 0);
            }
        }

        fn on_window_destroyed(&self, window: Option<&mut Window>) {
            let Some(window) = window else {
                inconsistent("native window destruction omitted its window");
            };
            if !self.owner.begin_destroy(window) {
                return;
            }
            #[cfg(test)]
            {
                private_context_cancel_fixture::window_destroyed();
                history_fixture::note_window_destroyed();
                offline_save_fixture::note_window_destroyed();
                split_geometry_fixture::note_window_destroyed();
                window_fullscreen_fixture::detach(window);
            }
            self.tabs.window_destroyed();
            // Tab cleanup can synchronously emit OnBeforeClose. Those callbacks
            // must finish before the final window receipt can cause shutdown.
            self.owner.finish_destroy();
        }
    }
}

wrap_task! {
    struct CloseFailedFirstWindow {
        window: Window,
    }

    impl Task {
        fn execute(&self) {
            self.window.close();
        }
    }
}

wrap_client! {
    struct PageClient {
        tabs: Weak<Tabs>,
        id: TabId,
        ticket: Option<BrowserTicket>,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(MainViewLifetime::new(self.tabs.clone(), self.id, self.ticket))
        }

        fn input_handler(&self) -> Option<InputHandler> {
            #[cfg(test)]
            if let Some(handler) = split_pointer_fixture::input_handler(self.id)
                .or_else(|| split_focus_fixture::input_handler(self.id))
            {
                return Some(handler);
            }
            Some(navigation::shortcut_handler(self.tabs.clone(), self.id))
        }

        fn focus_handler(&self) -> Option<FocusHandler> {
            #[cfg(test)]
            {
                split_pointer_fixture::focus_handler(self.id)
                    .or_else(|| split_focus_fixture::focus_handler(self.id))
            }
            #[cfg(not(test))]
            None
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            self.tabs
                .upgrade()
                .map(|tabs| tabs.attachment_handler(self.id))
        }

        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            #[cfg(test)]
            if split_focus_fixture::participating(self.id) || split_pointer_fixture::participating(self.id) {
                return Some(SplitFixtureContextMenu::new());
            }
            self.tabs
                .upgrade()
                .map(|tabs| tabs.link_menu_handler(self.id))
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(NativeTitle::new(self.tabs.clone(), self.id))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(NavigationProgress::new(self.tabs.clone(), self.id))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(NavigationIntent::new(self.tabs.clone(), self.id))
        }

        fn find_handler(&self) -> Option<FindHandler> {
            self.tabs.upgrade().and_then(|tabs| tabs.find_handler())
        }
    }
}

wrap_request_handler! {
    struct NavigationIntent {
        tabs: Weak<Tabs>,
        id: TabId,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            is_redirect: i32,
        ) -> i32 {
            let mut browser = browser;
            if let (Some(tabs), Some(frame)) = (self.tabs.upgrade(), frame)
                && frame.is_main() != 0
            {
                tabs.invalidate_link_context(self.id);
                if let Some(browser) = browser.as_deref_mut() {
                    tabs.observe_switcher_site(
                        self.id,
                        browser,
                        site_receipt::Event::Begin(frame, is_redirect != 0),
                    );
                }
                tabs.observe_page_status(self.id, browser, |status, browser| {
                    let prior = page_status::MainFrame::read(frame);
                    let current = browser
                        .main_frame()
                        .as_ref()
                        .and_then(page_status::MainFrame::read);
                    let address = request
                        .map(|request| CefString::from(&request.url()).to_string())
                        .unwrap_or_default();
                    status.before_browse(
                        is_redirect != 0,
                        &address,
                        prior.filter(|prior| current.as_ref() == Some(prior)),
                    );
                });
            }
            // Observation only. CEF still owns loading and its error page.
            0
        }

        fn on_render_process_terminated(
            &self,
            browser: Option<&mut Browser>,
            _status: TerminationStatus,
            _error_code: i32,
            _error_string: Option<&CefString>,
        ) {
            if let (Some(tabs), Some(browser)) = (self.tabs.upgrade(), browser) {
                tabs.observe_switcher_site(self.id, browser, site_receipt::Event::Revoke);
            }
        }
    }
}

wrap_life_span_handler! {
    struct MainViewLifetime {
        tabs: Weak<Tabs>,
        id: TabId,
        ticket: Option<BrowserTicket>,
    }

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
        ) -> i32 {
            1
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(tabs) = self.tabs.upgrade() {
                tabs.browser_created(self.id, self.ticket, browser.as_deref());
            } else if self.ticket.is_some() {
                inconsistent("a reserved browser lost its tab owner during creation");
            }
        }

        fn do_close(&self, browser: Option<&mut Browser>) -> i32 {
            let identifier = browser.as_ref().map(|browser| browser.identifier());
            i32::from(
                self.tabs
                    .upgrade()
                    .is_some_and(|tabs| tabs.allow_tab_teardown(self.id, identifier)),
            )
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let Some(tabs) = self.tabs.upgrade() else {
                if self.ticket.is_some() {
                    inconsistent("a reserved browser lost its tab owner during close");
                }
                return;
            };
            let identifier = browser.as_ref().map(|browser| browser.identifier());
            if let Some(ticket) = self.ticket {
                if !identifier.is_some_and(|identifier| identifier > 0) {
                    inconsistent("native browser close omitted its registered identity");
                }
                if !tabs.acknowledge_browser_close(ticket, identifier) {
                    return;
                }
            }
            let window = navigation::window_for_browser(browser);
            tabs.browser_closed(self.id, identifier, window.as_ref());
            tabs.browser_close_cleanup_complete();
        }
    }
}

wrap_display_handler! {
    struct NativeTitle {
        tabs: Weak<Tabs>,
        id: TabId,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            let Some(tabs) = self.tabs.upgrade() else { return };
            let mut browser = browser;
            if let Some(frame) = frame.as_deref().filter(|frame| frame.is_main() != 0)
                && let Some(browser) = browser.as_deref_mut()
            {
                tabs.observe_switcher_site(self.id, browser, site_receipt::Event::Address(frame));
                if tabs.is_active(self.id) {
                    tabs.invalidate_link_context(self.id);
                    tabs.find_document_changed(browser);
                    tabs.observe_page_status(self.id, Some(browser), |status, browser| {
                        status.reset(browser.is_loading() != 0);
                    });
                }
            }
            if tabs.is_active(self.id) {
                navigation::address_changed(browser, frame, url);
            }
        }

        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            if let Some(tabs) = self.tabs.upgrade() {
                let window = navigation::window_for_browser(browser);
                let title = title.map(ToString::to_string).unwrap_or_default();
                tabs.title_changed(self.id, &title, window.as_ref());
            }
        }

        fn on_console_message(
            &self,
            browser: Option<&mut Browser>,
            level: LogSeverity,
            message: Option<&CefString>,
            source: Option<&CefString>,
            line: i32,
        ) -> i32 {
            #[cfg(test)]
            offline_save_fixture::note_console_message(browser, level, message, source, line);
            #[cfg(not(test))]
            let _ = (browser, level, message, source, line);
            0
        }
    }
}

wrap_load_handler! {
    struct NavigationProgress {
        tabs: Weak<Tabs>,
        id: TabId,
    }

    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            browser: Option<&mut Browser>,
            loading: i32,
            can_back: i32,
            can_forward: i32,
        ) {
            if let Some(tabs) = self.tabs.upgrade()
                && tabs.is_active(self.id)
            {
                let mut browser = browser;
                tabs.observe_page_status(self.id, browser.as_deref_mut(), |status, browser| {
                    let current = browser
                        .main_frame()
                        .as_ref()
                        .and_then(page_status::MainFrame::read);
                    if loading != 0 {
                        status.loading_started(current.as_ref());
                    } else {
                        status.loading_finished(browser.is_loading() != 0, current);
                    }
                });
                if loading == 0
                    && let Some(current) = browser.as_deref_mut()
                    && current.is_valid() != 0
                    && current.is_loading() == 0
                {
                    let id = current.identifier();
                    if let Some(window) = navigation::window_for_browser(Some(current))
                        && window
                            .view_for_id(navigation::ACTIVE_VIEW_ID)
                            .and_then(|view| view.as_browser_view())
                            .and_then(|view| view.browser())
                            .is_some_and(|owner| owner.is_valid() != 0 && owner.identifier() == id)
                    {
                        // Browser policy can reset the mute flag after a
                        // commit without changing the displayed page title.
                        tabs.refresh_tab_audio(&window);
                    }
                }
                navigation::loading_changed(browser, can_back, can_forward);
            }
        }

        fn on_load_start(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _transition_type: TransitionType,
        ) {
            if let (Some(tabs), Some(browser), Some(frame)) = (self.tabs.upgrade(), browser, frame)
                && frame.is_main() != 0
            {
                tabs.observe_switcher_site(self.id, browser, site_receipt::Event::Commit(frame));
                tabs.invalidate_link_context(self.id);
                tabs.find_document_changed(browser);
                // OnLoadStart means a commit; this notice is provisional-only.
                tabs.observe_page_status(self.id, Some(browser), |status, _| status.reset(true));
            }
        }

        fn on_load_end(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            http_status_code: i32,
        ) {
            if let (Some(tabs), Some(browser), Some(frame)) = (self.tabs.upgrade(), browser, frame)
                && frame.is_main() != 0
            {
                tabs.observe_switcher_site(
                    self.id,
                    browser,
                    site_receipt::Event::End(frame, http_status_code),
                );
            }
        }

        fn on_load_error(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            error_code: Errorcode,
            _error_text: Option<&CefString>,
            failed_url: Option<&CefString>,
        ) {
            let mut browser = browser;
            if let (Some(tabs), Some(frame)) = (self.tabs.upgrade(), frame)
                && frame.is_main() != 0
            {
                if let Some(browser) = browser.as_deref_mut() {
                    tabs.observe_switcher_site(self.id, browser, site_receipt::Event::Revoke);
                }
                tabs.observe_page_status(self.id, browser, |status, browser| {
                    let reported = page_status::MainFrame::read(frame);
                    let current = browser
                        .main_frame()
                        .as_ref()
                        .and_then(page_status::MainFrame::read);
                    let address = failed_url.map(ToString::to_string).unwrap_or_default();
                    status.failed(
                        matches!(error_code, Errorcode::ABORTED | Errorcode::NONE),
                        &address,
                        reported,
                        current,
                    );
                });
            }
        }
    }
}

#[cfg(test)]
wrap_context_menu_handler! {
    struct SplitFixtureContextMenu {}

    impl ContextMenuHandler {
        fn on_before_context_menu(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
        ) {
            if let Some(model) = model {
                model.clear();
            }
        }
    }
}
