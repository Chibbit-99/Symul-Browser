//! The pinned x64 CEF bootstrap owns the process entry and sandbox object.

#[cfg(not(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")))]
compile_error!("Build this client for x86_64-pc-windows-msvc.");

use std::{
    env,
    ffi::{OsString, c_void},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    slice,
};

use cef::*;
use symul::{
    desktop_runtime::{self, Dispatch, DispatchPolicy},
    launch,
};

mod first_window;
#[path = "../../../src/linux/content_deck.rs"]
mod native_deck;
#[allow(dead_code)]
#[path = "../../../src/linux/window_lifetime.rs"]
mod native_window_lifetime;

const REFUSED: i32 = 74;
const REPARSE_POINT: u32 = 0x400;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;

const _: () = {
    use cef::sys::*;
    use std::mem::{offset_of, size_of};
    assert!(size_of::<cef_main_args_t>() == 8);
    assert!(size_of::<cef_settings_t>() == 496);
    assert!(offset_of!(cef_settings_t, root_cache_path) == 128);
    assert!(size_of::<cef_app_t>() == 80);
    assert!(size_of::<cef_browser_process_handler_t>() == 96);
    assert!(size_of::<cef_window_delegate_t>() == 320);
    assert!(size_of::<cef_button_delegate_t>() == 144);
    assert!(size_of::<cef_browser_view_delegate_t>() == 208);
    assert!(size_of::<cef_client_t>() == 200);
    assert!(size_of::<cef_life_span_handler_t>() == 88);
    assert!(size_of::<cef_task_t>() == 48);
    assert!(offset_of!(cef_browser_host_t, try_close_browser) == 56);
    assert!(offset_of!(cef_browser_host_t, is_ready_to_be_closed) == 64);
    assert!(offset_of!(cef_browser_settings_t, chrome_zoom_bubble) == 256);
};

unsafe extern "C" {
    fn symul_windows_run(
        instance: sys::HINSTANCE,
        sandbox: *mut c_void,
        version: *mut c_void,
        session: unsafe extern "C" fn(sys::HINSTANCE, *mut c_void, i32, *const u16, usize) -> i32,
    ) -> i32;
    fn symul_cef_browser_settings_size() -> usize;
}

/// # Safety
/// Only the pinned Windows x64 bootstrap may call this export on its process
/// entry thread, with its own live sandbox and version objects.
#[unsafe(export_name = "RunWinMain")]
pub unsafe extern "C" fn run_win_main(
    instance: sys::HINSTANCE,
    _command_line: *mut u16,
    _show: i32,
    sandbox: *mut c_void,
    version: *mut c_void,
) -> i32 {
    // The C++ side interprets the exact pinned header and owns the loader.
    unsafe { symul_windows_run(instance, sandbox, version, symul_cef_session) }
}

// Invoked synchronously only by the bridge, after loading and identifying CEF.
unsafe extern "C" fn symul_cef_session(
    instance: sys::HINSTANCE,
    sandbox: *mut c_void,
    child: i32,
    resources: *const u16,
    resources_len: usize,
) -> i32 {
    let sandbox = sandbox.cast::<u8>();
    let args = MainArgs { instance };
    let expected = if child == 0 {
        DispatchPolicy::BrowserOnly
    } else {
        DispatchPolicy::HelperOnly
    };
    match desktop_runtime::route_dispatch(expected, execute_process(Some(&args), None, sandbox)) {
        Ok(Dispatch::HelperExited(code)) => return code,
        Ok(Dispatch::Browser) => {}
        Err(_) => return REFUSED,
    }
    // The bridge passes a borrowed wstring of this length, live through return.
    let resources = PathBuf::from(OsString::from_wide(unsafe {
        slice::from_raw_parts(resources, resources_len)
    }));
    match browser(&args, sandbox, &resources) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("Symul Windows: {error}");
            REFUSED
        }
    }
}

