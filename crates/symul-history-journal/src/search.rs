//! Query only an already-decoded, caller-selected host-and-order snapshot.
//! This is not browsing history capture, persistence, or profile authorization.

use crate::{Error, MAX_SITE_BYTES, Scope, Visit, read_snapshot::Snapshot};

/// A fixed cap for each page. The codec separately bounds the entire journal.
pub const PAGE_SIZE: usize = 8;
pub const MAX_QUERY_BYTES: usize = MAX_SITE_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchError {
    Snapshot(Error),
    InvalidQuery,
}

/// One query over one immutable snapshot. Pagination has no external cursor:
/// start a new search if the query, snapshot, or owner changes.
pub struct Search<'snapshot> {
    matches: Vec<&'snapshot Visit>,
    start: usize,
}

impl<'snapshot> Search<'snapshot> {
    /// Check the caller-supplied scope before inspecting the query. Printable
    /// ASCII is literal, ignoring ASCII case and surrounding ordinary spaces.
    /// An empty query browses recent visits; repeats retain distinct ordinals.
    /// The original query isn't retained. Scope equality isn't authorization.
    pub fn open(
        snapshot: &'snapshot Snapshot,
        scope: Scope,
        query: &str,
    ) -> Result<Self, SearchError> {
        let visits = snapshot.visits(scope).map_err(SearchError::Snapshot)?;
        if query.len() > MAX_QUERY_BYTES || !query.bytes().all(|byte| (b' '..=b'~').contains(&byte))
        {
            return Err(SearchError::InvalidQuery);
        }
        let normalized = query.trim_matches(' ').to_ascii_lowercase();
        let matches = visits
            .iter()
            .rev()
            .filter(|visit| visit.site().contains(&normalized))
            .collect();
        Ok(Self { matches, start: 0 })
    }

    /// The exact matching count before pagination.
    pub fn total(&self) -> usize {
        self.matches.len()
    }

    /// Borrow this page in newest-first order. No URL, title or time data is
    /// available here, and observing a row doesn't authorize acting on it.
    pub fn rows(&self) -> &[&'snapshot Visit] {
        &self.matches[self.start..(self.start + PAGE_SIZE).min(self.total())]
    }

    pub fn has_older(&self) -> bool {
        self.start + PAGE_SIZE < self.total()
    }

    pub fn has_newer(&self) -> bool {
        self.start != 0
    }

    /// Move to the next older page, or leave the current page unchanged.
    pub fn older(&mut self) -> bool {
        if !self.has_older() {
            return false;
        }
        self.start += PAGE_SIZE;
        true
    }

    /// Move to the next newer page, or leave the current page unchanged.
    pub fn newer(&mut self) -> bool {
        if !self.has_newer() {
            return false;
        }
        self.start -= PAGE_SIZE;
        true
    }
}
