use symul_local_query::{
    Label, LabelHit, MAX_LABEL_RESULTS, MAX_LABEL_ROWS, MAX_LABEL_UNITS, MatchClass, Query,
    rank_labels,
};

fn label(id: u64, text: &str) -> Label<'_> {
    Label { id, text }
}

#[test]
fn bounded_results_prefer_exact_then_prefix_then_terms_with_stable_ties() {
    let q = Query::new("café menu").unwrap();
    let items = [
        label(10, "Menu for Café"),
        label(20, "Café Menu: Weekend"),
        label(21, "CAFÉ MENU: DAILY"),
        label(30, " Café\t Menu "),
        label(11, "Café"),
    ];
    let result = rank_labels(&q, &items, 3);
    assert_eq!(
        result.hits,
        [
            LabelHit {
                id: 30,
                class: MatchClass::Exact,
            },
            LabelHit {
                id: 20,
                class: MatchClass::Prefix,
            },
            LabelHit {
                id: 21,
                class: MatchClass::Prefix,
            },
        ]
    );
    assert!(result.results_clipped);
    assert!(!result.rows_clipped);
}

#[test]
fn input_budget_and_opaque_ids_prevent_unbounded_or_conflicting_results() {
    let q = Query::new("needle").unwrap();
    let oversized = format!("needle {}", "🚀".repeat(MAX_LABEL_UNITS));
    let mut items = vec![label(0, "unrelated"); MAX_LABEL_ROWS + 1];
    items[1] = label(1, &oversized);
    items[2] = label(1, "needle");
    items[3] = label(0, "needle");
    items[4] = label(2, "needle in range");
    items[MAX_LABEL_ROWS] = label(3, "needle");
    let result = rank_labels(&q, &items, 2);
    assert_eq!(result.examined, MAX_LABEL_ROWS);
    assert_eq!(result.skipped_oversize, 1);
    assert!(result.rows_clipped);
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].id, 2);
}

#[test]
fn the_caller_cannot_raise_the_global_result_cap() {
    let q = Query::new("draft").unwrap();
    let max = u64::try_from(MAX_LABEL_RESULTS).unwrap();
    let items: Vec<_> = (0..=max).map(|id| label(id, "Draft")).collect();
    let result = rank_labels(&q, &items, usize::MAX);
    assert_eq!(result.hits.len(), MAX_LABEL_RESULTS);
    assert_eq!(result.hits.last().unwrap().id, max - 1);
    assert!(result.results_clipped);

    let empty = rank_labels(&q, &items, 0);
    assert!(empty.hits.is_empty() && empty.results_clipped);
}
