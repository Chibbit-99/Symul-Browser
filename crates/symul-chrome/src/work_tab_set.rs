//! Membership in one explicit, window-local tab set. No chrome side effects.

use std::num::NonZeroU64;

use crate::TabId;

const CAPACITY: usize = 6;

/// An adapter's fresh read of its exact ordinary window and mounted tab IDs.
///
/// The adapter must revalidate native ownership, pending-close state and the
/// visible presentation before constructing this value for an action. Use a
/// new, never-reused presentation value after hiding/replacing that surface.
#[derive(Clone, Copy, Debug)]
pub struct LiveTabs<'a> {
    owner: NonZeroU64,
    presentation: NonZeroU64,
    active: TabId,
    ordered: &'a [TabId],
}

impl<'a> LiveTabs<'a> {
    pub fn new(
        owner: NonZeroU64,
        presentation: NonZeroU64,
        active: TabId,
        ordered: &'a [TabId],
    ) -> Option<Self> {
        if ordered.len() > CAPACITY
            || !ordered.contains(&active)
            || ordered
                .iter()
                .enumerate()
                .any(|(index, id)| ordered[..index].contains(id))
        {
            return None;
        }
        Some(Self {
            owner,
            presentation,
            active,
            ordered,
        })
    }
}

/// The exact model and input observation used to present the work tab set.
#[derive(Debug)]
pub struct WorkTabsView {
    owner: NonZeroU64,
    presentation: NonZeroU64,
    revision: u64,
    active: TabId,
    ordered: Vec<TabId>,
    rows: Vec<TabId>,
}

impl WorkTabsView {
    pub fn rows(&self) -> &[TabId] {
        &self.rows
    }

    pub fn active_is_member(&self) -> bool {
        self.rows.contains(&self.active)
    }
}

#[derive(Debug)]
pub struct WorkTabs {
    owner: NonZeroU64,
    revision: u64,
    members: Vec<TabId>,
}

impl WorkTabs {
    pub fn new(owner: NonZeroU64) -> Self {
        Self {
            owner,
            revision: 0,
            members: Vec::new(),
        }
    }

    pub fn observe(&self, current: LiveTabs<'_>) -> Option<WorkTabsView> {
        if current.owner != self.owner || self.revision == u64::MAX {
            return None;
        }
        Some(WorkTabsView {
            owner: current.owner,
            presentation: current.presentation,
            revision: self.revision,
            active: current.active,
            ordered: current.ordered.to_vec(),
            rows: current
                .ordered
                .iter()
                .copied()
                .filter(|id| self.members.contains(id))
                .collect(),
        })
    }

    /// Add or remove only the current live tab. An old click cannot toggle
    /// a different tab or revive a closed one. A duplicate is a no-op.
    pub fn set_active_member(
        &mut self,
        shown: &WorkTabsView,
        current: LiveTabs<'_>,
        member: bool,
    ) -> bool {
        if !self.is_current(shown, current)
            || self.members.contains(&current.active) == member
            || (member && self.members.len() == CAPACITY)
            || !self.bump_revision()
        {
            return false;
        }
        if member {
            self.members.push(current.active);
        } else {
            self.members.retain(|id| *id != current.active);
        }
        true
    }

    /// Return an exact already live member ID only. Does not select a tab.
    pub fn chosen_member(
        &self,
        shown: &WorkTabsView,
        current: LiveTabs<'_>,
        requested: TabId,
    ) -> Option<TabId> {
        (self.is_current(shown, current) && shown.rows.contains(&requested)).then_some(requested)
    }

    /// Forget a confirmed closed ID in the same adapter-owned window.
    /// Reopen creates a fresh Chrome ID, with no inherited membership.
    pub fn forget_closed(&mut self, owner: NonZeroU64, closed: TabId) -> bool {
        if owner != self.owner || !self.members.contains(&closed) || !self.bump_revision() {
            return false;
        }
        self.members.retain(|id| *id != closed);
        true
    }

    fn is_current(&self, shown: &WorkTabsView, current: LiveTabs<'_>) -> bool {
        self.revision != u64::MAX
            && current.owner == self.owner
            && shown.owner == self.owner
            && shown.revision == self.revision
            && shown.presentation == current.presentation
            && shown.active == current.active
            && shown.ordered.as_slice() == current.ordered
    }

    fn bump_revision(&mut self) -> bool {
        // Reserve the terminal value. Never mutate while keeping a receipt
        // current at exhaustion, and never wrap to a previously issued value.
        let Some(next) = self.revision.checked_add(1) else {
            return false;
        };
        self.revision = next;
        next != u64::MAX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhaustion_retires_outstanding_rows_without_mutating_membership() {
        let owner = NonZeroU64::MIN;
        let mut work = WorkTabs::new(owner);
        work.revision = u64::MAX - 1;
        let tab = TabId(1);
        let ordered = [tab];
        let current = LiveTabs::new(owner, NonZeroU64::MIN, tab, &ordered).unwrap();
        let shown = work.observe(current).unwrap();
        assert!(!work.set_active_member(&shown, current, true));
        assert!(work.members.is_empty());
        assert!(work.observe(current).is_none());
        assert!(work.chosen_member(&shown, current, tab).is_none());
    }
}
