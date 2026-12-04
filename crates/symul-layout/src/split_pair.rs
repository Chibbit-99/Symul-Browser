//! Window-local pairing decisions for already known opaque pane identities.
//! This model does not create, attach, focus, or store any browser view.

use crate::{
    SplitFraction,
    divider::{Divider, PaneWidths},
};

pub const MIN_PANE_WIDTH: u32 = 240;
pub const SPLIT_GUTTER: u32 = 8;

/// Distinguishes an explicit pair assignment from an older one, even when
/// the same two identities are paired again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PairRevision(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SplitProjection<T> {
    Empty,
    Single {
        active: T,
        /// The pair is retained logically but cannot fit at this width.
        suspended: bool,
    },
    Paired {
        leading: T,
        trailing: T,
        active: T,
        revision: PairRevision,
        widths: PaneWidths,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Selection<T> {
    Empty,
    Single(T),
    Pair {
        leading: T,
        trailing: T,
        active: T,
        revision: PairRevision,
    },
}

/// The leading pane is the previously active identity; the trailing pane
/// is an existing peer the user explicitly chose. Narrower widths only
/// affect projection, never reorder or dispose either identity.
pub struct SplitPair<T> {
    selection: Selection<T>,
    last_revision: u64,
}

impl<T> Default for SplitPair<T> {
    fn default() -> Self {
        Self {
            selection: Selection::Empty,
            last_revision: 0,
        }
    }
}

impl<T: Copy + Eq> SplitPair<T> {
    /// Choose ordinary single-pane mode. Stale/nonlive identities leave
    /// the previous selection unchanged.
    pub fn show_single(&mut self, active: T, is_live: impl Fn(T) -> bool) -> bool {
        if !is_live(active) {
            return false;
        }
        self.selection = Selection::Single(active);
        true
    }

    /// Pair the existing single active pane with a second live identity.
    /// Replacing either member requires an explicit return to single mode.
    pub fn pair_with(&mut self, trailing: T, is_live: impl Fn(T) -> bool) -> bool {
        let Selection::Single(leading) = self.selection else {
            return false;
        };
        if leading == trailing || !is_live(leading) || !is_live(trailing) {
            return false;
        }
        let Some(revision) = self.last_revision.checked_add(1) else {
            return false;
        };
        self.last_revision = revision;
        self.selection = Selection::Pair {
            leading,
            trailing,
            active: leading,
            revision: PairRevision(revision),
        };
        true
    }

    /// Accept focus only for a visible member of the current assignment.
    /// The caller must supply the current width and liveness, not a cached
    /// resize or an assumption from an event's originating pane.
    pub fn focus_visible(
        &mut self,
        revision: PairRevision,
        target: T,
        width: u32,
        is_live: impl Fn(T) -> bool,
    ) -> bool {
        let Selection::Pair {
            leading,
            trailing,
            active,
            revision: current,
        } = &mut self.selection
        else {
            return false;
        };
        if revision != *current
            || (target != *leading && target != *trailing)
            || !is_live(*leading)
            || !is_live(*trailing)
            || divider(width).is_none()
        {
            return false;
        }
        *active = target;
        true
    }

    /// Leave split preview with the most recently focused member selected.
    pub fn unpair(&mut self) -> bool {
        let Selection::Pair { active, .. } = self.selection else {
            return false;
        };
        self.selection = Selection::Single(active);
        true
    }

    pub fn close(&mut self, closed: T) -> bool {
        self.reconcile_live(|id| id != closed)
    }

    /// Drop missing members; never promote an unrelated tab or resurrect
    /// a closed pane after widening. The host chooses any replacement.
    pub fn reconcile_live(&mut self, is_live: impl Fn(T) -> bool) -> bool {
        let previous = self.selection;
        self.selection = match previous {
            Selection::Single(active) if !is_live(active) => Selection::Empty,
            Selection::Pair {
                leading, trailing, ..
            } => match (is_live(leading), is_live(trailing)) {
                (true, true) => previous,
                (true, false) => Selection::Single(leading),
                (false, true) => Selection::Single(trailing),
                (false, false) => Selection::Empty,
            },
            _ => previous,
        };
        self.selection != previous
    }

    /// Project the retained assignment; callers reconcile host-side closures
    /// first. Changing width here cannot modify the pair or focused member.
    pub fn project(&self, width: u32) -> SplitProjection<T> {
        match self.selection {
            Selection::Empty => SplitProjection::Empty,
            Selection::Single(active) => SplitProjection::Single {
                active,
                suspended: false,
            },
            Selection::Pair {
                leading,
                trailing,
                active,
                revision,
            } => match divider(width) {
                Some(divider) => SplitProjection::Paired {
                    leading,
                    trailing,
                    active,
                    revision,
                    widths: divider.preferred(SplitFraction::default()),
                },
                None => SplitProjection::Single {
                    active,
                    suspended: true,
                },
            },
        }
    }
}

fn divider(width: u32) -> Option<Divider> {
    Divider::fit(width, SPLIT_GUTTER, MIN_PANE_WIDTH, MIN_PANE_WIDTH)
}
