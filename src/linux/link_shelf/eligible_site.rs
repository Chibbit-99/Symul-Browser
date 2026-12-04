//! Validation only for capturing the exact current native site root.

use url::Url;

pub(super) const MAX_URL_BYTES: usize = 2_048;

pub(super) fn parse(raw: &str) -> Option<Url> {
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
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.as_str() != raw
    {
        return None;
    }
    Some(url)
}
