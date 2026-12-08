//! Explicit saves for one in-memory Symul bookmark session.

use symul_library_model::bookmark_candidates::{
    BookmarkId, IdentityKey, SavedBookmark, duplicate_suggestions,
};
use url::Url;

pub const MAX_SESSION_BOOKMARKS: usize = 64;
pub const MAX_BOOKMARK_URL_BYTES: usize = 2_048;
pub const MAX_BOOKMARK_TITLE_BYTES: usize = 256;
const MAX_TITLE_SOURCE_BYTES: usize = 1_024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BookmarkScope {
    Regular,
    Private,
}

/// The caller supplies the currently selected tab's successful, committed
/// primary document. Pending, failed, stale or subframe events are unavailable.
/// This adapter does not observe navigation on its own.
pub enum BookmarkSource<'a> {
    CommittedTopLevel { address: &'a str, title: &'a str },
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BookmarkSave {
    Saved(BookmarkId),
    AlreadySaved(BookmarkId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BookmarkRefusal {
    PrivateSession,
    UnavailablePage,
    InvalidAddress,
    AddressTooLong,
    CredentialedAddress,
    SessionLimit,
}

pub struct SessionBookmark {
    id: BookmarkId,
    address: Url,
    title: String,
}

impl SessionBookmark {
    pub fn id(&self) -> BookmarkId {
        self.id
    }

    pub fn address(&self) -> &str {
        self.address.as_str()
    }

    pub fn title(&self) -> &str {
        &self.title
    }
}

/// The owner constructs one store per regular session. This type has no
/// filesystem path, browser context, connection or serialization API.
pub struct SessionBookmarks {
    scope: BookmarkScope,
    saved: Vec<SessionBookmark>,
}

impl SessionBookmarks {
    pub fn new(scope: BookmarkScope) -> Self {
        Self {
            scope,
            saved: Vec::new(),
        }
    }

    /// Read-only, in save order.
    pub fn entries(&self) -> &[SessionBookmark] {
        &self.saved
    }

    pub fn save(&mut self, source: BookmarkSource<'_>) -> Result<BookmarkSave, BookmarkRefusal> {
        if self.scope == BookmarkScope::Private {
            return Err(BookmarkRefusal::PrivateSession);
        }
        let BookmarkSource::CommittedTopLevel { address, title } = source else {
            return Err(BookmarkRefusal::UnavailablePage);
        };
        let address = checked_address(address)?;
        let id = BookmarkId(self.saved.len() as u64 + 1);
        let existing_key = self
            .saved
            .iter()
            .find(|entry| entry.address.as_str() == address.as_str())
            .map(|entry| IdentityKey(entry.id.0));

        // Keys are opaque and assigned within this session, not derived from
        // URL text. Only the established address serialization can share a key.
        let mut review_rows: Vec<_> = self
            .saved
            .iter()
            .map(|entry| SavedBookmark {
                id: entry.id,
                identity: Some(IdentityKey(entry.id.0)),
                save_order: entry.id.0,
            })
            .collect();
        review_rows.push(SavedBookmark {
            id,
            identity: Some(existing_key.unwrap_or(IdentityKey(id.0))),
            save_order: id.0,
        });
        if let Some(keeper) = duplicate_suggestions(&review_rows)
            .into_iter()
            .find(|group| group.other_records.contains(&id))
            .map(|group| group.keeper)
        {
            return Ok(BookmarkSave::AlreadySaved(keeper));
        }

        if self.saved.len() == MAX_SESSION_BOOKMARKS {
            return Err(BookmarkRefusal::SessionLimit);
        }
        self.saved.push(SessionBookmark {
            id,
            address,
            title: bookmark_title(title),
        });
        Ok(BookmarkSave::Saved(id))
    }
}

pub(crate) fn checked_address(raw: &str) -> Result<Url, BookmarkRefusal> {
    if raw.len() > MAX_BOOKMARK_URL_BYTES {
        return Err(BookmarkRefusal::AddressTooLong);
    }
    if raw.contains('\\') || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(BookmarkRefusal::InvalidAddress);
    }
    let Some((scheme, rest)) = raw.split_once("://") else {
        return Err(BookmarkRefusal::InvalidAddress);
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(BookmarkRefusal::InvalidAddress);
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err(BookmarkRefusal::InvalidAddress);
    }
    // Reject even empty userinfo before the parser can discard it.
    if authority.contains('@') {
        return Err(BookmarkRefusal::CredentialedAddress);
    }
    let address = Url::parse(raw).map_err(|_| BookmarkRefusal::InvalidAddress)?;
    if address.host_str().is_none() {
        return Err(BookmarkRefusal::InvalidAddress);
    }
    if !address.username().is_empty() || address.password().is_some() {
        return Err(BookmarkRefusal::CredentialedAddress);
    }
    if address.as_str().len() > MAX_BOOKMARK_URL_BYTES {
        return Err(BookmarkRefusal::AddressTooLong);
    }
    Ok(address)
}

fn bookmark_title(source: &str) -> String {
    let mut title = String::new();
    for (offset, ch) in source.char_indices() {
        if offset + ch.len_utf8() > MAX_TITLE_SOURCE_BYTES {
            break;
        }
        if ch.is_control()
            || matches!(
                ch,
                '\u{061c}'
                    | '\u{200e}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
            )
        {
            continue;
        }
        if title.len() + ch.len_utf8() > MAX_BOOKMARK_TITLE_BYTES {
            break;
        }
        title.push(ch);
    }
    let title = title.trim();
    if title.is_empty() {
        "Saved page".into()
    } else {
        title.into()
    }
}
