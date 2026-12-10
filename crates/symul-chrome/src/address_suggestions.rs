//! In-window address suggestions drawn only from tabs already open in this
//! window. The host supplies each tab's title and displayed address; this
//! module never loads, fetches, activates or edits anything. Highlighting a
//! row is a visual preview only, and the raw typed text is never rewritten.

use crate::TabId;

/// Upper bound on rows shown at once. A Symul window holds at most six tabs.
pub const MAX_ROWS: usize = 6;
const MAX_QUERY_BYTES: usize = 2_048;

/// One live tab offered by the host, in tab-strip order.
#[derive(Clone, Copy, Debug)]
pub struct OpenTab<'a> {
    pub id: TabId,
    pub title: &'a str,
    /// The tab's displayed web address. The host passes an empty string for
    /// blank, Start and other new-tab placeholders, which never match.
    pub address: &'a str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenTabSuggestion {
    id: TabId,
    title: String,
    address: String,
}

impl OpenTabSuggestion {
    pub fn id(&self) -> TabId {
        self.id
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn address(&self) -> &str {
        &self.address
    }
}

/// Explicit vertical movement through the visible rows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Down,
    Up,
}

/// What Enter means for the address bar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Enter {
    /// Switch to this already-open tab. The list is now hidden.
    SwitchTo(TabId),
    /// No highlighted row: run the host's normal raw-address submit path.
    SubmitTyped,
}

/// What Escape means for the address bar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Escape {
    /// The visible list was hidden; keep focus and the typed text.
    Hidden,
    /// The list was already hidden: run the host's cancel/revert behavior.
    Revert,
}

/// Suggestion state for one focused address editor.
///
/// `query` is the last raw text observed from the editor. Equal text is not a
/// new edit, so caret movement or a repeated notification never re-opens a
/// list the user dismissed.
#[derive(Debug, Default)]
pub struct AddressSuggestions {
    query: String,
    rows: Vec<OpenTabSuggestion>,
    selection: Option<usize>,
    visible: bool,
}

impl AddressSuggestions {
    /// Observe the editor's raw text after a user action. A changed text
    /// recomputes rows from `tabs`, excluding `active`, and clears the
    /// highlight. Returns true when the text changed.
    pub fn observe_input(
        &mut self,
        raw: &str,
        active: Option<TabId>,
        tabs: &[OpenTab<'_>],
    ) -> bool {
        if raw == self.query {
            return false;
        }
        raw.clone_into(&mut self.query);
        self.rows = matching_rows(raw, active, tabs);
        self.selection = None;
        self.visible = !self.rows.is_empty();
        true
    }

    /// Adopt the editor's current text without treating it as typing, for
    /// example after focus arrives or the host replaces the displayed address.
    pub fn rebase(&mut self, raw: &str) {
        raw.clone_into(&mut self.query);
        self.hide();
    }

    /// Hide the list and forget its rows. The observed text is kept.
    pub fn hide(&mut self) {
        self.rows.clear();
        self.selection = None;
        self.visible = false;
    }

    /// Clear the pending row choice without editing the query or hiding rows.
    /// Returns true only when there was a visible highlight to clear.
    pub fn clear_highlight(&mut self) -> bool {
        self.selection.take().is_some() && self.visible
    }

    /// Steps through `None ↔ 0 .. len - 1`. Returns false when no list is shown.
    pub fn step(&mut self, step: Step) -> bool {
        if !self.visible || self.rows.is_empty() {
            return false;
        }
        let last = self.rows.len() - 1;
        self.selection = match (step, self.selection) {
            (Step::Down, None) => Some(0),
            (Step::Down, Some(index)) if index >= last => None,
            (Step::Down, Some(index)) => Some(index + 1),
            (Step::Up, None) => Some(last),
            (Step::Up, Some(0)) => None,
            (Step::Up, Some(index)) => Some((index - 1).min(last)),
        };
        true
    }

    /// Enter accepts only an explicitly highlighted row, never row zero by
    /// default. Either way the list is hidden afterwards.
    pub fn enter(&mut self) -> Enter {
        let target = self
            .selection
            .filter(|_| self.visible)
            .and_then(|index| self.rows.get(index))
            .map(OpenTabSuggestion::id);
        self.hide();
        target.map_or(Enter::SubmitTyped, Enter::SwitchTo)
    }

    /// The first Escape hides a visible list; the next one belongs to the host.
    pub fn escape(&mut self) -> Escape {
        if self.visible {
            self.hide();
            Escape::Hidden
        } else {
            Escape::Revert
        }
    }

    /// An explicit pointer choice of a visible row. Hides the list on success.
    pub fn choose(&mut self, index: usize) -> Option<TabId> {
        if !self.visible {
            return None;
        }
        let id = self.rows.get(index)?.id;
        self.hide();
        Some(id)
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn rows(&self) -> &[OpenTabSuggestion] {
        if self.visible { &self.rows } else { &[] }
    }

    pub fn selection(&self) -> Option<usize> {
        self.selection.filter(|_| self.visible)
    }

    pub fn query(&self) -> &str {
        &self.query
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MatchRank {
    ExactAddress,
    ExactTitle,
    Terms,
}

/// Case-insensitive literal terms; every term must occur in the title or the
/// address. Prefer byte-exact displayed addresses, then case-folded exact
/// titles, and retain strip order within each rank.
/// The active tab and address-less placeholders never match.
fn matching_rows(raw: &str, active: Option<TabId>, tabs: &[OpenTab<'_>]) -> Vec<OpenTabSuggestion> {
    if raw.len() > MAX_QUERY_BYTES {
        return Vec::new();
    }
    let typed = raw.trim();
    let normalized = typed.to_lowercase();
    let terms: Vec<_> = normalized.split_whitespace().collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let mut ranked = Vec::with_capacity(MAX_ROWS);
    for tab in tabs {
        if Some(tab.id) == active || tab.address.trim().is_empty() {
            continue;
        }
        let title = tab.title.trim().to_lowercase();
        let shown_address = tab.address.trim();
        let address = shown_address.to_lowercase();
        let rank = if shown_address == typed {
            MatchRank::ExactAddress
        } else if title == normalized {
            MatchRank::ExactTitle
        } else if terms
            .iter()
            .all(|term| title.contains(term) || address.contains(term))
        {
            MatchRank::Terms
        } else {
            continue;
        };
        // Keep this bounded even if the caller offers more tabs than the
        // native strip, and append among equal ranks rather than reordering.
        let index = ranked.partition_point(|(previous, _)| *previous <= rank);
        if index == MAX_ROWS {
            continue;
        }
        ranked.insert(
            index,
            (
                rank,
                OpenTabSuggestion {
                    id: tab.id,
                    title: tab.title.to_owned(),
                    address: tab.address.to_owned(),
                },
            ),
        );
        ranked.truncate(MAX_ROWS);
    }
    ranked
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect()
}
