use symul_chrome::{
    Chrome, TabId,
    address_suggestions::{AddressSuggestions, Enter, Escape, MAX_ROWS, OpenTab, Step},
};

struct Fixture {
    ids: Vec<TabId>,
    titles: Vec<&'static str>,
    addresses: Vec<&'static str>,
}

impl Fixture {
    fn new(tabs: &[(&'static str, &'static str)]) -> Self {
        let mut chrome = Chrome::default();
        let ids = tabs
            .iter()
            .map(|(title, _)| chrome.open_tab(title).unwrap())
            .collect();
        Self {
            ids,
            titles: tabs.iter().map(|(title, _)| *title).collect(),
            addresses: tabs.iter().map(|(_, address)| *address).collect(),
        }
    }

    fn open(&self) -> Vec<OpenTab<'_>> {
        self.ids
            .iter()
            .zip(&self.titles)
            .zip(&self.addresses)
            .map(|((id, title), address)| OpenTab {
                id: *id,
                title,
                address,
            })
            .collect()
    }

    fn ids(&self, suggestions: &AddressSuggestions) -> Vec<TabId> {
        suggestions.rows().iter().map(|row| row.id()).collect()
    }
}

fn three() -> Fixture {
    Fixture::new(&[
        ("Omni Alpha", "http://127.0.0.1:8000/symul-omni-alpha"),
        ("Omni Bravo", "http://127.0.0.1:8000/symul-omni-bravo"),
        ("Omni Charlie", "http://127.0.0.1:8000/symul-omni-charlie"),
    ])
}

#[test]
fn matches_title_and_address_case_insensitively_in_strip_order() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    assert!(suggestions.observe_input("oMNi", None, &tabs.open()));
    assert_eq!(tabs.ids(&suggestions), tabs.ids);
    assert!(suggestions.observe_input("SYMUL-OMNI-BRAVO", None, &tabs.open()));
    assert_eq!(tabs.ids(&suggestions), [tabs.ids[1]]);
    assert_eq!(suggestions.rows()[0].title(), "Omni Bravo");
    assert_eq!(
        suggestions.rows()[0].address(),
        "http://127.0.0.1:8000/symul-omni-bravo"
    );
    // Every whitespace-separated term must match the title or the address.
    assert!(suggestions.observe_input("charlie 127.0.0.1", None, &tabs.open()));
    assert_eq!(tabs.ids(&suggestions), [tabs.ids[2]]);
    assert!(suggestions.observe_input("charlie bravo", None, &tabs.open()));
    assert!(suggestions.rows().is_empty());
    assert!(!suggestions.is_visible());
}

#[test]
fn exact_visible_address_and_title_precede_terms_without_changing_the_draft() {
    let tabs = Fixture::new(&[
        ("https://example.test/alpha", "https://unrelated.test/"),
        ("Other case", "https://example.test/Alpha"),
        ("First true address", "https://example.test/alpha"),
        ("Second true address", "https://example.test/alpha"),
    ]);
    let mut suggestions = AddressSuggestions::default();
    let raw = "  https://example.test/alpha  ";
    assert!(suggestions.observe_input(raw, None, &tabs.open()));
    assert_eq!(
        tabs.ids(&suggestions),
        [tabs.ids[2], tabs.ids[3], tabs.ids[0], tabs.ids[1]]
    );
    assert_eq!(suggestions.query(), raw);
    assert_eq!(suggestions.selection(), None);
    assert_eq!(suggestions.enter(), Enter::SubmitTyped);
}

#[test]
fn exact_title_promotes_only_matching_tabs_and_keeps_ties_in_strip_order() {
    let tabs = Fixture::new(&[
        ("Archive Ordinary Page", "https://one.test/"),
        ("Ordinary Page", "https://two.test/"),
        ("ordinary PAGE", "https://three.test/"),
        ("Ordinary Page Notes", "https://four.test/"),
    ]);
    let mut suggestions = AddressSuggestions::default();
    assert!(suggestions.observe_input("oRdInArY page", None, &tabs.open()));
    assert_eq!(
        tabs.ids(&suggestions),
        [tabs.ids[1], tabs.ids[2], tabs.ids[0], tabs.ids[3]]
    );
    assert_eq!(suggestions.selection(), None);
    assert!(suggestions.step(Step::Down));
    assert_eq!(suggestions.enter(), Enter::SwitchTo(tabs.ids[1]));
}

