#![forbid(unsafe_code)]

//! Local tab state and chrome presentation for Symul. No renderer or I/O.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::num::NonZeroU64;
use std::sync::{Arc, Weak};

pub mod address_completion;
pub mod address_suggestions;
pub mod appearance;
pub mod tab_pins;
pub mod work_tab_set;

pub const PRODUCT_NAME: &str = "Symul";
const UNNAMED_TAB: &str = "Untitled tab";
const SUMMARY_ROOM: u32 = 152;
const TAB_ROOM: u32 = 112;
const MAX_HOST_BYTES: usize = 253;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TabId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabMove {
    Earlier,
    Later,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tab {
    id: TabId,
    title: String,
    site_host: Option<String>,
    pinned: bool,
}

impl Tab {
    pub fn id(&self) -> TabId {
        self.id
    }

    pub fn is_pinned(&self) -> bool {
        self.pinned
    }

    pub fn title(&self) -> &str {
        if self.title.is_empty() {
            UNNAMED_TAB
        } else {
            &self.title
        }
    }

    /// The current hostname verified by the browser adapter, never a URL.
    pub fn site_host(&self) -> Option<&str> {
        self.site_host.as_deref()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusRequest {
    Address,
    Page(TabId),
    SwitcherSearch,
    TabSummary,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SwitcherKey {
    Next,
    Previous,
    First,
    Last,
    Confirm,
    CloseSelected,
    Cancel,
}

#[derive(Debug, Default)]
struct Switcher {
    query: String,
    selection: Option<TabId>,
}

#[derive(Debug)]
pub struct SwitcherView<'a> {
    pub query: &'a str,
    pub results: Vec<&'a Tab>,
    pub selection: Option<TabId>,
}

#[derive(Debug)]
pub struct ChromeView<'a> {
    pub active: Option<TabId>,
    pub active_title: &'a str,
    pub tab_count: usize,
    pub visible_tabs: &'a [Tab],
    pub hidden_count: usize,
    pub prioritize_switcher: bool,
}

/// A pin proposal made only for the active tab of an exact caller-owned window.
#[derive(Debug)]
pub struct ActivePinPlan {
    tab: TabId,
    inner: tab_pins::PinPlan,
}

/// A provisional identity in one Chrome model, not a live tab, native
/// browser ticket, or permission to navigate. Dropping it releases the
/// portable slot; the adapter must manage any native reservation separately.
#[derive(Debug)]
#[must_use = "keep the token until committing or aborting the inactive tab"]
pub struct InactiveTabReservation {
    id: TabId,
    identity: Arc<()>,
}

impl InactiveTabReservation {
    /// A non-reused ID for correlating a provisional tab with the adapter.
    /// No selection or visible tab operation recognizes it until committed.
    pub fn id(&self) -> TabId {
        self.id
    }
}

#[derive(Debug)]
struct PendingInactiveTab {
    identity: Weak<()>,
    source: TabId,
    strip_revision: u64,
    capacity: usize,
}

/// Where a deliberate blank tab enters this window's existing order.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BlankTabPlacement {
    #[default]
    End,
    BesideActive,
}

impl BlankTabPlacement {
    pub fn toggle(self) -> Self {
        match self {
            Self::End => Self::BesideActive,
            Self::BesideActive => Self::End,
        }
    }
}

/// A single window's tabs, in strip order.
#[derive(Debug, Default)]
pub struct Chrome {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    last_issued: u64,
    strip_revision: u64,
    switcher: Option<Switcher>,
    focus: Option<FocusRequest>,
    inactive_tab: Option<PendingInactiveTab>,
}

impl Chrome {
    /// Hold one slot at the caller's tab limit without changing the live
    /// strip, selection or pending focus. Only a window with a selected tab
    /// and no open switcher can stage an inactive tab.
    pub fn reserve_inactive_tab(&mut self, capacity: usize) -> Option<InactiveTabReservation> {
        let source = self.active?;
        if self.switcher.is_some()
            || self.live_reservation().is_some()
            || self.tabs.len() >= capacity
            || self.strip_revision == u64::MAX
        {
            return None;
        }
        let id = self.issue_tab_id()?;
        let identity = Arc::new(());
        self.inactive_tab = Some(PendingInactiveTab {
            identity: Arc::downgrade(&identity),
            source,
            strip_revision: self.strip_revision,
            capacity,
        });
        Some(InactiveTabReservation { id, identity })
    }

    /// Append an untitled inactive tab without changing the active tab,
    /// existing order or focus. A stale source/strip never restores or evicts
    /// anything. On failure the slot remains held until abort or token drop.
    pub fn commit_inactive_tab(&mut self, reservation: &InactiveTabReservation) -> Option<TabId> {
        let pending = self.exact_reservation(reservation)?;
        if self.active != Some(pending.source)
            || self.strip_revision != pending.strip_revision
            || self.switcher.is_some()
            || self.tabs.len() >= pending.capacity
        {
            return None;
        }
        self.inactive_tab = None;
        self.insert_tab(self.tabs.len(), reservation.id, String::new());
        self.advance_strip_revision();
        Some(reservation.id)
    }

    /// Release only this exact provisional slot, even if the strip changed.
    /// This does not close or select a live tab, and never recycles an ID.
    pub fn abort_inactive_tab(&mut self, reservation: &InactiveTabReservation) -> bool {
        if self.exact_reservation(reservation).is_none() {
            return false;
        }
        self.inactive_tab = None;
        true
    }

    fn live_reservation(&self) -> Option<&PendingInactiveTab> {
        self.inactive_tab
            .as_ref()
            .filter(|pending| pending.identity.strong_count() != 0)
    }

    fn exact_reservation(
        &self,
        reservation: &InactiveTabReservation,
    ) -> Option<&PendingInactiveTab> {
        self.live_reservation().filter(|pending| {
            std::ptr::eq(
                pending.identity.as_ptr(),
                Arc::as_ptr(&reservation.identity),
            )
        })
    }

    fn issue_tab_id(&mut self) -> Option<TabId> {
        let id = TabId(self.last_issued.checked_add(1)?);
        self.last_issued = id.0;
        Some(id)
    }

    fn insert_tab(&mut self, index: usize, id: TabId, title: String) {
        self.tabs.insert(
            index,
            Tab {
                id,
                title,
                site_host: None,
                pinned: false,
            },
        );
    }

    /// Open a tab without reusing the identity of a previously closed tab.
    pub fn open_tab(&mut self, title: &str) -> Option<TabId> {
        self.open_tab_at(self.tabs.len(), title)
    }

    /// Open a new untitled tab and return its exact native strip index.
    /// A pinned active tab inserts at the beginning of the unpinned suffix.
    pub fn open_blank_tab(&mut self, placement: BlankTabPlacement) -> Option<(TabId, usize)> {
        let index = match placement {
            BlankTabPlacement::End => self.tabs.len(),
            BlankTabPlacement::BesideActive => self
                .active
                .and_then(|id| self.tabs.iter().position(|tab| tab.id == id))
                .map_or(self.tabs.len(), |active| {
                    let pinned = self.tabs.iter().take_while(|tab| tab.pinned).count();
                    (active + 1).max(pinned)
                }),
        };
        self.open_tab_at(index, "").map(|id| (id, index))
    }

    fn open_tab_at(&mut self, index: usize, title: &str) -> Option<TabId> {
        if self
            .live_reservation()
            .is_some_and(|pending| self.tabs.len().saturating_add(1) >= pending.capacity)
        {
            return None;
        }
        let id = self.issue_tab_id()?;
        self.insert_tab(index, id, title.trim().to_owned());
        self.active = Some(id);
        self.switcher = None;
        self.request_address_focus();
        self.advance_strip_revision();
        Some(id)
    }

    pub fn activate_tab(&mut self, id: TabId) -> bool {
        if !self.tabs.iter().any(|tab| tab.id == id) {
            return false;
        }
        if self.active != Some(id) {
            self.advance_strip_revision();
        }
        self.active = Some(id);
        self.switcher = None;
        self.focus = Some(FocusRequest::Page(id));
        true
    }

    /// The adjacent logical indices for a move. Unlike cycling, moving does
    /// not wrap and does not depend on which chips fit in the visible strip.
    pub fn active_move_positions(&self, direction: TabMove) -> Option<(usize, usize)> {
        let active = self.active?;
        let current = self.tabs.iter().position(|tab| tab.id == active)?;
        let destination = match direction {
            TabMove::Earlier => current.checked_sub(1)?,
            TabMove::Later => current
                .checked_add(1)
                .filter(|index| *index < self.tabs.len())?,
        };
        self.permits_tab_reorder(active, destination)
            .then_some((current, destination))
    }

    /// Test a single-tab move by its final logical index, not a visible chip
    /// position or drag insertion boundary. The pinned prefix cannot be crossed.
    /// This does not authorize a native gesture or perform the move.
    pub fn permits_tab_reorder(&self, id: TabId, destination: usize) -> bool {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return false;
        };
        self.tabs
            .get(destination)
            .is_some_and(|target| tab.id != target.id && tab.pinned == target.pinned)
    }

    /// Swap only the model order. Keep the active identity, pending focus,
    /// selected switcher identity, and every title attached to the same tab.
    pub fn move_active_tab(&mut self, direction: TabMove) -> bool {
        let Some((current, destination)) = self.active_move_positions(direction) else {
            return false;
        };
        self.tabs.swap(current, destination);
        self.advance_strip_revision();
        true
    }

    /// Prepare a pin transition without changing activation, focus, or order.
    /// The caller supplies a stable non-reused token for this exact window.
    pub fn plan_active_pin(
        &self,
        owner: NonZeroU64,
        pinned: bool,
    ) -> Result<Option<ActivePinPlan>, tab_pins::PinError> {
        let tab = self.active.ok_or(tab_pins::PinError::MissingTab)?;
        if self.tabs.len() > tab_pins::MAX_PIN_STRIP {
            return Err(tab_pins::PinError::TooManyTabs);
        }
        let scope = self
            .pin_scope(owner)
            .ok_or(tab_pins::PinError::StaleScope)?;
        let intent = tab_pins::PinIntent { scope, tab, pinned };
        tab_pins::plan_pin(scope, &self.pin_order(), intent)
            .map(|plan| plan.map(|inner| ActivePinPlan { tab, inner }))
    }

    /// Preview the exact whole-strip result while owner, revision and input
    /// still match. A native caller can preflight its existing chip views first.
    pub fn planned_active_pin_order<'a>(
        &self,
        owner: NonZeroU64,
        plan: &'a ActivePinPlan,
    ) -> Option<&'a [tab_pins::PinTab]> {
        if self.active != Some(plan.tab) || self.tabs.len() > tab_pins::MAX_PIN_STRIP {
            return None;
        }
        let scope = self.pin_scope(owner)?;
        plan.inner.order_if_current(scope, &self.pin_order())
    }

    /// Apply the checked move to the live Tab object, without copying its
    /// title/host or changing selection, visibility policy or focus intent.
    pub fn commit_active_pin(&mut self, owner: NonZeroU64, plan: &ActivePinPlan) -> bool {
        let Some(after) = self.planned_active_pin_order(owner, plan) else {
            return false;
        };
        let Some(from) = self.tabs.iter().position(|tab| tab.id == plan.tab) else {
            return false;
        };
        let Some(to) = after.iter().position(|tab| tab.id == plan.tab) else {
            return false;
        };
        let mut tab = self.tabs.remove(from);
        tab.pinned = after[to].pinned;
        self.tabs.insert(to, tab);
        self.advance_strip_revision();
        true
    }

    fn pin_scope(&self, owner: NonZeroU64) -> Option<tab_pins::PinScope> {
        // Saturation invalidates pending plans and retires pin proposals;
        // ordinary tab operations can still continue without revision reuse.
        if self.strip_revision == u64::MAX {
            return None;
        }
        Some(tab_pins::PinScope {
            owner,
            revision: NonZeroU64::new(self.strip_revision)?,
        })
    }

    fn pin_order(&self) -> Vec<tab_pins::PinTab> {
        self.tabs
            .iter()
            .map(|tab| tab_pins::PinTab {
                id: tab.id,
                pinned: tab.pinned,
            })
            .collect()
    }

    fn advance_strip_revision(&mut self) {
        self.strip_revision = self.strip_revision.saturating_add(1);
    }

    pub fn set_title(&mut self, id: TabId, title: &str) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return false;
        };
        tab.title = title.trim().to_owned();
        self.reconcile_switcher();
        true
    }

    /// Replace an optional host verified by the browser adapter, never a URL.
    /// Missing or invalid input clears the previous host. Returns true on a change.
    pub fn set_site_host(&mut self, id: TabId, host: Option<&str>) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return false;
        };
        let host = host.and_then(canonical_site_host);
        if tab.site_host == host {
            return false;
        }
        tab.site_host = host;
        self.reconcile_switcher();
        true
    }

    /// Closing the active tab picks the tab to its right, or its left if last.
    pub fn close_tab(&mut self, id: TabId) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        self.tabs.remove(index);
        self.advance_strip_revision();
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| self.tabs.last())
                .map(Tab::id);
            if self.switcher.is_none() {
                self.focus = Some(
                    self.active
                        .map_or(FocusRequest::TabSummary, FocusRequest::Page),
                );
            }
        } else if self.focus == Some(FocusRequest::Page(id)) {
            self.focus = None;
        }
        self.reconcile_switcher();
        true
    }

    /// Expose a contiguous tab slice that never drops the active tab when
    /// at least one slot fits. The summary button survives even at zero slots.
    pub fn view(&self, width: u32) -> ChromeView<'_> {
        let active_index = self
            .active
            .and_then(|id| self.tabs.iter().position(|tab| tab.id == id));
        let capacity =
            ((width.saturating_sub(SUMMARY_ROOM) / TAB_ROOM) as usize).min(self.tabs.len());
        let start = active_index
            .unwrap_or(0)
            .saturating_sub(capacity / 2)
            .min(self.tabs.len() - capacity);
        let hidden_count = self.tabs.len() - capacity;
        ChromeView {
            active: self.active,
            active_title: active_index.map_or(PRODUCT_NAME, |index| self.tabs[index].title()),
            tab_count: self.tabs.len(),
            visible_tabs: &self.tabs[start..start + capacity],
            hidden_count,
            prioritize_switcher: hidden_count > 0,
        }
    }

    pub fn request_address_focus(&mut self) {
        self.switcher = None;
        self.focus = Some(FocusRequest::Address);
    }

    /// Take the latest intent; a consumer receives it at most once.
    pub fn take_focus_request(&mut self) -> Option<FocusRequest> {
        self.focus.take()
    }

    pub fn open_switcher(&mut self) {
        if self.switcher.is_none() {
            self.switcher = Some(Switcher {
                query: String::new(),
                selection: self.active,
            });
        }
        self.focus = Some(FocusRequest::SwitcherSearch);
    }

    pub fn set_switcher_query(&mut self, query: &str) -> bool {
        let Some(switcher) = &mut self.switcher else {
            return false;
        };
        switcher.query = query.to_owned();
        self.reconcile_switcher();
        true
    }

    pub fn switcher_view(&self) -> Option<SwitcherView<'_>> {
        let switcher = self.switcher.as_ref()?;
        Some(SwitcherView {
            query: &switcher.query,
            results: self.matching_tabs(&switcher.query),
            selection: switcher.selection,
        })
    }

    /// Handles explicit keyboard intent only while the switcher is open.
    pub fn switcher_key(&mut self, key: SwitcherKey) -> bool {
        let Some(switcher) = &self.switcher else {
            return false;
        };
        if key == SwitcherKey::Cancel {
            self.switcher = None;
            self.focus = Some(FocusRequest::TabSummary);
            return true;
        }
        let ids: Vec<_> = self
            .matching_tabs(&switcher.query)
            .into_iter()
            .map(Tab::id)
            .collect();
        let Some(index) = ids.iter().position(|id| Some(*id) == switcher.selection) else {
            return false;
        };
        let last = ids.len() - 1;
        let index = match key {
            SwitcherKey::Next => {
                if index == last {
                    0
                } else {
                    index + 1
                }
            }
            SwitcherKey::Previous => {
                if index == 0 {
                    last
                } else {
                    index - 1
                }
            }
            SwitcherKey::First => 0,
            SwitcherKey::Last => last,
            SwitcherKey::Confirm => return self.activate_tab(ids[index]),
            SwitcherKey::CloseSelected => {
                let next = ids
                    .get(index + 1)
                    .or_else(|| index.checked_sub(1).and_then(|i| ids.get(i)));
                if self.close_tab(ids[index]) {
                    if let Some(switcher) = &mut self.switcher {
                        switcher.selection = next.copied();
                    }
                    return true;
                }
                return false;
            }
            SwitcherKey::Cancel => return false,
        };
        if let Some(switcher) = &mut self.switcher {
            switcher.selection = Some(ids[index]);
        }
        true
    }

    fn matching_tabs(&self, query: &str) -> Vec<&Tab> {
        let normalized = query.to_lowercase();
        let terms: Vec<_> = normalized.split_whitespace().collect();
        self.tabs
            .iter()
            .filter(|tab| {
                if terms.is_empty() {
                    return true;
                }
                let title = tab.title().to_lowercase();
                terms.iter().all(|term| {
                    title.contains(*term)
                        || tab
                            .site_host
                            .as_ref()
                            .is_some_and(|host| host.contains(*term))
                })
            })
            .collect()
    }

    fn reconcile_switcher(&mut self) {
        let Some(switcher) = &self.switcher else {
            return;
        };
        let matches = self.matching_tabs(&switcher.query);
        let selection = switcher
            .selection
            .filter(|id| matches.iter().any(|tab| tab.id == *id))
            .or_else(|| {
                self.active
                    .filter(|id| matches.iter().any(|tab| tab.id == *id))
            })
            .or_else(|| matches.first().map(|tab| tab.id));
        if let Some(switcher) = &mut self.switcher {
            switcher.selection = selection;
        }
    }
}

