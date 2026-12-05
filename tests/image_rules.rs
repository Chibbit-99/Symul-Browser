use symul::image_rules::{ImageDecision, ImageRules, InvalidTopLevel};

#[test]
fn add_duplicate_and_remove_are_exact_and_report_changes() {
    let mut rules = ImageRules::new();
    assert_eq!(
        rules.decision(Some("https://example.test/")),
        ImageDecision::Allow
    );
    assert_eq!(rules.add("HTTP://ExAmPlE.test:8123/path"), Ok(true));
    assert_eq!(rules.add("https://example.test:443/other"), Ok(false));
    assert_eq!(
        rules.decision(Some("https://EXAMPLE.TEST:9000/?q=1")),
        ImageDecision::Block
    );
    assert_eq!(
        rules.decision(Some("http://other.test/")),
        ImageDecision::Allow
    );
    assert_eq!(rules.remove("https://example.test:99/"), Ok(true));
    assert_eq!(rules.remove("http://example.test/"), Ok(false));
    assert_eq!(
        rules.decision(Some("http://example.test/")),
        ImageDecision::Allow
    );
}

#[test]
fn parent_and_subdomain_are_independent_in_both_directions() {
    let mut rules = ImageRules::new();
    assert_eq!(rules.add("https://example.test/"), Ok(true));
    assert_eq!(
        rules.decision(Some("https://child.example.test/")),
        ImageDecision::Allow
    );
    assert_eq!(rules.add("https://child.example.test/"), Ok(true));
    assert_eq!(rules.remove("https://child.example.test/"), Ok(true));
    assert_eq!(
        rules.decision(Some("https://example.test/")),
        ImageDecision::Block
    );
    assert_eq!(
        rules.decision(Some("https://child.example.test/")),
        ImageDecision::Allow
    );
    assert_eq!(rules.remove("https://example.test/"), Ok(true));
    assert_eq!(rules.add("https://child.example.test/"), Ok(true));
    assert_eq!(
        rules.decision(Some("https://example.test/")),
        ImageDecision::Allow
    );
    assert_eq!(
        rules.decision(Some("https://child.example.test/")),
        ImageDecision::Block
    );
}

#[test]
fn cross_origin_frame_does_not_own_the_top_level_decision() {
    let top = "http://127.0.0.1:8123/page";
    let frame_and_image_host = "http://localhost:9123/frame";
    let mut rules = ImageRules::new();
    // The caller supplies the top-level address regardless of frame/image URL.
    assert_eq!(rules.decision(Some(top)), ImageDecision::Allow);
    assert_eq!(rules.add(frame_and_image_host), Ok(true));
    assert_eq!(rules.decision(Some(top)), ImageDecision::Allow);
    assert_eq!(
        rules.decision(Some(frame_and_image_host)),
        ImageDecision::Block
    );
    assert_eq!(rules.add(top), Ok(true));
    assert_eq!(rules.decision(Some(top)), ImageDecision::Block);
    assert_eq!(rules.remove(top), Ok(true));
    assert_eq!(rules.decision(Some(top)), ImageDecision::Allow);
    assert_eq!(
        rules.decision(Some(frame_and_image_host)),
        ImageDecision::Block
    );
}

#[test]
fn missing_and_invalid_context_never_matches_or_changes_rules() {
    let mut rules = ImageRules::new();
    assert_eq!(rules.add("https://example.test/"), Ok(true));
    assert_eq!(rules.decision(None), ImageDecision::Allow);
    for bad in [
        "",
        "example.test",
        "https:example.test",
        "https:///example.test",
        "file:///example.test",
        "data:text/html,example.test",
        "https://example.test:bad/",
        " https://example.test/",
        "https://example.test/\n",
        "https://example.test\\evil.test/",
    ] {
        assert_eq!(rules.decision(Some(bad)), ImageDecision::Allow, "{bad:?}");
        assert_eq!(rules.add(bad), Err(InvalidTopLevel), "{bad:?}");
        assert_eq!(rules.remove(bad), Err(InvalidTopLevel), "{bad:?}");
    }
    assert_eq!(
        rules.decision(Some("https://example.test/")),
        ImageDecision::Block
    );
}

#[test]
fn canonical_dns_and_ip_hosts_share_their_rules() {
    let mut rules = ImageRules::new();
    assert_eq!(rules.add("https://BÜCHER.example./"), Ok(true));
    assert_eq!(rules.add("http://xn--bcher-kva.example:8080/"), Ok(false));
    assert_eq!(
        rules.decision(Some("https://xn--bcher-kva.example/")),
        ImageDecision::Block
    );
    assert_eq!(rules.add("http://[2001:0db8::1]:80/"), Ok(true));
    assert_eq!(
        rules.decision(Some("https://[2001:db8::1]:443/")),
        ImageDecision::Block
    );
    assert_eq!(rules.add("http://127.0.0.1:1/"), Ok(true));
    assert_eq!(
        rules.decision(Some("http://127.0.0.1:2/")),
        ImageDecision::Block
    );
    assert_eq!(
        rules.decision(Some("http://localhost:1/")),
        ImageDecision::Allow
    );
}
