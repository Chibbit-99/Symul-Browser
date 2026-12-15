//! Per-user launcher. Candidate profiles are isolated until activation.

use std::{
    env, fs,
    fs::{File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use symul_launcher::{LAUNCHER, platform};

const SELECTION: &str = "installed-selection";
const STOPPED: &[u8] = b"SYMUL-TRIAL/1 STOPPED\n";

struct Entry {
    build: String,
    profile: String,
}

impl Entry {
    fn parse(line: &str) -> io::Result<Self> {
        let (build, profile) = line.split_once(' ').ok_or_else(invalid_selection)?;
        if !build_id(build)
            || !profile
                .strip_prefix("profile-")
                .is_some_and(|id| id.len() == 12 && id.bytes().all(|c| c.is_ascii_alphanumeric()))
        {
            return Err(invalid_selection());
        }
        Ok(Self {
            build: build.into(),
            profile: profile.into(),
        })
    }
}

fn invalid_selection() -> io::Error {
    io::Error::other("Invalid installed browser selection")
}

fn build_id(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn selection(root: &Path) -> io::Result<Option<(Entry, Option<Entry>)>> {
    let path = root.join(SELECTION);
    match platform::plain_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let mut value = String::new();
    File::open(path)?.take(256).read_to_string(&mut value)?;
    let lines: Vec<_> = value.split_terminator('\n').collect();
    if let [active, previous] = lines.as_slice() {
        let previous = (*previous != "-")
            .then(|| Entry::parse(previous))
            .transpose()?;
        return Ok(Some((Entry::parse(active)?, previous)));
    }
    Err(invalid_selection())
}

fn commit(root: &Path, active: &Entry, previous: Option<&Entry>) -> io::Result<()> {
    let previous = previous.map_or_else(
        || "-".into(),
        |entry| format!("{} {}", entry.build, entry.profile),
    );
    super::write_selection(
        root,
        SELECTION,
        format_args!("{} {}\n{previous}\n", active.build, active.profile),
    )
}

#[cfg(target_os = "linux")]
fn lock(path: &Path) -> io::Result<File> {
    use rustix::fs::{FlockOperation, flock};
    let directory = File::open(path)?;
    flock(&directory, FlockOperation::NonBlockingLockExclusive)
        .map_err(|error| io::Error::other(format!("Symul path is in use: {error}")))?;
    Ok(directory)
}

#[cfg(target_os = "linux")]
fn private_directory(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let metadata = path.symlink_metadata()?;
    if !metadata.is_dir()
        || metadata.uid() != rustix::process::geteuid().as_raw()
        || metadata.mode() & 0o7777 != 0o700
    {
        return Err(io::Error::other(
            "Expected an owned mode-0700 Symul directory",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn lock(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    let lock = path.join(".symul-lock");
    let handle = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(0x0020_0000)
        .open(&lock)?;
    use std::os::windows::fs::MetadataExt;
    let metadata = handle.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("Unexpected launcher lock file"));
    }
    Ok(handle)
}

#[cfg(windows)]
use platform::plain_directory as private_directory;

fn sync_directory(_path: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    File::open(_path)?.sync_all()?;
    Ok(())
}

fn snapshot(source: &Path, destination: &Path) -> io::Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if entry.path().symlink_metadata()?.file_attributes() & 0x400 != 0 {
                return Err(io::Error::other("Reparse point in browser profile"));
            }
            if entry.file_name() == ".symul-lock" {
                continue;
            }
        }
        let target = destination.join(entry.file_name());
        if kind.is_dir() {
            fs::create_dir(&target)?;
            snapshot(&entry.path(), &target)?;
        } else if kind.is_file() {
            let mut input = File::open(entry.path())?;
            let mut output = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&target)?;
            io::copy(&mut input, &mut output)?;
            output.sync_all()?;
        } else {
            return Err(io::Error::other(
                "Unexpected link or special file in the browser profile",
            ));
        }
    }
    sync_directory(destination)
}

fn create_profile(
    profiles: &Path,
    build: String,
    from: Option<&Entry>,
) -> io::Result<(Entry, tempfile::TempDir)> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("profile-").rand_bytes(12);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let new = builder.tempdir_in(profiles)?;
    if let Some(entry) = from {
        let source = profiles.join(&entry.profile);
        private_directory(&source)?;
        let _profile_lock = lock(&source)?;
        snapshot(&source, new.path())?;
    }
    let profile = new.path().file_name().unwrap().to_string_lossy().into_owned();
    sync_directory(profiles)?;
    Ok((Entry { build, profile }, new))
}

