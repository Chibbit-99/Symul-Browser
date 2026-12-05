//! Specification-only placeholders for Symul's four native Reader acceptance
//! scenarios. The authoritative steps live in `docs/reader-acceptance.md`.
//!
//! `cargo test --test reader_acceptance` runs the specification pin and reports
//! the four scenarios as ignored with their reasons. Forcing them with
//! `-- --include-ignored` fails with an actionable message: they are pending
//! native Reader work, never silent passes.

const SPEC: &str = include_str!("../docs/reader-acceptance.md");

const SCENARIO_HEADINGS: [&str; 4] = [
    "## Scenario 1: Reopen",
    "## Scenario 2: Restart",
    "## Scenario 3: Reset",
    "## Scenario 4: Private-window isolation",
];

const PLACEHOLDER_NAMES: [&str; 4] = [
    "reopen_keeps_all_four_reader_choices_selected_and_applied",
    "restart_keeps_all_four_reader_choices_selected_and_applied",
    "reset_restores_defaults_that_persist_through_reopen_and_restart",
    "private_window_reader_choices_never_reach_the_normal_profile",
];

fn require_spec(fragment: &str) {
    assert!(
        SPEC.contains(fragment),
        "specification is missing: {fragment}"
    );
}

#[test]
fn specification_document_defines_all_four_scenarios() {
    for fragment in SCENARIO_HEADINGS {
        require_spec(fragment);
    }
    for fragment in PLACEHOLDER_NAMES {
        require_spec(fragment);
    }
}

#[test]
#[ignore = "pending native Reader with live appearance controls; see docs/reader-acceptance.md"]
fn reopen_keeps_all_four_reader_choices_selected_and_applied() {
    panic!("scenario 1 pending native Reader; see docs/reader-acceptance.md");
}

#[test]
#[ignore = "pending same-profile restart persistence; see docs/reader-acceptance.md"]
fn restart_keeps_all_four_reader_choices_selected_and_applied() {
    panic!("scenario 2 pending native Reader; see docs/reader-acceptance.md");
}

#[test]
#[ignore = "pending Reader Reset control; see docs/reader-acceptance.md"]
fn reset_restores_defaults_that_persist_through_reopen_and_restart() {
    panic!("scenario 3 pending native Reader; see docs/reader-acceptance.md");
}

#[test]
#[ignore = "pending private-window copy-once isolation; see docs/reader-acceptance.md"]
fn private_window_reader_choices_never_reach_the_normal_profile() {
    panic!("scenario 4 pending native Reader; see docs/reader-acceptance.md");
}
