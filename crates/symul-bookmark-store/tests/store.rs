use std::{fs, io, net::TcpListener};

use symul_bookmark_store::{
    DATA_FILE, Error, FORMAT_VERSION, MAX_FILE_BYTES, MAX_TEXT_BYTES, Record, STAGING_FILE,
    Snapshot, Store,
};
use symul_library_model::bookmark_tree::InvalidTree;

fn folder() -> Record {
    Record::Folder {
        id: 7,
        parent: None,
        order: 4,
        title: "Synthetic & \"Sydney\" 📚".into(),
    }
}

fn link(id: u64, order: u32, title: &str, url: &str) -> Record {
    Record::Link {
        id,
        parent: Some(7),
        order,
        title: title.into(),
        url: url.into(),
    }
}

fn example() -> Snapshot {
    // Deliberately not in display order, and IDs do not imply sibling order.
    Snapshot::new(vec![
        link(
            1,
            30,
            "Second — literal %_",
            "https://two.example.test:8443/b?q=2&q=1#B",
        ),
        folder(),
        link(
            9,
            10,
            "First <synthetic>",
            "https://ONE.example.test/a%2Fb?x=%25#A",
        ),
    ])
    .unwrap()
}

fn seed(directory: &std::path::Path) -> (Store, Vec<u8>) {
    let mut store = Store::open(directory).unwrap();
    store.save(example()).unwrap();
    let bytes = fs::read(directory.join(DATA_FILE)).unwrap();
    (store, bytes)
}

fn assert_no_staging(directory: &std::path::Path) {
    assert!(!directory.join(STAGING_FILE).exists());
}

#[test]
fn two_links_reopen_with_exact_urls_titles_folder_and_explicit_order() {
    let directory = tempfile::tempdir().unwrap();
    let (store, _) = seed(directory.path());
    let expected = vec![
        folder(),
        link(
            9,
            10,
            "First <synthetic>",
            "https://ONE.example.test/a%2Fb?x=%25#A",
        ),
        link(
            1,
            30,
            "Second — literal %_",
            "https://two.example.test:8443/b?q=2&q=1#B",
        ),
    ];
    assert_eq!(store.snapshot().records(), expected);
    drop(store);
    let reopened = Store::open(directory.path()).unwrap();
    assert_eq!(reopened.snapshot().records(), expected);
    let document: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.path().join(DATA_FILE)).unwrap()).unwrap();
    assert_eq!(document["version"], FORMAT_VERSION);
    assert_no_staging(directory.path());
}

#[test]
fn opening_missing_data_is_read_only_and_only_explicit_save_creates_a_file() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path()).unwrap();
    assert!(store.snapshot().records().is_empty());
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    store.save(Snapshot::default()).unwrap();
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    assert!(
        Store::open(directory.path())
            .unwrap()
            .snapshot()
            .records()
            .is_empty()
    );
    let missing_directory = directory.path().join("must-not-create");
    assert!(Store::open(&missing_directory).is_err());
    assert!(!missing_directory.exists());
}

#[test]
fn occupied_staging_path_fails_without_touching_good_data_or_foreign_staging() {
    let directory = tempfile::tempdir().unwrap();
    let (mut store, before) = seed(directory.path());
    let staging = directory.path().join(STAGING_FILE);
    fs::write(&staging, b"another writer or interrupted save").unwrap();
    assert!(matches!(store.save(Snapshot::default()), Err(Error::Io(_))));
    assert_eq!(fs::read(directory.path().join(DATA_FILE)).unwrap(), before);
    assert_eq!(
        fs::read(&staging).unwrap(),
        b"another writer or interrupted save"
    );
    assert_eq!(
        Store::open(directory.path()).unwrap().snapshot(),
        &example()
    );
    assert_eq!(store.snapshot(), &example());
}