#[test]
fn cap_does_not_drop_a_late_exact_match_or_displace_more_than_one_term_row() {
    let tabs = Fixture::new(&[
        ("Notes A", "https://one.test/"),
        ("Notes B", "https://two.test/"),
        ("Notes C", "https://three.test/"),
        ("Notes D", "https://four.test/"),
        ("Notes E", "https://five.test/"),
        ("Notes F", "https://six.test/"),
        ("Notes", "https://seven.test/"),
    ]);
    let mut suggestions = AddressSuggestions::default();
    assert!(suggestions.observe_input("notes", None, &tabs.open()));
    assert_eq!(suggestions.rows().len(), MAX_ROWS);
    assert_eq!(
        tabs.ids(&suggestions),
        [
            tabs.ids[6],
            tabs.ids[0],
            tabs.ids[1],
            tabs.ids[2],
            tabs.ids[3],
            tabs.ids[4],
        ]
    );
}

#[test]
fn excludes_the_active_tab_and_address_less_placeholders() {
    let tabs = Fixture::new(&[
        ("Omni Alpha", "http://127.0.0.1:8000/symul-omni-alpha"),
        ("Start", ""),
        ("Omni Start lookalike", "   "),
        ("Omni Bravo", "http://127.0.0.1:8000/symul-omni-bravo"),
    ]);
    let mut suggestions = AddressSuggestions::default();
    suggestions.observe_input("omni", Some(tabs.ids[3]), &tabs.open());
    assert_eq!(tabs.ids(&suggestions), [tabs.ids[0]]);
    suggestions.observe_input("start", None, &tabs.open());
    assert!(suggestions.rows().is_empty());
    suggestions.observe_input("omni alpha", Some(tabs.ids[0]), &tabs.open());
    assert!(!suggestions.is_visible());
}

#[test]
fn blank_or_oversized_input_never_matches_and_rows_are_capped() {
    let tabs = Fixture::new(&[
        ("Site 1", "https://one.test/"),
        ("Site 2", "https://two.test/"),
        ("Site 3", "https://three.test/"),
        ("Site 4", "https://four.test/"),
        ("Site 5", "https://five.test/"),
        ("Site 6", "https://six.test/"),
        ("Site 7", "https://seven.test/"),
    ]);
    let mut suggestions = AddressSuggestions::default();
    assert!(suggestions.observe_input("   ", None, &tabs.open()));
    assert!(!suggestions.is_visible());
    suggestions.observe_input("site", None, &tabs.open());
    assert_eq!(suggestions.rows().len(), MAX_ROWS);
    assert_eq!(tabs.ids(&suggestions), tabs.ids[..MAX_ROWS]);
    let oversized = format!("site{}", "e".repeat(4_096));
    suggestions.observe_input(&oversized, None, &tabs.open());
    assert!(!suggestions.is_visible());
}

#[test]
fn typing_resets_the_highlight_and_unchanged_text_is_not_an_edit() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    suggestions.observe_input("omni", None, &tabs.open());
    assert!(suggestions.step(Step::Down));
    assert_eq!(suggestions.selection(), Some(0));
    // An unchanged-text notification alone does not clear the highlight.
    assert!(!suggestions.observe_input("omni", None, &tabs.open()));
    assert_eq!(suggestions.selection(), Some(0));
    assert!(suggestions.observe_input("omni ", None, &tabs.open()));
    assert_eq!(suggestions.selection(), None);
    assert_eq!(suggestions.query(), "omni ");
}

#[test]
fn clearing_the_highlight_keeps_the_query_rows_and_normal_enter_escape() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    suggestions.observe_input("omni", None, &tabs.open());
    assert!(suggestions.step(Step::Down));
    assert!(suggestions.clear_highlight());
    assert!(!suggestions.clear_highlight());
    assert!(!suggestions.observe_input("omni", None, &tabs.open()));
    assert!(suggestions.is_visible());
    assert_eq!(suggestions.selection(), None);
    assert_eq!(suggestions.query(), "omni");
    assert_eq!(tabs.ids(&suggestions), tabs.ids);
    assert_eq!(suggestions.enter(), Enter::SubmitTyped);

    suggestions.observe_input("omni ", None, &tabs.open());
    assert!(suggestions.step(Step::Up));
    assert!(suggestions.clear_highlight());
    assert_eq!(suggestions.escape(), Escape::Hidden);
    assert!(!suggestions.clear_highlight());
    assert!(!suggestions.observe_input("omni ", None, &tabs.open()));
    assert_eq!(suggestions.escape(), Escape::Revert);
}

#[test]
fn down_steps_through_rows_and_back_to_the_typed_query() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    suggestions.observe_input("omni", None, &tabs.open());
    let mut seen = Vec::new();
    for _ in 0..5 {
        assert!(suggestions.step(Step::Down));
        seen.push(suggestions.selection());
    }
    assert_eq!(seen, [Some(0), Some(1), Some(2), None, Some(0)]);
    assert_eq!(suggestions.query(), "omni");
}