fn browser(args: &MainArgs, sandbox: *mut u8, resources: &Path) -> io::Result<()> {
    let fixture = fixture_destination(env::args_os().skip(1))?;
    let profile = if fixture.is_some() {
        Profile::disposable()?
    } else {
        Profile::persistent()?
    };
    let trial = env::var_os("SYMUL_TRIAL_PIPE")
        .map(|name| Trial::open(name, &profile))
        .transpose()?;
    if trial.is_some() {
        set_app_identity()?;
    }
    let destination = fixture.unwrap_or_else(|| launch::start_page().to_owned());
    let settings = Settings {
        no_sandbox: 0,
        command_line_args_disabled: 1,
        root_cache_path: cef_path(profile.path())?,
        cache_path: if matches!(profile, Profile::Persistent { .. }) {
            cef_path(profile.path())?
        } else {
            CefString::default()
        },
        resources_dir_path: cef_path(resources)?,
        locales_dir_path: cef_path(&resources.join("locales"))?,
        ..Settings::default()
    };
    // The published Rust bindings include an experimental tail on the browser
    // settings object. CEF must see the stable SDK's exact size.
    let browser_settings_size = unsafe { symul_cef_browser_settings_size() };
    if browser_settings_size != 264
        || browser_settings_size > std::mem::size_of::<sys::cef_browser_settings_t>()
    {
        return Err(io::Error::other(
            "The stable CEF browser settings layout differs",
        ));
    }
    let (mut app, session) = first_window::create_app(
        [destination, launch::start_page().to_owned()],
        browser_settings_size,
        trial,
    );
    let initialized = initialize(Some(args), Some(&settings), Some(&mut app), sandbox);
    match desktop_runtime::run_initialized(
        initialized,
        || session.shutdown_receipt().is_some(),
        run_message_loop,
        shutdown,
    ) {
        Ok(()) => {}
        Err(desktop_runtime::SessionError::InitializeRefused) => {
            return Err(io::Error::other(
                "CEF refused sandboxed browser initialization",
            ));
        }
        Err(desktop_runtime::SessionError::LoopEndedBeforeDrain) => {
            eprintln!("Symul Windows: CEF loop ended before the browser drained");
            std::process::abort();
        }
    }
    drop(app);
    if session.shutdown_receipt() != Some(native_window_lifetime::Shutdown::Normal) {
        return Err(io::Error::other("The Windows browser window did not start"));
    }
    session.report_stopped()?;
    Ok(())
}

struct Trial {
    pipe: File,
    profile: PathBuf,
    build: &'static str,
    ready: bool,
}

impl Trial {
    fn open(name: OsString, profile: &Profile) -> io::Result<Self> {
        let build = option_env!("SYMUL_BUILD_COMMIT")
            .filter(|value| value.len() == 40 && value.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or_else(|| io::Error::other("This browser lacks an installed build identity"))?;
        if env::var_os("SYMUL_PROFILE_DIR").is_none()
            || !matches!(profile, Profile::Persistent { .. })
        {
            return Err(io::Error::other(
                "Trial needs a launcher-owned persistent profile",
            ));
        }
        let pipe = OpenOptions::new().write(true).open(name)?;
        Ok(Self {
            pipe,
            profile: profile.path().to_owned(),
            build,
            ready: false,
        })
    }

    fn ready(&mut self) -> io::Result<()> {
        let context = request_context_get_global_context()
            .ok_or_else(|| io::Error::other("CEF did not open the global request context"))?;
        let actual = CefString::from(&context.cache_path()).to_string();
        if context.is_global() == 0
            || !Path::new(&actual).is_absolute()
            || Path::new(&actual).canonicalize()? != self.profile.join("Default").canonicalize()?
        {
            return Err(io::Error::other("CEF opened an unexpected profile"));
        }
        writeln!(self.pipe, "SYMUL-TRIAL/2 READY {}", self.build)?;
        self.ready = true;
        Ok(())
    }

    fn stopped(&mut self) -> io::Result<()> {
        if !self.ready {
            return Err(io::Error::other("Symul closed before readiness"));
        }
        self.pipe.write_all(b"SYMUL-TRIAL/1 STOPPED\n")
    }
}

fn set_app_identity() -> io::Result<()> {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(id: *const u16) -> i32;
    }
    let identity: Vec<_> = "org.symul.BrowserUser\0".encode_utf16().collect();
    // The terminated identifier is borrowed only for this call.
    if unsafe { SetCurrentProcessExplicitAppUserModelID(identity.as_ptr()) } < 0 {
        return Err(io::Error::other(
            "Could not set Symul's Windows app identity",
        ));
    }
    Ok(())
}

