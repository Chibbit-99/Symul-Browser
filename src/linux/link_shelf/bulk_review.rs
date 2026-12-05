//! One-use, in-memory review of exact verified roots from this window.
//! Native code must freshly authenticate every candidate on both calls.

use std::{
    num::{NonZeroI32, NonZeroU64},
    rc::Rc,
};

use symul_chrome::TabId;
use symul_library_model::bookmark_tree::FolderId;
use url::Url;

use super::{LIMIT, eligible_site};

const MAX_CANDIDATES: usize = 6;

/// Process-local identity. Clones remain the same window; a new key cannot
/// accidentally match a closed window even if a platform handle gets reused.
#[derive(Clone)]
pub(in crate::linux) struct WindowKey(Rc<()>);

impl WindowKey {
    pub(in crate::linux) fn new() -> Self {
        Self(Rc::new(()))
    }
}

impl PartialEq for WindowKey {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for WindowKey {}

#[derive(Clone, Eq, PartialEq)]
pub(super) struct Scope {
    window: WindowKey,
    parent: Option<FolderId>,
}

impl Scope {
    pub(super) fn new(window: &WindowKey, parent: Option<FolderId>) -> Self {
        Self {
            window: window.clone(),
            parent,
        }
    }
}

#[derive(Clone, Eq, PartialEq)]
pub(in crate::linux) struct Candidate {
    window: WindowKey,
    tab: TabId,
    browser_id: NonZeroI32,
    document_revision: NonZeroU64,
    root: Url,
}

impl Candidate {
    /// Checks only the exact root syntax and stamp shape, not provenance.
    /// The caller must bind the tab, browser and revision to a fresh receipt
    /// in the same mounted native window. No raw address is retained.
    pub(in crate::linux) fn new(
        window: &WindowKey,
        tab: TabId,
        browser_id: i32,
        document_revision: u64,
        address: &str,
    ) -> Option<Self> {
        if browser_id < 0 || document_revision == u64::MAX {
            return None;
        }
        Some(Self {
            window: window.clone(),
            tab,
            browser_id: NonZeroI32::new(browser_id)?,
            document_revision: NonZeroU64::new(document_revision)?,
            root: eligible_site::parse(address)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Rejection {
    TooManyCandidates,
    DuplicateOwner,
    ForeignWindow,
    Changed,
    AtCapacity,
    NothingToSave,
}

/// Owns only bounded typed stamps and canonical roots, not browser pointers,
/// paths, titles, prior shelf URLs, or a reusable save token.
pub(super) struct Review {
    scope: Scope,
    all_candidates: Vec<Candidate>,
    new_roots: Vec<Url>,
}

impl Review {
    /// Accepts logical strip order, independent of which tabs fit in chrome.
    /// Only roots absent from the entire shelf are offered for saving.
    pub(super) fn prepare(
        scope: Scope,
        candidates: &[Candidate],
        all_saved: &[&Url],
    ) -> Result<Self, Rejection> {
        validate_candidates(&scope, candidates)?;
        let new_roots = additions(candidates, all_saved)?;
        Ok(Self {
            scope,
            all_candidates: candidates.to_vec(),
            new_roots,
        })
    }

    /// Exact planned additions for user review, in first-in logical order.
    pub(super) fn roots(&self) -> &[Url] {
        &self.new_roots
    }

    /// Consumes the review on success or failure. Fresh sampling is a
    /// separate native authority. Every stamp must match, even when two
    /// tabs produced one displayed root or a root was already saved.
    pub(super) fn save(
        self,
        scope: &Scope,
        fresh: &[Candidate],
        all_saved: &[&Url],
    ) -> Result<Vec<Url>, Rejection> {
        if scope.window != self.scope.window {
            return Err(Rejection::ForeignWindow);
        }
        validate_candidates(scope, fresh)?;
        if scope != &self.scope || fresh != self.all_candidates.as_slice() {
            return Err(Rejection::Changed);
        }
        let additions = additions(fresh, all_saved)?;
        if additions != self.new_roots {
            return Err(Rejection::Changed);
        }
        Ok(additions)
    }
}

fn validate_candidates(scope: &Scope, candidates: &[Candidate]) -> Result<(), Rejection> {
    if candidates.len() > MAX_CANDIDATES {
        return Err(Rejection::TooManyCandidates);
    }
    for (index, candidate) in candidates.iter().enumerate() {
        if candidate.window != scope.window {
            return Err(Rejection::ForeignWindow);
        }
        if candidates[..index]
            .iter()
            .any(|prior| prior.tab == candidate.tab || prior.browser_id == candidate.browser_id)
        {
            return Err(Rejection::DuplicateOwner);
        }
    }
    Ok(())
}

fn additions(candidates: &[Candidate], all_saved: &[&Url]) -> Result<Vec<Url>, Rejection> {
    if all_saved.len() > LIMIT {
        return Err(Rejection::AtCapacity);
    }

    let mut roots = Vec::new();
    for candidate in candidates {
        let root = &candidate.root;
        if !all_saved.contains(&root) && !roots.contains(root) {
            roots.push(root.clone());
        }
    }

    if roots.is_empty() {
        return Err(Rejection::NothingToSave);
    }
    if roots.len() > LIMIT - all_saved.len() {
        return Err(Rejection::AtCapacity);
    }
    Ok(roots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use symul_chrome::Chrome;

    fn make_candidates(window: &WindowKey, roots: &[&str]) -> Vec<Candidate> {
        let mut model = Chrome::default();
        roots
            .iter()
            .zip(1..)
            .map(|(root, id)| Candidate::new(window, model.open_tab("").unwrap(), id, 1, root))
            .collect::<Option<_>>()
            .unwrap()
    }

    #[test]
    fn follows_logical_order_dedupes_exact_roots_and_keeps_old_shelf_entries() {
        let window = WindowKey::new();
        let scope = Scope::new(&window, Some(FolderId(1)));
        let candidates = make_candidates(
            &window,
            &[
                "https://z.test/",
                "https://a.test/",
                "https://z.test/",
                "https://already.test/",
                "http://z.test/",
                "https://z.test:8443/",
            ],
        );
        let previously_saved = Url::parse("https://already.test/").unwrap();
        let saved = [&previously_saved];
        let review = Review::prepare(scope.clone(), &candidates, &saved).unwrap();
        let expected = [
            "https://z.test/",
            "https://a.test/",
            "http://z.test/",
            "https://z.test:8443/",
        ];
        assert_eq!(
            review.roots().iter().map(Url::as_str).collect::<Vec<_>>(),
            expected
        );
        let additions = review.save(&scope, &candidates, &saved).unwrap();
        assert_eq!(
            additions.iter().map(Url::as_str).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(previously_saved.as_str(), "https://already.test/");
    }

    #[test]
    fn rejects_any_changed_receipt_including_a_deduped_or_already_saved_tab() {
        let window = WindowKey::new();
        let scope = Scope::new(&window, None);
        let candidates = make_candidates(
            &window,
            &[
                "https://new.test/",
                "https://new.test/",
                "https://saved.test/",
            ],
        );
        let prior = Url::parse("https://saved.test/").unwrap();
        for index in 0..candidates.len() {
            let review = Review::prepare(scope.clone(), &candidates, &[&prior]).unwrap();
            let mut fresh = candidates.clone();
            fresh[index].document_revision = NonZeroU64::new(2).unwrap();
            assert_eq!(
                review.save(&scope, &fresh, &[&prior]),
                Err(Rejection::Changed)
            );
        }
        for fresh in [
            candidates[..2].to_vec(),
            vec![
                candidates[1].clone(),
                candidates[0].clone(),
                candidates[2].clone(),
            ],
            {
                let mut changed = candidates.clone();
                changed[1].browser_id = NonZeroI32::new(99).unwrap();
                changed
            },
            {
                let mut changed = candidates.clone();
                changed[1].root = Url::parse("https://different.test/").unwrap();
                changed
            },
        ] {
            let review = Review::prepare(scope.clone(), &candidates, &[&prior]).unwrap();
            assert_eq!(
                review.save(&scope, &fresh, &[&prior]),
                Err(Rejection::Changed)
            );
        }
    }

    #[test]
    fn rejects_foreign_window_even_if_local_tab_and_browser_numbers_match() {
        let window = WindowKey::new();
        let foreign = WindowKey::new();
        let scope = Scope::new(&window, None);
        let candidates = make_candidates(&window, &["https://new.test/"]);
        let outsiders = make_candidates(&foreign, &["https://new.test/"]);
        assert_eq!(
            Review::prepare(scope.clone(), &outsiders, &[]).err(),
            Some(Rejection::ForeignWindow)
        );
        let review = Review::prepare(scope.clone(), &candidates, &[]).unwrap();
        assert_eq!(
            review.save(&scope, &outsiders, &[]),
            Err(Rejection::ForeignWindow)
        );
        let review = Review::prepare(scope, &candidates, &[]).unwrap();
        assert_eq!(
            review.save(&Scope::new(&foreign, None), &candidates, &[]),
            Err(Rejection::ForeignWindow)
        );
    }

    #[test]
    fn rejects_scope_change_and_does_not_silently_drop_changed_additions() {
        let window = WindowKey::new();
        let scope = Scope::new(&window, Some(FolderId(1)));
        let candidates = make_candidates(&window, &["https://a.test/", "https://b.test/"]);
        let review = Review::prepare(scope.clone(), &candidates, &[]).unwrap();
        assert_eq!(
            review.save(&Scope::new(&window, None), &candidates, &[]),
            Err(Rejection::Changed)
        );
        let a = Url::parse("https://a.test/").unwrap();
        let review = Review::prepare(scope.clone(), &candidates, &[]).unwrap();
        assert_eq!(
            review.save(&scope, &candidates, &[&a]),
            Err(Rejection::Changed)
        );
        let review = Review::prepare(scope.clone(), &candidates, &[&a]).unwrap();
        assert_eq!(
            review.save(&scope, &candidates, &[]),
            Err(Rejection::Changed)
        );
    }

    #[test]
    fn applies_both_global_limits_before_returning_any_new_root() {
        let window = WindowKey::new();
        let scope = Scope::new(&window, None);
        let candidates = make_candidates(&window, &["https://new.test/"; 7]);
        assert_eq!(
            Review::prepare(scope.clone(), &candidates, &[]).err(),
            Some(Rejection::TooManyCandidates)
        );
        let mut duplicate_owner = candidates[..2].to_vec();
        duplicate_owner[1].browser_id = duplicate_owner[0].browser_id;
        assert_eq!(
            Review::prepare(scope.clone(), &duplicate_owner, &[]).err(),
            Some(Rejection::DuplicateOwner)
        );
        let prior: Vec<_> = (0..LIMIT)
            .map(|i| Url::parse(&format!("https://old.test/{i}")).unwrap())
            .collect();
        let saved: Vec<_> = prior.iter().collect();
        assert_eq!(
            Review::prepare(scope.clone(), &candidates[..1], &saved).err(),
            Some(Rejection::AtCapacity)
        );
        let review = Review::prepare(scope.clone(), &candidates[..6], &saved[..5]).unwrap();
        assert_eq!(review.roots().len(), 1);
        assert_eq!(
            review.save(&scope, &candidates[..6], &saved),
            Err(Rejection::AtCapacity)
        );
        assert_eq!(
            Review::prepare(scope.clone(), &[], &saved).err(),
            Some(Rejection::NothingToSave)
        );
        let already = Url::parse("https://new.test/").unwrap();
        assert_eq!(
            Review::prepare(scope, &candidates[..1], &[&already]).err(),
            Some(Rejection::NothingToSave)
        );
    }

    #[test]
    fn candidate_constructor_rejects_nonroots_and_unusable_stamps() {
        let window = WindowKey::new();
        let id = Chrome::default().open_tab("").unwrap();
        for address in [
            "data:text/html,Start",
            "https://example.test/private",
            "https://example.test/?token=private",
            "https://example.test/#fragment",
            "https://user:pass@example.test/",
            "https://example.test:443/",
            "https://Example.test/",
        ] {
            assert!(Candidate::new(&window, id, 1, 1, address).is_none());
        }
        for (browser, revision) in [(-1, 1), (0, 1), (1, 0), (1, u64::MAX)] {
            assert!(
                Candidate::new(&window, id, browser, revision, "https://example.test/").is_none()
            );
        }
    }
}
