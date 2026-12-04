#[path = "../src/linux/link_shelf/eligible_site.rs"]
mod eligible_site;

#[test]
fn a_canonical_site_root_is_preserved_byte_for_byte() {
    for input in [
        "https://example.test/",
        "http://localhost:8123/",
        "http://[::1]:8123/",
    ] {
        assert_eq!(eligible_site::parse(input).unwrap().as_str(), input);
    }
}

#[test]
fn new_capture_rejects_urls_requiring_strip_normalize_or_guess() {
    let oversized = format!(
        "https://{}.example/",
        "a".repeat(eligible_site::MAX_URL_BYTES)
    );
    for input in [
        "https://example.test",
        "https://EXAMPLE.test/",
        "https://example.test:443/",
        "https://example.test/path",
        "https://example.test/%2F",
        "https://example.test/./",
        "https://example.test/?token=hidden",
        "https://example.test/?",
        "https://example.test/#token",
        "https://example.test/#",
        "https://viewer:password@example.test/",
        "https://@example.test/",
        "https://example.test/\t",
        "https://example.test/\\",
        "https:///example.test/",
        "file:///path",
        "data:text/plain,offline",
        &oversized,
    ] {
        assert!(eligible_site::parse(input).is_none(), "{input:?}");
    }
}
