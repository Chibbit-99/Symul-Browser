use symul_library_model::bookmark_candidates::{
    BookmarkId, DuplicateSuggestion, IdentityKey, SavedBookmark, duplicate_suggestions,
};

fn saved(id: u64, identity: Option<u64>, save_order: u64) -> SavedBookmark {
    SavedBookmark {
        id: BookmarkId(id),
        identity: identity.map(IdentityKey),
        save_order,
    }
}

#[test]
fn suggests_only_records_with_an_explicit_shared_identity() {
    let input = [
        saved(1, None, 0),
        saved(2, None, 0),
        saved(3, Some(10), 10),
        saved(4, Some(20), 10),
        saved(5, Some(10), 20),
    ];
    assert_eq!(
        duplicate_suggestions(&input),
        [DuplicateSuggestion {
            keeper: BookmarkId(3),
            other_records: vec![BookmarkId(5)],
        }]
    );
    assert_eq!(input[4].identity, Some(IdentityKey(10)));
}

#[test]
fn orders_groups_and_members_without_using_input_order_or_key_value() {
    let input = [
        saved(7, Some(50), 2),
        saved(11, Some(1), 9),
        saved(3, Some(50), 2),
        saved(9, Some(1), 3),
        saved(6, Some(50), 5),
    ];
    let expected = [
        DuplicateSuggestion {
            keeper: BookmarkId(3),
            other_records: vec![BookmarkId(7), BookmarkId(6)],
        },
        DuplicateSuggestion {
            keeper: BookmarkId(9),
            other_records: vec![BookmarkId(11)],
        },
    ];
    assert_eq!(duplicate_suggestions(&input), expected);
    let reversed = input.into_iter().rev().collect::<Vec<_>>();
    assert_eq!(duplicate_suggestions(&reversed), expected);
}

#[test]
fn replayed_identical_rows_do_not_create_false_duplicates() {
    let record = saved(3, Some(10), 10);
    assert!(duplicate_suggestions(&[record, record]).is_empty());
}

#[test]
fn omits_ambiguous_ids_even_if_one_conflicting_row_reappears() {
    let input = [
        saved(3, Some(10), 10),
        saved(3, Some(20), 10),
        saved(3, Some(10), 10),
        saved(4, Some(10), 20),
        saved(5, Some(20), 20),
        saved(6, Some(20), 30),
    ];
    assert_eq!(
        duplicate_suggestions(&input),
        [DuplicateSuggestion {
            keeper: BookmarkId(5),
            other_records: vec![BookmarkId(6)],
        }]
    );
    assert!(duplicate_suggestions(&[saved(1, Some(2), 0), saved(1, Some(2), 1)]).is_empty());
}
