use symul_library_model::bookmark_tree::{
    BookmarkId, BookmarkTree, Entry, EntryId, FolderId, InvalidTree, MAX_DEPTH, MAX_ENTRIES, Row,
};

fn folder(id: u64, parent: Option<u64>, order: u32) -> Entry {
    Entry {
        id: EntryId::Folder(FolderId(id)),
        parent: parent.map(FolderId),
        order,
    }
}

fn bookmark(id: u64, parent: Option<u64>, order: u32) -> Entry {
    Entry {
        id: EntryId::Bookmark(BookmarkId(id)),
        parent: parent.map(FolderId),
        order,
    }
}

fn row(entry: Entry, depth: usize) -> Row {
    Row {
        id: entry.id,
        parent: entry.parent,
        depth,
    }
}

#[test]
fn parents_precede_their_mixed_order_children_and_input_order_is_irrelevant() {
    let before = bookmark(10, None, 3);
    let collection = folder(4, None, 19);
    let recorded = bookmark(11, Some(4), 1);
    let nested = folder(6, Some(4), 2);
    let deeply_saved = bookmark(12, Some(6), 0);
    let after = bookmark(13, Some(4), 5);
    let empty = folder(5, None, 30);

    let mut entries = [
        recorded,
        before,
        after,
        empty,
        deeply_saved,
        collection,
        nested,
    ];
    let tree = BookmarkTree::project(&entries).unwrap();
    assert_eq!(
        tree.rows(),
        [
            row(before, 0),
            row(collection, 0),
            row(recorded, 1),
            row(nested, 1),
            row(deeply_saved, 2),
            row(after, 1),
            row(empty, 0),
        ]
    );
    assert_eq!(
        tree.children(None).unwrap().copied().collect::<Vec<_>>(),
        [row(before, 0), row(collection, 0), row(empty, 0)]
    );
    assert_eq!(
        tree.children(Some(FolderId(4)))
            .unwrap()
            .copied()
            .collect::<Vec<_>>(),
        [row(recorded, 1), row(nested, 1), row(after, 1)]
    );
    entries.reverse();
    assert_eq!(BookmarkTree::project(&entries).unwrap(), tree);
}

#[test]
fn keeps_empty_folders_and_distinguishes_unknown_folders() {
    let empty_root = BookmarkTree::project(&[]).unwrap();
    assert!(empty_root.rows().is_empty());
    assert_eq!(empty_root.children(None).unwrap().count(), 0);

    let tree = BookmarkTree::project(&[folder(1, None, 0), folder(2, Some(1), 0)]).unwrap();
    assert_eq!(tree.rows().len(), 2);
    assert_eq!(tree.children(Some(FolderId(2))).unwrap().count(), 0);
    assert!(tree.children(Some(FolderId(9))).is_none());
}

#[test]
fn rejects_missing_folder_parents_including_a_matching_bookmark_id() {
    assert_eq!(
        BookmarkTree::project(&[bookmark(8, Some(3), 0), bookmark(3, None, 0)]),
        Err(InvalidTree::MissingParent {
            child: EntryId::Bookmark(BookmarkId(8)),
            parent: FolderId(3),
        })
    );
    assert_eq!(
        BookmarkTree::project(&[folder(8, Some(3), 0)]),
        Err(InvalidTree::MissingParent {
            child: EntryId::Folder(FolderId(8)),
            parent: FolderId(3),
        })
    );
}

#[test]
fn rejects_self_links_and_unreachable_cycles_without_returning_valid_roots() {
    assert_eq!(
        BookmarkTree::project(&[folder(1, Some(1), 0)]),
        Err(InvalidTree::Cycle)
    );
    assert_eq!(
        BookmarkTree::project(&[
            folder(9, None, 0),
            folder(2, Some(3), 5),
            folder(3, Some(4), 0),
            bookmark(8, Some(2), 0),
            folder(4, Some(2), 1),
        ]),
        Err(InvalidTree::Cycle)
    );
}

#[test]
fn enforces_id_uniqueness_and_shared_order_only_within_a_parent() {
    let group = folder(1, None, 0);
    let root_bookmark = bookmark(1, None, 7);
    let nested_bookmark = bookmark(2, Some(1), 7);
    assert!(BookmarkTree::project(&[group, root_bookmark, nested_bookmark]).is_ok());
    for entries in [
        [group, folder(1, Some(5), 2)],
        [root_bookmark, bookmark(1, Some(1), 0)],
    ] {
        assert_eq!(
            BookmarkTree::project(&entries),
            Err(InvalidTree::DuplicateId(entries[0].id))
        );
    }
    assert_eq!(
        BookmarkTree::project(&[group, bookmark(6, None, 0)]),
        Err(InvalidTree::DuplicateOrder {
            parent: None,
            order: 0,
        })
    );
    let parent = Some(1);
    assert_eq!(
        BookmarkTree::project(&[group, folder(2, parent, 7), bookmark(2, parent, 7)]),
        Err(InvalidTree::DuplicateOrder {
            parent: parent.map(FolderId),
            order: 7,
        })
    );
}

#[test]
fn exact_input_and_depth_limits_are_supported_and_enforced() {
    let mut entries = (0..MAX_ENTRIES as u32)
        .map(|id| bookmark(u64::from(id), None, id))
        .collect::<Vec<_>>();
    assert_eq!(
        BookmarkTree::project(&entries).unwrap().rows().len(),
        MAX_ENTRIES
    );
    entries.push(entries[0]);
    assert_eq!(
        BookmarkTree::project(&entries),
        Err(InvalidTree::TooManyEntries)
    );

    let mut chain = (0..=MAX_DEPTH as u64)
        .map(|id| folder(id, id.checked_sub(1), 0))
        .collect::<Vec<_>>();
    let tree = BookmarkTree::project(&chain).unwrap();
    assert_eq!(tree.rows().last().unwrap().depth, MAX_DEPTH);
    let over = bookmark(1, Some(MAX_DEPTH as u64), 0);
    chain.push(over);
    assert_eq!(
        BookmarkTree::project(&chain),
        Err(InvalidTree::TooDeep(over.id))
    );
}
