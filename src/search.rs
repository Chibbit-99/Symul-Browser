//! Dormant model for deliberate, window-local web search. No I/O or browser
//! integration; editing never produces a destination.

use url::Url;

const MAX_QUERY_BYTES: usize = 512;
const MAX_DESTINATION_BYTES: usize = 2_048;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchProvider {
    DuckDuckGo,
    Brave,
}

impl SearchProvider {
    fn endpoint(self) -> &'static str {
        // Candidate routes documented by their providers. Do not add source
        // or referral fields or accept an endpoint supplied by the caller.
        match self {
            Self::DuckDuckGo => "https://duckduckgo.com/",
            Self::Brave => "https://search.brave.com/search",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchError {
    SelectProvider,
    EmptyQuery,
    ControlCharacter,
    QueryTooLong,
    DestinationTooLong,
    InvalidEndpoint,
}

/// A prepared URL, never a network request. Do not log its contents.
pub struct SearchSubmission {
    provider: SearchProvider,
    destination: Url,
}

impl SearchSubmission {
    pub fn provider(&self) -> SearchProvider {
        self.provider
    }

    pub fn into_url(self) -> Url {
        self.destination
    }
}

/// Intended for one window. There is no default provider and no persistence.
#[derive(Default)]
pub struct WebSearchDraft {
    provider: Option<SearchProvider>,
    query: Option<Result<String, SearchError>>,
}

impl WebSearchDraft {
    pub fn choose_provider(&mut self, provider: SearchProvider) {
        self.provider = Some(provider);
    }

    /// Keep only a bounded, validated copy. An invalid edit invalidates the
    /// old query rather than leaving it eligible for a later submission.
    pub fn set_query(&mut self, input: &str) {
        self.query = Some(validated_query(input).map(str::to_owned));
    }

    pub fn clear_query(&mut self) {
        self.query = None;
    }

    pub fn can_submit(&self) -> bool {
        self.provider.is_some() && self.query.as_ref().is_some_and(Result::is_ok)
    }

    /// Call only from an explicit Search action. The UI owns one-shot gesture
    /// handling and live navigation; this model never performs either.
    pub fn submit(&self) -> Result<SearchSubmission, SearchError> {
        let provider = self.provider.ok_or(SearchError::SelectProvider)?;
        let query = self
            .query
            .as_ref()
            .ok_or(SearchError::EmptyQuery)?
            .as_deref()
            .map_err(|error| *error)?;
        let mut destination =
            Url::parse(provider.endpoint()).map_err(|_| SearchError::InvalidEndpoint)?;
        destination.query_pairs_mut().append_pair("q", query);
        if destination.as_str().len() > MAX_DESTINATION_BYTES {
            return Err(SearchError::DestinationTooLong);
        }
        Ok(SearchSubmission {
            provider,
            destination,
        })
    }
}

fn validated_query(input: &str) -> Result<&str, SearchError> {
    // Reject before trimming. A pasted newline or tab must not be silently
    // discarded even at either end, and whitespace cannot evade the cap.
    if input.len() > MAX_QUERY_BYTES {
        return Err(SearchError::QueryTooLong);
    }
    if input.chars().any(char::is_control) {
        return Err(SearchError::ControlCharacter);
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_window_has_no_provider_and_only_a_valid_draft_can_be_submitted() {
        let mut draft = WebSearchDraft::default();
        assert!(!draft.can_submit());
        assert_eq!(draft.submit().err(), Some(SearchError::SelectProvider));
        draft.set_query("local only");
        assert!(!draft.can_submit());
        assert_eq!(draft.submit().err(), Some(SearchError::SelectProvider));

        draft.choose_provider(SearchProvider::DuckDuckGo);
        assert!(draft.can_submit());
        draft.clear_query();
        assert!(!draft.can_submit());
        assert_eq!(draft.submit().err(), Some(SearchError::EmptyQuery));
        draft.set_query("new query");
        assert_eq!(
            draft.submit().unwrap().provider(),
            SearchProvider::DuckDuckGo
        );
        assert_eq!(
            WebSearchDraft::default().submit().err(),
            Some(SearchError::SelectProvider)
        );
    }

    #[test]
    fn submit_encodes_exactly_one_query_for_each_fixed_https_provider() {
        let mut draft = WebSearchDraft::default();
        draft.set_query("  A+b & café/#% 🦀  ");
        for (provider, expected) in [
            (
                SearchProvider::DuckDuckGo,
                "https://duckduckgo.com/?q=A%2Bb+%26+caf%C3%A9%2F%23%25+%F0%9F%A6%80",
            ),
            (
                SearchProvider::Brave,
                "https://search.brave.com/search?q=A%2Bb+%26+caf%C3%A9%2F%23%25+%F0%9F%A6%80",
            ),
        ] {
            draft.choose_provider(provider);
            let submission = draft.submit().unwrap();
            assert_eq!(submission.provider(), provider);
            let url = submission.into_url();
            assert_eq!(url.as_str(), expected);
            assert_eq!(url.scheme(), "https");
            assert!(url.username().is_empty());
            assert_eq!(url.password(), None);
            assert_eq!(url.fragment(), None);
            let pairs: Vec<_> = url.query_pairs().collect();
            assert_eq!(pairs.len(), 1);
            assert_eq!(pairs[0].0, "q");
            assert_eq!(pairs[0].1, "A+b & café/#% 🦀");
        }
    }

    #[test]
    fn url_like_text_never_changes_host_path_fragment_or_query_keys() {
        let mut draft = WebSearchDraft::default();
        draft.choose_provider(SearchProvider::Brave);
        draft.set_query("https://example.test/path?source=other#part");
        let url = draft.submit().unwrap().into_url();
        assert_eq!(
            url.as_str(),
            "https://search.brave.com/search?q=https%3A%2F%2Fexample.test%2Fpath%3Fsource%3Dother%23part"
        );
        assert_eq!(url.host_str(), Some("search.brave.com"));
        assert_eq!(url.path(), "/search");
        assert_eq!(url.fragment(), None);
        assert_eq!(url.query_pairs().count(), 1);
    }

    #[test]
    fn controls_blank_and_overlong_edits_cannot_reuse_a_previous_query() {
        let mut draft = WebSearchDraft::default();
        draft.choose_provider(SearchProvider::DuckDuckGo);
        for bad in ["\nsearch", "search\t", "search\0again", "search\u{85}"] {
            draft.set_query("valid first");
            assert!(draft.can_submit());
            draft.set_query(bad);
            assert!(!draft.can_submit());
            assert_eq!(draft.submit().err(), Some(SearchError::ControlCharacter));
        }
        draft.set_query(" \u{2003} ");
        assert_eq!(draft.submit().err(), Some(SearchError::EmptyQuery));
        draft.set_query(&(" ".repeat(MAX_QUERY_BYTES) + "q"));
        assert_eq!(draft.submit().err(), Some(SearchError::QueryTooLong));
    }

    #[test]
    fn utf8_limit_applies_before_encoding_and_serialized_result_is_bounded() {
        let mut draft = WebSearchDraft::default();
        draft.choose_provider(SearchProvider::Brave);
        let maximum = "🦀".repeat(MAX_QUERY_BYTES / "🦀".len());
        assert_eq!(maximum.len(), MAX_QUERY_BYTES);
        draft.set_query(&maximum);
        let url = draft.submit().unwrap().into_url();
        assert!(url.as_str().len() <= MAX_DESTINATION_BYTES);
        assert_eq!(
            url.query_pairs().next().unwrap().1.as_ref(),
            maximum.as_str()
        );

        draft.set_query(&(maximum + "a"));
        assert!(!draft.can_submit());
        assert_eq!(draft.submit().err(), Some(SearchError::QueryTooLong));
    }
}