// This is a host-only choke point, not a URL parser. IPv6 uses its bracketed
// URL-host form, so accepting a port or userinfo cannot look like a host.
fn canonical_site_host(raw: &str) -> Option<String> {
    if raw.len() > MAX_HOST_BYTES + 1 || !raw.is_ascii() {
        return None;
    }
    if let Some(ip) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return ip.parse::<Ipv6Addr>().ok().map(|ip| format!("[{ip}]"));
    }
    let name = raw.strip_suffix('.').unwrap_or(raw);
    if name.is_empty() || name.len() > MAX_HOST_BYTES {
        return None;
    }
    if let Ok(ip) = name.parse::<Ipv4Addr>() {
        return Some(ip.to_string());
    }
    let valid = name.split('.').all(|label| {
        let bytes = label.as_bytes();
        !bytes.is_empty()
            && bytes.len() <= 63
            && bytes[0].is_ascii_alphanumeric()
            && bytes[bytes.len() - 1].is_ascii_alphanumeric()
            && bytes
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
    });
    if !valid {
        return None;
    }
    let last = name.rsplit('.').next()?;
    // Reject noncanonical numeric IPv4 spellings, rather than treating them
    // as DNS. Normal canonical IPv4 has already been parsed above.
    if last.bytes().all(|byte| byte.is_ascii_digit())
        || last
            .strip_prefix("0x")
            .or_else(|| last.strip_prefix("0X"))
            .is_some_and(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return None;
    }
    Some(name.to_ascii_lowercase())
}

