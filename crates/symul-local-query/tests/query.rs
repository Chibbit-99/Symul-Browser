use symul_local_query::{MAX_QUERY_TERMS, MAX_QUERY_UNITS, Query, search_text};

#[test]
fn normalizes_unicode_whitespace_in_the_query_but_not_in_source_text() {
    let query = Query::new("\t café\u{2003}menu \n").unwrap();
    let source = "Open CAFÉ menu";
    let hit = search_text(&query, source).first.unwrap();
    assert_eq!(hit.before, "Open ");
    assert_eq!(hit.matched, "CAFÉ menu");
    assert!(search_text(&query, "CAFÉ\tmenu").first.is_none());
    assert!(Query::new("\u{2003}\t ").is_none());
}

#[test]
fn raw_length_and_term_count_are_admission_limits() {
    let exact = "🚀".repeat(MAX_QUERY_UNITS / 2);
    assert!(Query::new(&exact).is_some());
    assert!(Query::new(&format!("{exact}x")).is_none());
    let exact = ["bike"; MAX_QUERY_TERMS].join(" ");
    assert!(Query::new(&exact).is_some());
    assert!(Query::new(&format!("{exact} rack")).is_none());
}
