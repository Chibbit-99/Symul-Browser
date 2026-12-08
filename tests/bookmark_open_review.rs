use symul::{
    bookmark_export::ExportEntry,
    bookmark_preview::open_review::{ReviewConsent, ReviewRefusal, RowAvailability, prepare},
};
use symul_library_model::bookmark_tree::{BookmarkId, EntryId, FolderId, InvalidTree, MAX_ENTRIES};

const NAVIGATION_REVIEW: ReviewConsent = ReviewConsent::ExplicitRegularNavigationReview;

fn link<'a>(
    id: u64,
    parent: Option<u64>,
    order: u32,
    title: &'a str,
    address: &'a str,
) -> ExportEntry<'a> {
    ExportEntry::Link {
        id: BookmarkId(id),
        parent: parent.map(FolderId),
        order,
        title,
        address,
    }
}

#[test]
fn only_separate_regular_consent_produces_any_review() {
    let source = [link(1, None, 0, "Synthetic", "https://example.invalid/")];
    assert!(matches!(
        prepare(ReviewConsent::TitlePreviewOnly, &source),
        Err(ReviewRefusal::ConsentRequired)
    ));
    assert!(matches!(
        prepare(ReviewConsent::Private, &source),
        Err(ReviewRefusal::PrivateScope)
    ));
    assert!(prepare(NAVIGATION_REVIEW, &[]).unwrap().rows().is_empty());
}

#[test]
fn sources_and_targets_share_the_ordered_tree_and_distinct_origins() {
    let a = "https://example.invalid:8443/a?fixture=one#first";
    let b = "https://example.invalid:9443/b?fixture=two#second";
    let ipv6 = "http://[2001:db8::1]:8080/";
    let source = [
        link(2, Some(1), 1, "Same title", b),
        ExportEntry::Folder {
            // Folder and bookmark IDs may overlap across typed namespaces.
            id: FolderId(1),
            parent: None,
            order: 0,
            title: "Bookmark group",
        },
        link(3, None, 1, "IPv6 fixture", ipv6),
        link(1, Some(1), 0, "  Same    title ", a),
    ];
    let review = prepare(NAVIGATION_REVIEW, &source).unwrap();
    let rows = review.rows();
    assert_eq!(
        rows.iter().map(|row| row.id()).collect::<Vec<_>>(),
        [BookmarkId(1), BookmarkId(2), BookmarkId(3)]
    );
    assert_eq!(rows[0].title(), rows[1].title());
    for (row, origin, exact) in [
        (&rows[0], "https://example.invalid:8443", a),
        (&rows[1], "https://example.invalid:9443", b),
        (&rows[2], "http://[2001:db8::1]:8080", ipv6),
    ] {
        assert_eq!(row.availability(), RowAvailability::Ready);
        assert_eq!(row.origin(), Some(origin));
        assert_eq!(review.target_for(row).unwrap().as_str(), exact);
    }
}

#[test]
fn a_row_from_another_review_cannot_resolve_even_when_identical() {
    let source = [link(1, None, 0, "Synthetic", "https://example.invalid/")];
    let left = prepare(NAVIGATION_REVIEW, &source).unwrap();
    let right = prepare(NAVIGATION_REVIEW, &source).unwrap();
    assert_eq!(left.rows()[0].id(), right.rows()[0].id());
    assert!(left.target_for(&right.rows()[0]).is_none());
    assert!(right.target_for(&left.rows()[0]).is_none());
    assert!(left.target_for(&left.rows()[0]).is_some());
}

#[test]
fn all_indistinguishable_rows_are_inert_after_sanitization() {
    let review = prepare(
        NAVIGATION_REVIEW,
        &[
            link(1, None, 0, "Same label", "https://example.invalid/a"),
            link(2, None, 1, "  Same   label", "https://example.invalid/b"),
            link(3, None, 2, "Same label", "https://example.invalid/a"),
            link(
                4,
                None,
                3,
                "https://hidden.invalid/",
                "https://example.invalid/c",
            ),
            link(5, None, 4, "masked@invalid", "https://example.invalid/d"),
            link(6, None, 5, "Other title", "https://example.invalid/e"),
        ],
    )
    .unwrap();
    assert_eq!(review.rows()[3].title(), "Untitled bookmark");
    assert_eq!(review.rows()[4].title(), "Untitled bookmark");
    for row in &review.rows()[..5] {
        assert_eq!(row.origin(), Some("https://example.invalid"));
        assert_eq!(row.availability(), RowAvailability::AmbiguousLabel);
        assert!(review.target_for(row).is_none());
    }
    assert_eq!(review.rows()[5].availability(), RowAvailability::Ready);
}

#[test]
fn unsupported_or_noncanonical_targets_do_not_show_or_resolve() {
    let oversized = format!("https://example.invalid/{}", "x".repeat(2048));
    let long_host = format!(
        "https://{}.{}.{}.{}.invalid/",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(63),
    );
    let cases = [
        "",
        "javascript:alert(1)",
        "file:///synthetic",
        "https://user:fake@example.invalid/",
        "https://@example.invalid/",
        "https://example.invalid/line\nbreak",
        "https://example.invalid/contains space",
        "https://example.invalid\\untrusted.invalid/",
        "https://EXAMPLE.invalid/",
        "https://example.invalid:443/",
        "https://example.invalid/a/../b",
        long_host.as_str(),
        oversized.as_str(),
    ];
    let source: Vec<_> = cases
        .iter()
        .enumerate()
        .map(|(i, address)| link(i as u64 + 1, None, i as u32, "Synthetic", address))
        .collect();
    let review = prepare(NAVIGATION_REVIEW, &source).unwrap();
    assert_eq!(review.rows().len(), cases.len());
    for row in review.rows() {
        assert_eq!(row.origin(), None);
        assert_eq!(row.title(), "Synthetic");
        assert_eq!(row.availability(), RowAvailability::UnsupportedTarget);
        assert!(review.target_for(row).is_none());
    }
}

#[test]
fn entire_tree_is_bounded_and_validated_before_the_32_row_sample() {
    let title = "Synthetic";
    let address = "https://example.invalid/";
    let mut source: Vec<_> = (0..MAX_ENTRIES)
        .rev()
        .map(|i| link(i as u64 + 1, None, i as u32, title, address))
        .collect();
    let review = prepare(NAVIGATION_REVIEW, &source).unwrap();
    assert_eq!(review.rows().len(), 32);
    assert_eq!(review.rows()[0].id(), BookmarkId(1));
    assert_eq!(review.rows()[31].id(), BookmarkId(32));

    source[0] = link(1, None, 255, title, address);
    assert!(matches!(
        prepare(NAVIGATION_REVIEW, &source),
        Err(ReviewRefusal::InvalidTree(InvalidTree::DuplicateId(
            EntryId::Bookmark(BookmarkId(1))
        )))
    ));
    source[0] = link(256, Some(3), 255, title, address);
    assert!(matches!(
        prepare(NAVIGATION_REVIEW, &source),
        Err(ReviewRefusal::InvalidTree(
            InvalidTree::MissingParent { .. }
        ))
    ));
    let long_title = "é".repeat(8_193);
    source[0] = link(256, None, 255, &long_title, address);
    assert!(matches!(
        prepare(NAVIGATION_REVIEW, &source),
        Err(ReviewRefusal::OversizedTitle)
    ));
    source.push(link(257, None, 256, title, address));
    assert!(matches!(
        prepare(NAVIGATION_REVIEW, &source),
        Err(ReviewRefusal::InvalidTree(InvalidTree::TooManyEntries))
    ));
}
