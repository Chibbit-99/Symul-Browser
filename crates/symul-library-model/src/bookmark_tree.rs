//! Bounded folder structure for an organizer. No URLs, titles, or storage.

use std::collections::BTreeMap;

pub use crate::bookmark_candidates::BookmarkId;

pub const MAX_ENTRIES: usize = 256;
/// Top-level rows have depth zero.
pub const MAX_DEPTH: usize = 8;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct FolderId(pub u64);

/// Folders and bookmarks have separate ID namespaces.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum EntryId {
    Folder(FolderId),
    Bookmark(BookmarkId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    pub id: EntryId,
    pub parent: Option<FolderId>,
    /// Explicit shared ordering of folder and bookmark siblings. Lower goes
    /// first; duplicate positions under the same parent are invalid.
    pub order: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row {
    pub id: EntryId,
    pub parent: Option<FolderId>,
    pub depth: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidTree {
    TooManyEntries,
    DuplicateId(EntryId),
    MissingParent {
        child: EntryId,
        parent: FolderId,
    },
    DuplicateOrder {
        parent: Option<FolderId>,
        order: u32,
    },
    TooDeep(EntryId),
    Cycle,
}

#[derive(Debug, Eq, PartialEq)]
pub struct BookmarkTree {
    rows: Vec<Row>,
}

impl BookmarkTree {
    /// Validates the entire input or returns an error, never a partial tree.
    /// Parents are visited before their descendants, with each folder's
    /// descendants adjacent. Input iteration order does not affect projection.
    pub fn project(entries: &[Entry]) -> Result<Self, InvalidTree> {
        if entries.len() > MAX_ENTRIES {
            return Err(InvalidTree::TooManyEntries);
        }

        let mut by_id = BTreeMap::new();
        let mut duplicate = None;
        for entry in entries {
            if by_id.insert(entry.id, *entry).is_some() {
                duplicate = Some(duplicate.map_or(entry.id, |id: EntryId| id.min(entry.id)));
            }
        }
        if let Some(id) = duplicate {
            return Err(InvalidTree::DuplicateId(id));
        }

        let mut children = BTreeMap::<Option<FolderId>, Vec<Entry>>::new();
        for entry in by_id.values() {
            if let Some(parent) = entry.parent
                && !by_id.contains_key(&EntryId::Folder(parent))
            {
                return Err(InvalidTree::MissingParent {
                    child: entry.id,
                    parent,
                });
            }
            children.entry(entry.parent).or_default().push(*entry);
        }

        for (&parent, siblings) in &mut children {
            siblings.sort_unstable_by_key(|entry| entry.order);
            for adjacent in siblings.windows(2) {
                if adjacent[0].order == adjacent[1].order {
                    return Err(InvalidTree::DuplicateOrder {
                        parent,
                        order: adjacent[0].order,
                    });
                }
            }
        }

        let mut rows = Vec::with_capacity(entries.len());
        let mut stack = Vec::new();
        if let Some(roots) = children.get(&None) {
            push_siblings(&mut stack, roots, 0);
        }
        while let Some((entry, depth)) = stack.pop() {
            if depth > MAX_DEPTH {
                return Err(InvalidTree::TooDeep(entry.id));
            }
            rows.push(Row {
                id: entry.id,
                parent: entry.parent,
                depth,
            });
            if let EntryId::Folder(folder) = entry.id
                && let Some(descendants) = children.get(&Some(folder))
            {
                push_siblings(&mut stack, descendants, depth + 1);
            }
        }

        // Every validated entry has exactly one parent or is a root. A
        // component unreachable from all roots necessarily contains a cycle.
        // No root-reachable row can repeat, so the stack is bounded by input.
        if rows.len() != entries.len() {
            return Err(InvalidTree::Cycle);
        }
        Ok(Self { rows })
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Root or direct folder contents in the same mixed sibling order.
    /// An existing empty folder gives an empty iterator; an unknown one
    /// gives None. The scan is capped by MAX_ENTRIES.
    pub fn children(&self, parent: Option<FolderId>) -> Option<impl Iterator<Item = &Row>> {
        if let Some(folder) = parent
            && !self
                .rows
                .iter()
                .any(|row| row.id == EntryId::Folder(folder))
        {
            return None;
        }
        Some(self.rows.iter().filter(move |row| row.parent == parent))
    }
}

fn push_siblings(stack: &mut Vec<(Entry, usize)>, siblings: &[Entry], depth: usize) {
    stack.extend(siblings.iter().rev().map(|&entry| (entry, depth)));
}
