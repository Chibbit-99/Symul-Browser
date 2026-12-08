use symul::{
    bookmark_export::{ExportEntry, MAX_FIELD_BYTES, export_bookmarks},
    bookmark_import::{BookmarkImportCandidate, parse_symul_bookmarks},
    bookmark_import_review::{
        AppendReviewError, AppendSummary, BookmarkAppendTarget, review_root_append,
    },
    library_session::BookmarkScope,
};
use symul_library_model::bookmark_tree::{BookmarkId, FolderId, MAX_ENTRIES};

const REGULAR: BookmarkScope = BookmarkScope::Regular;
const ADDRESS: &str = "https://fixture.invalid/Raw?a=1&b=2#Part";

fn folder(id: u64, parent: Option<u64>, order: u32, title: &str) -> ExportEntry<'_> {
    ExportEntry::Folder {
        id: FolderId(id),
        parent: parent.map(FolderId),
        order,
        title,
    }
}

fn link<'a>(id: u64, parent: Option<u64>, order: u32, title: &'a str) -> ExportEntry<'a> {
    ExportEntry::Link {
        id: BookmarkId(id),
        parent: parent.map(FolderId),
        order,
        title,
        address: ADDRESS,
    }
}

fn candidate(rows: &[ExportEntry<'_>]) -> BookmarkImportCandidate {
    let markup = export_bookmarks(REGULAR, rows).unwrap();
    parse_symul_bookmarks(REGULAR, markup.as_bytes()).unwrap()
}

fn target<'a>(rows: &'a [ExportEntry<'a>], limit: usize) -> BookmarkAppendTarget<'a> {
    BookmarkAppendTarget {
        scope: Some(REGULAR),
        row_capacity: Some(limit),
        entries: rows,
    }
}

#[test]
fn append_remaps_overlapping_namespaces_without_changing_existing_rows_or_sibling_order() {
    let existing = [
        // Different ID namespaces may occupy the same number.
        folder(4, None, 9, "Existing root"),
        folder(100, Some(4), u32::MAX, "Child keeps its exact high order"),
        link(12, Some(100), 17, "Unchanged child link"),
        link(4, None, 43, "Existing root link"),
    ];
    let parsed = candidate(&[
        link(2, Some(7), 14, "Incoming nested link"),
        folder(7, None, 13, "Incoming root"),
        folder(3, Some(7), 9, "Incoming empty folder"),
        link(1, None, 21, "Duplicate address not deduplicated"),
    ]);
    let left_before = export_bookmarks(REGULAR, &existing).unwrap();
    let review = review_root_append(&parsed, target(&existing, 8)).unwrap();
    assert_eq!(
        review.summary(),
        AppendSummary {
            previous_entries: 4,
            added_folders: 2,
            added_links: 2
        }
    );
    let result: Vec<_> = review.proposed_entries().collect();
    assert_eq!(
        export_bookmarks(REGULAR, &result[..4]).unwrap(),
        left_before
    );
    assert!(matches!(
        &result[..],
        [
            ExportEntry::Folder {
                id: FolderId(4),
                parent: None,
                order: 9,
                title: "Existing root"
            },
            ExportEntry::Folder {
                id: FolderId(100),
                parent: Some(FolderId(4)),
                order: u32::MAX,
                ..
            },
            ExportEntry::Link {
                id: BookmarkId(12),
                parent: Some(FolderId(100)),
                order: 17,
                ..
            },
            ExportEntry::Link {
                id: BookmarkId(4),
                parent: None,
                order: 43,
                ..
            },
            ExportEntry::Folder {
                id: FolderId(101),
                parent: None,
                order: 44,
                title: "Incoming root"
            },
            ExportEntry::Folder {
                id: FolderId(102),
                parent: Some(FolderId(101)),
                order: 0,
                title: "Incoming empty folder"
            },
            ExportEntry::Link {
                id: BookmarkId(13),
                parent: Some(FolderId(101)),
                order: 1,
                address: ADDRESS,
                ..
            },
            ExportEntry::Link {
                id: BookmarkId(14),
                parent: None,
                order: 45,
                address: ADDRESS,
                ..
            },
        ]
    ));
    // The union satisfies the same tree validator used to produce the file.
    assert!(export_bookmarks(REGULAR, &result).is_ok());
    assert!(review.matches_target_contents(target(&existing, 8)));
}

#[test]
fn equality_compares_supplied_rows_and_bounds_without_attesting_identity() {
    let source = candidate(&[folder(1, None, 0, "Incoming")]);
    let existing = [folder(3, None, 0, "Keep"), link(1, Some(3), 4, "Also keep")];
    let verified = target(&existing, 9);
    let review = review_root_append(&source, verified).unwrap();
    assert!(review.matches_target_contents(verified));
    assert!(!review.matches_target_contents(target(&existing, 10)));
    assert!(!review.matches_target_contents(BookmarkAppendTarget {
        scope: None,
        ..verified
    }));
    let reordered = [existing[1], existing[0]];
    assert!(!review.matches_target_contents(target(&reordered, 9)));
    let edited = [folder(3, None, 0, "Renamed"), existing[1]];
    assert!(!review.matches_target_contents(target(&edited, 9)));
    let moved = [existing[0], link(1, Some(3), 5, "Also keep")];
    assert!(!review.matches_target_contents(target(&moved, 9)));
    let changed = [
        existing[0],
        ExportEntry::Link {
            id: BookmarkId(1),
            parent: Some(FolderId(3)),
            order: 4,
            title: "Also keep",
            address: "https://fixture.invalid/Raw?a=1&b=2#Different",
        },
    ];
    assert!(!review.matches_target_contents(target(&changed, 9)));
}

#[test]
fn no_target_no_capacity_private_and_excess_rows_fail_closed() {
    let source = candidate(&[link(1, None, 0, "One")]);
    let empty = target(&[], 1);
    assert_eq!(
        review_root_append(
            &source,
            BookmarkAppendTarget {
                scope: None,
                ..empty
            }
        )
        .err(),
        Some(AppendReviewError::TargetScopeUnknown)
    );
    assert_eq!(
        review_root_append(
            &source,
            BookmarkAppendTarget {
                scope: Some(BookmarkScope::Private),
                ..empty
            }
        )
        .err(),
        Some(AppendReviewError::PrivateTarget)
    );
    assert_eq!(
        review_root_append(
            &source,
            BookmarkAppendTarget {
                row_capacity: None,
                ..empty
            }
        )
        .err(),
        Some(AppendReviewError::CapacityUnknown)
    );
    assert_eq!(
        review_root_append(&source, target(&[], MAX_ENTRIES + 1)).err(),
        Some(AppendReviewError::InvalidCapacity)
    );
    assert_eq!(
        review_root_append(&source, target(&[], 0)).err(),
        Some(AppendReviewError::CapacityExceeded)
    );

    let rows: Vec<_> = (0..MAX_ENTRIES - 1)
        .map(|position| link(position as u64 + 1, None, position as u32, "Existing"))
        .collect();
    assert!(review_root_append(&source, target(&rows, MAX_ENTRIES)).is_ok());
    assert_eq!(
        review_root_append(&source, target(&rows, MAX_ENTRIES - 1)).err(),
        Some(AppendReviewError::CapacityExceeded)
    );
}

#[test]
fn empty_append_is_valid_at_zero_capacity_and_with_exhausted_target_counters() {
    let empty = candidate(&[]);
    let review = review_root_append(&empty, target(&[], 0)).unwrap();
    assert_eq!(
        review.summary(),
        AppendSummary {
            previous_entries: 0,
            added_folders: 0,
            added_links: 0
        }
    );
    assert_eq!(review.proposed_entries().count(), 0);

    let existing = [
        folder(u64::MAX, None, 9, "Full folder IDs"),
        link(u64::MAX, None, u32::MAX, "Full link IDs"),
    ];
    let review = review_root_append(&empty, target(&existing, 2)).unwrap();
    assert_eq!(review.proposed_entries().count(), 2);
    let incoming = candidate(&[folder(1, None, 0, "No room")]);
    assert_eq!(
        review_root_append(&incoming, target(&existing, 2)).err(),
        Some(AppendReviewError::CapacityExceeded)
    );
}

#[test]
fn namespace_and_root_order_overflow_are_independent_without_renumbering() {
    let add_folder = candidate(&[folder(1, None, 0, "Folder")]);
    let add_link = candidate(&[link(1, None, 0, "Link")]);
    let folder_full = [folder(u64::MAX, None, 0, "Existing")];
    let link_full = [link(u64::MAX, None, 0, "Existing")];

    assert_eq!(
        review_root_append(&add_folder, target(&folder_full, 5)).err(),
        Some(AppendReviewError::FolderIdsExhausted)
    );
    let review = review_root_append(&add_folder, target(&link_full, 5)).unwrap();
    assert!(matches!(
        review.proposed_entries().nth(1),
        Some(ExportEntry::Folder {
            id: FolderId(1),
            ..
        })
    ));
    assert_eq!(
        review_root_append(&add_link, target(&link_full, 5)).err(),
        Some(AppendReviewError::LinkIdsExhausted)
    );
    assert!(review_root_append(&add_link, target(&folder_full, 5)).is_ok());

    let last = [folder(1, None, u32::MAX - 1, "Last available order")];
    let one = review_root_append(&add_link, target(&last, 5)).unwrap();
    assert!(matches!(
        one.proposed_entries().nth(1),
        Some(ExportEntry::Link {
            order: u32::MAX,
            ..
        })
    ));
    let two = candidate(&[folder(1, None, 0, "First"), link(1, None, 1, "Second")]);
    assert_eq!(
        review_root_append(&two, target(&last, 5)).err(),
        Some(AppendReviewError::RootOrderExhausted)
    );
}

#[test]
fn invalid_existing_layout_refuses_the_review_but_opaque_existing_data_is_not_rewritten() {
    let source = candidate(&[link(1, None, 0, "Input")]);
    let too_long = "x".repeat(MAX_FIELD_BYTES + 1);
    for rows in [
        vec![folder(1, Some(99), 0, "Missing parent")],
        vec![
            folder(1, None, 0, "First"),
            folder(1, None, 1, "Duplicate folder ID"),
        ],
        vec![
            folder(1, None, 7, "Same order"),
            link(1, None, 7, "Same order"),
        ],
        vec![folder(1, None, 0, &too_long)],
    ] {
        assert_eq!(
            review_root_append(&source, target(&rows, 3)).err(),
            Some(AppendReviewError::InvalidTarget)
        );
    }

    let rows = [ExportEntry::Link {
        id: BookmarkId(6),
        parent: None,
        order: 9,
        title: "Existing opaque data",
        address: "saved-locally:opaque-fixture",
    }];
    let review = review_root_append(&source, target(&rows, 3)).unwrap();
    assert!(matches!(
        review.proposed_entries().next(),
        Some(ExportEntry::Link {
            id: BookmarkId(6),
            order: 9,
            address: "saved-locally:opaque-fixture",
            ..
        })
    ));
}
