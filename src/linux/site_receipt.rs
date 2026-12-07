//! An optional tab-search host from one unambiguous fresh main-frame load.
//! Values stored between callbacks are frame tokens, never document URLs.

use cef::*;
use url::Url;

const MAX_TOKEN_BYTES: usize = 256;
const MAX_DOCUMENT_BYTES: usize = 8 * 1024;
const FIRST_AUTHORITY_COLUMNS: usize = 18;
const LATER_AUTHORITY_COLUMNS: usize = 24;
pub(super) const MAX_IDENTITY_LINES: usize = 4;
const MAX_AUTHORITY_BYTES: usize =
    FIRST_AUTHORITY_COLUMNS + (MAX_IDENTITY_LINES - 1) * LATER_AUTHORITY_COLUMNS;

/// Read-only browser chrome projection. No full URL, credentials or TLS verdict.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PageIdentity {
    protocol: &'static str,
    authority: String,
}

impl PageIdentity {
    pub(super) fn lines(&self) -> impl Iterator<Item = String> + '_ {
        let split = self.authority.len().min(FIRST_AUTHORITY_COLUMNS);
        let (first, rest) = self.authority.split_at(split);
        std::iter::once(format!("{} address: {first}", self.protocol)).chain(
            rest.as_bytes().chunks(LATER_AUTHORITY_COLUMNS).map(|line| {
                // Only a bounded ASCII authority can construct this projection.
                std::str::from_utf8(line)
                    .expect("ASCII authority")
                    .to_owned()
            }),
        )
    }
}

fn page_identity(raw: &str) -> Option<PageIdentity> {
    if raw.len() > MAX_DOCUMENT_BYTES || raw.chars().any(char::is_control) || raw.contains('\\') {
        return None;
    }
    // Examine the original authority; the URL serializer can drop an empty
    // userinfo marker. Percent-encoded authorities are not admitted either.
    let (_, after_scheme) = raw.split_once("://")?;
    let raw_authority = after_scheme.split(['/', '?', '#']).next()?;
    if raw_authority.is_empty() || raw_authority.contains(['@', '%']) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let protocol = match url.scheme() {
        "http" => "HTTP",
        "https" => "HTTPS",
        _ => return None,
    };
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?;
    // Keep the complete canonical ASCII hostname (IDNA is not decoded for UI).
    let authority = url
        .port()
        .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"));
    (!authority.is_empty()
        && authority.len() <= MAX_AUTHORITY_BYTES
        && authority.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':' | b'[' | b']')
        }))
    .then_some(PageIdentity {
        protocol,
        authority,
    })
}

type Token = String;

#[derive(Clone, Default)]
enum Phase {
    #[default]
    Idle,
    Started(Token),
    Committed(Token),
    Unattributed,
}

#[derive(Clone, Default)]
pub(super) struct Receipt {
    phase: Phase,
    confirmed: Option<Token>,
    document_revision: u64,
}

