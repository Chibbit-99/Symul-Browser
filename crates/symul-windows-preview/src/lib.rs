//! Compile-only native Windows preview entry point.
//! A linked DLL is not a launchable or trusted Symul build.

#[cfg(not(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")))]
compile_error!("This preview supports only the x86_64-pc-windows-msvc target.");

#[cfg(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc"))]
mod preview {
    use std::{
        env,
        ffi::c_void,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicU8, Ordering},
        },
    };

    use cef::*;

    const FIXTURE_SWITCH: &str = "--symul-fixture-port=";
    const WINDOW_TITLE: &str = "Symul Windows preview";
    const API_ERROR: i32 = 70;
    const ARGUMENT_ERROR: i32 = 71;
    const PROFILE_ERROR: i32 = 72;
    const PREVIEW_ERROR: i32 = 73;

    const WAITING: u8 = 0;
    const CREATING: u8 = 1;
    const CREATED: u8 = 2;
    const CLOSED: u8 = 3;
    const FAILED: u8 = 4;

    // The pinned native header's fifth parameter is cef_version_info_t*.
    // This preview does not dereference it or guess its layout.
    #[repr(C)]
    pub struct CefVersionInfo {
        _opaque: [u8; 0],
    }

    // Native CEF header: HINSTANCE, LPWSTR, int, void*, cef_version_info_t*.
    //
    // Safety: Only the matching Windows x64 CEF bootstrap may call this entry
    // point, on its normal process entry thread, with its live sandbox object.
    #[unsafe(export_name = "RunWinMain")]
    pub unsafe extern "C" fn run_win_main(
        instance: sys::HINSTANCE,
        _command_line: *mut u16,
        _command_show: i32,
        sandbox_info: *mut c_void,
        version_info: *mut CefVersionInfo,
    ) -> i32 {
        if instance.0.is_null() || sandbox_info.is_null() || version_info.is_null() {
            return API_ERROR;
        }
        if api_hash(sys::CEF_API_VERSION_LAST, 0).is_null() {
            return API_ERROR;
        }

        // No pointer arithmetic or replacement: this is the bootstrap pointer
        // for both the CEF helper dispatch and browser initialization.
        let sandbox = sandbox_info.cast::<u8>();
        let args = MainArgs { instance };
        match execute_process(Some(&args), None, sandbox) {
            code if code >= 0 => return code,
            -1 => {}
            _ => return API_ERROR,
        }

        let Some(url) = fixture_url() else {
            return ARGUMENT_ERROR;
        };
        let Ok(profile) = tempfile::Builder::new()
            .prefix("symul-windows-preview-")
            .tempdir()
        else {
            return PROFILE_ERROR;
        };
        let Some(profile_path) = profile.path().to_str() else {
            return PROFILE_ERROR;
        };
        let settings = Settings {
            no_sandbox: 0,
            command_line_args_disabled: 1,
            root_cache_path: CefString::from(profile_path),
            ..Settings::default()
        };
        let lifecycle = Arc::new(Lifecycle::default());
        let mut app = PreviewApp::new(url, Arc::clone(&lifecycle));
        if initialize(Some(&args), Some(&settings), Some(&mut app), sandbox) != 1 {
            return PREVIEW_ERROR;
        }
        if !matches!(lifecycle.phase.load(Ordering::Relaxed), FAILED | CLOSED) {
            lifecycle.loop_running.store(true, Ordering::Relaxed);
            run_message_loop();
            lifecycle.loop_running.store(false, Ordering::Relaxed);
        }
        shutdown();
        drop(app);
        if lifecycle.phase.load(Ordering::Relaxed) == CLOSED {
            0
        } else {
            PREVIEW_ERROR
        }
    }

    fn fixture_url() -> Option<Arc<str>> {
        let mut args = env::args_os().skip(1);
        let arg = args.next()?.into_string().ok()?;
        if args.next().is_some() {
            return None;
        }
        let port = arg.strip_prefix(FIXTURE_SWITCH)?;
        if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = port.parse::<u16>().ok()?;
        if port < 1024 {
            return None;
        }
        Some(Arc::from(format!(
            "http://127.0.0.1:{port}/symul-windows-preview"
        )))
    }

    #[derive(Default)]
    struct Lifecycle {
        phase: AtomicU8,
        loop_running: AtomicBool,
    }

    impl Lifecycle {
        fn finish(&self, phase: u8) {
            self.phase.store(phase, Ordering::Relaxed);
            if self.loop_running.load(Ordering::Relaxed) {
                quit_message_loop();
            }
        }
    }

    wrap_app! {
        struct PreviewApp {
            url: Arc<str>,
            lifecycle: Arc<Lifecycle>,
        }

        impl App {
            fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
                Some(PreviewProcess::new(Arc::clone(&self.url), Arc::clone(&self.lifecycle)))
            }
        }
    }

    wrap_browser_process_handler! {
        struct PreviewProcess {
            url: Arc<str>,
            lifecycle: Arc<Lifecycle>,
        }

        impl BrowserProcessHandler {
            fn on_context_initialized(&self) {
                if self.lifecycle.phase.compare_exchange(
                    WAITING, CREATING, Ordering::Relaxed, Ordering::Relaxed,
                ).is_err() {
                    return;
                }
                let window = WindowInfo {
                    runtime_style: RuntimeStyle::ALLOY,
                    ..WindowInfo::default()
                }
                .set_as_popup(Default::default(), WINDOW_TITLE);
                let browser_settings = BrowserSettings {
                    javascript: State::DISABLED,
                    ..BrowserSettings::default()
                };
                let mut client = PreviewClient::new(Arc::clone(&self.url), Arc::clone(&self.lifecycle));
                let url = CefString::from(self.url.as_ref());
                if browser_host_create_browser(
                    Some(&window),
                    Some(&mut client),
                    Some(&url),
                    Some(&browser_settings),
                    None,
                    None,
                ) != 1 {
                    self.lifecycle.finish(FAILED);
                }
            }
        }
    }

    wrap_client! {
        struct PreviewClient {
            url: Arc<str>,
            lifecycle: Arc<Lifecycle>,
        }

        impl Client {
            fn life_span_handler(&self) -> Option<LifeSpanHandler> {
                Some(PreviewLifeSpan::new(Arc::clone(&self.lifecycle)))
            }

            fn request_handler(&self) -> Option<RequestHandler> {
                Some(PreviewRequest::new(Arc::clone(&self.url)))
            }
        }
    }

    wrap_life_span_handler! {
        struct PreviewLifeSpan {
            lifecycle: Arc<Lifecycle>,
        }

        impl LifeSpanHandler {
            fn on_after_created(&self, _browser: Option<&mut Browser>) {
                let _ = self.lifecycle.phase.compare_exchange(
                    CREATING, CREATED, Ordering::Relaxed, Ordering::Relaxed,
                );
            }

            fn on_before_close(&self, browser: Option<&mut Browser>) {
                let phase = self.lifecycle.phase.load(Ordering::Relaxed);
                self.lifecycle.finish(if browser.is_some() && phase == CREATED {
                    CLOSED
                } else {
                    FAILED
                });
            }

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
        }
    }

    fn is_fixture_request(request: Option<&mut Request>, url: &str) -> bool {
        request.is_some_and(|request| {
            CefString::from(&request.url()).to_string() == url
                && CefString::from(&request.method()).to_string() == "GET"
        })
    }

    wrap_request_handler! {
        struct PreviewRequest {
            url: Arc<str>,
        }

        impl RequestHandler {
            fn on_before_browse(
                &self,
                _browser: Option<&mut Browser>,
                _frame: Option<&mut Frame>,
                request: Option<&mut Request>,
                _user_gesture: i32,
                is_redirect: i32,
            ) -> i32 {
                i32::from(is_redirect != 0 || !is_fixture_request(request, self.url.as_ref()))
            }

            fn resource_request_handler(
                &self,
                _browser: Option<&mut Browser>,
                _frame: Option<&mut Frame>,
                request: Option<&mut Request>,
                is_navigation: i32,
                is_download: i32,
                _request_initiator: Option<&CefString>,
                disable_default_handling: Option<&mut i32>,
            ) -> Option<ResourceRequestHandler> {
                if is_download == 0 && is_navigation != 0
                    && is_fixture_request(request, self.url.as_ref())
                {
                    return None;
                }
                if let Some(disable) = disable_default_handling {
                    *disable = 1;
                }
                Some(BlockedResource::new())
            }
        }
    }

    wrap_resource_request_handler! {
        struct BlockedResource;

        impl ResourceRequestHandler {
            fn on_before_resource_load(
                &self,
                _browser: Option<&mut Browser>,
                _frame: Option<&mut Frame>,
                _request: Option<&mut Request>,
                _callback: Option<&mut Callback>,
            ) -> ReturnValue {
                ReturnValue::CANCEL
            }
        }
    }
}
