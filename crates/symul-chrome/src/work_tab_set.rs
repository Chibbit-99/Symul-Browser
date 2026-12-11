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

/// The two explicit slots in one window, not profile or tab IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkSetSlot {
    First,
    Second,
}

#[derive(Debug)]
struct NamedWorkSet {
    members: WorkTabs,
    name: Option<String>,
    default_name: &'static str,
}

impl NamedWorkSet {
    fn new(owner: NonZeroU64, default_name: &'static str) -> Self {
        Self {
            members: WorkTabs::new(owner),
            name: None,
            default_name,
        }
    }

    fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(self.default_name)
    }
}

/// One action receipt for one rendered collection. Creating or switching
/// retires every receipt for the old collection, even with the same tabs.
#[derive(Debug)]
pub struct WorkSetsView {
    current: WorkSetSlot,
    revision: u64,
    membership: WorkTabsView,
}

impl WorkSetsView {
    pub fn rows(&self) -> &[TabId] {
        self.membership.rows()
    }

    pub fn active_is_member(&self) -> bool {
        self.membership.active_is_member()
    }
}

/// Exact reviewed transfer. The native adapter must still revalidate that
/// its presentation and browser are current before applying this plan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkSetMove {
    owner: NonZeroU64,
    active: TabId,
    order: Vec<TabId>,
    source: WorkSetSlot,
    destination: WorkSetSlot,
    destination_label: String,
    set_revision: u64,
    source_revision: u64,
    destination_revision: u64,
}

impl WorkSetMove {
    pub fn destination_label(&self) -> &str {
        &self.destination_label
    }
}

#[derive(Debug)]
pub struct WorkSets {
    first: NamedWorkSet,
    second: Option<NamedWorkSet>,
    current: WorkSetSlot,
    revision: u64,
}

impl WorkSets {
    pub fn new(owner: NonZeroU64) -> Self {
        Self {
            first: NamedWorkSet::new(owner, "First set"),
            second: None,
            current: WorkSetSlot::First,
            revision: 0,
        }
    }

    pub fn observe(&self, current: LiveTabs<'_>) -> Option<WorkSetsView> {
        (self.revision != u64::MAX).then_some(())?;
        Some(WorkSetsView {
            current: self.current,
            revision: self.revision,
            membership: self.selected()?.members.observe(current)?,
        })
    }

    pub fn current_name(&self) -> Option<&str> {
        self.selected()?.name.as_deref()
    }

    pub fn current_label(&self) -> Option<&str> {
        self.second.as_ref()?;
        self.selected().map(NamedWorkSet::label)
    }

    pub fn other(&self) -> Option<(WorkSetSlot, &str)> {
        match self.current {
            WorkSetSlot::First => Some((WorkSetSlot::Second, self.second.as_ref()?.label())),
            WorkSetSlot::Second => Some((WorkSetSlot::First, self.first.label())),
        }
    }

    pub fn create_second(&mut self, shown: &WorkSetsView, current: LiveTabs<'_>) -> bool {
        if self.second.is_some() || !self.is_current(shown, current) || !self.advance() {
            return false;
        }
        let fallback = if self.first.label().eq_ignore_ascii_case("Second set") {
            "Other set"
        } else {
            "Second set"
        };
        self.second = Some(NamedWorkSet::new(current.owner, fallback));
        true
    }

    pub fn switch(
        &mut self,
        shown: &WorkSetsView,
        current: LiveTabs<'_>,
        target: WorkSetSlot,
    ) -> bool {
        if self.other().map(|(slot, _)| slot) != Some(target)
            || !self.is_current(shown, current)
            || !self.advance()
        {
            return false;
        }
        self.current = target;
        true
    }