#[test]
fn up_steps_from_the_last_row_back_to_the_typed_query() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    suggestions.observe_input("omni", None, &tabs.open());
    let mut seen = Vec::new();
    for _ in 0..5 {
        assert!(suggestions.step(Step::Up));
        seen.push(suggestions.selection());
    }
    assert_eq!(seen, [Some(2), Some(1), Some(0), None, Some(2)]);
    // Mixed directions always reach None from either end.
    assert!(suggestions.step(Step::Down));
    assert_eq!(suggestions.selection(), None);
    assert!(suggestions.step(Step::Down));
    assert!(suggestions.step(Step::Up));
    assert_eq!(suggestions.selection(), None);
}

#[test]
fn a_single_row_toggles_between_none_and_zero() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    suggestions.observe_input("bravo", None, &tabs.open());
    assert_eq!(suggestions.rows().len(), 1);
    for (step, expected) in [
        (Step::Down, Some(0)),
        (Step::Down, None),
        (Step::Up, Some(0)),
        (Step::Up, None),
    ] {
        assert!(suggestions.step(step));
        assert_eq!(suggestions.selection(), expected);
    }
}

#[test]
fn stepping_requires_a_visible_list() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    assert!(!suggestions.step(Step::Down));
    suggestions.observe_input("nothing here", None, &tabs.open());
    assert!(!suggestions.step(Step::Up));
    assert_eq!(suggestions.selection(), None);
}

#[test]
fn enter_with_no_highlight_submits_the_typed_text_not_row_zero() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    suggestions.observe_input("omni", None, &tabs.open());
    assert!(suggestions.is_visible());
    assert_eq!(suggestions.enter(), Enter::SubmitTyped);
    assert!(!suggestions.is_visible());
    assert_eq!(suggestions.query(), "omni");
    // Stepping back to None after a highlight also submits the typed text.
    suggestions.observe_input("omni a", None, &tabs.open());
    suggestions.step(Step::Down);
    suggestions.step(Step::Up);
    assert_eq!(suggestions.enter(), Enter::SubmitTyped);
    // With no list at all Enter still belongs to the normal submit path.
    assert_eq!(suggestions.enter(), Enter::SubmitTyped);
}

#[test]
fn enter_with_a_highlight_switches_to_exactly_that_tab_and_hides() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    suggestions.observe_input("omni", Some(tabs.ids[0]), &tabs.open());
    suggestions.step(Step::Down);
    suggestions.step(Step::Down);
    assert_eq!(suggestions.selection(), Some(1));
    assert_eq!(suggestions.enter(), Enter::SwitchTo(tabs.ids[2]));
    assert!(!suggestions.is_visible());
    assert_eq!(suggestions.selection(), None);
    assert_eq!(suggestions.enter(), Enter::SubmitTyped);
}

#[test]
fn escape_hides_first_then_defers_to_the_host_revert() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    suggestions.observe_input("omni", None, &tabs.open());
    suggestions.step(Step::Down);
    assert_eq!(suggestions.escape(), Escape::Hidden);
    assert!(!suggestions.is_visible());
    assert_eq!(suggestions.selection(), None);
    assert_eq!(suggestions.query(), "omni");
    // A caret move after dismissal does not reopen the list.
    assert!(!suggestions.observe_input("omni", None, &tabs.open()));
    assert!(!suggestions.is_visible());
    assert_eq!(suggestions.escape(), Escape::Revert);
    // Typing again reopens it with no highlight.
    suggestions.observe_input("omni b", None, &tabs.open());
    assert!(suggestions.is_visible());
    assert_eq!(suggestions.selection(), None);
}

#[test]
fn pointer_choice_needs_a_visible_row_and_hides_the_list() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    assert_eq!(suggestions.choose(0), None);
    suggestions.observe_input("omni", Some(tabs.ids[1]), &tabs.open());
    assert_eq!(suggestions.choose(2), None);
    assert!(suggestions.is_visible());
    assert_eq!(suggestions.choose(1), Some(tabs.ids[2]));
    assert!(!suggestions.is_visible());
    assert_eq!(suggestions.choose(0), None);
}

#[test]
fn rebase_adopts_host_text_without_showing_a_list() {
    let tabs = three();
    let mut suggestions = AddressSuggestions::default();
    suggestions.observe_input("omni", None, &tabs.open());
    suggestions.rebase("http://127.0.0.1:8000/symul-omni-alpha");
    assert!(!suggestions.is_visible());
    assert!(!suggestions.observe_input(
        "http://127.0.0.1:8000/symul-omni-alpha",
        None,
        &tabs.open()
    ));
    assert!(!suggestions.is_visible());
}
