//! Owner-side reopen bridge for the one bookmark already granted at startup.
//! No paths, reads, writes, native view handles, or navigation of its own.

use std::{
    cell::{Cell, RefCell},
    num::NonZeroU64,
};

use symul_bookmark_store::{Record, Snapshot};
use url::Url;

use super::bookmark_reopen_intent::{ExactRoot, PresentedReview, Reopen, ReviewId, Source};

/// Deliberately neither clonable nor printable. Keep this separate from the
/// display-only preview and move it to the one primary normal window.
pub(super) struct GrantedRoot(ExactRoot);

impl GrantedRoot {
    /// Project from the same validated snapshot that produced the preview.
    /// This first version recognizes precisely the shape that first-save writes.
    pub(super) fn from_snapshot(
        snapshot: &Snapshot,
        parse_exact_root: fn(&str) -> Option<Url>,
    ) -> Option<Self> {
        let [
            Record::Link {
                id: 1,
                parent: None,
                order: 0,
                url,
                ..
            },
        ] = snapshot.records()
        else {
            return None;
        };
        Some(Self(ExactRoot::parse(url, parse_exact_root)?))
    }
}

/// One startup scope and one owner. No live reload, saving, or scope fallback.
pub(super) struct Flow<W, T, K> {
    scope: NonZeroU64,
    // A native capture can reenter UI callbacks. Any revoke/new review that
    // occurs between captures invalidates prior authorization, even if the
    // caller reports the same source identifiers afterward.
    epoch: Cell<u64>,
    // The intent has consumed this review, but it is still revocable until
    // the second capture returns and dispatch begins.
    capturing: Cell<Option<(ReviewId, u64)>>,
    intent: RefCell<Option<Reopen<W, T, K>>>,
}

struct CaptureGuard<'a>(&'a Cell<Option<(ReviewId, u64)>>);

impl Drop for CaptureGuard<'_> {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

impl<W: Copy + Eq, T: Copy + Eq, K: Copy + Eq> Flow<W, T, K> {
    pub(super) fn new(primary: W, scope: NonZeroU64, grant: GrantedRoot) -> Self {
        Self {
            scope,
            epoch: Cell::new(0),
            capturing: Cell::new(None),
            intent: RefCell::new(Some(Reopen::from_granted_root(primary, scope, grant.0))),
        }
    }

    /// Only an owned native bookmark review control should call this. It
    /// yields a redacted site description, not a navigable URL.
    pub(super) fn review(&self, current: Source<W, T, K>) -> Option<PresentedReview> {
        let next = self.epoch.get().checked_add(1)?;
        if next == u64::MAX {
            return None;
        }
        let review = self
            .intent
            .try_borrow_mut()
            .ok()?
            .as_mut()?
            .begin(current)?;
        self.epoch.set(next);
        Some(review)
    }

    /// Cancel only the review that owned the retiring native controls.
    pub(super) fn cancel(&self, id: ReviewId) -> bool {
        let epoch = self.epoch.get();
        let pending = self
            .intent
            .borrow_mut()
            .as_mut()
            .is_some_and(|intent| intent.revoke_exact(id));
        if !pending && self.capturing.get() != Some((id, epoch)) {
            return false;
        }
        self.epoch.set(epoch.saturating_add(1));
        true
    }

    /// End the review on dismissal, ownership change, or native deactivation.
    pub(super) fn dismiss(&self) {
        self.revoke(false);
    }

    /// Permanently remove authority on grant/owner loss. A dismissed view can
    /// be reopened; a dropped grant cannot.
    pub(super) fn remove_grant(&self) {
        self.revoke(true);
    }

    fn revoke(&self, remove_grant: bool) {
        self.epoch.set(self.epoch.get().saturating_add(1));
        // No external callbacks execute while this private state is borrowed.
        let mut state = self.intent.borrow_mut();
        if remove_grant {
            *state = None;
        } else if let Some(intent) = state.as_mut() {
            intent.revoke();
        }
    }

    /// Call only for the separate, exact native Open button activation. Each
    /// capture returns None unless that control and its primary normal window,
    /// tab, native browser ticket, document, and menu lifetime are still live.
    /// The second capture occurs after releasing every intent borrow.
    pub(super) fn open<R>(
        &self,
        id: ReviewId,
        mut capture: impl FnMut() -> Option<Source<W, T, K>>,
        navigate: impl FnOnce(&Url) -> R,
    ) -> Option<R> {
        let epoch = self.epoch.get();
        if epoch == u64::MAX || self.capturing.get().is_some() {
            return None;
        }
        let current = capture();
        if self.epoch.get() != epoch {
            return None;
        }
        let request = self
            .intent
            .try_borrow_mut()
            .ok()?
            .as_mut()?
            .confirm(id, current)?;
        let current = {
            self.capturing.set(Some((id, epoch)));
            let _guard = CaptureGuard(&self.capturing);
            capture()
        };
        if self.epoch.get() != epoch {
            return None;
        }
        request.dispatch(Some(self.scope), current, navigate)
    }
}
