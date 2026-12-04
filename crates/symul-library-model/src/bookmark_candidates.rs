//! Groups saved records by explicit caller identities without comparing URLs.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct BookmarkId(pub u64);

/// An opaque key assigned by the caller after its own equivalence checks.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct IdentityKey(pub u64);

#[derive(Clone, Copy, Debug)]
pub struct SavedBookmark {
    pub id: BookmarkId,
    pub identity: Option<IdentityKey>,
    /// Lower values indicate an earlier save. Ties use the record ID.
    pub save_order: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DuplicateSuggestion {
    pub keeper: BookmarkId,
    pub other_records: Vec<BookmarkId>,
}

/// Returns review suggestions, never deletion actions. Unknown identities
/// are excluded. Repeated identical rows do not create copies; if one ID
/// has conflicting known identity or order values, it is omitted entirely.
/// Members and groups are ordered by an earlier save, then by record ID.
pub fn duplicate_suggestions(bookmarks: &[SavedBookmark]) -> Vec<DuplicateSuggestion> {
    let mut unique = BTreeMap::new();
    for bookmark in bookmarks {
        let Some(identity) = bookmark.identity else {
            continue;
        };
        let record = Some((identity, bookmark.save_order));
        unique
            .entry(bookmark.id)
            .and_modify(|prior| {
                if *prior != record {
                    *prior = None;
                }
            })
            .or_insert(record);
    }

    let mut groups: BTreeMap<IdentityKey, Vec<(u64, BookmarkId)>> = BTreeMap::new();
    for (id, record) in unique {
        if let Some((identity, save_order)) = record {
            groups.entry(identity).or_default().push((save_order, id));
        }
    }

    let mut suggestions = Vec::new();
    for mut group in groups.into_values().filter(|group| group.len() >= 2) {
        group.sort_unstable();
        let first = group[0];
        suggestions.push((
            first,
            DuplicateSuggestion {
                keeper: first.1,
                other_records: group.into_iter().skip(1).map(|(_, id)| id).collect(),
            },
        ));
    }
    suggestions.sort_unstable_by_key(|(first, _)| *first);
    suggestions
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect()
}
