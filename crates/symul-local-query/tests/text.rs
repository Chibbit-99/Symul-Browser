use symul_local_query::{
    MAX_CONTEXT_UNITS, MAX_COUNTED_MATCHES, MAX_TEXT_UNITS, Query, search_text,
};

#[test]
fn original_scalars_are_returned_after_lowercase_expansion_and_final_sigma() {
    let text = "🚀 İSTANBUL, ΟΣ, and CAFÉ";
    let expansion = Query::new("\u{307}stan").unwrap();
    let hit = search_text(&expansion, text).first.unwrap();
    assert_eq!((hit.before, hit.matched), ("🚀 ", "İSTAN"));
    assert_eq!(hit.after, "BUL, ΟΣ, and CAFÉ");
    let sigma = Query::new("ος").unwrap();
    let hit = search_text(&sigma, text).first.unwrap();
    assert_eq!(hit.matched, "ΟΣ");
    assert_eq!(hit.before, "🚀 İSTANBUL, ");
}

#[test]
fn context_never_splits_non_bmp_scalars() {
    let left = format!("{}a", "🚀".repeat(MAX_CONTEXT_UNITS));
    let right = format!("b{}", "🚀".repeat(MAX_CONTEXT_UNITS));
    let text = format!("{left}DATA{right}");
    let query = Query::new("data").unwrap();
    let hit = search_text(&query, &text).first.unwrap();
    assert_eq!(hit.matched, "DATA");
    assert!(hit.before_clipped && hit.after_clipped);
    assert!(hit.before.ends_with('a') && hit.after.starts_with('b'));
    assert_eq!(hit.before.encode_utf16().count(), MAX_CONTEXT_UNITS - 1);
    assert_eq!(hit.after.encode_utf16().count(), MAX_CONTEXT_UNITS - 1);
}

#[test]
fn distinguishes_truncated_no_hit_from_a_complete_negative_search() {
    let query = Query::new("target").unwrap();
    let complete = search_text(&query, "no matches here");
    assert!(!complete.source_clipped && complete.first.is_none());

    let input = format!("{}🚀target", "x".repeat(MAX_TEXT_UNITS - 1));
    let truncated = search_text(&query, &input);
    assert!(truncated.source_clipped && truncated.first.is_none());
}

#[test]
fn a_count_is_marked_capped_only_when_an_additional_match_exists() {
    let query = Query::new("aa").unwrap();
    let at_limit = "aa".repeat(MAX_COUNTED_MATCHES);
    let hit = search_text(&query, &at_limit).first.unwrap();
    assert_eq!(hit.matches, MAX_COUNTED_MATCHES);
    assert!(!hit.count_capped);
    let over = format!("{at_limit}aa");
    let hit = search_text(&query, &over).first.unwrap();
    assert_eq!(hit.matches, MAX_COUNTED_MATCHES);
    assert!(hit.count_capped);
}