fn fixture_destination(mut args: impl Iterator<Item = OsString>) -> io::Result<Option<String>> {
    let Some(arg) = args.next() else {
        return Ok(None);
    };
    let refusal = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected one Windows fixture port",
        )
    };
    let text = arg.to_str().ok_or_else(refusal)?;
    let port = text
        .strip_prefix("--symul-fixture-port=")
        .ok_or_else(refusal)?;
    if args.next().is_some()
        || port.is_empty()
        || port.len() > 5
        || !port.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(refusal());
    }
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|port| *port >= 1024)
        .ok_or_else(refusal)?;
    Ok(Some(format!(
        "http://127.0.0.1:{port}/symul-windows-preview"
    )))
}

fn cef_path(path: &Path) -> io::Result<CefString> {
    path.to_str()
        .map(CefString::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid CEF path"))
}

enum Profile {
    Temporary(tempfile::TempDir),
    Persistent { path: PathBuf, _lock: File },
}

impl Profile {
    fn disposable() -> io::Result<Self> {
        tempfile::Builder::new()
            .prefix("symul-windows-fixture-")
            .tempdir()
            .map(Self::Temporary)
    }

    fn persistent() -> io::Result<Self> {
        use std::os::windows::fs::MetadataExt;

        let base = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| io::Error::other("LOCALAPPDATA is unavailable"))?;
        let app = base.join("Symul");
        let path = if let Some(value) = env::var_os("SYMUL_PROFILE_DIR") {
            let path = PathBuf::from(value);
            let profiles = app.join("profiles");
            let meta = fs::symlink_metadata(&profiles)?;
            if path.parent() != Some(profiles.as_path())
                || !meta.is_dir()
                || meta.file_attributes() & REPARSE_POINT != 0
                || !path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.strip_prefix("profile-").is_some_and(|id| {
                            id.len() == 12 && id.bytes().all(|c| c.is_ascii_alphanumeric())
                        })
                    })
            {
                return Err(io::Error::other("Unexpected launcher profile path"));
            }
            path
        } else {
            app.join("profile")
        };
        for directory in [&app, &path] {
            match fs::create_dir(directory) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            let meta = fs::symlink_metadata(directory)?;
            if !meta.is_dir() || meta.file_attributes() & REPARSE_POINT != 0 {
                return Err(io::Error::other("The profile directory is redirected"));
            }
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(OPEN_REPARSE_POINT)
            .open(path.join(".symul-lock"))?;
        let metadata = lock.metadata()?;
        if !metadata.is_file() || metadata.file_attributes() & REPARSE_POINT != 0 {
            return Err(io::Error::other("The profile lock is redirected"));
        }
        match fs::symlink_metadata(path.join("Default")) {
            Ok(meta) if meta.is_dir() && meta.file_attributes() & REPARSE_POINT == 0 => {}
            Ok(_) => return Err(io::Error::other("The CEF Default profile is redirected")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(Self::Persistent { path, _lock: lock })
    }

    fn path(&self) -> &Path {
        match self {
            Self::Temporary(dir) => dir.path(),
            Self::Persistent { path, .. } => path,
        }
    }
}
