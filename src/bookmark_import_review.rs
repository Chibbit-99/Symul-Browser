//! Pure root-append review for a parsed Symul bookmark file. A review retains
//! two supplied inputs; it does not discover, authorize, lock, or write a
//! profile, grant freshness, or choose a destination on disk.

use std::collections::BTreeMap;

use symul_library_model::bookmark_tree::{
    BookmarkId, BookmarkTree, Entry, EntryId, FolderId, MAX_ENTRIES,
};

use crate::{
    bookmark_export::{ExportEntry, MAX_FIELD_BYTES},
    bookmark_import::BookmarkImportCandidate,
    library_session::BookmarkScope,
};

/// The caller supplies the complete target tree and its verified row limit.
/// Missing scope or capacity is not treated as an empty regular destination.
#[derive(Clone, Copy)]
pub struct BookmarkAppendTarget<'a> {
    pub scope: Option<BookmarkScope>,
    pub row_capacity: Option<usize>,
    pub entries: &'a [ExportEntry<'a>],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppendReviewError {
    TargetScopeUnknown,
    PrivateTarget,
    CapacityUnknown,
    InvalidCapacity,
    CapacityExceeded,
    InvalidTarget,
    FolderIdsExhausted,
    LinkIdsExhausted,
    RootOrderExhausted,
    InvalidUnion,
}

/// A numeric summary has no titles, paths, links, or owner identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AppendSummary {
    pub previous_entries: usize,
    pub added_folders: usize,
    pub added_links: usize,
}

/// The append destination is the exact caller-supplied root, never a selected
/// folder or implicit profile. Neither this plan nor its rows authorize saving.
pub struct BookmarkAppendReview<'a> {
    target: BookmarkAppendTarget<'a>,
    additions: Vec<ExportEntry<'a>>,
    summary: AppendSummary,
}

impl BookmarkAppendReview<'_> {
    pub fn summary(&self) -> AppendSummary {
        self.summary
    }

    /// The unchanged target rows followed by remapped additions. Treat text
    /// and addresses as raw data; this is neither a UI model nor a command.
    pub fn proposed_entries(&self) -> impl Iterator<Item = ExportEntry<'_>> {
        self.target.entries.iter().chain(&self.additions).copied()
    }

    /// Exact ordered content comparison only. Different stores can contain
    /// identical rows. Any eventual apply must also prove the live owner,
    /// destination, authority, capacity in bytes, and mutation continuity.
    pub fn matches_target_contents(&self, current: BookmarkAppendTarget<'_>) -> bool {
        current.scope == self.target.scope
            && current.row_capacity == self.target.row_capacity
            && current.entries.len() == self.target.entries.len()
            && current
                .entries
                .iter()
                .zip(self.target.entries)
                .all(|(&left, &right)| {
                    placement(left) == placement(right) && fields(left) == fields(right)
                })
    }
}

/// Append only new roots in file order, after the highest existing root order.
/// Existing IDs, positions, parents, text and addresses are never rewritten.
/// New IDs increase beyond the observed maximum in each typed namespace;
/// deleted or otherwise reserved IDs are outside this model.
pub fn review_root_append<'a>(
    candidate: &'a BookmarkImportCandidate,
    target: BookmarkAppendTarget<'a>,
) -> Result<BookmarkAppendReview<'a>, AppendReviewError> {
    match target.scope {
        None => return Err(AppendReviewError::TargetScopeUnknown),
        Some(BookmarkScope::Private) => return Err(AppendReviewError::PrivateTarget),
        Some(BookmarkScope::Regular) => {}
    }
    let capacity = target
        .row_capacity
        .ok_or(AppendReviewError::CapacityUnknown)?;
    if capacity > MAX_ENTRIES {
        return Err(AppendReviewError::InvalidCapacity);
    }
    let additions = candidate.entries().len();
    if target.entries.len() > capacity || additions > capacity - target.entries.len() {
        return Err(AppendReviewError::CapacityExceeded);
    }
    let mut placements: Vec<_> = target.entries.iter().copied().map(placement).collect();
    BookmarkTree::project(&placements).map_err(|_| AppendReviewError::InvalidTarget)?;
    if target.entries.iter().copied().any(|entry| {
        let (title, address) = fields(entry);
        title.len() > MAX_FIELD_BYTES
            || address.is_some_and(|url| url.is_empty() || url.len() > MAX_FIELD_BYTES)
    }) {
        return Err(AppendReviewError::InvalidTarget);
    }

    let (mut folder_id, mut link_id) = (0, 0);
    let mut last_root = None::<u32>;
    for existing in &placements {
        match existing.id {
            EntryId::Folder(FolderId(id)) => folder_id = folder_id.max(id),
            EntryId::Bookmark(BookmarkId(id)) => link_id = link_id.max(id),
        }
        if existing.parent.is_none() {
            last_root = Some(last_root.map_or(existing.order, |order| order.max(existing.order)));
        }
    }
    let folders = candidate.folder_count();
    let links = candidate.link_count();
    if folder_id.checked_add(folders as u64).is_none() {
        return Err(AppendReviewError::FolderIdsExhausted);
    }
    if link_id.checked_add(links as u64).is_none() {
        return Err(AppendReviewError::LinkIdsExhausted);
    }
    let mut next_root = last_root.map_or(Some(0), |order| order.checked_add(1));
    let mut remapped_parents = BTreeMap::new();
    let mut remapped = Vec::with_capacity(additions);
    for entry in candidate.entries() {
        let source = placement(entry);
        let (parent, order) = if let Some(parent) = source.parent {
            let parent = remapped_parents
                .get(&parent)
                .copied()
                .ok_or(AppendReviewError::InvalidUnion)?;
            (Some(parent), source.order)
        } else {
            let order = next_root.ok_or(AppendReviewError::RootOrderExhausted)?;
            next_root = order.checked_add(1);
            (None, order)
        };
        let entry = match entry {
            ExportEntry::Folder { id, title, .. } => {
                folder_id += 1;
                let assigned = FolderId(folder_id);
                remapped_parents.insert(id, assigned);
                ExportEntry::Folder {
                    id: assigned,
                    parent,
                    order,
                    title,
                }
            }
            ExportEntry::Link { title, address, .. } => {
                link_id += 1;
                ExportEntry::Link {
                    id: BookmarkId(link_id),
                    parent,
                    order,
                    title,
                    address,
                }
            }
        };
        placements.push(placement(entry));
        remapped.push(entry);
    }
    BookmarkTree::project(&placements).map_err(|_| AppendReviewError::InvalidUnion)?;
    Ok(BookmarkAppendReview {
        target,
        additions: remapped,
        summary: AppendSummary {
            previous_entries: target.entries.len(),
            added_folders: folders,
            added_links: links,
        },
    })
}

fn placement(entry: ExportEntry<'_>) -> Entry {
    match entry {
        ExportEntry::Folder {
            id, parent, order, ..
        } => Entry {
            id: EntryId::Folder(id),
            parent,
            order,
        },
        ExportEntry::Link {
            id, parent, order, ..
        } => Entry {
            id: EntryId::Bookmark(id),
            parent,
            order,
        },
    }
}

fn fields(entry: ExportEntry<'_>) -> (&str, Option<&str>) {
    match entry {
        ExportEntry::Folder { title, .. } => (title, None),
        ExportEntry::Link { title, address, .. } => (title, Some(address)),
    }
}
