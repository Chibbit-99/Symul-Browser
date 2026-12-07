//! An optional tab-search host from one unambiguous fresh main-frame load.
//! Values stored between callbacks are frame tokens, never document URLs.

use cef::*;
use url::Url;

const MAX_TOKEN_BYTES: usize = 256;
const MAX_DOCUMENT_BYTES: usize = 8 * 1024;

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
        self.with_completed_non_post_address(browser, |revision, raw, _| accept_root(revision, raw))
    }

    /// Supplies one transient address for an explicit fresh navigation.
    /// A non-POST entry does not prove the destination is side-effect free.
    pub(super) fn with_plain_page_frame<T>(
        &self,
        browser: &Browser,
        accept: impl FnOnce(u64, &str, Frame) -> Option<T>,
    ) -> Option<T> {
        self.with_completed_non_post_address(browser, |revision, raw, frame| {
            if plain_page_address(raw) {
                accept(revision, raw, frame)
            } else {
                None
            }
        })
    }

    fn with_completed_non_post_address<T>(
        &self,
        browser: &Browser,
        accept: impl FnOnce(u64, &str, Frame) -> Option<T>,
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
        accept(revision, &address, frame)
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