pub(super) fn run() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    let data = env::var_os("XDG_DATA_HOME")
        .filter(|value| Path::new(value).is_absolute())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("Missing user data directory"))?;
    #[cfg(target_os = "linux")]
    let root = data.join("symul");
    #[cfg(windows)]
    let root = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("Missing LOCALAPPDATA"))?
        .join("Symul");
    private_directory(&root)?;
    #[cfg(target_os = "linux")]
    let root = root.canonicalize()?;
    if env::current_exe()?.canonicalize()? != root.join(LAUNCHER).canonicalize()? {
        return Err(io::Error::other("Use the fixed per-user launcher"));
    }
    let profiles = root.join("profiles");
    private_directory(&profiles)?;
    let _install_lock = lock(&root)?;
    let args: Vec<_> = env::args().skip(2).collect();
    let current = selection(&root)?;
    let (target, previous, pending_profile) = match (args.as_slice(), current) {
        ([action, build], None) if action == "initialize" && build_id(build) => {
            return super::write_selection(&root, "first-build", build);
        }
        ([], None) => {
            let path = root.join("first-build");
            platform::plain_file(&path)?;
            let mut build = String::new();
            File::open(path)?.take(41).read_to_string(&mut build)?;
            if !build_id(&build) {
                return Err(invalid_selection());
            }
            let (target, pending) = create_profile(&profiles, build, None)?;
            (target, None, Some(pending))
        }
        ([], Some((active, _))) => (active, None, None),
        ([action, build], Some((active, _)))
            if action == "trial" && build_id(build) && *build != active.build =>
        {
            let (target, pending) = create_profile(&profiles, build.clone(), Some(&active))?;
            (target, Some(active), Some(pending))
        }
        ([action, confirm], Some((active, Some(previous))))
            if action == "rollback" && confirm == "--restore-profile-copy" =>
        {
            eprintln!(
                "Opening a copy of the pre-update profile. Newer browser data stays in its original profile."
            );
            let (target, pending) =
                create_profile(&profiles, previous.build.clone(), Some(&previous))?;
            (target, Some(active), Some(pending))
        }
        ([action], Some((_, Some(_)))) if action == "rollback" => {
            return Err(io::Error::other(
                "Rollback opens a separate copy of the pre-update profile and preserves newer data. Use rollback --restore-profile-copy to continue.",
            ));
        }
        _ => {
            return Err(io::Error::other(
                "Expected a normal launch, trial BUILD or rollback",
            ));
        }
    };
    launch(
        &root,
        &profiles,
        &target,
        previous.as_ref(),
        pending_profile,
    )
}

fn launch(
    root: &Path,
    profiles: &Path,
    target: &Entry,
    previous: Option<&Entry>,
    pending_profile: Option<tempfile::TempDir>,
) -> io::Result<()> {
    let versions = root.join("versions");
    private_directory(&versions)?;
    let bundle = versions.join(&target.build);
    private_directory(&bundle)?;
    #[cfg(target_os = "linux")]
    let app = bundle.join("symul");
    #[cfg(windows)]
    let app = bundle.join("SymulBrowser.exe");
    platform::plain_file(&app)?;
    let profile = profiles.join(&target.profile);
    private_directory(&profile)?;
    let mut receiver = platform::Receiver::new()?;
    let mut command = Command::new(&app);
    #[cfg(target_os = "linux")]
    configure_linux(&mut command, &bundle)?;
    command
        .current_dir(bundle)
        .env("SYMUL_PROFILE_DIR", &profile)
        .stdin(Stdio::null());
    receiver.configure(&mut command);
    let mut child = command.spawn()?;
    let activate = pending_profile.is_some();
    // A successfully spawned browser may write profile data before readiness.
    // Only scratch from a failed pre-spawn attempt can be dropped safely.
    if let Some(pending) = pending_profile {
        let _ = pending.keep();
    }
    let pid = child.id();
    let ready = format!("SYMUL-TRIAL/2 READY {}\n", target.build);
    let result = super::wait_ready(
        &mut child,
        &mut receiver,
        ready.as_bytes(),
        Duration::from_secs(30),
    )
    .and_then(|()| {
        if activate {
            commit(root, target, previous)
        } else {
            Ok(())
        }
    });
    if let Err(error) = result {
        #[cfg(target_os = "linux")]
        {
            use rustix::process::{Pid, Signal, kill_process_group};
            if let Some(group) = Pid::from_raw(pid as i32) {
                let _ = kill_process_group(group, Signal::KILL);
            }
        }
        #[cfg(windows)]
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let outcome = child.wait()?;
    let mut stopped = [0; STOPPED.len()];
    let mut received = 0;
    while received < stopped.len() {
        let count = receiver.read(pid, &mut stopped[received..])?;
        if count == 0 {
            break;
        }
        received += count;
    }
    if !outcome.success() || received != STOPPED.len() || stopped != STOPPED {
        return Err(io::Error::other(
            "Browser ended without confirming clean shutdown; selection retained",
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn configure_linux(command: &mut Command, bundle: &Path) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    let cef = bundle.join("cef");
    let library = cef.join("libcef.so");
    private_directory(&cef)?;
    platform::plain_file(&library)?;
    command.env_clear();
    for key in [
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "LANGUAGE",
        "LC_ALL",
        "LC_CTYPE",
        "DISPLAY",
        "XAUTHORITY",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
    ] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    command
        .current_dir(bundle)
        .env("PATH", "/usr/bin:/bin")
        .env("LD_LIBRARY_PATH", &cef)
        .env("LD_PRELOAD", &library)
        .env("SYMUL_CEF_RESOURCES", &cef)
        .process_group(0);
    use rustix::process::{Signal, getpid, getppid, set_parent_process_death_signal};
    let launcher_pid = getpid();
    // Only async-signal-safe syscalls execute here, between fork and exec.
    unsafe {
        command.pre_exec(move || {
            set_parent_process_death_signal(Some(Signal::KILL))?;
            if getppid() != Some(launcher_pid) {
                return Err(io::Error::from_raw_os_error(
                    rustix::io::Errno::SRCH.raw_os_error(),
                ));
            }
            Ok(())
        });
    }
    Ok(())
}
