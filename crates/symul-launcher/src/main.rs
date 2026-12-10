use std::{
    env, fs,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use symul_launcher::{BROWSER, LAUNCHER, READY, platform, user_root};

mod installed;

#[derive(Copy, Clone, Eq, PartialEq)]
enum Version {
    A,
    B,
}

impl Version {
    fn parse(name: &str) -> io::Result<Self> {
        match name {
            "A" => Ok(Self::A),
            "B" => Ok(Self::B),
            _ => Err(io::Error::other("version must be A or B")),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
        }
    }
}

#[derive(Copy, Clone)]
struct Selection {
    active: Version,
    previous: Option<Version>,
}

impl Selection {
    fn read(root: &Path) -> io::Result<Option<Self>> {
        let path = root.join("selection");
        match platform::plain_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
        let mut value = String::new();
        File::open(path)?.take(64).read_to_string(&mut value)?;
        let mut lines = value.split_terminator('\n');
        let active = Version::parse(lines.next().unwrap_or(""))?;
        let previous = match lines.next() {
            Some("-") => None,
            Some(value) => Some(Version::parse(value)?),
            None => return Err(io::Error::other("incomplete launcher selection")),
        };
        if lines.next().is_some() || previous == Some(active) || !value.ends_with('\n') {
            return Err(io::Error::other("invalid launcher selection"));
        }
        Ok(Some(Self { active, previous }))
    }

    fn commit(self, root: &Path) -> io::Result<()> {
        write_selection(root, "selection", self)
    }
}

fn write_selection(root: &Path, name: &str, value: impl std::fmt::Display) -> io::Result<()> {
    let mut next = tempfile::NamedTempFile::new_in(root)?;
    write!(next, "{value}")?;
    next.as_file().sync_all()?;
    let staged = next.into_temp_path();
    #[cfg(target_os = "linux")]
    let directory = File::open(root)?;
    platform::replace(&staged, &root.join(name))?;
    #[cfg(target_os = "linux")]
    if let Err(error) = directory.sync_all() {
        // The rename already made this selection visible. A directory
        // sync error leaves durability uncertain after a system crash.
        let _ = writeln!(
            io::stderr().lock(),
            "Warning: selection is visible but may not survive a crash: could not sync selection directory: {error}"
        );
    }
    Ok(())
}

impl std::fmt::Display for Selection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            formatter,
            "{}\n{}",
            self.active.name(),
            self.previous.map_or("-", Version::name)
        )
    }
}

fn main() -> io::Result<()> {
    platform::ordinary_user()?;
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--installed")) {
        return installed::run();
    }
    let root = user_root()?;
    platform::plain_directory(&root)?;
    let launcher = root.join(LAUNCHER);
    platform::plain_file(&launcher)?;
    if fs::canonicalize(env::current_exe()?)? != fs::canonicalize(launcher)? {
        return Err(io::Error::other(
            "run the launcher from the fixed per-user path",
        ));
    }

    let args: Vec<_> = env::args_os().skip(1).collect();
    let args: Option<Vec<_>> = args.iter().map(|arg| arg.to_str()).collect();
    let args = args
        .as_deref()
        .ok_or_else(|| io::Error::other("invalid launcher argument"))?;
    if args == ["status"] {
        print!(
            "{}",
            Selection::read(&root)?.ok_or_else(|| io::Error::other("no version selected"))?
        );
        return Ok(());
    }
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("selection.lock"))?;
    lock.try_lock()
        .map_err(|error| io::Error::other(format!("launcher is busy: {error}")))?;
    let state = Selection::read(&root)?;
    let (version, new_selection) = match (args, state) {
        (["init", "A"], None) => (
            Version::A,
            Some(Selection {
                active: Version::A,
                previous: None,
            }),
        ),
        ([] | ["launch"], Some(selection)) => (selection.active, None),
        (["trial", version], Some(selection)) => {
            let version = Version::parse(version)?;
            if version == selection.active {
                return Err(io::Error::other("trial version is already active"));
            }
            (
                version,
                Some(Selection {
                    active: version,
                    previous: Some(selection.active),
                }),
            )
        }
        (["rollback"], Some(selection)) => {
            let previous = selection
                .previous
                .ok_or_else(|| io::Error::other("no previous version"))?;
            (
                previous,
                Some(Selection {
                    active: previous,
                    previous: Some(selection.active),
                }),
            )
        }
        _ => {
            return Err(io::Error::other(
                "expected init A, launch, trial A/B, rollback or status",
            ));
        }
    };
    launch(&root, version, new_selection)
}

fn launch(root: &Path, version: Version, selection: Option<Selection>) -> io::Result<()> {
    let bundles = root.join("bundles");
    let bundle = bundles.join(version.name());
    platform::plain_directory(&bundles)?;
    platform::plain_directory(&bundle)?;
    let executable = bundle.join(BROWSER);
    platform::plain_file(&executable)?;
    let profile = tempfile::Builder::new()
        .prefix("profile-")
        .tempdir_in(root)?;
    let mut receiver = platform::Receiver::new()?;
    let mut command = Command::new(executable);
    command
        .current_dir(&bundle)
        .env("SYMUL_DUMMY_PROFILE", profile.path())
        .stdin(Stdio::piped());
    receiver.configure(&mut command);
    let mut child = command.spawn()?;
    let result =
        wait_ready(&mut child, &mut receiver, READY, Duration::from_secs(5)).and_then(|()| {
            if let Some(selection) = selection {
                selection.commit(root)?;
            }
            Ok(())
        });
    if let Err(error) = result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    // The dummy holds its readiness connection and waits for EOF on this
    // handle. Keep the profile and lock alive until the session ends.
    drop(child.stdin.take());
    if !child.wait()?.success() {
        return Err(io::Error::other(
            "browser ended unsuccessfully after readiness",
        ));
    }
    Ok(())
}

fn wait_ready(
    child: &mut Child,
    receiver: &mut platform::Receiver,
    expected: &[u8],
    deadline: Duration,
) -> io::Result<()> {
    let start = Instant::now();
    let mut buffer = vec![0; expected.len() + 1];
    let mut used = 0;
    loop {
        if child.try_wait()?.is_some() {
            return Err(io::Error::other("browser exited before readiness"));
        }
        if start.elapsed() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "browser readiness timed out",
            ));
        }
        match receiver.read(child.id(), &mut buffer[used..]) {
            Ok(0) => return Err(io::Error::other("browser disconnected before readiness")),
            Ok(count) => {
                used += count;
                if !expected.starts_with(&buffer[..used]) {
                    return Err(io::Error::other("wrong readiness report"));
                }
                if used == expected.len() {
                    if child.try_wait()?.is_some() {
                        return Err(io::Error::other("browser exited before activation"));
                    }
                    return Ok(());
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(error) => return Err(error),
        }
    }
}