pub(super) enum Event<'a> {
    Begin(&'a Frame, bool),
    Commit(&'a Frame),
    Address(&'a Frame),
    End(&'a Frame, i32),
    Revoke,
}

pub(super) enum Observation {
    Begin(Option<Token>, bool),
    Commit(Option<Token>),
    Address(Option<Token>),
    End(Token, Option<String>),
    Revoke,
    Ignore,
}

pub(super) enum HostUpdate {
    Keep,
    Clear,
    Confirm(String),
}

impl Receipt {
    pub(super) fn same_bookmark_stamp(&self, copied: &Self) -> bool {
        self.document_revision == copied.document_revision && self.confirmed == copied.confirmed
    }

    pub(super) fn matches_current(&self, browser: &Browser) -> bool {
        let current = browser.main_frame().as_ref().and_then(token);
        self.matches_token(current.as_ref())
    }

    fn matches_token(&self, current: Option<&Token>) -> bool {
        self.confirmed
            .as_ref()
            .is_some_and(|value| current == Some(value))
    }

    /// Supplies only a transient address to the bulk review's exact-root validator.
    /// A completion receipt and its live entry are required; no method is inferred.
    pub(super) fn with_bulk_address<T>(
        &self,
        browser: &Browser,
        accept_root: impl FnOnce(u64, &str) -> Option<T>,
    ) -> Option<T> {
        self.with_completed_non_post_address(browser, accept_root)
    }

    /// Supplies one transient address for an explicit fresh navigation.
    /// A non-POST entry does not prove the destination is side-effect free.
    pub(super) fn with_plain_page_address<T>(
        &self,
        browser: &Browser,
        accept: impl FnOnce(u64, &str) -> Option<T>,
    ) -> Option<T> {
        self.with_completed_non_post_address(browser, |revision, raw| {
            if plain_page_address(raw) {
                accept(revision, raw)
            } else {
                None
            }
        })
    }

    /// Exposes only formatted identity for this settled, non-POST live entry.
    /// The same receipt also governs cases where navigation replay is allowed,
    /// but this path has no navigation, fetch, permissions or TLS assertion.
    pub(super) fn with_page_identity<T>(
        &self,
        browser: &Browser,
        accept: impl FnOnce(u64, PageIdentity) -> Option<T>,
    ) -> Option<T> {
        self.with_completed_non_post_address(browser, |revision, uri| {
            accept(revision, page_identity(uri)?)
        })
    }

    fn with_completed_non_post_address<T>(
        &self,
        browser: &Browser,
        accept: impl FnOnce(u64, &str) -> Option<T>,
    ) -> Option<T> {
        if currently_on(ThreadId::UI) == 0 || browser.is_valid() == 0 || browser.is_loading() != 0 {
            return None;
        }
        let frame = browser.main_frame()?;
        let frame_token = token(&frame)?;
        let revision = self.bulk_revision(Some(&frame_token))?;
        let visible = browser.host()?.visible_navigation_entry()?;
        if visible.is_valid() == 0
            || visible.has_post_data() != 0
            || visible.completion_time().val <= 0
            || !successful_status(visible.http_status_code())
        {
            return None;
        }
        let address = checked_string(&frame.url(), MAX_DOCUMENT_BYTES)?;
        if checked_string(&visible.url(), MAX_DOCUMENT_BYTES)? != address {
            return None;
        }
        accept(revision, &address)
    }

    fn bulk_revision(&self, current: Option<&Token>) -> Option<u64> {
        let revision = self.document_revision;
        (revision != 0 && revision != u64::MAX && self.matches_token(current)).then_some(revision)
    }

    pub(super) fn observe(&mut self, observed: Observation) -> HostUpdate {
        // Tabs authenticates the native owner before supplying observations.
        // Do not reuse a stamp across reloads, even for the same address, or
        // across history/address changes that happen to keep the same token.
        if !matches!(&observed, Observation::Ignore) {
            self.document_revision = self.document_revision.saturating_add(1);
        }
        match observed {
            Observation::Begin(prior, redirected) => {
                self.confirmed = None;
                self.phase = match (std::mem::take(&mut self.phase), prior, redirected) {
                    (Phase::Idle, Some(token), false) => Phase::Started(token),
                    _ => Phase::Unattributed,
                };
                HostUpdate::Clear
            }
            Observation::Commit(current) => {
                self.confirmed = None;
                self.phase = match (std::mem::take(&mut self.phase), current) {
                    (Phase::Started(prior), Some(token)) if prior != token => {
                        Phase::Committed(token)
                    }
                    _ => Phase::Unattributed,
                };
                HostUpdate::Clear
            }
            Observation::Address(current) => {
                // A normal commit reports its address between start and end.
                // Same-document address changes have no such fresh candidate.
                if let Phase::Committed(token) = &self.phase
                    && current.as_ref() == Some(token)
                {
                    return HostUpdate::Keep;
                }
                self.confirmed = None;
                self.phase = Phase::Idle;
                HostUpdate::Clear
            }
            Observation::End(current, host) => {
                let phase = std::mem::take(&mut self.phase);
                match (phase, host) {
                    (Phase::Committed(token), Some(host)) if token == current => {
                        self.confirmed = Some(current);
                        HostUpdate::Confirm(host)
                    }
                    // Don't index a mismatched or failed completion.
                    _ => HostUpdate::Keep,
                }
            }
            Observation::Revoke => {
                self.confirmed = None;
                self.phase = Phase::Idle;
                HostUpdate::Clear
            }
            Observation::Ignore => HostUpdate::Keep,
        }
    }
}

impl Event<'_> {
    pub(super) fn read(self, browser: &Browser) -> Observation {
        match self {
            Self::Begin(frame, redirected) => {
                Observation::Begin(current_token(browser, frame), redirected)
            }
            Self::Commit(frame) => Observation::Commit(current_token(browser, frame)),
            Self::Address(frame) => Observation::Address(current_token(browser, frame)),
            Self::End(frame, status) => {
                let Some(token) = current_token(browser, frame) else {
                    return Observation::Ignore;
                };
                let host = if successful_status(status) {
                    end_host(browser, frame, status)
                } else {
                    None
                };
                Observation::End(token, host)
            }
            Self::Revoke => Observation::Revoke,
        }
    }
}

fn checked_string(raw: &CefStringUserfree, max: usize) -> Option<String> {
    let data: Option<&sys::_cef_string_utf16_t> = raw.into();
    let data = data?;
    if data.length == 0 || data.length > max {
        return None;
    }
    let value = CefString::from(raw).to_string();
    (value.len() <= max).then_some(value)
}

fn token(frame: &Frame) -> Option<Token> {
    if frame.is_valid() == 0 || frame.is_main() == 0 {
        return None;
    }
    checked_string(&frame.identifier(), MAX_TOKEN_BYTES)
}

fn current_token(browser: &Browser, reported: &Frame) -> Option<Token> {
    let seen = token(reported)?;
    let current = token(&browser.main_frame()?)?;
    (seen == current).then_some(current)
}

fn successful_status(status: i32) -> bool {
    (200..300).contains(&status) && !matches!(status, 204 | 205)
}

fn end_host(browser: &Browser, frame: &Frame, status: i32) -> Option<String> {
    let entry = browser.host()?.visible_navigation_entry()?;
    if entry.is_valid() == 0 || entry.http_status_code() != status {
        return None;
    }
    let end_url = checked_string(&frame.url(), MAX_DOCUMENT_BYTES)?;
    let current_url = checked_string(&browser.main_frame()?.url(), MAX_DOCUMENT_BYTES)?;
    let visible_url = checked_string(&entry.url(), MAX_DOCUMENT_BYTES)?;
    if end_url != current_url || end_url != visible_url {
        return None;
    }
    host_only(&end_url)
}

fn host_only(address: &str) -> Option<String> {
    if address.len() > MAX_DOCUMENT_BYTES || address.chars().any(char::is_control) {
        return None;
    }
    let parsed = Url::parse(address).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.authority().contains('@')
        || parsed.as_str() != address
    {
        return None;
    }
    let host = parsed.host_str()?;
    (host.is_ascii() && host.len() <= 254).then(|| host.to_owned())
}

fn plain_page_address(raw: &str) -> bool {
    // Reject rather than rewrite encoded, queried or fragmented addresses.
    raw.len() <= 2_048
        && !raw.contains(['%', '\\'])
        && !raw.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        && host_only(raw).is_some()
        && Url::parse(raw).is_ok_and(|url| url.query().is_none() && url.fragment().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_address_keeps_exact_plain_urls_and_rejects_ambiguous_inputs() {
        for raw in ["http://localhost:8123/article", "https://example.test/a-b"] {
            assert!(plain_page_address(raw));
        }
        for raw in [
            "https://example.test/story?",
            "https://example.test/story?secret=synthetic",
            "https://example.test/story#",
            "https://example.test/story#place",
            "https://example.test/%61",
            "https://example.test/%0d%0a",
            "https://example.test/a\\b",
            "https://example.test/a b",
            "https://reader@example.test/story",
            "https://@example.test/story",
            "https://EXAMPLE.test/story",
            "https://example.test:443/story",
            "https://example.test",
            "file:///tmp/synthetic",
            "about:blank",
        ] {
            assert!(!plain_page_address(raw), "{raw}");
        }
        let overlong = format!("https://example.test/{}", "x".repeat(2_049));
        assert!(!plain_page_address(&overlong));
    }

    fn prior(token: &str) -> Option<Token> {
        Some(token.into())
    }

    #[test]
    fn bulk_stamps_are_replaced_even_when_a_new_load_confirms_the_same_host() {
        let mut receipt = Receipt::default();
        let old = prior("from");
        let first = prior("first");
        let second = prior("second");
        begin(&mut receipt, old, first.clone());
        receipt.observe(Observation::End("first".into(), prior("host.test")));
        let stamp = receipt.bulk_revision(first.as_ref()).unwrap();

        receipt.observe(Observation::Ignore);
        assert_eq!(receipt.bulk_revision(first.as_ref()), Some(stamp));

        begin(&mut receipt, first.clone(), second.clone());
        assert_eq!(receipt.bulk_revision(first.as_ref()), None);
        receipt.observe(Observation::End("second".into(), prior("host.test")));
        let fresh = receipt.bulk_revision(second.as_ref()).unwrap();
        assert!(fresh > stamp);

        // This is an observed same-frame address change, not proof of a new load.
        receipt.observe(Observation::Address(second.clone()));
        assert_eq!(receipt.bulk_revision(second.as_ref()), None);
        receipt.observe(Observation::Address(second.clone()));
        assert_eq!(receipt.bulk_revision(second.as_ref()), None);
    }

    #[test]
    fn exhausted_bulk_stamps_leave_existing_site_receipts_unchanged() {
        let mut receipt = Receipt {
            document_revision: u64::MAX - 1,
            ..Receipt::default()
        };
        let current = prior("confirmed");
        begin(&mut receipt, prior("old"), current.clone());
        receipt.observe(Observation::End("confirmed".into(), prior("host.test")));
        assert!(receipt.matches_token(current.as_ref()));
        assert_eq!(receipt.bulk_revision(current.as_ref()), None);
    }

    fn begin(receipt: &mut Receipt, old: Option<Token>, new: Option<Token>) {
        assert!(matches!(
            receipt.observe(Observation::Begin(old, false)),
            HostUpdate::Clear
        ));
        assert!(matches!(
            receipt.observe(Observation::Commit(new)),
            HostUpdate::Clear
        ));
    }

    #[test]
    fn explicit_site_capture_requires_the_same_still_confirmed_frame() {
        let old = "old".to_string();
        let visible = "visible".to_string();
        for revoke in [
            Observation::Begin(Some(visible.clone()), false),
            Observation::Address(Some(visible.clone())),
            Observation::Revoke,
        ] {
            let mut receipt = Receipt::default();
            begin(&mut receipt, Some(old.clone()), Some(visible.clone()));
            assert!(!receipt.matches_token(Some(&visible)));
            receipt.observe(Observation::End(visible.clone(), prior("host.test")));
            assert!(receipt.matches_token(Some(&visible)));
            assert!(!receipt.matches_token(Some(&old)));
            receipt.observe(revoke);
            receipt.observe(Observation::End(visible.clone(), prior("host.test")));
            assert!(!receipt.matches_token(Some(&visible)));
        }
    }

    #[test]
    fn only_a_distinct_current_frame_can_index_a_confirmed_host() {
        for old in [None, prior("result-frame")] {
            let mut receipt = Receipt::default();
            begin(&mut receipt, old, prior("result-frame"));
            assert!(matches!(
                receipt.observe(Observation::End("result-frame".into(), prior("host.test"))),
                HostUpdate::Keep
            ));
        }

        let mut receipt = Receipt::default();
        begin(&mut receipt, prior("old-frame"), prior("new-frame"));
        assert!(matches!(
            receipt.observe(Observation::Address(prior("new-frame"))),
            HostUpdate::Keep
        ));
        assert!(matches!(
            receipt.observe(Observation::Ignore), // Stale callback does not match the current frame.
            HostUpdate::Keep
        ));
        assert!(matches!(
            receipt.observe(Observation::End("new-frame".into(), prior("host.test"))),
            HostUpdate::Confirm(host) if host == "host.test"
        ));
        assert!(matches!(
            receipt.observe(Observation::Address(prior("new-frame"))),
            HostUpdate::Clear
        ));
    }

    #[test]
    fn stale_ambiguous_and_failed_completions_cannot_grant_a_site() {
        for revoked in [
            Observation::Revoke,
            Observation::Begin(prior("new"), false),
            Observation::End("new".into(), None),
            Observation::End("unrelated".into(), prior("other.test")),
        ] {
            let mut receipt = Receipt::default();
            begin(&mut receipt, prior("old"), prior("new"));
            assert!(!matches!(receipt.observe(revoked), HostUpdate::Confirm(_)));
            assert!(matches!(
                receipt.observe(Observation::End("new".into(), prior("host.test"))),
                HostUpdate::Keep
            ));
        }

        let mut receipt = Receipt::default();
        let _ = receipt.observe(Observation::Begin(prior("old"), false));
        let _ = receipt.observe(Observation::Begin(prior("old"), true));
        let _ = receipt.observe(Observation::Commit(prior("new")));
        assert!(matches!(
            receipt.observe(Observation::End("new".into(), prior("host.test"))),
            HostUpdate::Keep
        ));
    }

    #[test]
    fn accepts_successful_web_documents_and_extracts_only_the_host() {
        assert_eq!(
            host_only("http://localhost:8765/a?secret=1#only-here").as_deref(),
            Some("localhost")
        );
        assert_eq!(
            host_only("https://[2001:db8::1]:2222/a").as_deref(),
            Some("[2001:db8::1]")
        );
        for address in [
            "data:text/html,Start",
            "chrome-error://chromewebdata/",
            "https://me:password@www.example.test/a",
            "https://@www.example.test/a",
            "https://host.test/control\n",
        ] {
            assert!(host_only(address).is_none());
        }
        for status in [0, -3, 204, 205, 404, 500] {
            assert!(!successful_status(status));
        }
        assert!(successful_status(200));
    }
}

// Projection tests operate on caller-supplied representations, not browser state.
#[cfg(test)]
mod page_identity_tests {
    use super::*;

    #[test]
    fn reports_only_protocol_canonical_host_and_nondefault_port() {
        for (url, line) in [
            (
                "http://Example.test:80/path?secret=x#hidden",
                "HTTP address: example.test",
            ),
            (
                "https://EXAMPLE.test:443/path?secret=x#hidden",
                "HTTPS address: example.test",
            ),
            (
                "https://example.test:8443/path",
                "HTTPS address: example.test:8443",
            ),
            ("http://[::1]:8000/ignored", "HTTP address: [::1]:8000"),
        ] {
            let identity = page_identity(url).unwrap();
            assert_eq!(identity.lines().collect::<Vec<_>>(), [line]);
        }
    }

    #[test]
    fn rejects_undeclared_and_encoded_authorities() {
        for url in [
            "http://name:secret@example.test/",
            "https://@example.test/",
            "https://%61@example.test/",
            "https://%65xample.test/",
            "https://example.test\\@other.test/",
            "https:///example.test/",
            "https://example.test/\nsecret",
            "chrome-error://chromewebdata/",
            "data:text/html,hi",
            "file:///tmp/local",
        ] {
            assert!(page_identity(url).is_none(), "{url}");
        }
    }

    #[test]
    fn wraps_without_dropping_or_revealing_any_extra_address_bytes() {
        let host = format!("{}.{}.example.test", "a".repeat(38), "b".repeat(27));
        let info = page_identity(&format!("https://{host}:8443/hidden")).unwrap();
        let lines = info.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), MAX_IDENTITY_LINES);
        assert_eq!(
            lines[0].strip_prefix("HTTPS address: ").unwrap().len(),
            FIRST_AUTHORITY_COLUMNS
        );
        assert!(
            lines[1..]
                .iter()
                .all(|line| line.len() <= LATER_AUTHORITY_COLUMNS)
        );
        assert_eq!(lines.join(""), format!("HTTPS address: {host}:8443"));
        let too_long = format!(
            "https://{}.{}.example.test/",
            "a".repeat(55),
            "b".repeat(55)
        );
        assert!(page_identity(&too_long).is_none());
    }
}
