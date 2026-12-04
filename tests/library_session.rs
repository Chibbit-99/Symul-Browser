use symul::library_session::{
    BookmarkRefusal, BookmarkSave, BookmarkScope, BookmarkSource, MAX_BOOKMARK_TITLE_BYTES,
    MAX_BOOKMARK_URL_BYTES, MAX_SESSION_BOOKMARKS, SessionBookmarks,
};

fn page<'a>(address: &'a str, title: &'a str) -> BookmarkSource<'a> {
    BookmarkSource::CommittedTopLevel { address, title }
}

#[test]
fn saves_one_normalized_committed_page_and_reuses_its_id_without_mutation() {
    let mut session = SessionBookmarks::new(BookmarkScope::Regular);
    let BookmarkSave::Saved(id) = session
        .save(page(
            "HTTPS://Example.test:443/lesson?q=one#top",
            " Lesson ",
        ))
        .unwrap()
    else {
        panic!("first deliberate save should create a bookmark");
    };
    let original = "https://example.test/lesson?q=one#top";
    assert_eq!(
        session.save(page(original, "Later title")),
        Ok(BookmarkSave::AlreadySaved(id))
    );
    assert_eq!(session.entries().len(), 1);
    let entry = &session.entries()[0];
    assert_eq!(entry.id(), id);
    assert_eq!(entry.address(), original);
    assert_eq!(entry.title(), "Lesson");
}

#[test]
fn does_not_assume_distinct_web_addresses_are_equivalent() {
    let mut session = SessionBookmarks::new(BookmarkScope::Regular);
    let addresses = [
        "https://example.test/path",
        "http://example.test/path",
        "https://example.test:8080/path",
        "https://example.test/path/",
        "https://example.test/path?k=v",
        "https://example.test/path#two",
        "https://www.example.test/path",
    ];
    for address in addresses {
        assert!(matches!(
            session.save(page(address, "Example")),
            Ok(BookmarkSave::Saved(_))
        ));
    }
    let addresses_in_session: Vec<_> = session
        .entries()
        .iter()
        .map(|entry| entry.address())
        .collect();
    assert_eq!(addresses_in_session, addresses);
}

#[test]
fn refusal_does_not_allocate_a_saved_entry_or_consume_its_slot() {
    let mut session = SessionBookmarks::new(BookmarkScope::Regular);
    assert_eq!(
        session.save(BookmarkSource::Unavailable),
        Err(BookmarkRefusal::UnavailablePage)
    );
    for invalid in [
        "",
        "www.example.test",
        "https:///example.test/path",
        "https://",
        "https://exa mple.test",
        "https://example.test\t/",
        "https://example.test/forbidden\\shortcut",
        "file:///tmp/example",
        "about:blank",
        "javascript:void(0)",
        "ws://example.test/",
    ] {
        assert_eq!(
            session.save(page(invalid, "Untrusted")),
            Err(BookmarkRefusal::InvalidAddress)
        );
    }
    for credentialed in [
        "https://reader@example.test/",
        "https://:secret@example.test/",
        "https://@example.test/",
    ] {
        assert_eq!(
            session.save(page(credentialed, "Untrusted")),
            Err(BookmarkRefusal::CredentialedAddress)
        );
    }

    assert!(session.entries().is_empty());
    assert!(matches!(
        session.save(page(
            "https://example.test/?mail=x@y.test",
            "Positive control"
        )),
        Ok(BookmarkSave::Saved(_))
    ));
    assert_eq!(session.entries().len(), 1);
}

#[test]
fn bounds_raw_and_encoded_urls_and_uses_bounded_safe_display_titles() {
    let mut session = SessionBookmarks::new(BookmarkScope::Regular);
    let too_long_raw = format!(
        "https://example.test/{}",
        "x".repeat(MAX_BOOKMARK_URL_BYTES)
    );
    let too_long_encoded = format!("https://example.test/{}", "é".repeat(400));
    assert!(too_long_encoded.len() < MAX_BOOKMARK_URL_BYTES);
    for address in [&too_long_raw, &too_long_encoded] {
        assert_eq!(
            session.save(page(address, "Oversized")),
            Err(BookmarkRefusal::AddressTooLong)
        );
    }
    let raw_title = format!("\u{202e}\0{}", "🌿".repeat(120));
    session
        .save(page("https://example.test/garden", &raw_title))
        .unwrap();
    assert_eq!(
        session.entries()[0].title(),
        "🌿".repeat(MAX_BOOKMARK_TITLE_BYTES / 4)
    );
    let late_title = format!("{}Do not scan this far", " ".repeat(10_000));
    session
        .save(page("https://example.test/empty", &late_title))
        .unwrap();
    assert_eq!(session.entries()[1].title(), "Saved page");
}

#[test]
fn quota_keeps_existing_records_and_still_recognizes_a_repeat() {
    let mut session = SessionBookmarks::new(BookmarkScope::Regular);
    for index in 0..MAX_SESSION_BOOKMARKS {
        let address = format!("https://example.test/item/{index}");
        assert!(matches!(
            session.save(page(&address, "Example")),
            Ok(BookmarkSave::Saved(_))
        ));
    }
    let first_id = session.entries()[0].id();
    assert_eq!(
        session.save(page("https://example.test/item/extra", "Overflow")),
        Err(BookmarkRefusal::SessionLimit)
    );
    assert_eq!(
        session.save(page("https://example.test/item/0", "Not a replacement")),
        Ok(BookmarkSave::AlreadySaved(first_id))
    );
    assert_eq!(session.entries().len(), MAX_SESSION_BOOKMARKS);
    assert_eq!(session.entries()[0].title(), "Example");
}

#[test]
fn private_and_independently_created_sessions_do_not_share_or_restore_entries() {
    let mut normal = SessionBookmarks::new(BookmarkScope::Regular);
    let mut separate = SessionBookmarks::new(BookmarkScope::Regular);
    let mut private = SessionBookmarks::new(BookmarkScope::Private);
    let address = "https://example.test/private-test";
    normal.save(page(address, "Main")).unwrap();
    assert_eq!(
        private.save(page(address, "Private")),
        Err(BookmarkRefusal::PrivateSession)
    );
    assert_eq!(
        private.save(BookmarkSource::Unavailable),
        Err(BookmarkRefusal::PrivateSession)
    );
    assert!(private.entries().is_empty());
    assert!(separate.entries().is_empty());
    separate.save(page(address, "Separate")).unwrap();
    assert_eq!(normal.entries()[0].title(), "Main");
    assert_eq!(separate.entries()[0].title(), "Separate");
    drop(normal);
    assert!(
        SessionBookmarks::new(BookmarkScope::Regular)
            .entries()
            .is_empty()
    );
}