#[cfg(test)]
mod host_match_tests {
    use super::*;

    fn result_ids(model: &Chrome) -> Vec<TabId> {
        model
            .switcher_view()
            .unwrap()
            .results
            .into_iter()
            .map(Tab::id)
            .collect()
    }

    #[test]
    fn accepts_only_bounded_canonical_ascii_hosts() {
        for (host, expected) in [
            ("Example.TEST.", "example.test"),
            ("LOCALHOST", "localhost"),
            ("127.0.0.1", "127.0.0.1"),
            ("[2001:0DB8:0:0:0:0:0:1]", "[2001:db8::1]"),
            ("XN--BCHER-KVA.example", "xn--bcher-kva.example"),
        ] {
            assert_eq!(canonical_site_host(host).as_deref(), Some(expected));
        }
        let overly_long_label = format!("{}.test", "a".repeat(64));
        let too_long_name = format!("{}test", "b.".repeat(128));
        for bad in [
            "",
            ".",
            "example..test",
            "example.test..",
            "-bad.example",
            "bad-.example",
            "foo_bar.example",
            "example.test:80",
            "127.0.0.1:80",
            "[::1]:80",
            "[fe80::1%25eth0]",
            "https://example.test",
            "example.test/private",
            "example.test?private=1",
            "example.test#private",
            "user@example.test",
            "example.test\\private",
            "example.test\u{7f}",
            "\"example.test\"",
            " example.test",
            "bücher.example",
            "127.1",
            "0177.0.0.1",
            "0x7f000001",
            &overly_long_label,
            &too_long_name,
        ] {
            assert!(canonical_site_host(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn title_and_host_terms_preserve_existing_order_and_selected_identity() {
        let mut model = Chrome::default();
        let first = model.open_tab("Telemetry Overview").unwrap();
        let second = model.open_tab("Telemetry Notes").unwrap();
        let third = model.open_tab("Budget Tools").unwrap();
        assert!(model.set_site_host(first, Some("site.example")));
        assert!(model.set_site_host(second, Some("SITE.EXAMPLE.")));
        assert!(model.set_site_host(third, Some("elsewhere.example")));

        model.open_switcher();
        assert!(model.set_switcher_query("telemetry SITE.example"));
        assert_eq!(result_ids(&model), [first, second]);
        assert_eq!(model.switcher_view().unwrap().selection, Some(first));
        assert!(model.switcher_key(SwitcherKey::Next));
        assert_eq!(model.switcher_view().unwrap().selection, Some(second));
        assert!(!model.set_site_host(second, Some("site.example")));
        assert_eq!(model.switcher_view().unwrap().selection, Some(second));
        assert!(model.set_switcher_query("telemetry"));
        assert_eq!(result_ids(&model), [first, second]);
        assert_eq!(model.switcher_view().unwrap().selection, Some(second));
        assert!(model.switcher_key(SwitcherKey::Confirm));
        assert_eq!(model.view(u32::MAX).active, Some(second));
    }

    #[test]
    fn invalid_or_missing_host_revokes_stale_results_but_keeps_title_search() {
        let mut model = Chrome::default();
        let first = model.open_tab("Trusted Tab").unwrap();
        let second = model.open_tab("Current Tab").unwrap();
        assert!(model.set_site_host(first, Some("site.example")));
        model.open_switcher();
        assert!(model.set_switcher_query("site.example"));
        assert_eq!(result_ids(&model), [first]);
        assert!(model.set_site_host(first, Some("https://site.example/private?token=ignored")));
        assert!(result_ids(&model).is_empty());
        assert_eq!(model.switcher_view().unwrap().selection, None);
        assert!(!model.switcher_key(SwitcherKey::Confirm));
        assert_eq!(model.view(u32::MAX).active, Some(second));

        assert!(model.set_site_host(first, Some("site.example")));
        assert_eq!(model.switcher_view().unwrap().selection, Some(first));
        assert!(model.set_site_host(first, None));
        assert!(result_ids(&model).is_empty());
        assert!(model.set_switcher_query("trusted"));
        assert_eq!(result_ids(&model), [first]);
        assert_eq!(model.switcher_view().unwrap().selection, Some(first));
        assert!(model.close_tab(first));
        assert!(!model.set_site_host(first, Some("site.example")));
        assert!(result_ids(&model).is_empty());
    }
}

#[cfg(test)]
mod reorder_tests {
    use super::*;

    fn order(model: &Chrome) -> Vec<TabId> {
        model
            .view(u32::MAX)
            .visible_tabs
            .iter()
            .map(|tab| tab.id())
            .collect()
    }

    #[test]
    fn blank_placement_keeps_the_pinned_prefix_and_unselected_identities() {
        let mut window = Chrome::default();
        let alpha = window.open_tab("Alpha").unwrap();
        let beta = window.open_tab("Beta").unwrap();
        let gamma = window.open_tab("Gamma").unwrap();
        let owner = NonZeroU64::new(9).unwrap();
        for pinned in [beta, gamma] {
            assert!(window.activate_tab(pinned));
            let plan = window.plan_active_pin(owner, true).unwrap().unwrap();
            assert!(window.commit_active_pin(owner, &plan));
        }
        assert!(window.activate_tab(beta));
        let (blank, at) = window
            .open_blank_tab(BlankTabPlacement::BesideActive)
            .unwrap();
        assert_eq!(at, 2);
        let projected = window.view(u32::MAX);
        assert_eq!(projected.active, Some(blank));
        assert_eq!(
            projected
                .visible_tabs
                .iter()
                .map(Tab::id)
                .collect::<Vec<_>>(),
            [beta, gamma, blank, alpha]
        );
        assert!(!projected.visible_tabs[2].pinned);
        assert_eq!(window.take_focus_request(), Some(FocusRequest::Address));
        let (next, at) = window
            .open_blank_tab(BlankTabPlacement::BesideActive)
            .unwrap();
        assert_eq!(at, 3);
        assert_eq!(window.view(u32::MAX).visible_tabs[3].id(), next);

        // Explicit URL/reopen callers still use open_tab and append.
        assert!(window.activate_tab(beta));
        let url = window.open_tab("Url").unwrap();
        assert_eq!(window.view(u32::MAX).visible_tabs.last().unwrap().id(), url);
    }

    #[test]
    fn default_blank_tab_appends_and_respects_a_held_capacity_slot() {
        let mut window = Chrome::default();
        let (first, at) = window
            .open_blank_tab(BlankTabPlacement::BesideActive)
            .unwrap();
        assert_eq!(at, 0);
        let tail = window.open_tab("Tail").unwrap();
        assert!(window.activate_tab(first));
        let reserved = window.reserve_inactive_tab(3).unwrap();
        assert_eq!(window.open_blank_tab(BlankTabPlacement::BesideActive), None);
        assert!(window.abort_inactive_tab(&reserved));
        let (blank, at) = window.open_blank_tab(BlankTabPlacement::default()).unwrap();
        assert_eq!(at, 2);
        assert_eq!(window.view(u32::MAX).visible_tabs[1].id(), tail);
        assert_eq!(window.view(u32::MAX).visible_tabs[2].id(), blank);
    }

    #[test]
    fn moves_only_the_active_identity_across_its_adjacent_tab() {
        let mut model = Chrome::default();
        let ids: Vec<_> = (0..6)
            .map(|_| model.open_tab("same title").unwrap())
            .collect();
        assert!(model.activate_tab(ids[2]));
        assert!(model.view(0).visible_tabs.is_empty());
        assert_eq!(model.active_move_positions(TabMove::Earlier), Some((2, 1)));
        assert!(model.move_active_tab(TabMove::Earlier));
        assert_eq!(
            order(&model),
            [ids[0], ids[2], ids[1], ids[3], ids[4], ids[5]]
        );
        assert_eq!(model.view(u32::MAX).active, Some(ids[2]));
        assert_eq!(model.take_focus_request(), Some(FocusRequest::Page(ids[2])));
        assert!(model.move_active_tab(TabMove::Later));
        assert_eq!(order(&model), ids);
    }

    #[test]
    fn empty_single_and_outer_tabs_do_not_wrap_or_change_focus() {
        let mut model = Chrome::default();
        assert!(!model.move_active_tab(TabMove::Earlier));
        assert!(!model.move_active_tab(TabMove::Later));
        let first = model.open_tab("First").unwrap();
        assert!(!model.move_active_tab(TabMove::Earlier));
        assert!(!model.move_active_tab(TabMove::Later));
        let last = model.open_tab("Last").unwrap();
        assert!(!model.move_active_tab(TabMove::Later));
        assert!(model.activate_tab(first));
        model.open_switcher();
        assert!(!model.move_active_tab(TabMove::Earlier));
        assert_eq!(model.switcher_view().unwrap().selection, Some(first));
        assert_eq!(
            model.take_focus_request(),
            Some(FocusRequest::SwitcherSearch)
        );
        assert_eq!(order(&model), [first, last]);
    }
}
