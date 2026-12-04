#![forbid(unsafe_code)]

//! Local tab state and chrome presentation for Symul. No renderer or I/O.

pub mod appearance;

pub const PRODUCT_NAME: &str = "Symul";
const UNNAMED_TAB: &str = "Untitled tab";
const SUMMARY_ROOM: u32 = 152;
const TAB_ROOM: u32 = 112;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TabId(u64);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tab {
    id: TabId,
    title: String,
}

impl Tab {
    pub fn id(&self) -> TabId {
        self.id
    }

    pub fn title(&self) -> &str {
        if self.title.is_empty() {
            UNNAMED_TAB
        } else {
            &self.title
        }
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

/// A single window's tabs, in strip order.
#[derive(Debug, Default)]
pub struct Chrome {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    last_issued: u64,
    switcher: Option<Switcher>,
    focus: Option<FocusRequest>,
}

impl Chrome {
    /// Open a tab without reusing the identity of a previously closed tab.
    pub fn open_tab(&mut self, title: &str) -> Option<TabId> {
        let id = TabId(self.last_issued.checked_add(1)?);
        self.last_issued = id.0;
        self.tabs.push(Tab {
            id,
            title: title.trim().to_owned(),
        });
        self.active = Some(id);
        self.switcher = None;
        self.request_address_focus();
        Some(id)
    }

    pub fn activate_tab(&mut self, id: TabId) -> bool {
        if !self.tabs.iter().any(|tab| tab.id == id) {
            return false;
        }
        self.active = Some(id);
        self.switcher = None;
        self.focus = Some(FocusRequest::Page(id));
        true
    }

    pub fn set_title(&mut self, id: TabId, title: &str) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return false;
        };
        tab.title = title.trim().to_owned();
        self.reconcile_switcher();
        true
    }

    /// Closing the active tab picks the tab to its right, or its left if last.
    pub fn close_tab(&mut self, id: TabId) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        self.tabs.remove(index);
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
                terms.iter().all(|term| title.contains(*term))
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
