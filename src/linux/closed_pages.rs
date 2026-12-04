//! A window-local stack of URLs from verified, explicit individual tab closes.
//! This never saves tab state, history, or anything to disk.

use std::{collections::VecDeque, rc::Rc};

use symul_chrome::TabId;
use url::Url;

const MAX_CLOSED: usize = 6;
const MAX_URL_BYTES: usize = 2048;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Owner {
    tab: TabId,
    browser: i32,
}

impl Owner {
    pub(super) fn new(tab: TabId, browser: i32) -> Option<Self> {
        (browser > 0).then_some(Self { tab, browser })
    }
}

struct CloseCandidate {
    owner: Owner,
    url: String,
    detached: bool,
}

#[derive(Clone)]
pub(super) struct ReopenEntry(Rc<str>);

impl ReopenEntry {
    pub(super) fn url(&self) -> &str {
        &self.0
    }
}

#[derive(Default)]
pub(super) struct ClosedPages {
    armed: Option<(Owner, String)>,
    pending: Vec<CloseCandidate>,
    entries: VecDeque<ReopenEntry>,
}

impl ClosedPages {
    /// Arm only for the duration of invoking CloseBrowser(false) for the
    /// individually selected tab. Even an accepted asynchronous DoClose does
    /// not qualify; a prior veto leaves no synchronous provenance.
    pub(super) fn arm(&mut self, owner: Owner, committed_url: &str) -> bool {
        if self.armed.is_some() {
            return false;
        }
        let Some(url) = validated_url(committed_url) else {
            return false;
        };
        self.armed = Some((owner, url));
        true
    }

    pub(super) fn disarm(&mut self, owner: Owner) {
        if self
            .armed
            .as_ref()
            .is_some_and(|(armed, _)| *armed == owner)
        {
            self.armed = None;
        }
    }

    /// The existing CEF DoClose path has just granted and queued individual
    /// tab teardown. No candidate is created from an old Requested marker.
    pub(super) fn note_ready(&mut self, owner: Owner) {
        if let Some((armed, url)) = self.armed.as_ref()
            && *armed == owner
            && self.pending.len() < MAX_CLOSED
            && !self
                .pending
                .iter()
                .any(|candidate| candidate.owner == owner)
        {
            self.pending.push(CloseCandidate {
                owner,
                url: url.clone(),
                detached: false,
            });
        }
    }

    pub(super) fn needs_snapshot(&self, owner: Owner) -> bool {
        self.pending
            .iter()
            .any(|candidate| candidate.owner == owner && !candidate.detached)
    }

    /// Called immediately before the allowed native tab View is detached,
    /// after re-reading its exact current committed main-frame URL.
    pub(super) fn mark_detached(&mut self, owner: Owner, committed_url: Option<&str>) {
        let Some(index) = self
            .pending
            .iter()
            .position(|candidate| candidate.owner == owner)
        else {
            return;
        };
        let current = committed_url.and_then(validated_url);
        if current.as_ref() == Some(&self.pending[index].url) {
            self.pending[index].detached = true;
        } else {
            self.pending.remove(index);
        }
    }

    /// Publish only from the actual native OnBeforeClose, never from a close
    /// intent, a guessed URL, or a renderer crash.
    pub(super) fn confirm_closed(&mut self, owner: Owner, intentional: bool) {
        let Some(index) = self
            .pending
            .iter()
            .position(|candidate| candidate.owner == owner)
        else {
            return;
        };
        let candidate = self.pending.remove(index);
        if !intentional || !candidate.detached {
            return;
        }
        if self.entries.len() == MAX_CLOSED {
            let _ = self.entries.pop_front();
        }
        self.entries.push_back(ReopenEntry(Rc::from(candidate.url)));
    }

    /// Clear a pending close even when CEF supplied no trustworthy browser ID.
    pub(super) fn forget_pending_tab(&mut self, tab: TabId) {
        if self
            .armed
            .as_ref()
            .is_some_and(|(owner, _)| owner.tab == tab)
        {
            self.armed = None;
        }
        self.pending.retain(|candidate| candidate.owner.tab != tab);
    }

    pub(super) fn peek(&self) -> Option<ReopenEntry> {
        self.entries.back().cloned()
    }

    /// Remove exactly the peeked entry once the host has verified a fresh slot
    /// actually opened. A failed or full open cannot consume the entry.
    pub(super) fn consume_opened(&mut self, selected: &ReopenEntry, opened: bool) -> bool {
        if !opened {
            return false;
        }
        let Some(index) = self
            .entries
            .iter()
            .position(|entry| Rc::ptr_eq(&entry.0, &selected.0))
        else {
            return false;
        };
        self.entries.remove(index).is_some()
    }

    pub(super) fn cancel_pending(&mut self) {
        self.armed = None;
        self.pending.clear();
    }

    pub(super) fn clear_window(&mut self) {
        self.cancel_pending();
        self.entries.clear();
    }
}

