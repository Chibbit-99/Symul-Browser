#![cfg(target_os = "linux")]

use std::{
    fs, io,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};

use rustix::fs::{CWD, Mode, mkfifoat};
use symul_bookmark_store::{
    DATA_FILE, Error, MAX_FILE_BYTES, Record, STAGING_FILE, Snapshot, Store,
    linux_read::OwnedBookmarkDirectory,
};

fn fixture() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

fn permissions(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn profile(parent: &Path, name: &str) -> PathBuf {
    let path = parent.join(name);
    fs::create_dir(&path).unwrap();
    permissions(&path, 0o700);
    path
}

fn snapshot(title: &str) -> Snapshot {
    Snapshot::new(vec![
        Record::Folder {
            id: 4,
            parent: None,
            order: 0,
            title: "Référence".into(),
        },
        Record::Link {
            id: 7,
            parent: Some(4),
            order: 0,
            title: title.into(),
            url: "https://example.invalid/Case/%2F?a=1#Exact".into(),
        },
    ])
    .unwrap()
}

fn save(path: &Path, title: &str) -> Snapshot {
    let expected = snapshot(title);
    Store::open(path).unwrap().save(expected.clone()).unwrap();
    expected
}

#[test]
fn owned_read_only_fixture_includes_exact_commits_without_creating_or_writing() {
    let root = fixture();
    let path = profile(root.path(), "bookmarks");
    let target = path.join(DATA_FILE);
    let first = save(&path, "First");
    let reader = OwnedBookmarkDirectory::open(&path).unwrap();
    assert_eq!(reader.read().unwrap(), first);

    // A normal writer atomically replaces the committed sibling. The held
    // directory stays the same and the next deliberate read sees the commit.
    let second = save(&path, "Second");
    permissions(&target, 0o400);
    permissions(&path, 0o500);
    let before = fs::read(&target).unwrap();
    let read_only = OwnedBookmarkDirectory::open(&path).unwrap();
    assert_eq!(reader.read().unwrap(), second);
    assert_eq!(read_only.read().unwrap(), second);
    assert_eq!(fs::read(&target).unwrap(), before);
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o7777,
        0o400
    );
    assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
    assert!(!path.join(STAGING_FILE).exists());
    permissions(&path, 0o700);
}

#[test]
fn only_absence_in_a_still_eligible_directory_is_empty() {
    let root = fixture();
    let empty = profile(root.path(), "empty");
    let reader = OwnedBookmarkDirectory::open(&empty).unwrap();
    assert_eq!(reader.read().unwrap(), Snapshot::default());
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);

    let missing = root.path().join("missing");
    assert!(matches!(
        OwnedBookmarkDirectory::open(&missing),
        Err(Error::Io(error)) if error.kind() == io::ErrorKind::NotFound
    ));
    assert!(!missing.exists());

    permissions(&empty, 0o300);
    assert!(reader.read().is_err());
    assert!(OwnedBookmarkDirectory::open(&empty).is_err());
    permissions(&empty, 0o700);
    fs::remove_dir(&empty).unwrap();
    assert!(matches!(reader.read(), Err(Error::InvalidData(_))));
}

#[test]
fn a_renamed_directory_never_follows_a_replacement_path() {
    let root = fixture();
    let path = profile(root.path(), "chosen");
    let original = save(&path, "Original");
    let reader = OwnedBookmarkDirectory::open(&path).unwrap();

    let moved = root.path().join("moved");
    fs::rename(&path, &moved).unwrap();
    let replacement = profile(root.path(), "chosen");
    let different = save(&replacement, "Different");
    assert_eq!(reader.read().unwrap(), original);
    assert_eq!(
        OwnedBookmarkDirectory::open(&path).unwrap().read().unwrap(),
        different
    );

    fs::remove_dir_all(moved).unwrap();
    assert!(reader.read().is_err());
    assert_eq!(
        OwnedBookmarkDirectory::open(&path).unwrap().read().unwrap(),
        different
    );
}

#[test]
fn path_must_be_literal_and_no_directory_symlink_or_unsafe_mode_is_accepted() {
    let root = fixture();
    let parent = profile(root.path(), "parent");
    let safe = profile(&parent, "safe");
    assert!(OwnedBookmarkDirectory::open(&safe).is_ok());

    let alias = root.path().join("alias");
    symlink(&safe, &alias).unwrap();
    let ancestor_alias = root.path().join("ancestor-alias");
    symlink(&parent, &ancestor_alias).unwrap();
    for candidate in [
        Path::new("relative"),
        &alias,
        &ancestor_alias.join("safe"),
        &parent.join("./safe"),
        &parent.join("../parent/safe"),
        &parent.join("safe//"),
    ] {
        assert!(OwnedBookmarkDirectory::open(candidate).is_err());
    }

    permissions(&safe, 0o750);
    assert!(OwnedBookmarkDirectory::open(&safe).is_err());
    permissions(&safe, 0o700);
    // A nonsticky writable ancestor is disallowed regardless of current UID.
    permissions(&parent, 0o777);
    assert!(OwnedBookmarkDirectory::open(&safe).is_err());
    permissions(&parent, 0o700);
}

#[test]
fn symlink_fifo_insecure_hardlink_and_bad_documents_fail_closed() {
    let root = fixture();
    let path = profile(root.path(), "owned");
    let reader = OwnedBookmarkDirectory::open(&path).unwrap();
    let target = path.join(DATA_FILE);
    let decoy = root.path().join("decoy");
    fs::write(&decoy, br#"{"version":1,"records":[]}"#).unwrap();
    permissions(&decoy, 0o600);
    symlink(&decoy, &target).unwrap();
    assert!(matches!(reader.read(), Err(Error::InvalidData(_))));
    fs::remove_file(&target).unwrap();

    mkfifoat(CWD, &target, Mode::RUSR).unwrap();
    assert!(matches!(reader.read(), Err(Error::InvalidData(_))));
    fs::remove_file(&target).unwrap();

    fs::hard_link(&decoy, &target).unwrap();
    assert!(matches!(reader.read(), Err(Error::InvalidData(_))));
    fs::remove_file(&target).unwrap();

    fs::write(&target, br#"{"version":1,"records":[]}"#).unwrap();
    permissions(&target, 0o644);
    assert!(matches!(reader.read(), Err(Error::InvalidData(_))));
    permissions(&target, 0o600);
    assert_eq!(reader.read().unwrap(), Snapshot::default());

    fs::write(&target, b"not JSON").unwrap();
    assert!(matches!(reader.read(), Err(Error::Json(_))));
    fs::write(&target, br#"{"version":2,"records":[]}"#).unwrap();
    assert!(matches!(reader.read(), Err(Error::UnsupportedVersion(2))));
    fs::OpenOptions::new()
        .write(true)
        .open(&target)
        .unwrap()
        .set_len((MAX_FILE_BYTES + 1) as u64)
        .unwrap();
    assert!(matches!(
        reader.read(),
        Err(Error::InvalidData("document exceeds the byte limit"))
    ));
    assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
}
