//! One explicit choice to reopen a root from an already granted bookmark read.
//! No paths, storage, network, CEF, or controls. The native adapter must still
//! prove primary normal-window ownership and a genuine separate Open action.

use std::num::NonZeroU64;

use url::Url;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Source<W, T, K> {
    pub(super) window: W,
    pub(super) tab: T,
    pub(super) browser: i32,
    pub(super) ticket: K,
    pub(super) document: u64,
    pub(super) generation: u64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct ReviewId {
    scope: NonZeroU64,
    sequence: NonZeroU64,
}

pub(super) struct PresentedReview {
    pub(super) id: ReviewId,
    pub(super) host: String,
    pub(super) secure: bool,
    pub(super) port: u16,
}

pub(super) struct Reopen<W, T, K> {
    window: W,
    scope: NonZeroU64,
    root: Url,
    last: u64,
    pending: Option<(ReviewId, Source<W, T, K>)>,
}

/// An opaque site root checked with the same policy used by first-create.
pub(super) struct ExactRoot(Url);

impl ExactRoot {
    pub(super) fn parse(
        exact_root: &str,
        parse_exact_root: fn(&str) -> Option<Url>,
    ) -> Option<Self> {
        let root = parse_exact_root(exact_root)?;
        if root.as_str() != exact_root
            || !matches!(root.scheme(), "http" | "https")
            || root.authority().contains('@')
            || root.path() != "/"
            || root.query().is_some()
            || root.fragment().is_some()
        {
            return None;
        }
        let host = root.host_str()?;
        if host.is_empty()
            || host.len() > 253
            || !host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
        {
            return None;
        }
        root.port_or_known_default()?;
        Some(Self(root))
    }
}

impl<W: Copy + Eq, T: Copy + Eq, K: Copy + Eq> Reopen<W, T, K> {
    pub(super) fn from_granted_root(window: W, read_scope: NonZeroU64, root: ExactRoot) -> Self {
        Self {
            window,
            scope: read_scope,
            root: root.0,
            last: 0,
            pending: None,
        }
    }

    /// Begin from an owned, visible review control, not from a page callback.
    pub(super) fn begin(&mut self, current: Source<W, T, K>) -> Option<PresentedReview> {
        if self.pending.is_some()
            || current.window != self.window
            || current.browser <= 0
            || !(1..u64::MAX).contains(&current.document)
            || !(1..u64::MAX).contains(&current.generation)
        {
            return None;
        }
        let sequence = NonZeroU64::new(self.last.checked_add(1)?)?;
        let id = ReviewId {
            scope: self.scope,
            sequence,
        };
        let host = self.root.host_str()?.to_owned();
        let port = self.root.port_or_known_default()?;
        self.last = sequence.get();
        self.pending = Some((id, current));
        Some(PresentedReview {
            id,
            host,
            secure: self.root.scheme() == "https",
            port,
        })
    }

    pub(super) fn revoke(&mut self) {
        self.pending = None;
    }

    pub(super) fn revoke_exact(&mut self, id: ReviewId) -> bool {
        if !self.pending.as_ref().is_some_and(|pending| pending.0 == id) {
            return false;
        }
        self.revoke();
        true
    }

    /// Only the exact current native Open action can authorize a request.
    /// A stale ID neither authorizes nor consumes a newer review.
    pub(super) fn confirm(
        &mut self,
        id: ReviewId,
        current: Option<Source<W, T, K>>,
    ) -> Option<OpenRequest<W, T, K>> {
        if self.pending.as_ref()?.0 != id {
            return None;
        }
        let (_, reviewed) = self.pending.take()?;
        if current != Some(reviewed) {
            return None;
        }
        Some(OpenRequest {
            scope: self.scope,
            reviewed,
            root: self.root.clone(),
        })
    }
}

/// Can be consumed only once, after releasing the mutable intent borrow.
/// Do not queue a navigation; a native adapter dispatches on the UI thread.
pub(super) struct OpenRequest<W, T, K> {
    scope: NonZeroU64,
    reviewed: Source<W, T, K>,
    root: Url,
}

impl<W: Eq, T: Eq, K: Eq> OpenRequest<W, T, K> {
    pub(super) fn dispatch<R>(
        self,
        current_scope: Option<NonZeroU64>,
        current: Option<Source<W, T, K>>,
        dispatch: impl FnOnce(&Url) -> R,
    ) -> Option<R> {
        if current_scope != Some(self.scope) || current != Some(self.reviewed) {
            return None;
        }
        Some(dispatch(&self.root))
    }
}
