use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;

use symul_bookmark_store::{DATA_FILE, Record, Snapshot, Store};

const ROLE: &str = "SYMUL_BOOKMARK_STORE_TEST_ROLE";
const FIXTURE: &str = "reopen-process.fixture";
const SAVED: &str = "saved";
const EMPTY: &str = "empty";
#[cfg(unix)]
const MODE_CONTROL: &str = "mode-control";

fn sentinel_rows() -> [Record; 4] {
    [
        Record::Folder {
            id: 21,
            parent: None,
            order: 0,
            title: "Référence".into(),
        },
        Record::Folder {
            id: 22,
            parent: Some(21),
            order: 0,
            title: "調べ物".into(),
        },
        Record::Link {
            id: 2,
            parent: Some(22),
            order: 0,
            title: "First – α".into(),
            url: "https://example.invalid/Case/%2F?b=2&a=%2b#Piece".into(),
        },
        Record::Link {
            id: 1,
            parent: Some(22),
            order: 1,
            title: "Second – β".into(),
            url: "https://example.invalid/Other?q=a%20b#Other".into(),
        },
    ]
}

#[test]
fn saved_snapshot_reopens_in_a_fresh_process_without_mutating_either_namespace() {
    let mut builder = tempfile::Builder::new();
    builder.prefix("symul-bookmark-reopen-");
    #[cfg(unix)]
    builder.permissions(fs::Permissions::from_mode(0o700));
    let fixture = builder.tempdir().unwrap();
    #[cfg(unix)]
    assert_eq!(mode(fixture.path()) & 0o077, 0, "fixture must be private");

    let saved = fixture.path().join(SAVED);
    let empty = fixture.path().join(EMPTY);
    fs::create_dir(&saved).unwrap();
    fs::create_dir(&empty).unwrap();
    fs::write(fixture.path().join(FIXTURE), FIXTURE).unwrap();

    run_child(fixture.path(), "write");
    assert_only_data_file(&saved);
    let data = saved.join(DATA_FILE);
    let before = fs::read(&data).unwrap();
    #[cfg(unix)]
    let before_mode = {
        // The control used the ordinary platform default in the same child.
        // A restrictive inherited umask must not explain the bookmark mode.
        assert_eq!(mode(&fixture.path().join(MODE_CONTROL)), 0o666);
        assert_eq!(mode(&data), 0o600);
        mode(&data)
    };

    run_child(fixture.path(), "read");
    assert_only_data_file(&saved);
    assert_eq!(fs::read(&data).unwrap(), before);
    #[cfg(unix)]
    assert_eq!(mode(&data), before_mode);

    run_child(fixture.path(), "empty");
    assert!(fs::read_dir(&empty).unwrap().next().is_none());
    assert_only_data_file(&saved);
    assert_eq!(fs::read(&data).unwrap(), before);
    #[cfg(unix)]
    assert_eq!(mode(&data), before_mode);
}

fn run_child(root: &Path, role: &str) {
    let binary = env::current_exe().unwrap();
    #[cfg(unix)]
    let mut command = if role == "write" {
        // Pass paths as arguments, not shell source. The test process's umask
        // stays unchanged, as do any concurrent tests.
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "umask 000 && exec \"$@\"", "bookmark-store-fixture"])
            .arg(&binary);
        command
    } else {
        Command::new(&binary)
    };
    #[cfg(not(unix))]
    let mut command = Command::new(&binary);
    let output = command
        .current_dir(root)
        .env(ROLE, role)
        .args([
            "--ignored",
            "--exact",
            "bookmark_store_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let receipt = format!("bookmark-store-child:{role}");
    assert!(
        output.status.success() && stdout.lines().any(|line| line == receipt.as_str()),
        "child {role} did not finish: {}\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "invoked in subprocesses by the disposable-profile test"]
fn bookmark_store_child() {
    assert_eq!(fs::read(FIXTURE).unwrap().as_slice(), FIXTURE.as_bytes());
    let role = env::var(ROLE).unwrap();
    match role.as_str() {
        "write" => {
            #[cfg(unix)]
            drop(fs::File::create_new(MODE_CONTROL).unwrap());
            let mut store = Store::open(SAVED).unwrap();
            assert!(store.snapshot().records().is_empty());
            assert!(fs::read_dir(SAVED).unwrap().next().is_none());
            let snapshot = Snapshot::new(sentinel_rows().into_iter().rev().collect()).unwrap();
            store.save(snapshot).unwrap();
        }
        "read" => {
            let store = Store::open(SAVED).unwrap();
            assert_eq!(store.snapshot().records(), sentinel_rows().as_slice());
        }
        "empty" => {
            let store = Store::open(EMPTY).unwrap();
            assert!(store.snapshot().records().is_empty());
            assert!(fs::read_dir(EMPTY).unwrap().next().is_none());
        }
        _ => panic!("unknown fixture role"),
    }
    println!("\nbookmark-store-child:{role}");
}

fn assert_only_data_file(directory: &Path) {
    let mut entries = fs::read_dir(directory).unwrap();
    let data = entries.next().unwrap().unwrap();
    assert_eq!(data.file_name(), DATA_FILE);
    assert!(data.file_type().unwrap().is_file());
    assert!(entries.next().is_none());
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}
