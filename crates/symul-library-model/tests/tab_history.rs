use symul_library_model::tab_history::{
    InvalidQuery, InvalidSnapshot, MAX_POSITIONS, MAX_QUERY_BYTES, MAX_ROWS, MAX_TITLE_BYTES, Scan,
    Snapshot, Visit,
};

fn visit(site: &str, title: &str) -> Option<Visit> {
    Some(Visit::new(site, title).expect("canonical fixture site"))
}

fn snapshot<const N: usize>(rows: [(bool, Option<Visit>); N]) -> Snapshot {
    let mut scan = Scan::default();
    for (index, (current, visit)) in rows.into_iter().enumerate() {
        scan.observe(index, N, current, visit).unwrap();
    }
    scan.finish().unwrap()
}

#[test]
fn scans_exactly_one_current_and_never_exposes_current_or_forward() {
    let history = snapshot([
        (false, visit("one.test", "Older")),
        (false, None),
        (false, visit("two.test", "Latest")),
        (true, visit("current.test", "Current")),
        (false, visit("forward.test", "Forward")),
    ]);
    let rows = history.filter("").unwrap();
    assert_eq!(
        rows.iter().map(|row| row.site()).collect::<Vec<_>>(),
        ["two.test", "one.test"]
    );
    assert!(history.filter("current").unwrap().is_empty());
    assert!(history.filter("forward").unwrap().is_empty());
    assert!(snapshot([(true, None)]).filter("").unwrap().is_empty());
}

#[test]
fn rejects_no_scan_incomplete_gaps_repeats_wrong_totals_and_multiple_current() {
    assert_eq!(Scan::default().finish(), Err(InvalidSnapshot));
    for observations in [
        vec![(0, 2, true)],
        vec![(0, 2, false), (1, 2, false)],
        vec![(0, 3, false), (2, 3, true), (1, 3, true), (2, 3, false)],
        vec![(0, 1, true), (0, 1, true)],
        vec![(0, 2, false), (1, 3, true)],
        vec![(0, 2, true), (1, 2, true)],
        vec![(0, 0, true)],
        vec![(0, MAX_POSITIONS + 1, true)],
    ] {
        let mut scan = Scan::default();
        for (index, total, current) in observations {
            // A structural rejection poisons the scan even if a caller tries
            // to feed otherwise plausible observations afterwards.
            let _ = scan.observe(index, total, current, visit("prior.test", "Fixture"));
        }
        assert_eq!(scan.finish(), Err(InvalidSnapshot));
    }
}

#[test]
fn bounds_scan_and_retains_only_twelve_latest_eligible_visits() {
    let mut scan = Scan::default();
    for index in 0..MAX_POSITIONS {
        let row = (index % 2 == 0)
            .then(|| Visit::new("example.test", &format!("Visit {index}")).unwrap());
        scan.observe(index, MAX_POSITIONS, index == MAX_POSITIONS - 3, row)
            .unwrap();
    }
    let history = scan.finish().unwrap();
    let rows = history.filter("visit").unwrap();
    assert_eq!(rows.len(), MAX_ROWS);
    assert_eq!(rows.first().unwrap().title(), Some("Visit 46"));
    assert_eq!(rows.last().unwrap().title(), Some("Visit 24"));
    assert!(history.filter("Visit 22").unwrap().is_empty());
    assert!(history.filter("Visit 48").unwrap().is_empty());
}

#[test]
fn filters_literal_visible_fields_only_and_preserves_duplicate_display_rows() {
    let history = snapshot([
        (false, visit("museum.test", "Café [Room]")),
        (false, visit("next.test", "CAFÉ Index")),
        (false, visit("museum.test", "Café [Room]")),
        (false, visit("library.test", "Agenda: café")),
        (true, None),
    ]);
    let rows = history.filter("  CAFÉ  ").unwrap();
    assert_eq!(
        rows.iter().map(|row| row.site()).collect::<Vec<_>>(),
        ["library.test", "museum.test", "next.test", "museum.test"]
    );
    let same_label = history.filter("[room]").unwrap();
    assert_eq!(same_label.len(), 2);
    assert_eq!(same_label[0], same_label[1]);
    assert_eq!(history.filter("MUSEUM.TEST").unwrap(), same_label);
    for query in ["museum.test café", ".*", "Cafe"] {
        assert!(history.filter(query).unwrap().is_empty());
    }
}

#[test]
fn never_keeps_suspicious_titles_or_accepts_addresses_as_sites() {
    for site in [
        "https://example.test",
        "example.test/path",
        "example.test?secret",
        "example.test#secret",
        "account@example.test",
        "example.test:8080",
        "EXAMPLE.test",
        "example..test",
        "-example.test",
        "café.test",
        "127.1",
        "0x7f000001",
        "[::1]:8080",
        "[0:0:0:0:0:0:0:1]",
    ] {
        assert_eq!(Visit::new(site, ""), None);
    }
    for site in [
        "localhost",
        "example.test.",
        "xn--caf-dma.test",
        "127.0.0.1",
        "[::1]",
        "[::ffff:c000:280]",
    ] {
        assert_eq!(Visit::new(site, "").unwrap().site(), site);
    }
    for title in [
        "Session https://example.test/reallyprivate?token=key",
        "Agenda: secret data:reallyprivate",
        "only example.test",
        "account@example.test",
        "secret\u{202e}reversed",
        "secret\nline",
        "Session /private",
        "",
    ] {
        let history = snapshot([(false, visit("safe.test", title)), (true, None)]);
        let rows = history.filter("safe.test").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title(), None);
        assert!(history.filter("secret").unwrap().is_empty());
        assert!(history.filter("reallyprivate").unwrap().is_empty());
    }
    assert_eq!(
        Visit::new("safe.test", "  Résumé: Draft  ")
            .unwrap()
            .title(),
        Some("Résumé: Draft")
    );
}

#[test]
fn raw_title_and_query_byte_limits_are_checked_before_trim_and_casefold() {
    let title = "é".repeat(MAX_TITLE_BYTES / 2);
    let history = snapshot([
        (false, visit("normal.test", &title)),
        (false, visit("limit.test", &format!(" {title}"))),
        (true, None),
    ]);
    let query = "É".repeat(MAX_QUERY_BYTES / 2);
    let rows = history.filter(&query).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title(), Some(title.as_str()));
    assert_eq!(history.filter(&format!(" {query}")), Err(InvalidQuery));
    assert_eq!(history.filter("\t"), Err(InvalidQuery));
    assert_eq!(history.filter("m\u{200b}atch"), Err(InvalidQuery));
    assert_eq!(history.filter("   ").unwrap().len(), 2);
}
