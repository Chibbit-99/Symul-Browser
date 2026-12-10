//! Linux-only intake for a single explicit bookmark directory.

pub(super) use symul::bookmark_preview::BookmarkPreview;

#[cfg(target_os = "linux")]
use std::{collections::BTreeMap, path::Path};
#[cfg(target_os = "linux")]
use symul::{
    bookmark_export::{ExportEntry, export_bookmarks},
    library_session::BookmarkScope,
};
#[cfg(target_os = "linux")]
use symul_bookmark_store::{Record, Snapshot, linux_read::OwnedBookmarkDirectory};
#[cfg(target_os = "linux")]
use symul_library_model::bookmark_tree::{BookmarkId, FolderId};

#[cfg(target_os = "linux")]
pub(super) fn load_preview(directory: Option<&Path>) -> Option<BookmarkPreview> {
    let directory = directory?;
    let view = match OwnedBookmarkDirectory::open(directory).and_then(|store| store.read()) {
        Ok(snapshot) => project(&snapshot),
        Err(_) => BookmarkPreview::Unavailable,
    };
    Some(view)
}

// Only ordinary primary startup calls this, after one explicit --bookmarks-dir
// read and before initializing the native UI. Do not retain the raw snapshot,
// generated markup, directory, or error details in the preview.
#[cfg(target_os = "linux")]
fn project(snapshot: &Snapshot) -> BookmarkPreview {
    let records = snapshot.records();
    let preview = BookmarkPreview::from_titles(records.iter().filter_map(|record| match record {
        Record::Link { title, .. } => Some(title.as_str()),
        Record::Folder { .. } => None,
    }));
    if records.is_empty() {
        return preview;
    }
    let mut children: BTreeMap<u64, Vec<&str>> = BTreeMap::new();
    for record in records {
        if let Record::Link {
            parent: Some(parent),
            title,
            ..
        } = record
        {
            children.entry(*parent).or_default().push(title.as_str());
        }
    }
    let preview = preview.with_launch_folders(records.iter().filter_map(|record| match record {
        Record::Folder { id, title, .. } => {
            Some((
                title.as_str(),
                children.get(id).map(Vec::as_slice).unwrap_or_default(),
            ))
        }
        Record::Link { .. } => None,
    }));
    let mut folders = 0;
    let entries: Vec<_> = records
        .iter()
        .map(|record| match record {
            Record::Folder {
                id,
                parent,
                order,
                title,
            } => {
                folders += 1;
                ExportEntry::Folder {
                    id: FolderId(*id),
                    parent: parent.map(FolderId),
                    order: *order,
                    title,
                }
            }
            Record::Link {
                id,
                parent,
                order,
                title,
                url,
            } => ExportEntry::Link {
                id: BookmarkId(*id),
                parent: parent.map(FolderId),
                order: *order,
                title,
                address: url,
            },
        })
        .collect();
    match export_bookmarks(BookmarkScope::Regular, &entries) {
        Ok(html) => preview.with_launch_export_size(folders, html.len()),
        Err(_) => preview,
    }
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
                && sample.launch_export_size().is_none()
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
        assert_eq!(sample.total_folders(), 1);
        assert_eq!(sample.folders()[0].name(), "Folder must not appear");
        assert_eq!(sample.folders()[0].total(), 40);
        assert_eq!(sample.folders()[0].titles(), sample.titles());
        let export_size = sample.launch_export_size().unwrap();
        assert_eq!(export_size.folders, 1);
        assert_eq!(export_size.links, 40);
        assert!(export_size.html_bytes > 40 * "Étiquette".len());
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

    #[test]
    fn launch_summary_matches_exact_export_bytes_and_hides_unsupported_sizes() {
        let folder = Record::Folder {
            id: 1,
            parent: None,
            order: 0,
            title: "Fish & Chips".into(),
        };
        let link = |url: &str| Record::Link {
            id: 2,
            parent: Some(1),
            order: 0,
            title: "Café".into(),
            url: url.into(),
        };
        let source = "https://example.invalid/a?q=1&x=2";
        let tree = Snapshot::new(vec![folder.clone(), link(source)]).unwrap();
        let BookmarkPreview::Ready(sample) = project(&tree) else {
            panic!("expected the synthetic title sample");
        };
        let html = export_bookmarks(
            BookmarkScope::Regular,
            &[
                ExportEntry::Folder {
                    id: FolderId(1),
                    parent: None,
                    order: 0,
                    title: "Fish & Chips",
                },
                ExportEntry::Link {
                    id: BookmarkId(2),
                    parent: Some(FolderId(1)),
                    order: 0,
                    title: "Café",
                    address: source,
                },
            ],
        )
        .unwrap();
        let summary = sample.launch_export_size().unwrap();
        assert_eq!(
            (summary.folders, summary.links, summary.html_bytes),
            (1, 1, html.len())
        );
        assert_eq!(sample.titles(), ["Café"]);

        for address in ["https://user:secret@example.invalid/", "file:///outside"] {
            let unsupported = Snapshot::new(vec![folder.clone(), link(address)]).unwrap();
            let BookmarkPreview::Ready(sample) = project(&unsupported) else {
                panic!("export refusal must not hide safe titles");
            };
            assert_eq!(sample.titles(), ["Café"]);
            assert!(sample.launch_export_size().is_none());
        }

        let BookmarkPreview::Ready(sample) = project(&Snapshot::new(vec![folder]).unwrap()) else {
            panic!("expected a folder-only preview");
        };
        assert!(sample.titles().is_empty());
        assert_eq!(sample.launch_export_size().unwrap().folders, 1);
    }
}
