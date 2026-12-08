//! Linux-only intake for a single explicit bookmark directory.

pub(super) use symul::bookmark_preview::BookmarkPreview;

#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(target_os = "linux")]
use symul_bookmark_store::{Record, linux_read::OwnedBookmarkDirectory};

#[cfg(target_os = "linux")]
pub(super) fn load_preview(directory: Option<&Path>) -> Option<BookmarkPreview> {
    let directory = directory?;
    let view = match OwnedBookmarkDirectory::open(directory).and_then(|store| store.read()) {
        Ok(snapshot) => BookmarkPreview::from_titles(snapshot.records().iter().filter_map(
            |record| match record {
                Record::Link { title, .. } => Some(title.as_str()),
                Record::Folder { .. } => None,
            },
        )),
        Err(_) => BookmarkPreview::Unavailable,
    };
    Some(view)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    use symul_bookmark_store::{DATA_FILE, STAGING_FILE, Snapshot, Store};

    use super::*;

    #[test]
    fn guarded_startup_reads_once_and_projects_only_ordered_bookmark_titles() {
        let fixture = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        assert!(load_preview(None).is_none());
        assert!(matches!(
            load_preview(Some(&fixture.path().join("missing"))),
            Some(BookmarkPreview::Unavailable)
        ));
        assert!(matches!(
            load_preview(Some(fixture.path())),
            Some(BookmarkPreview::Ready(sample)) if sample.total() == 0 && sample.titles().is_empty()
        ));
        assert!(fs::read_dir(fixture.path()).unwrap().next().is_none());

        let folder = Record::Folder {
            id: 50,
            parent: None,
            order: 0,
            title: "Folder must not appear".into(),
        };
        let rows = (0..40).rev().map(|order| Record::Link {
            id: u64::from(order) + 1,
            parent: Some(50),
            order,
            title: format!("Étiquette {order}"),
            url: "http://example.invalid/private-path?q=secret#fragment".into(),
        });
        let snapshot = Snapshot::new(rows.chain([folder]).collect()).unwrap();
        Store::open(fixture.path()).unwrap().save(snapshot).unwrap();
        let data = fixture.path().join(DATA_FILE);
        fs::set_permissions(&data, fs::Permissions::from_mode(0o600)).unwrap();
        let bytes = fs::read(&data).unwrap();
        let mode = fs::metadata(&data).unwrap().permissions().mode();
        let preview = load_preview(Some(fixture.path())).unwrap();
        let BookmarkPreview::Ready(sample) = preview else {
            panic!("the synthetic bookmark store was not available");
        };
        assert_eq!(sample.total(), 40);
        assert_eq!(
            sample.titles(),
            (0..32)
                .map(|order| format!("Étiquette {order}"))
                .collect::<Vec<_>>()
        );
        assert_eq!(fs::read(&data).unwrap(), bytes);
        assert_eq!(fs::metadata(&data).unwrap().permissions().mode(), mode);
        assert!(!fixture.path().join(STAGING_FILE).exists());

        fs::set_permissions(&data, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            load_preview(Some(fixture.path())),
            Some(BookmarkPreview::Unavailable)
        ));
        fs::set_permissions(&data, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&data, b"synthetic corrupt bookmark fixture").unwrap();
        assert!(matches!(
            load_preview(Some(fixture.path())),
            Some(BookmarkPreview::Unavailable)
        ));
    }
}
