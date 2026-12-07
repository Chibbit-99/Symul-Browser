//! Single-use native intent boundary; standalone review state does no I/O.
use std::num::{NonZeroI32, NonZeroU64};

use symul_bookmark_store::{Error, Record, Snapshot};
use url::Url;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Source<W, T> {
    pub(super) window: W,
    pub(super) tab: T,
    pub(super) browser: NonZeroI32,
    pub(super) document: NonZeroU64,
}

#[derive(Clone, Eq, PartialEq)]
pub(super) struct Capture<W, T> {
    source: Source<W, T>,
    root: Url,
}

impl<W, T> Capture<W, T> {
    /// The adapter supplies the transient with_bulk_address value and existing
    /// Session Links exact-root parser, not omnibox text or a synthesized URL.
    /// Window, Tabs, Browser/View, and lifetime identities already must match.
    pub(super) fn from_live_root(
        source: Source<W, T>,
        raw: &str,
        parse_exact_root: fn(&str) -> Option<Url>,
    ) -> Option<Self> {
        if source.browser.get() <= 0 || source.document.get() == u64::MAX {
            return None;
        }
        let root = parse_exact_root(raw)?;
        if root.as_str() != raw {
            return None;
        }
        let capture = Self { source, root };
        capture.host()?;
        Some(capture)
    }

    fn host(&self) -> Option<&str> {
        let host = self.root.host_str()?;
        (!host.is_empty()
            && host.len() <= 253
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b)))
        .then_some(host)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct ReviewId(NonZeroU64);

pub(super) struct PresentedReview {
    pub(super) id: ReviewId,
    pub(super) host: String,
    pub(super) secure: bool,
    pub(super) port: u16,
}

struct Pending<W, T> {
    id: ReviewId,
    capture: Capture<W, T>,
}

/// D is a moved OwnedBookmarkDirectory in the app, an inert token in tests.
/// There is no path here. The ordinary read-only preview never creates this.
pub(super) struct CreateReview<W, T, D> {
    window: W,
    chosen: Option<D>,
    pending: Option<Pending<W, T>>,
    last: u64,
}

impl<W: Copy + Eq, T: Eq, D> CreateReview<W, T, D> {
    pub(super) fn new(window: W, explicit_create_selection: D) -> Self {
        Self {
            window,
            chosen: Some(explicit_create_selection),
            pending: None,
            last: 0,
        }
    }

    /// Only a distinct, owned, real native review action calls this.
    pub(super) fn begin(&mut self, capture: Capture<W, T>) -> Option<PresentedReview> {
        if self.chosen.is_none() || self.pending.is_some() || capture.source.window != self.window {
            return None;
        }
        let id = ReviewId(NonZeroU64::new(self.last.checked_add(1)?)?);
        let host = capture.host()?.to_owned();
        let secure = capture.root.scheme() == "https";
        let port = capture.root.port_or_known_default()?;
        self.last = id.0.get();
        self.pending = Some(Pending { id, capture });
        Some(PresentedReview {
            id,
            host,
            secure,
            port,
        })
    }

    /// Revoke on dismissal, tab/URL/load generation change, deactivation,
    /// destruction, and any transition away from confirmed native review.
    pub(super) fn revoke(&mut self) {
        self.pending = None;
    }

    /// Exact registered Confirm control only, after a fresh native capture.
    /// Stale actions cannot consume a newer review. Successful authorization
    /// consumes the chosen descriptor even if the worker later fails to start.
    pub(super) fn confirm(
        &mut self,
        id: ReviewId,
        current: Option<Capture<W, T>>,
    ) -> Option<ConfirmedSave<D>> {
        if self.pending.as_ref()?.id != id {
            return None;
        }
        let pending = self.pending.take()?;
        if current.as_ref() != Some(&pending.capture) {
            return None;
        }
        Some(ConfirmedSave {
            chosen: self.chosen.take()?,
            root: pending.capture.root,
        })
    }
}

