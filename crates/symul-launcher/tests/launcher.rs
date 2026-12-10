use std::{
    env, fs,
    path::PathBuf,
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use symul_launcher::{BROWSER, LAUNCHER, platform};

struct Fixture {
    _temporary: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        platform::ordinary_user().expect("run tests with a standard account");
        let temporary = tempfile::tempdir().unwrap();
        let base = temporary.path().canonicalize().unwrap();
        let root = base.join("symul-launcher-fixture");
        let from = |name, compiled| {
            env::var_os("SYMUL_TEST_BIN_DIR")
                .map(PathBuf::from)
                .map_or_else(|| PathBuf::from(compiled), |dir| dir.join(name))
        };
        for version in ["A", "B"] {
            let bundle = root.join("bundles").join(version);
            fs::create_dir_all(&bundle).unwrap();
            fs::copy(
                from(BROWSER, env!("CARGO_BIN_EXE_symul-dummy")),
                bundle.join(BROWSER),
            )
            .unwrap();
        }
        fs::copy(
            from(LAUNCHER, env!("CARGO_BIN_EXE_symul-launcher")),
            root.join(LAUNCHER),
        )
        .unwrap();
        Self {
            _temporary: temporary,
            base,
            root,
        }
    }

    fn configure(&self, command: &mut Command) {
        command
            .env("XDG_DATA_HOME", &self.base)
            .env("HOME", &self.base)
            .env("LOCALAPPDATA", &self.base);
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(self.root.join(LAUNCHER));
        self.configure(&mut command);
        command.args(args);
        command
    }

    fn run(&self, args: &[&str], expected: &str) {
        let output = self.command(args).output().unwrap();
        assert_success(output, expected);
    }

    fn fail(&self, args: &[&str], error: &str) {
        let output = self.command(args).output().unwrap();
        assert!(!output.status.success(), "{args:?} unexpectedly succeeded");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(error), "{args:?}: {stderr}");
    }

    fn start_trial(&self) -> Child {
        self.command(&["trial", "B"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn bundle(&self, version: &str) -> PathBuf {
        self.root.join("bundles").join(version)
    }

    fn mode(&self, mode: &str) {
        let bundle = self.bundle("B");
        let _ = fs::remove_file(bundle.join("last-profile"));
        fs::write(bundle.join("mode"), mode).unwrap();
    }

    fn wait_for_profile(&self, version: &str) -> PathBuf {
        let marker = self.bundle(version).join("last-profile");
        let start = Instant::now();
        loop {
            if let Ok(profile) = fs::read_to_string(&marker) {
                let profile = PathBuf::from(profile);
                if profile.parent() == Some(self.root.as_path()) {
                    return profile;
                }
            }
            assert!(
                start.elapsed() < Duration::from_secs(4),
                "no profile recorded at {marker:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn assert_success(output: Output, expected: &str) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
        expected
    );
}

fn opened(version: &str) -> String {
    format!("opened {version} as an ordinary user\n")
}

#[test]
fn activation_and_rollback_at_one_path() {
    let fixture = Fixture::new();
    let launcher = fixture.root.join(LAUNCHER);
    let original_launcher = fs::read(&launcher).unwrap();
    let a = fixture.bundle("A").join(BROWSER);
    let original_a = fs::read(&a).unwrap();

    fixture.run(&["init", "A"], &opened("A"));
    let first_profile = fixture.wait_for_profile("A");
    assert!(!first_profile.exists());
    fixture.run(&[], &opened("A"));
    let next_profile = fixture.wait_for_profile("A");
    assert_ne!(first_profile, next_profile);
    assert!(!next_profile.exists());

    fixture.mode("gate");
    let trial = fixture.start_trial();
    let trial_profile = fixture.wait_for_profile("B");
    assert_eq!(
        fs::read_to_string(trial_profile.join("fixture-data")).unwrap(),
        "B"
    );
    fixture.run(&["status"], "A\n-\n");
    assert_eq!(fs::read(&a).unwrap(), original_a);
    fs::write(fixture.bundle("B").join("release-ready"), "").unwrap();
    assert_success(trial.wait_with_output().unwrap(), &opened("B"));
    assert!(!trial_profile.exists());
    fixture.run(&["status"], "B\nA\n");
    fixture.run(&[], &opened("B"));
    fixture.run(&["rollback"], &opened("A"));
    fixture.run(&["status"], "A\nB\n");
    fixture.run(&[], &opened("A"));
    assert_eq!(fs::read(launcher).unwrap(), original_launcher);
    assert_eq!(fs::read(a).unwrap(), original_a);
}

#[test]
fn failures_and_interruption_keep_last_good() {
    let fixture = Fixture::new();
    fixture.run(&["init", "A"], &opened("A"));
    for (mode, error) in [
        ("crash", "exited before readiness"),
        ("wrong", "wrong readiness report"),
        ("peer", "wrong process"),
        ("hold", "readiness timed out"),
    ] {
        fixture.mode(mode);
        fixture.fail(&["trial", "B"], error);
        fixture.run(&["status"], "A\n-\n");
        fixture.run(&[], &opened("A"));
    }

    fixture.mode("hold");
    let mut interrupted = fixture.start_trial();
    fixture.wait_for_profile("B");
    fixture.run(&["status"], "A\n-\n");
    fixture.fail(&["trial", "B"], "launcher is busy");
    interrupted.kill().unwrap();
    interrupted.wait().unwrap();
    fixture.run(&["status"], "A\n-\n");
    fixture.run(&[], &opened("A"));
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires strace fault injection"]
fn selection_directory_sync_failure_keeps_committed_session() {
    let fixture = Fixture::new();
    fixture.run(&["init", "A"], &opened("A"));
    let trace = fixture.base.join("fsync.trace");
    let mut strace = Command::new("strace");
    fixture.configure(&mut strace);
    // The first fsync is on the staged file. Fail the second, on the directory.
    let output = strace
        .args([
            "-y",
            "-e",
            "trace=fsync",
            "-e",
            "inject=fsync:error=EIO:when=2",
            "-o",
        ])
        .arg(&trace)
        .arg(fixture.root.join(LAUNCHER))
        .args(["trial", "B"])
        .output()
        .unwrap();
    let trace = fs::read_to_string(trace).unwrap();
    let directory = format!("<{}>", fixture.root.display());
    assert!(
        trace.lines().any(|line| {
            line.contains(&directory) && line.contains("EIO") && line.contains("(INJECTED)")
        }),
        "{trace}"
    );
    let warning = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_success(output, &opened("B"));
    assert!(
        warning.contains("selection is visible but may not survive a crash"),
        "{warning}"
    );

    fixture.run(&["status"], "B\nA\n");
    fixture.run(&[], &opened("B"));
    fixture.run(&["rollback"], &opened("A"));
    fixture.run(&["status"], "A\nB\n");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires GIO and a disposable desktop session"]
fn desktop_entry_opens_the_fixed_launcher() {
    let fixture = Fixture::new();
    fixture.run(&["init", "A"], &opened("A"));
    let marker = fixture.bundle("A").join("last-profile");
    fs::remove_file(&marker).unwrap();
    let entry = fixture.base.join("org.symul.BrowserUser.desktop");
    let executable = fixture.root.join(LAUNCHER);
    let exec = executable
        .to_str()
        .unwrap()
        .replace('%', "%%")
        .replace('\\', "\\\\\\\\")
        .replace('"', "\\\\\"")
        .replace('$', "\\\\$")
        .replace('`', "\\\\`");
    fs::write(
        &entry,
        format!("[Desktop Entry]\nType=Application\nName=Symul dummy launcher\nExec=\"{exec}\"\n"),
    )
    .unwrap();
    let mut gio = Command::new("gio");
    fixture.configure(&mut gio);
    assert_success(gio.arg("launch").arg(entry).output().unwrap(), &opened("A"));
    let profile = fixture.wait_for_profile("A");
    assert!(!profile.exists());
}
