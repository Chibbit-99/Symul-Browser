use symul_library_model::history_rank::{MAX_RETURNED_VISITS, SearchVisit, VisitId, rank_visits};

fn row(id: u64, address: &str, observations: u32, last_seen_ms: u64) -> SearchVisit<'_> {
    SearchVisit {
        id: VisitId(id),
        search_address: address,
        title: "",
        observations,
        last_seen_ms,
    }
}

#[test]
fn prefix_beats_a_high_weight_interior_or_title_match() {
    let visits = [
        row(3, "elsewhere.test/?lookup=needle", 200, 10),
        SearchVisit {
            title: "Needle",
            ..row(4, "another.test", 300, 10)
        },
        row(2, "Needle.test", 1, 0),
    ];
    assert_eq!(rank_visits(&visits, " NEEdle ", 10, 1), [VisitId(2)]);
}

#[test]
fn symbols_are_literal_and_titles_still_match() {
    let visits = [
        row(1, "site.test/reviewXX", 10, 10),
        SearchVisit {
            title: "Révision_% des tâches",
            ..row(2, "site.test/notes", 1, 10)
        },
    ];
    assert_eq!(rank_visits(&visits, "_%", 10, 8), [VisitId(2)]);
    assert_eq!(rank_visits(&visits, "RÉVISION", 10, 8), [VisitId(2)]);
}

#[test]
fn clocks_extremes_and_stable_ties_cannot_distort_the_ranking() {
    let visits = [
        row(8, "site.test/future", 1, u64::MAX),
        row(3, "site.test/current", 1, 72_000_000),
        row(5, "site.test/very-old", 1, 0),
        row(6, "site.test/frequent", 40, 25_000_000),
    ];
    assert_eq!(
        rank_visits(&visits, "site", 72_000_000, usize::MAX),
        [VisitId(6), VisitId(3), VisitId(8), VisitId(5)]
    );
    assert_eq!(
        rank_visits(&[row(2, "site.test/old", u32::MAX, 0)], "site", u64::MAX, 1),
        [VisitId(2)]
    );
}

#[test]
fn shortlist_enforces_the_cap_and_emits_duplicate_ids_only_once() {
    let mut visits: Vec<_> = (0..256)
        .rev()
        .map(|id| row(id, "site.test", 1, 0))
        .collect();
    visits.push(row(250, "site.test/new", u32::MAX, 100));
    let results = rank_visits(&visits, "site", 100, usize::MAX);
    assert_eq!(results.len(), MAX_RETURNED_VISITS);
    assert_eq!(results.first(), Some(&VisitId(250)));
    assert_eq!(results.last(), Some(&VisitId(126)));
    assert_eq!(
        rank_visits(&[visits[5], visits[256]], "site", 100, 2),
        [VisitId(250)]
    );
}

#[test]
fn blank_queries_and_zero_limits_do_not_enumerate_history() {
    let visits = [row(1, "site.test", 2, 10)];
    assert!(rank_visits(&visits, " \t", 10, 8).is_empty());
    assert!(rank_visits(&visits, "site", 10, 0).is_empty());
}
