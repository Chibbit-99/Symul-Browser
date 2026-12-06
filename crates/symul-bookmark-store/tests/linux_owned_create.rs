#![cfg(target_os = "linux")]

use std::{
    fs,
    os::unix::fs::{DirBuilderExt as _, PermissionsExt as _, symlink},
    path::Path,
    sync::Barrier,
    thread,
};

use symul_bookmark_store::{
    DATA_FILE, Error, MAX_TEXT_BYTES, Record, STAGING_FILE, Snapshot,
    linux_read::{CreateOutcome, FirstBookmarkWriter, OwnedBookmarkDirectory},
};

fn owner_dir(path: &Path) {
    fs::DirBuilder::new().mode(0o700).create(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn sample(title: &str) -> Snapshot {
    Snapshot::new(vec![Record::Link {
        id: 1,
        parent: None,
        order: 0,
        title: title.into(),
        url: "https://fixture.invalid/example".into(),
    }])
    .unwrap()
}

#[test]
fn explicit_first_create_is_private_and_reopens_without_a_staging_entry() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("chosen");
    owner_dir(&path);
    let snapshot = sample("Synthetic first bookmark");
    let writer = FirstBookmarkWriter::open(&path).unwrap();
    assert_eq!(
        writer.create(&snapshot).unwrap(),
        CreateOutcome::CreatedAndSynced
    );
    let entry = path.join(DATA_FILE);
    assert_eq!(
        fs::metadata(entry).unwrap().permissions().mode() & 0o7777,
        0o600
    );
    drop(writer);
    assert_eq!(
        OwnedBookmarkDirectory::open(&path).unwrap().read().unwrap(),
        snapshot
    );
    assert!(!path.join(STAGING_FILE).exists());
}

#[test]
fn any_existing_destination_or_pending_name_is_left_unchanged() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("chosen");
    owner_dir(&path);
    let writer = FirstBookmarkWriter::open(&path).unwrap();
    let data = path.join(DATA_FILE);
    let pending = path.join(STAGING_FILE);
    fs::write(&data, b"foreign non-json").unwrap();
    assert!(matches!(
        writer.create(&sample("New")),
        Err(Error::ChangedOnDisk)
    ));
    assert_eq!(fs::read(&data).unwrap(), b"foreign non-json");
    assert!(!pending.exists());
    fs::remove_file(&data).unwrap();
    symlink("missing", &data).unwrap();
    assert!(matches!(
        writer.create(&sample("New")),
        Err(Error::ChangedOnDisk)
    ));
    assert_eq!(fs::read_link(&data).unwrap(), Path::new("missing"));
    fs::remove_file(&data).unwrap();
    fs::write(&pending, b"foreign pending").unwrap();
    assert!(writer.create(&sample("New")).is_err());
    assert!(!data.exists());
    assert_eq!(fs::read(&pending).unwrap(), b"foreign pending");
}

#[test]
fn a_competing_create_never_overwrites_the_winning_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("chosen");
    owner_dir(&path);
    let barrier = Barrier::new(2);
    let results = thread::scope(|scope| {
        let run = |label| {
            let writer = FirstBookmarkWriter::open(&path).unwrap();
            let snapshot = sample(label);
            barrier.wait();
            (snapshot.clone(), writer.create(&snapshot))
        };
        let a = scope.spawn(move || run("Alpha"));
        let b = scope.spawn(move || run("Bravo"));
        [a.join().unwrap(), b.join().unwrap()]
    });
    let winners: Vec<_> = results
        .iter()
        .filter(|(_, result)| result.is_ok())
        .collect();
    assert_eq!(winners.len(), 1);
    let current = OwnedBookmarkDirectory::open(&path).unwrap().read().unwrap();
    assert_eq!(&current, &winners[0].0);
    assert!(!path.join(STAGING_FILE).exists());
}

#[test]
fn a_replaced_path_does_not_redirect_the_existing_descriptor() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("chosen");
    let old = root.path().join("old");
    owner_dir(&path);
    let writer = FirstBookmarkWriter::open(&path).unwrap();
    fs::rename(&path, &old).unwrap();
    owner_dir(&path);
    assert!(writer.create(&sample("Exact old directory")).is_ok());
    assert!(!path.join(DATA_FILE).exists());
    assert!(old.join(DATA_FILE).is_file());
}

#[test]
fn a_read_only_directory_or_oversized_snapshot_is_not_written() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("chosen");
    owner_dir(&path);
    let writer = FirstBookmarkWriter::open(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o500)).unwrap();
    assert!(writer.create(&sample("Refuse")).is_err());
    assert!(!path.join(STAGING_FILE).exists());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();

    let large = "\0".repeat(MAX_TEXT_BYTES);
    let entries = (0..16)
        .map(|i| Record::Link {
            id: u64::from(i + 1),
            parent: None,
            order: i,
            title: large.clone(),
            url: "https://fixture.invalid/".into(),
        })
        .collect();
    let snapshot = Snapshot::new(entries).unwrap();
    assert!(writer.create(&snapshot).is_err());
    assert!(!path.join(DATA_FILE).exists());
    assert!(!path.join(STAGING_FILE).exists());
}

#[test]
fn confirmed_selection_carries_the_original_directory_without_reopening_its_path() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("chosen");
    let original = root.path().join("original");
    owner_dir(&path);
    let selection = OwnedBookmarkDirectory::open(&path).unwrap();

    fs::rename(&path, &original).unwrap();
    owner_dir(&path);
    let writer = FirstBookmarkWriter::from_confirmed_selection(selection).unwrap();
    let snapshot = sample("Confirmed original");
    assert_eq!(
        writer.create(&snapshot).unwrap(),
        CreateOutcome::CreatedAndSynced,
    );
    let restored = OwnedBookmarkDirectory::open(&original)
        .unwrap()
        .read()
        .unwrap();
    assert_eq!(restored, snapshot);
    assert!(!path.join(DATA_FILE).exists());
}

#[test]
fn write_opt_in_rechecks_the_descriptor_mode_after_read_selection() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("chosen");
    owner_dir(&path);
    let selection = OwnedBookmarkDirectory::open(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o500)).unwrap();
    assert!(FirstBookmarkWriter::from_confirmed_selection(selection).is_err());
    assert!(!path.join(DATA_FILE).exists());
    assert!(!path.join(STAGING_FILE).exists());
}