/// Non-Clone exact invocation; dropping it before dispatch has no effects.
pub(super) struct ConfirmedSave<D> {
    chosen: D,
    root: Url,
}

impl<D> ConfirmedSave<D> {
    /// Call on an eventual worker, not CEF's UI thread. The worker consumes
    /// the descriptor via the no-replace writer; this conversion never writes.
    pub(super) fn into_work(self) -> Result<(D, Snapshot), Error> {
        let host = self
            .root
            .host_str()
            .ok_or(Error::InvalidData("missing reviewed host"))?;
        let snapshot = Snapshot::new(vec![Record::Link {
            id: 1,
            parent: None,
            order: 0,
            title: host.to_owned(),
            url: self.root.as_str().to_owned(),
        }])?;
        Ok((self.chosen, snapshot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestCapture = Capture<u64, u64>;
    const ROOT: &str = "https://site.example/";

    // Restricted synthetic adapter, not the product policy oracle.
    fn fixture_root(raw: &str) -> Option<Url> {
        matches!(raw, ROOT | "http://peer.example:8080/").then(|| Url::parse(raw).unwrap())
    }

    fn capture(w: u64, t: u64, b: i32, d: u64, raw: &str) -> Option<TestCapture> {
        TestCapture::from_live_root(
            Source {
                window: w,
                tab: t,
                browser: NonZeroI32::new(b)?,
                document: NonZeroU64::new(d)?,
            },
            raw,
            fixture_root,
        )
    }

    #[test]
    fn one_confirmation_emits_the_exact_selected_snapshot_once() {
        let mut state = CreateReview::new(1, "inert descriptor token");
        let source = capture(1, 2, 3, 4, ROOT).unwrap();
        let review = state.begin(source.clone()).unwrap();
        assert_eq!(review.host, "site.example");
        assert!(review.secure);
        assert_eq!(review.port, 443);
        let save = state.confirm(review.id, Some(source.clone())).unwrap();
        assert!(state.confirm(review.id, Some(source.clone())).is_none());
        assert!(state.begin(source).is_none());
        let (chosen, snapshot) = save.into_work().unwrap();
        assert_eq!(chosen, "inert descriptor token");
        assert_eq!(
            snapshot.records(),
            [Record::Link {
                id: 1,
                parent: None,
                order: 0,
                title: "site.example".to_owned(),
                url: ROOT.to_owned(),
            }]
        );
    }

    #[test]
    fn stale_id_cannot_consume_new_review_but_changed_identity_revokes_it() {
        for changed in [
            None,
            capture(2, 2, 3, 4, ROOT),
            capture(1, 9, 3, 4, ROOT),
            capture(1, 2, 9, 4, ROOT),
            capture(1, 2, 3, 9, ROOT),
            capture(1, 2, 3, 4, "http://peer.example:8080/"),
        ] {
            let mut state = CreateReview::new(1, "inert");
            let source = capture(1, 2, 3, 4, ROOT).unwrap();
            let first = state.begin(source.clone()).unwrap();
            state.revoke();
            let next = state.begin(source.clone()).unwrap();
            assert!(state.confirm(first.id, Some(source.clone())).is_none());
            assert!(state.confirm(next.id, changed).is_none());
            assert!(state.confirm(next.id, Some(source.clone())).is_none());
            assert!(state.begin(source).is_some());
        }
    }

    #[test]
    fn foreign_window_unknown_stamps_and_ineligible_addresses_cannot_arm() {
        let mut state = CreateReview::new(1, "inert");
        assert!(state.begin(capture(2, 2, 3, 4, ROOT).unwrap()).is_none());
        assert!(capture(1, 2, 0, 4, ROOT).is_none());
        assert!(capture(1, 2, -1, 4, ROOT).is_none());
        assert!(capture(1, 2, 3, 0, ROOT).is_none());
        assert!(capture(1, 2, 3, u64::MAX, ROOT).is_none());
        assert!(capture(1, 2, 3, 4, "https://site.example/?data").is_none());
    }
}
