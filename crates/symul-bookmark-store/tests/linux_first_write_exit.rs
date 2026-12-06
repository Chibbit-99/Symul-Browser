//! Linux process-exit checkpoints, not browser shutdown or power-loss tests.
#![cfg(target_os = "linux")]

use std::{
    env, fs,
    fs::File,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio, exit},
    thread,
    time::{Duration, Instant},
};

use rustix::{
    fs::{Mode, OFlags, RenameFlags, fchmod, open, openat, renameat_with},
    process::geteuid,
};
use symul_bookmark_store::{
    DATA_FILE, Record, STAGING_FILE, Snapshot,
    linux_read::{CreateOutcome, FirstBookmarkWriter, OwnedBookmarkDirectory},
};

const ROLE: &str = "SYMUL_BOOKMARK_FIRST_WRITE_EXIT_FIXTURE";
const FIXTURE_PREFIX: &str = "symul-first-write-exit-";
const CHILD_NAME: &str = "exclusively-created-child-directory";
const EXIT_WITHOUT_RECEIPT: i32 = 77;
const STARTED: &[u8] = b"synthetic worker started\n";
const MAX_CONTROL_BYTES: u64 = 512;
const WAIT_BUDGET: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Checkpoint {
    BeforeStart,
    Staged,
    Published,
}

