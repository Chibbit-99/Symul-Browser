//! Portable preparation of a separate, explicitly opted-in local bookmark
//! navigation review. This neither opens a bookmark nor proves profile, file,
//! window, gesture, or time-of-use ownership. It accepts no existing preview.

use std::{collections::BTreeMap, ptr};

use symul_library_model::bookmark_tree::{
    BookmarkId, BookmarkTree, EntryId, InvalidTree, MAX_ENTRIES,
};
use url::Url;

use super::{MAX_PREVIEW_TITLES, MAX_TITLE_INPUT_BYTES, display_title};
use crate::{bookmark_export::ExportEntry, library_session::checked_address};

// Scheme (8) + a bounded ASCII host (253) + colon and port (6).
const MAX_HOST_BYTES: usize = 253;
const MAX_ORIGIN_BYTES: usize = 267;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviewConsent {
    TitlePreviewOnly,
    ExplicitRegularNavigationReview,
    Private,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviewRefusal {
    ConsentRequired,
    PrivateScope,
    InvalidTree(InvalidTree),
    OversizedTitle,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowAvailability {
    Ready,
    UnsupportedTarget,
    AmbiguousLabel,
}

// Neither rows nor reviews implement Debug, Clone, or serialization. A row
// is only selectable through its exact parent review, not via ID or text.
pub struct ReviewedRow {
    id: BookmarkId,
    title: String,
    origin: Option<String>,
    target: Option<Url>,
}

impl ReviewedRow {
    pub fn id(&self) -> BookmarkId {
        self.id
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn origin(&self) -> Option<&str> {
        self.origin.as_deref()
    }

    pub fn availability(&self) -> RowAvailability {
        match (&self.origin, &self.target) {
            (_, Some(_)) => RowAvailability::Ready,
            (Some(_), None) => RowAvailability::AmbiguousLabel,
            (None, None) => RowAvailability::UnsupportedTarget,
        }
    }
}

pub struct LocalBookmarkReview {
    rows: Vec<ReviewedRow>,
}

impl LocalBookmarkReview {
    pub fn rows(&self) -> &[ReviewedRow] {
        &self.rows
    }

    /// Return only the exact, canonical target paired with this exact row
    /// in this review. The caller must independently check current ownership,
    /// activation and freshness. This borrows data; it grants no navigation.
    pub fn target_for(&self, row: &ReviewedRow) -> Option<&Url> {
        self.rows
            .iter()
            .find(|candidate| ptr::eq(*candidate, row))?
            .target
            .as_ref()
    }
}

/// Derive the display and targets together from one input, after checking
/// placement throughout it. This consent value is a policy input, not an
/// authority proof; the host must supply the snapshot and separate consent.
pub fn prepare(
    consent: ReviewConsent,
    source: &[ExportEntry<'_>],
) -> Result<LocalBookmarkReview, ReviewRefusal> {
    match consent {
        ReviewConsent::TitlePreviewOnly => return Err(ReviewRefusal::ConsentRequired),
        ReviewConsent::Private => return Err(ReviewRefusal::PrivateScope),
        ReviewConsent::ExplicitRegularNavigationReview => {}
    }
    if source.len() > MAX_ENTRIES {
        return Err(ReviewRefusal::InvalidTree(InvalidTree::TooManyEntries));
    }

    let mut by_id = BTreeMap::new();
    let mut placements = Vec::with_capacity(source.len());
    for &entry in source {
        let placement = entry.placement();
        placements.push(placement);
        let title = match entry {
            ExportEntry::Folder { title, .. } | ExportEntry::Link { title, .. } => title,
        };
        if title.len() > MAX_TITLE_INPUT_BYTES {
            return Err(ReviewRefusal::OversizedTitle);
        }
        if let ExportEntry::Link {
            id, title, address, ..
        } = entry
        {
            by_id.insert(id, (title, address));
        }
    }

    let tree = BookmarkTree::project(&placements).map_err(ReviewRefusal::InvalidTree)?;
    let mut rows = Vec::with_capacity(MAX_PREVIEW_TITLES);
    for row in tree
        .rows()
        .iter()
        .filter_map(|row| match row.id {
            EntryId::Bookmark(id) => Some(id),
            EntryId::Folder(_) => None,
        })
        .take(MAX_PREVIEW_TITLES)
    {
        let (title, address) = by_id[&row];
        let (origin, target) = parse_exact_target(address)
            .map_or((None, None), |(origin, target)| {
                (Some(origin), Some(target))
            });
        rows.push(ReviewedRow {
            id: row,
            title: display_title(title),
            origin,
            target,
        });
    }

    // A person viewing only the title and origin cannot distinguish these
    // rows, even if the paths/IDs are different. Disable *all* such rows.
    for i in 0..rows.len() {
        if rows[i].origin.is_some()
            && rows.iter().enumerate().any(|(j, other)| {
                i != j && other.origin == rows[i].origin && other.title == rows[i].title
            })
        {
            rows[i].target = None;
        }
    }

    Ok(LocalBookmarkReview { rows })
}

fn parse_exact_target(raw: &str) -> Option<(String, Url)> {
    let target = checked_address(raw).ok()?;
    if target.as_str() != raw {
        return None;
    }
    let host = target.host_str()?;
    if host.len() > MAX_HOST_BYTES || !host.is_ascii() {
        return None;
    }
    let origin = target.origin().ascii_serialization();
    if origin.len() > MAX_ORIGIN_BYTES {
        return None;
    }
    Some((origin, target))
}