    pub fn move_plan(&self, shown: &WorkSetsView, current: LiveTabs<'_>) -> Option<WorkSetMove> {
        if !self.is_current(shown, current) || self.revision >= u64::MAX - 1 {
            return None;
        }
        let second = self.second.as_ref()?;
        let (source, destination, target) = match self.current {
            WorkSetSlot::First => (&self.first, second, WorkSetSlot::Second),
            WorkSetSlot::Second => (second, &self.first, WorkSetSlot::First),
        };
        if destination.members.owner != current.owner
            || !source.members.members.contains(&current.active)
            || destination.members.members.contains(&current.active)
            || destination.members.members.len() >= CAPACITY
            || source.members.revision >= u64::MAX - 1
            || destination.members.revision >= u64::MAX - 1
        {
            return None;
        }
        Some(WorkSetMove {
            owner: current.owner,
            active: current.active,
            order: current.ordered.to_vec(),
            source: self.current,
            destination: target,
            destination_label: destination.label().to_owned(),
            set_revision: self.revision,
            source_revision: source.members.revision,
            destination_revision: destination.members.revision,
        })
    }

    /// Transfer one exact live member without touching current selection,
    /// native tab order, either name, or any other membership.
    pub fn move_active(
        &mut self,
        shown: &WorkSetsView,
        current: LiveTabs<'_>,
        reviewed: &WorkSetMove,
    ) -> bool {
        if self.move_plan(shown, current).as_ref() != Some(reviewed) {
            return false;
        }
        let Some(second) = self.second.as_mut() else {
            return false;
        };
        let (source, destination) = match self.current {
            WorkSetSlot::First => (&mut self.first, second),
            WorkSetSlot::Second => (second, &mut self.first),
        };
        // Every revision and both owners were checked before touching either
        // list. Unlike two separate actions, this cannot leave a half-move.
        destination.members.members.push(current.active);
        source.members.members.retain(|id| *id != current.active);
        source.members.revision += 1;
        destination.members.revision += 1;
        self.revision += 1;
        true
    }

    pub fn can_merge_second(&self, shown: &WorkSetsView, current: LiveTabs<'_>) -> bool {
        self.current == WorkSetSlot::Second
            && self.is_current(shown, current)
            && self.first.members.owner == current.owner
            && self.revision < u64::MAX - 1
            && self.first.members.revision < u64::MAX - 1
    }

    /// Drop only the second set's label and grouping. Membership becomes the
    /// union of exact mounted tab IDs in the original native tab order.
    pub fn merge_second(&mut self, shown: &WorkSetsView, current: LiveTabs<'_>) -> bool {
        if !self.can_merge_second(shown, current) {
            return false;
        }
        let Some(second) = self.second.as_ref() else {
            return false;
        };
        let members = current
            .ordered
            .iter()
            .copied()
            .filter(|id| {
                self.first.members.members.contains(id) || second.members.members.contains(id)
            })
            .collect();
        self.first.members.members = members;
        self.first.members.revision += 1;
        self.revision += 1;
        self.current = WorkSetSlot::First;
        self.second = None;
        true
    }

    pub fn can_rename(
        &self,
        shown: &WorkSetsView,
        current: LiveTabs<'_>,
        name: Option<&str>,
    ) -> bool {
        if !self.is_current(shown, current) || name.is_some_and(|name| !valid_name(name)) {
            return false;
        }
        self.selected().is_some_and(|set| {
            let label = name.unwrap_or(set.default_name);
            self.other()
                .is_none_or(|(_, other)| !label.eq_ignore_ascii_case(other))
        })
    }

    pub fn rename(
        &mut self,
        shown: &WorkSetsView,
        current: LiveTabs<'_>,
        name: Option<String>,
    ) -> bool {
        if !self.can_rename(shown, current, name.as_deref()) {
            return false;
        }
        if self.current_name() == name.as_deref() {
            return true;
        }
        if !self.advance() {
            return false;
        }
        let Some(set) = self.selected_mut() else {
            return false;
        };
        set.name = name;
        true
    }

    pub fn set_active_member(
        &mut self,
        shown: &WorkSetsView,
        current: LiveTabs<'_>,
        member: bool,
    ) -> bool {
        self.is_current(shown, current)
            && self.selected_mut().is_some_and(|set| {
                set.members
                    .set_active_member(&shown.membership, current, member)
            })
    }

