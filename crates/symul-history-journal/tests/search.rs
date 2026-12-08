use symul_history_journal::{
    Error, Journal, MAX_VISITS, Scope,
    read_snapshot::{Snapshot, read_snapshot},
    search::{MAX_QUERY_BYTES, PAGE_SIZE, Search, SearchError},
};

fn scope(byte: u8) -> Scope {
    Scope::new([byte; 16]).unwrap()
}

fn snapshot(owner: Scope, sites: &[&str]) -> Snapshot {
    let mut journal = Journal::empty(owner);
    for site in sites {
        journal.append(owner, site).unwrap();
    }
    read_snapshot(owner, journal.encode(owner).unwrap().as_slice()).unwrap()
}

fn keys<'a>(search: &Search<'a>) -> Vec<(u64, &'a str)> {
    search
        .rows()
        .iter()
        .map(|row| (row.id(), row.site()))
        .collect()
}

#[test]
fn ascii_substring_is_literal_and_repeated_visits_are_not_collapsed() {
    let owner = scope(1);
    let saved = snapshot(
        owner,
        &[
            "notes.example",
            "other.example",
            "notebook-2.example",
            "notes.example",
        ],
    );
    let result = Search::open(&saved, owner, "  NoTe  ").unwrap();
    assert_eq!(result.total(), 3);
    assert_eq!(
        keys(&result),
        vec![
            (4, "notes.example"),
            (3, "notebook-2.example"),
            (1, "notes.example"),
        ]
    );
    for literal in ["%", "_", "*", "note example", "https://notes.example"] {
        let mut empty = Search::open(&saved, owner, literal).unwrap();
        assert_eq!(empty.total(), 0);
        assert!(empty.rows().is_empty());
        assert!(!empty.older());
        assert!(!empty.newer());
    }
}

#[test]
fn pages_preserve_order_and_do_not_wrap_or_borrow_another_search_position() {
    let owner = scope(1);
    let names: Vec<&str> = (0..PAGE_SIZE * 2 + 1)
        .map(|index| {
            if index == 0 {
                "other.example"
            } else {
                "notes.example"
            }
        })
        .collect();
    let saved = snapshot(owner, &names);
    let mut all = Search::open(&saved, owner, "  ").unwrap();
    assert_eq!(all.total(), names.len());
    assert_eq!(all.rows().len(), PAGE_SIZE);
    assert_eq!(all.rows()[0].id(), names.len() as u64);
    assert!(!all.has_newer());
    assert!(!all.newer());
    assert!(all.has_older());
    assert!(all.older());
    assert!(all.has_newer());
    assert_eq!(all.rows().len(), PAGE_SIZE);
    assert_eq!(all.rows()[0].id(), (PAGE_SIZE + 1) as u64);

    // A replacement filter on the same snapshot still starts on page one.
    let mut filtered = Search::open(&saved, owner, "notes").unwrap();
    assert_eq!(filtered.total(), PAGE_SIZE * 2);
    assert!(!filtered.has_newer());
    assert_eq!(filtered.rows()[0].id(), names.len() as u64);
    assert!(filtered.older());
    assert!(!filtered.older());
    assert_eq!(filtered.rows().len(), PAGE_SIZE);

    assert!(all.older());
    assert!(!all.has_older());
    assert!(!all.older());
    assert_eq!(keys(&all), vec![(1, "other.example")]);
    assert!(all.newer());
    assert_eq!(all.rows()[0].id(), (PAGE_SIZE + 1) as u64);
    assert!(all.newer());
    assert!(!all.newer());
}

#[test]
fn wrong_scope_fails_before_a_query_is_examined_and_snapshots_stay_separate() {
    let normal = scope(1);
    let other = scope(2);
    let normal_saved = snapshot(normal, &["normal.example"]);
    let other_saved = snapshot(other, &["other.example"]);
    assert_eq!(
        Search::open(&normal_saved, other, "\n").err(),
        Some(SearchError::Snapshot(Error::WrongScope))
    );
    assert_eq!(
        Search::open(&other_saved, normal, "").err(),
        Some(SearchError::Snapshot(Error::WrongScope))
    );
    let normal_result = Search::open(&normal_saved, normal, "").unwrap();
    let other_result = Search::open(&other_saved, other, "").unwrap();
    assert_eq!(keys(&normal_result), vec![(1, "normal.example")]);
    assert_eq!(keys(&other_result), vec![(1, "other.example")]);
}

#[test]
fn raw_query_bound_and_invalid_input_fail_without_broadening_the_search() {
    let owner = scope(1);
    let label = "a".repeat(63);
    let host = format!("{label}.{label}.{label}.{}", "z".repeat(61));
    assert_eq!(host.len(), MAX_QUERY_BYTES);
    let saved = snapshot(owner, &[host.as_str()]);
    let exact = Search::open(&saved, owner, &host.to_ascii_uppercase()).unwrap();
    assert_eq!(keys(&exact), vec![(1, host.as_str())]);
    let oversized = " ".repeat(MAX_QUERY_BYTES + 1);
    for invalid in ["\n", "\t", "a\0b", "é", oversized.as_str()] {
        assert_eq!(
            Search::open(&saved, owner, invalid).err(),
            Some(SearchError::InvalidQuery)
        );
    }
}

#[test]
fn maximum_journal_pages_exactly_once_and_an_empty_journal_stays_empty() {
    let owner = scope(1);
    let saved = snapshot(owner, &["notes.example"; MAX_VISITS]);
    let mut search = Search::open(&saved, owner, "example").unwrap();
    let mut seen = Vec::new();
    loop {
        assert!(search.rows().len() <= PAGE_SIZE);
        seen.extend(search.rows().iter().map(|row| row.id()));
        if !search.older() {
            break;
        }
    }
    assert_eq!(seen, (1..=MAX_VISITS as u64).rev().collect::<Vec<_>>());

    let blank = snapshot(owner, &[]);
    let mut no_history = Search::open(&blank, owner, "").unwrap();
    assert_eq!(no_history.total(), 0);
    assert!(no_history.rows().is_empty());
    assert!(!no_history.older());
    assert!(!no_history.newer());
}
