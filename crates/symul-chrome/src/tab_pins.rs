//! A reorder proposal for pinning one tab in an existing live strip.
//!
//! No browser state is changed here. The native owner must retain the exact
//! window scope and revalidate the proposal before applying a whole-strip update.

use std::num::NonZeroU64;

use crate::TabId;

/// Symul's current desktop tab limit. This is not a limit on the portable Chrome
/// model as a whole; it bounds the input accepted by this particular policy.
pub const MAX_PIN_STRIP: usize = 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PinScope {
    pub owner: NonZeroU64,
    pub revision: NonZeroU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PinTab {
    pub id: TabId,
    pub pinned: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PinIntent {
    pub scope: PinScope,
    pub tab: TabId,
    pub pinned: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PinError {
    StaleScope,
    TooManyTabs,
    DuplicateTab,
    BrokenPrefix,
    MissingTab,
}

#[derive(Debug, Eq, PartialEq)]
pub struct PinPlan {
    scope: PinScope,
    before: Vec<PinTab>,
    after: Vec<PinTab>,
}

impl PinPlan {
    /// Only the same window/revision and exact before-image can use this plan.
    /// A caller must commit this all at once or not at all.
    pub fn order_if_current(&self, scope: PinScope, ordered: &[PinTab]) -> Option<&[PinTab]> {
        (scope == self.scope && ordered == self.before.as_slice()).then_some(self.after.as_slice())
    }
}

/// The input has one prefix of pinned tabs, followed by the remaining tabs.
/// Pinning appends to that prefix; unpinning inserts at the start of the
/// unpinned group. Other identities and their relative order stay intact.
/// Requesting the existing pin state is a valid no-op.
pub fn plan_pin(
    scope: PinScope,
    ordered: &[PinTab],
    intent: PinIntent,
) -> Result<Option<PinPlan>, PinError> {
    if scope != intent.scope {
        return Err(PinError::StaleScope);
    }
    if ordered.len() > MAX_PIN_STRIP {
        return Err(PinError::TooManyTabs);
    }

    let pinned_count = ordered.iter().take_while(|tab| tab.pinned).count();
    let mut target = None;
    for (index, tab) in ordered.iter().enumerate() {
        if ordered[..index].iter().any(|earlier| earlier.id == tab.id) {
            return Err(PinError::DuplicateTab);
        }
        if tab.pinned && index >= pinned_count {
            return Err(PinError::BrokenPrefix);
        }
        if tab.id == intent.tab {
            target = Some(index);
        }
    }
    let target = target.ok_or(PinError::MissingTab)?;
    if ordered[target].pinned == intent.pinned {
        return Ok(None);
    }

    let mut after = ordered.to_vec();
    let mut changed = after.remove(target);
    changed.pinned = intent.pinned;
    // In the unpin case the target was in the prefix and has already been
    // removed. A valid prefix with that target necessarily had length >= 1.
    let destination = if intent.pinned {
        pinned_count
    } else {
        pinned_count - 1
    };
    after.insert(destination, changed);
    Ok(Some(PinPlan {
        scope,
        before: ordered.to_vec(),
        after,
    }))
}