    pub fn chosen_member(
        &self,
        shown: &WorkSetsView,
        current: LiveTabs<'_>,
        requested: TabId,
    ) -> Option<TabId> {
        self.is_current(shown, current).then_some(())?;
        self.selected()?
            .members
            .chosen_member(&shown.membership, current, requested)
    }

    pub fn forget_closed(&mut self, owner: NonZeroU64, closed: TabId) {
        self.first.members.forget_closed(owner, closed);
        if let Some(second) = &mut self.second {
            second.members.forget_closed(owner, closed);
        }
    }

    fn is_current(&self, shown: &WorkSetsView, current: LiveTabs<'_>) -> bool {
        self.revision != u64::MAX
            && shown.current == self.current
            && shown.revision == self.revision
            && self
                .selected()
                .is_some_and(|set| set.members.is_current(&shown.membership, current))
    }

    fn selected(&self) -> Option<&NamedWorkSet> {
        match self.current {
            WorkSetSlot::First => Some(&self.first),
            WorkSetSlot::Second => self.second.as_ref(),
        }
    }

    fn selected_mut(&mut self) -> Option<&mut NamedWorkSet> {
        match self.current {
            WorkSetSlot::First => Some(&mut self.first),
            WorkSetSlot::Second => self.second.as_mut(),
        }
    }

    fn advance(&mut self) -> bool {
        let Some(next) = self.revision.checked_add(1) else {
            return false;
        };
        self.revision = next;
        next != u64::MAX
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 20
        && name.trim() == name
        && name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b' ' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_exhaustion_does_not_drop_the_second_group() {
        let owner = NonZeroU64::MIN;
        let tab = TabId(1);
        let ordered = [tab];
        let live = LiveTabs::new(owner, NonZeroU64::MIN, tab, &ordered).unwrap();
        for first_exhausted in [false, true] {
            let mut sets = WorkSets::new(owner);
            let first = sets.observe(live).unwrap();
            assert!(sets.create_second(&first, live));
            let first = sets.observe(live).unwrap();
            assert!(sets.switch(&first, live, WorkSetSlot::Second));
            let second = sets.observe(live).unwrap();
            assert!(sets.set_active_member(&second, live, true));
            if first_exhausted {
                sets.first.members.revision = u64::MAX - 1;
            } else {
                sets.revision = u64::MAX - 1;
            }
            let shown = sets.observe(live).unwrap();
            assert!(!sets.merge_second(&shown, live));
            assert_eq!(sets.observe(live).unwrap().rows(), &[tab]);
            assert!(sets.first.members.members.is_empty());
            assert!(sets.second.is_some());
        }
    }

    #[test]
    fn transfer_overflow_or_full_destination_cannot_partially_remove_source_membership() {
        let owner = NonZeroU64::MIN;
        let tab = TabId(1);
        let order = [tab];
        let live = LiveTabs::new(owner, NonZeroU64::MIN, tab, &order).unwrap();
        for guard in 0..4 {
            let mut sets = WorkSets::new(owner);
            let initial = sets.observe(live).unwrap();
            assert!(sets.set_active_member(&initial, live, true));
            let source = sets.observe(live).unwrap();
            assert!(sets.create_second(&source, live));
            let source = sets.observe(live).unwrap();
            let reviewed = sets.move_plan(&source, live).unwrap();
            let destination = &mut sets.second.as_mut().unwrap().members;
            match guard {
                0 => sets.revision = u64::MAX - 1,
                1 => sets.first.members.revision = u64::MAX - 1,
                2 => destination.revision = u64::MAX - 1,
                _ => destination.members = (2..=7).map(TabId).collect(),
            }
            let expected = sets.second.as_ref().unwrap().members.members.clone();
            let source = sets.observe(live).unwrap();
            assert!(sets.move_plan(&source, live).is_none());
            assert!(!sets.move_active(&source, live, &reviewed));
            assert_eq!(sets.first.members.members, [tab]);
            assert_eq!(sets.second.as_ref().unwrap().members.members, expected);
        }
    }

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