impl Checkpoint {
    fn name(self) -> &'static str {
        match self {
            Self::BeforeStart => "before-start",
            Self::Staged => "staged",
            Self::Published => "published",
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
enum ExitObservation {
    NotStarted,
    Unverified,
}

fn snapshot() -> Snapshot {
    Snapshot::new(vec![Record::Link {
        id: 1,
        parent: None,
        order: 0,
        title: "exit-checkpoint.invalid".into(),
        url: "https://exit-checkpoint.invalid/".into(),
    }])
    .unwrap()
}

fn fixture() -> tempfile::TempDir {
    let fixture = tempfile::Builder::new()
        .prefix(FIXTURE_PREFIX)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    assert_private_directory(fixture.path());
    fixture
}

fn private_directory(path: &Path) {
    // Exclusive create: a manually called helper can never touch a directory
    // already present at this fixed relative fixture name.
    fs::DirBuilder::new().mode(0o700).create(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    assert_private_directory(path);
}

fn assert_private_directory(path: &Path) {
    let metadata = fs::symlink_metadata(path).unwrap();
    assert!(metadata.file_type().is_dir());
    assert_eq!(metadata.uid(), geteuid().as_raw());
    assert_eq!(metadata.mode() & 0o7777, 0o700);
}

fn only_names(directory: &Path, expected: &[&str]) {
    let mut entries: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    entries.sort_unstable();
    let expected: Vec<_> = expected
        .iter()
        .copied()
        .map(std::ffi::OsString::from)
        .collect();
    assert_eq!(entries, expected);
}

fn private_regular_bytes(path: &Path, expected: &[u8]) {
    let metadata = fs::symlink_metadata(path).unwrap();
    assert!(metadata.file_type().is_file());
    assert_eq!(metadata.uid(), geteuid().as_raw());
    assert_eq!(metadata.nlink(), 1);
    assert_eq!(metadata.mode() & 0o7777, 0o600);
    assert_eq!(metadata.len(), u64::try_from(expected.len()).unwrap());
    assert_eq!(fs::read(path).unwrap(), expected);
}

fn try_wait_for(child: &mut Child, budget: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + budget;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn run_checkpoint(root: &Path, phase: Checkpoint, control_bytes: &[u8]) -> ExitObservation {
    let mut child = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "checkpoint_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .current_dir(root)
        .env(ROLE, phase.name())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // No paths or real profile data in argv, environment, or stdin. This
    // fixed tiny payload fits a pipe buffer even before the child reads.
    let mut stdin = child.stdin.take().unwrap();
    let sent = stdin.write_all(control_bytes);
    drop(stdin);
    let status = try_wait_for(&mut child, WAIT_BUDGET).unwrap_or_else(|| {
        let _ = child.kill();
        let _ = try_wait_for(&mut child, Duration::from_secs(2));
        panic!("owned synthetic bookmark checkpoint did not exit");
    });
    sent.unwrap();
    // Deliberately identical for every checkpoint; not a success receipt.
    assert_eq!(status.code(), Some(EXIT_WITHOUT_RECEIPT));
    let mut sentinel = Vec::new();
    child
        .stderr
        .take()
        .unwrap()
        .take(64)
        .read_to_end(&mut sentinel)
        .unwrap();
    match sentinel.as_slice() {
        [] => ExitObservation::NotStarted,
        bytes if bytes == STARTED => ExitObservation::Unverified,
        _ => panic!("unexpected checkpoint control bytes"),
    }
}

#[test]
fn process_exit_checkpoints_have_exact_descriptor_readback() {
    let control = fixture();
    let expected = snapshot();
    // Real production writer control, on its own otherwise unused directory.
    // Only the control has a writer receipt and directory-fsync success.
    let writer = FirstBookmarkWriter::open(control.path()).unwrap();
    assert_eq!(
        writer.create(&expected).unwrap(),
        CreateOutcome::CreatedAndSynced
    );
    drop(writer);
    only_names(control.path(), &[DATA_FILE]);
    let data = control.path().join(DATA_FILE);
    let bytes = fs::read(&data).unwrap();
    assert!(!bytes.is_empty());
    assert!(u64::try_from(bytes.len()).unwrap() <= MAX_CONTROL_BYTES);
    private_regular_bytes(&data, &bytes);

    for phase in [
        Checkpoint::BeforeStart,
        Checkpoint::Staged,
        Checkpoint::Published,
    ] {
        let ownership = fixture();
        let observation = run_checkpoint(ownership.path(), phase, &bytes);
        only_names(ownership.path(), &[CHILD_NAME]);
        let directory = ownership.path().join(CHILD_NAME);
        assert_private_directory(&directory);
        let descriptor = OwnedBookmarkDirectory::open(&directory).unwrap();
        match phase {
            Checkpoint::BeforeStart => {
                assert_eq!(observation, ExitObservation::NotStarted);
                only_names(&directory, &[]);
                assert_eq!(descriptor.read().unwrap(), Snapshot::default());
                only_names(&directory, &[]);
            }
            Checkpoint::Staged => {
                assert_eq!(observation, ExitObservation::Unverified);
                only_names(&directory, &[STAGING_FILE]);
                let staging = directory.join(STAGING_FILE);
                private_regular_bytes(&staging, &bytes);
                assert_eq!(descriptor.read().unwrap(), Snapshot::default());
                only_names(&directory, &[STAGING_FILE]);
                private_regular_bytes(&staging, &bytes);
                // No cleanup, retry or repair: the disposable directory alone
                // is removed by the parent fixture at normal test teardown.
            }
            Checkpoint::Published => {
                assert_eq!(observation, ExitObservation::Unverified);
                only_names(&directory, &[DATA_FILE]);
                let published = directory.join(DATA_FILE);
                private_regular_bytes(&published, &bytes);
                assert_eq!(descriptor.read().unwrap(), expected);
                only_names(&directory, &[DATA_FILE]);
                private_regular_bytes(&published, &bytes);
                // Kernel readback after process exit is not a writer receipt
                // and does not prove the rename survives a machine power loss.
            }
        }
    }
}

#[test]
fn checkpoint_child() {
    let phase = match env::var(ROLE).ok().as_deref() {
        None => return,
        Some("before-start") => Checkpoint::BeforeStart,
        Some("staged") => Checkpoint::Staged,
        Some("published") => Checkpoint::Published,
        Some(_) => panic!("invalid synthetic checkpoint role"),
    };

    let root = env::current_dir().unwrap();
    assert_private_directory(&root);
    assert!(
        root.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(FIXTURE_PREFIX))
    );
    let mut payload = Vec::new();
    io::stdin()
        .lock()
        .take(MAX_CONTROL_BYTES + 1)
        .read_to_end(&mut payload)
        .unwrap();
    assert!(!payload.is_empty());
    assert!(u64::try_from(payload.len()).unwrap() <= MAX_CONTROL_BYTES);
    let document: serde_json::Value = serde_json::from_slice(&payload).unwrap();
    assert_eq!(
        document,
        serde_json::json!({
            "version": 1,
            "records": [{
                "kind": "link",
                "id": 1,
                "parent": null,
                "order": 0,
                "title": "exit-checkpoint.invalid",
                "url": "https://exit-checkpoint.invalid/"
            }]
        })
    );

    // Child uses only its fresh, parent-owned staging tree and exact fixed
    // names. It never receives or reopens any user-chosen path.
    let path = PathBuf::from(CHILD_NAME);
    private_directory(&path);
    if phase == Checkpoint::BeforeStart {
        exit(EXIT_WITHOUT_RECEIPT);
    }
    io::stderr().lock().write_all(STARTED).unwrap();
    let directory = open(
        &path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    let permissions = Mode::RUSR | Mode::WUSR;
    let stage = openat(
        &directory,
        STAGING_FILE,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        permissions,
    )
    .unwrap();
    fchmod(&stage, permissions).unwrap();
    let mut staged = File::from(stage);
    staged.write_all(&payload).unwrap();
    staged.sync_all().unwrap();
    if phase == Checkpoint::Published {
        renameat_with(
            &directory,
            STAGING_FILE,
            &directory,
            DATA_FILE,
            RenameFlags::NOREPLACE,
        )
        .unwrap();
    }
    // Deliberately skip directory fsync and real writer return, and bypass
    // destructor cleanup. Both mid-write stages are synthetic substeps.
    exit(EXIT_WITHOUT_RECEIPT)
}
