//! Linux CEF host for the first Symul desktop milestone.

use std::{
    cell::{Cell, RefCell},
    env, io,
    path::{Path, PathBuf},
    ptr,
    rc::Rc,
};

use cef::*;
use symul::launch;

mod navigation;

const APP_NAME: &str = "Symul";
type StartupError = Rc<Cell<Option<&'static str>>>;

pub fn run() -> Result<i32, Box<dyn std::error::Error>> {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let arguments = args::Args::new();
    let main_args = arguments.as_main_args();

    // CEF helper processes never parse Symul's options or create a window.
    match execute_process(Some(main_args), None, ptr::null_mut()) {
        code if code >= 0 => return Ok(code),
        -1 => {}
        _ => return Err(io::Error::other("CEF subprocess dispatch failed").into()),
    }

    let destination = launch::destination(env::args_os().skip(1))?;
    let runtime = resource_directory()?;
    let profile = tempfile::Builder::new()
        .prefix("symul-profile-")
        .tempdir()?;
    let settings = Settings {
        no_sandbox: 0,
        command_line_args_disabled: 1,
        root_cache_path: cef_path(profile.path())?,
        resources_dir_path: cef_path(&runtime)?,
        locales_dir_path: cef_path(&runtime.join("locales"))?,
        ..Settings::default()
    };
    let startup_error = StartupError::default();
    let mut app = SymulApp::new(destination, Rc::clone(&startup_error));
    if initialize(
        Some(main_args),
        Some(&settings),
        Some(&mut app),
        ptr::null_mut(),
    ) != 1
    {
        return Err(io::Error::other("Could not initialize CEF with the sandbox enabled").into());
    }

    if startup_error.get().is_none() {
        run_message_loop();
    }
    shutdown();
    drop(app);
    if let Some(error) = startup_error.get() {
        return Err(io::Error::other(error).into());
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

fn report_startup_error(slot: &StartupError, message: &'static str) {
    slot.set(Some(message));
    quit_message_loop();
}

wrap_app! {
    struct SymulApp {
        destination: String,
        startup_error: StartupError,
    }

    impl App {
        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(FirstWindow::new(
                self.destination.clone(),
                Rc::clone(&self.startup_error),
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
        startup_error: StartupError,
    }

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            let address = CefString::from(self.destination.as_str());
            let mut client = PageClient::new();
            let mut view_delegate = PageViewStyle::new();
            let webview = browser_view_create(
                Some(&mut client),
                Some(&address),
                Some(&BrowserSettings::default()),
                None,
                None,
                Some(&mut view_delegate),
            );
            let Some(webview) = webview else {
                report_startup_error(&self.startup_error, "Could not create the main web view");
                return;
            };

            let mut window_delegate = HostWindow::new(RefCell::new(Some(webview)));
            if window_create_top_level(Some(&mut window_delegate)).is_none() {
                report_startup_error(&self.startup_error, "Could not create the main window");
            }
        }
    }
}

wrap_browser_view_delegate! {
    struct PageViewStyle {}

    impl ViewDelegate {}
    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }
    }
}

wrap_window_delegate! {
    struct HostWindow {
        webview: RefCell<Option<BrowserView>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 1000, height: 680 }
        }
    }

    impl PanelDelegate {}
    impl WindowDelegate {
        fn window_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }

        fn on_window_created(&self, window: Option<&mut Window>) {
            if let (Some(window), Some(webview)) =
                (window, self.webview.borrow().as_ref())
            {
                window.set_title(Some(&CefString::from(APP_NAME)));
                if navigation::install(window, webview).is_none() {
                    eprintln!("Symul: native navigation controls are unavailable");
                    window.add_child_view(Some(&mut View::from(webview)));
                }
                window.show();
                webview.request_focus();
            }
        }

        fn on_accelerator(&self, window: Option<&mut Window>, command: i32) -> i32 {
            i32::from(command == navigation::FOCUS_ADDRESS
                && window.is_some_and(|window| navigation::focus_address(window)))
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            let browser = self.webview.borrow().as_ref().and_then(|view| view.browser());
            browser
                .and_then(|browser| browser.host())
                .map_or(1, |host| host.try_close_browser())
        }

        fn on_window_destroyed(&self, _window: Option<&mut Window>) {
            self.webview.borrow_mut().take();
        }
    }
}

wrap_client! {
    struct PageClient;

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(MainViewLifetime::new())
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(NativeTitle::new())
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(NavigationProgress::new())
        }
    }
}

wrap_life_span_handler! {
    struct MainViewLifetime;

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

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            quit_message_loop();
        }
    }
}

wrap_display_handler! {
    struct NativeTitle;

    impl DisplayHandler {
        fn on_address_change(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            navigation::address_changed(browser, frame, url);
        }

        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            let window = browser_view_get_for_browser(browser).and_then(|view| view.window());
            let Some(window) = window else { return };
            let subtitle: String = title
                .map(ToString::to_string)
                .unwrap_or_default()
                .chars()
                .filter(|ch| !ch.is_control())
                .take(120)
                .collect();
            let display = if subtitle.trim().is_empty() {
                APP_NAME.to_owned()
            } else {
                format!("{APP_NAME} | {}", subtitle.trim())
            };
            window.set_title(Some(&CefString::from(display.as_str())));
        }
    }
}

wrap_load_handler! {
    struct NavigationProgress {}

    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            browser: Option<&mut Browser>,
            _loading: i32,
            can_back: i32,
            can_forward: i32,
        ) {
            navigation::loading_changed(browser, can_back, can_forward);
        }
    }
}