#[test]
fn unknown_version_is_never_repaired_or_overwritten_including_after_open() {
    let directory = tempfile::tempdir().unwrap();
    let (mut store, _) = seed(directory.path());
    let path = directory.path().join(DATA_FILE);
    let future = b"{\"version\":42,\"future_payload\":{\"keep\":true}}\n";
    fs::write(&path, future).unwrap();
    assert!(matches!(
        Store::open(directory.path()),
        Err(Error::UnsupportedVersion(42))
    ));
    assert!(matches!(
        store.save(Snapshot::default()),
        Err(Error::UnsupportedVersion(42))
    ));
    assert_eq!(fs::read(path).unwrap(), future);
    assert_eq!(store.snapshot(), &example());
    assert_no_staging(directory.path());
}

#[test]
fn malformed_missing_version_invalid_schema_and_oversized_data_are_preserved() {
    let directory = tempfile::tempdir().unwrap();
    let (mut store, _) = seed(directory.path());
    let path = directory.path().join(DATA_FILE);
    let mut cases = vec![
        b"not JSON".to_vec(),
        b"{\"records\":[]}".to_vec(),
        b"{\"version\":1,\"records\":[],\"unrecognized\":true}".to_vec(),
        b"{\"version\":1,\"version\":1,\"records\":[]}".to_vec(),
        b"{\"version\":1,\"records\":[{\"kind\":\"unknown\"}]}".to_vec(),
        b"{\"version\":1,\"records\":[{\"kind\":\"link\",\"id\":1,\"parent\":99,\"order\":0,\"title\":\"Orphan\",\"url\":\"https://orphan.example.test\"}]}".to_vec(),
        b"{\"version\":1,\"records\":[{\"kind\":\"folder\",\"id\":1,\"parent\":null,\"order\":0,\"title\":\"F\",\"unknown\":true}]}".to_vec(),
        b"\xff\xfe".to_vec(),
    ];
    cases.push(vec![b' '; MAX_FILE_BYTES + 1]);
    for bytes in cases {
        fs::write(&path, &bytes).unwrap();
        assert!(Store::open(directory.path()).is_err());
        assert!(store.save(Snapshot::default()).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_no_staging(directory.path());
    }
    assert_eq!(store.snapshot(), &example());
}

#[test]
fn unreadable_data_path_is_not_treated_as_missing_or_overwritten() {
    let directory = tempfile::tempdir().unwrap();
    let (mut store, before) = seed(directory.path());
    let path = directory.path().join(DATA_FILE);
    let backup = directory.path().join("last-good.json");
    fs::rename(&path, &backup).unwrap();
    fs::create_dir(&path).unwrap();
    let sentinel = path.join("keep");
    fs::write(&sentinel, b"must survive").unwrap();
    assert!(Store::open(directory.path()).is_err());
    assert!(store.save(Snapshot::default()).is_err());
    assert!(path.is_dir());
    assert_eq!(fs::read(sentinel).unwrap(), b"must survive");
    assert_eq!(fs::read(&backup).unwrap(), before);
    assert_no_staging(directory.path());
}

#[cfg(unix)]
#[test]
fn permission_denied_data_is_never_overwritten() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let (mut store, before) = seed(directory.path());
    let path = directory.path().join(DATA_FILE);
    let permissions = fs::metadata(&path).unwrap().permissions();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    // Privileged runners may bypass mode bits: the non-file test remains
    // portable, while this test requires a real PermissionDenied observation.
    let denied =
        matches!(fs::read(&path), Err(error) if error.kind() == io::ErrorKind::PermissionDenied);
    let results = if denied {
        Some((
            Store::open(directory.path()),
            store.save(Snapshot::default()),
        ))
    } else {
        None
    };
    fs::set_permissions(&path, permissions).unwrap();
    let Some((opened, saved)) = results else {
        panic!("run permission-denied test as an unprivileged user, not root");
    };
    assert!(
        matches!(opened, Err(Error::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied)
    );
    assert!(
        matches!(saved, Err(Error::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied)
    );
    assert_eq!(fs::read(path).unwrap(), before);
    assert_eq!(store.snapshot(), &example());
    assert_no_staging(directory.path());
}

#[test]
fn stale_handle_cannot_replace_a_newer_successful_save_or_deleted_data() {
    let directory = tempfile::tempdir().unwrap();
    let (mut first, _) = seed(directory.path());
    let mut stale = Store::open(directory.path()).unwrap();
    first.save(Snapshot::default()).unwrap();
    let before = fs::read(directory.path().join(DATA_FILE)).unwrap();
    assert!(matches!(stale.save(example()), Err(Error::ChangedOnDisk)));
    assert_eq!(fs::read(directory.path().join(DATA_FILE)).unwrap(), before);
    fs::remove_file(directory.path().join(DATA_FILE)).unwrap();
    assert!(matches!(first.save(example()), Err(Error::ChangedOnDisk)));
    assert!(!directory.path().join(DATA_FILE).exists());
    assert_no_staging(directory.path());
}

#[test]
fn existing_validator_rejects_duplicate_order_missing_parent_and_cycles() {
    assert!(matches!(
        Snapshot::new(vec![
            folder(),
            link(1, 0, "A", "https://a.example.test"),
            link(2, 0, "B", "https://b.example.test"),
        ]),
        Err(Error::InvalidTree(InvalidTree::DuplicateOrder { .. }))
    ));
    assert!(matches!(
        Snapshot::new(vec![link(1, 0, "A", "https://a.example.test")]),
        Err(Error::InvalidTree(InvalidTree::MissingParent { .. }))
    ));
    assert!(matches!(
        Snapshot::new(vec![Record::Folder {
            id: 7,
            parent: Some(7),
            order: 0,
            title: "Cycle".into(),
        }]),
        Err(Error::InvalidTree(InvalidTree::Cycle))
    ));
    assert!(matches!(
        Snapshot::new(vec![Record::Folder {
            id: 7,
            parent: None,
            order: 0,
            title: "x".repeat(MAX_TEXT_BYTES + 1),
        }]),
        Err(Error::InvalidData(_))
    ));
}

#[test]
fn loading_exact_loopback_urls_makes_no_connection_and_no_filesystem_changes() {
    let directory = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!(
        "http://{}/must-not-be-fetched?x=1#part",
        listener.local_addr().unwrap()
    );
    let snapshot = Snapshot::new(vec![folder(), link(1, 0, "Inert local URL", &url)]).unwrap();
    let mut store = Store::open(directory.path()).unwrap();
    store.save(snapshot.clone()).unwrap();
    drop(store);
    let before = fs::read(directory.path().join(DATA_FILE)).unwrap();
    for _ in 0..3 {
        assert_eq!(Store::open(directory.path()).unwrap().snapshot(), &snapshot);
    }
    assert!(matches!(listener.accept(), Err(error) if error.kind() == io::ErrorKind::WouldBlock));
    assert_eq!(fs::read(directory.path().join(DATA_FILE)).unwrap(), before);
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn symlinked_data_and_staging_are_refused_without_touching_targets() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let (mut store, before) = seed(directory.path());
    let target = directory.path().join("untouched.json");
    fs::write(&target, &before).unwrap();
    let data = directory.path().join(DATA_FILE);
    fs::remove_file(&data).unwrap();
    symlink(&target, &data).unwrap();
    assert!(Store::open(directory.path()).is_err());
    assert!(store.save(Snapshot::default()).is_err());
    assert_eq!(fs::read(&target).unwrap(), before);
    fs::remove_file(&data).unwrap();
    fs::write(&data, &before).unwrap();
    let staging = directory.path().join(STAGING_FILE);
    symlink(&target, &staging).unwrap();
    assert!(store.save(Snapshot::default()).is_err());
    assert!(
        fs::symlink_metadata(&staging)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(target).unwrap(), before);
    assert_eq!(fs::read(data).unwrap(), before);
}
