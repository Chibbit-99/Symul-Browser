//! Exact native site-root and plain page-draft validation.

use url::Url;

pub(super) const MAX_URL_BYTES: usize = 2_048;

pub(super) fn parse(raw: &str) -> Option<Url> {
    let url = exact_http_url(raw)?;
    (url.path() == "/").then_some(url)
}

pub(super) fn plain_page(raw: &str) -> Option<Url> {
    if raw.contains('%') {
        return None;
    }
    exact_http_url(raw)
}

fn exact_http_url(raw: &str) -> Option<Url> {
    if raw.len() > MAX_URL_BYTES
        || raw.contains('\\')
        || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || url.authority().contains('@')
        || url.query().is_some()
        || url.fragment().is_some()
        || url.as_str() != raw
    {
        return None;
    }
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_draft_keeps_exact_port_and_path_without_expanding_site_roots() {
        for raw in [
            "http://127.0.0.1:49123/kp",
            "https://example.test:8443/docs/file.html",
        ] {
            assert_eq!(plain_page(raw).unwrap().as_str(), raw);
            assert!(parse(raw).is_none());
        }
        let root = "http://127.0.0.1:49123/";
        assert_eq!(parse(root).unwrap().as_str(), root);
    }

    #[test]
    fn page_draft_rejects_ambiguous_and_noncanonical_spellings() {
        for raw in [
            "http://name:secret@example.test/kp",
            "https://name@example.test/kp",
            "https://example.test/kp?token=redacted",
            "https://example.test/kp#piece",
            "https://example.test/exact%20name",
            "https://example.test/kp?",
            "https://example.test/kp#",
            "https://example.test:443/kp",
            "https://EXAMPLE.test/kp",
            "https://example.test/docs/../kp",
            "https://example.test/a\\kp",
            " https://example.test/kp",
            "https://example.test/kp\n",
            "https:///example.test/kp",
            "file:///tmp/kp",
        ] {
            assert!(plain_page(raw).is_none(), "{raw:?}");
        }
        let oversized = format!("https://example.test/{}", "p".repeat(MAX_URL_BYTES));
        assert!(plain_page(&oversized).is_none());
    }
}