fn validated_url(raw: &str) -> Option<String> {
    if raw.len() > MAX_URL_BYTES
        || raw.contains('\\')
        || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return None;
    }
    let (_, after_scheme) = raw.split_once("://")?;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.as_str().len() > MAX_URL_BYTES
    {
        return None;
    }
    Some(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use symul_chrome::Chrome;

    const PAGE: &str = "http://localhost/before-close";

    fn owners() -> (Owner, Owner) {
        let mut tabs = Chrome::default();
        (
            Owner::new(tabs.open_tab("First").unwrap(), 11).unwrap(),
            Owner::new(tabs.open_tab("Second").unwrap(), 12).unwrap(),
        )
    }

    fn add_closed(stack: &mut ClosedPages, owner: Owner, url: &str) {
        assert!(stack.arm(owner, url));
        stack.note_ready(owner);
        stack.disarm(owner);
        stack.mark_detached(owner, Some(url));
        stack.confirm_closed(owner, true);
    }

    #[test]
    fn ready_and_detached_are_not_published_until_actual_matching_close() {
        let (owner, other) = owners();
        let mut stack = ClosedPages::default();
        assert!(stack.arm(owner, PAGE));
        stack.note_ready(other);
        stack.note_ready(owner);
        stack.disarm(owner);
        assert!(stack.peek().is_none());
        stack.mark_detached(owner, Some(PAGE));
        assert!(stack.peek().is_none());
        stack.confirm_closed(other, true);
        assert!(stack.peek().is_none());
        stack.confirm_closed(owner, true);
        assert_eq!(stack.peek().unwrap().url(), PAGE);
    }

    #[test]
    fn veto_or_late_do_close_cannot_create_a_reopen_entry() {
        let (owner, _) = owners();
        let mut stack = ClosedPages::default();
        assert!(stack.arm(owner, PAGE));
        stack.disarm(owner);
        stack.note_ready(owner);
        stack.mark_detached(owner, Some(PAGE));
        stack.confirm_closed(owner, true);
        assert!(stack.peek().is_none());
    }

    #[test]
    fn changed_frame_or_window_close_drops_pending_not_prior_entries() {
        let (owner, _) = owners();
        let mut stack = ClosedPages::default();
        add_closed(&mut stack, owner, PAGE);
        assert!(stack.arm(owner, PAGE));
        stack.note_ready(owner);
        stack.disarm(owner);
        stack.mark_detached(owner, Some("https://localhost/newer"));
        stack.confirm_closed(owner, true);
        assert_eq!(stack.entries.len(), 1);

        assert!(stack.arm(owner, PAGE));
        stack.note_ready(owner);
        stack.disarm(owner);
        stack.mark_detached(owner, Some(PAGE));
        stack.cancel_pending();
        stack.confirm_closed(owner, true);
        assert_eq!(stack.entries.len(), 1);
        stack.clear_window();
        assert!(stack.peek().is_none());
    }

    #[test]
    fn the_stack_is_bounded_and_consumption_is_exact_even_after_new_closes() {
        let (owner, other) = owners();
        let mut stack = ClosedPages::default();
        for number in 0..7 {
            add_closed(
                &mut stack,
                owner,
                &format!("https://localhost/page-{number}"),
            );
        }
        assert_eq!(stack.entries.len(), 6);
        assert_eq!(
            stack.entries.front().unwrap().url(),
            "https://localhost/page-1"
        );
        let latest = stack.peek().unwrap();
        assert_eq!(latest.url(), "https://localhost/page-6");
        assert!(!stack.consume_opened(&latest, false));
        add_closed(&mut stack, other, PAGE);
        assert!(stack.consume_opened(&latest, true));
        assert!(!stack.consume_opened(&latest, true));
        assert_eq!(stack.peek().unwrap().url(), PAGE);
    }

    #[test]
    fn an_identical_url_from_another_window_cannot_consume_this_receipt() {
        let (owner, _) = owners();
        let mut first = ClosedPages::default();
        let mut second = ClosedPages::default();
        add_closed(&mut first, owner, PAGE);
        add_closed(&mut second, owner, PAGE);
        assert!(!second.consume_opened(&first.peek().unwrap(), true));
        assert_eq!(second.peek().unwrap().url(), PAGE);
    }

    #[test]
    fn non_web_credentialed_and_oversized_targets_are_never_armed() {
        let (owner, _) = owners();
        let mut stack = ClosedPages::default();
        let oversized = format!("https://localhost/{}", "x".repeat(MAX_URL_BYTES));
        for raw in [
            "",
            "file:///tmp/example",
            "data:text/html,fixture",
            "https://user@localhost/hidden",
            "https://@localhost/hidden",
            "https://localhost/a\nb",
            oversized.as_str(),
        ] {
            assert!(!stack.arm(owner, raw));
        }
        assert_eq!(
            validated_url("HTTPS://Example.test").as_deref(),
            Some("https://example.test/")
        );
    }
}
