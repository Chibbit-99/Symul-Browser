//! An in-window shelf of addresses the user explicitly added for this session.
//! The native host, not the shelf, may open a selected address in a new tab.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, btree_map::Entry as RouteEntry},
    rc::{Rc, Weak},
    sync::atomic::{AtomicU64, Ordering},
};

use cef::*;
use symul_library_model::bookmark_tree::{BookmarkId, BookmarkTree, Entry, EntryId, FolderId};
use url::{Position, Url};

use super::{appearance::ChromeAppearance, navigation::ACTIVE_VIEW_ID};

pub(super) mod bulk_review;

use bulk_review::{Candidate, Rejection, Review, Scope, WindowKey};
mod eligible_site;

pub(super) fn eligible_root(raw: &str) -> Option<Url> {
    eligible_site::parse(raw)
}

pub(super) const CLOSE_SHELF: i32 = 152;
const PANEL: i32 = 180;
const INPUT: i32 = 181;
const STATUS: i32 = 182;
const ENTRY: i32 = 183;
const PREVIOUS: i32 = 184;
const NEXT: i32 = 185;
const OPEN: i32 = 186;
const REMOVE: i32 = 187;
const ADD_SITE: i32 = 188;
const MODE: i32 = 189;
const FOLDER_INPUT: i32 = 190;
const CREATE_FOLDER: i32 = 191;
const USE_FOLDER: i32 = 192;
const UNFILED: i32 = 193;
const FOLDER_LABEL: i32 = 194;
const LINK_FORM: i32 = 195;
const LINK_LIST: i32 = 196;
const LINK_ACTIONS: i32 = 197;
const FOLDER_FORM: i32 = 198;
const FOLDER_SCOPE: i32 = 199;
const HEADING: i32 = 200;
const TAB_ROOTS: i32 = 201;
const BULK_DESTINATION: i32 = 202;
const BULK_PROGRESS: i32 = 203;
const BULK_LINES: [i32; 3] = [204, 205, 206];
const BULK_PREVIOUS: i32 = 207;
const BULK_NEXT: i32 = 208;
const BULK_SAVE: i32 = 209;
const BULK_ACTIONS: i32 = 210;
const FOLDER_NAME_ROW: i32 = 211;
const RENAME_FOLDER: i32 = 212;
const CANCEL_RENAME: i32 = 213;
const CHOOSE_LINK: i32 = 214;
const CHOICE_PANEL: i32 = 215;
const CHOICE_ROWS: [i32; 6] = [216, 217, 218, 219, 220, 221];
const NAME: i32 = 222;
const NAME_FORM: i32 = 223;
const NAME_INPUT: i32 = 224;
const NAME_APPLY: i32 = 225;
const NAME_CANCEL: i32 = 226;
const OPEN_EMPTY: i32 = 227;
const CHOICE_ORDER: i32 = 228;
const MOVE_EARLIER: i32 = 229;
const MOVE_LATER: i32 = 230;
const CHOICE_HEADER: i32 = 231;
const STATUS_TEXT: i32 = 232;
const UNDO_REMOVE: i32 = 233;
const MOVE_SCOPE: i32 = 234;
const MOVE_SCOPE_MIN_WIDTH: i32 = 456;
const MOVE_SCOPE_WIDTH: i32 = 128;
const MOVE_WIDTH: i32 = 27;
const USE_PAGE_URL: i32 = 19716;
const USE_PAGE_URL_MIN_WIDTH: i32 = 600;
const USE_PAGE_URL_WIDTH: i32 = 120;
const NAME_BYTES: usize = 20;
// Match the existing exact ASCII root review display bound.
const ROOT_LINE_BYTES: usize = 24;
const ROOT_PAGE_BYTES: usize = BULK_LINES.len() * ROOT_LINE_BYTES;
const ROOT_REVIEW_BYTES: usize = 4 * ROOT_PAGE_BYTES;
const FOLDER_NAME_BYTES: usize = 20;
const SESSION_FOLDER: FolderId = FolderId(1);
const ROW_HEIGHT: i32 = 26;
const LIMIT: usize = 6;
const URL_BYTES: usize = eligible_site::MAX_URL_BYTES;
const DISPLAY_CHARS: usize = 25;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Status {
    #[default]
    Ready,
    Added,
    AlreadyAdded,
    OtherFolder,
    FolderCreated,
    FolderRenamed,
    FolderNameUnchanged,
    LinkNamed,
    LinkNameCleared,
    LinkMoved,
    InvalidName,
    FolderMissing,
    InvalidFolder,
    FolderExists,
    Invalid,
    TooLong,
    AtCapacity,
    Removed,
    Restored,
    NoRoom,
    SiteUnavailable,
    PageUrlStaged,
    PageUrlKeepDraft,
    PageUrlUnavailable,
    PageUrlChanged,
    BulkUnavailable,
    BulkChanged,
    BulkTooLong,
    BulkNothingNew,
    BulkSaved,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Ready => "Cleared when this window closes",
            Self::Added => "Link added",
            Self::AlreadyAdded => "Link already added",
            Self::OtherFolder => "Link already in another folder",
            Self::FolderCreated => "Folder created",
            Self::FolderRenamed => "Folder renamed",
            Self::FolderNameUnchanged => "Name unchanged",
            Self::LinkNamed => "Link name saved",
            Self::LinkNameCleared => "Link name cleared",
            Self::LinkMoved => "Link order updated",
            Self::InvalidName => "Use up to 20 plain characters",
            Self::FolderMissing => "No session folder",
            Self::InvalidFolder => "Use 1–20 plain characters",
            Self::FolderExists => "One session folder already exists",
            Self::Invalid => "Enter a full HTTP or HTTPS URL",
            Self::TooLong => "That address is too long",
            Self::AtCapacity => "Six links max. Remove one first.",
            Self::Removed => "Link removed",
            Self::Restored => "Link restored",
            Self::NoRoom => "No room for a new tab",
            Self::SiteUnavailable => "Open a loaded site root first",
            Self::PageUrlStaged => "Review the page URL before adding",
            Self::PageUrlKeepDraft => "Existing URL draft kept",
            Self::PageUrlUnavailable => "No plain loaded page URL available",
            Self::PageUrlChanged => "Page changed. Reopen Session Links",
            Self::BulkUnavailable => "No verified tab roots available",
            Self::BulkChanged => "Tabs changed. Review roots again.",
            Self::BulkTooLong => "A root is too long to review",
            Self::BulkNothingNew => "No new tab roots to save",
            Self::BulkSaved => "Tab roots saved",
        }
    }
}

#[derive(Clone, Eq, PartialEq)]
struct LinkRecord {
    id: BookmarkId,
    order: u32,
    parent: Option<FolderId>,
    address: Url,
    name: Option<String>,
}

impl LinkRecord {
    fn label(&self) -> String {
        self.name.as_ref().map_or_else(
            || display_address(&self.address),
            |name| format!("{name} · {}", self.address.host_str().unwrap_or_default()),
        )
    }

    fn destination_hint(&self) -> Option<String> {
        self.name.as_ref()?;
        Some(format!(
            "Destination: {} · {}",
            &self.address[Position::BeforeHost..Position::AfterPort],
            display_address(&self.address)
        ))
    }
}

#[derive(Clone, Eq, PartialEq)]
struct NameEdit {
    scope: Scope,
    record: BookmarkId,
    revision: u64,
}

impl NameEdit {
    fn matches(&self, owner: &WindowKey, links: &SessionLinks) -> bool {
        self.scope == Scope::new(owner, links.parent)
            && links
                .scoped()
                .get(links.selected)
                .is_some_and(|row| row.id == self.record)
    }
}

#[derive(Clone, Eq, PartialEq)]
struct ScopeMove {
    source: Scope,
    destination: Option<FolderId>,
    destination_name: String,
    selected: BookmarkId,
    records: Vec<LinkRecord>,
    next_order: u32,
    restores: u64,
    folder_revision: u64,
}

impl ScopeMove {
    fn capture(owner: &WindowKey, links: &SessionLinks) -> Option<Self> {
        let folder = links.folder.as_ref()?;
        let destination = match links.parent {
            None => Some(SESSION_FOLDER),
            Some(SESSION_FOLDER) => None,
            Some(_) => return None,
        };
        links.next_order.checked_add(1)?;
        (links.restores != u64::MAX && links.folder_revision != u64::MAX).then_some(())?;
        let selected = links.scoped().get(links.selected)?.id;
        Some(Self {
            source: Scope::new(owner, links.parent),
            destination,
            destination_name: destination.map_or_else(|| "Unfiled".to_owned(), |_| folder.clone()),
            selected,
            records: links.records.clone(),
            next_order: links.next_order,
            restores: links.restores,
            folder_revision: links.folder_revision,
        })
    }
}

#[derive(Default)]
struct SessionLinks {
    records: Vec<LinkRecord>,
    folder: Option<String>,
    folder_revision: u64,
    parent: Option<FolderId>,
    next_order: u32,
    restores: u64,
    selected: usize,
    // Exact per-scope cursors, indexed by unfiled / named folder; never URLs.
    remembered_selection: [Option<BookmarkId>; 2],
    status: Status,
}

impl SessionLinks {
    fn add(&mut self, raw: &str) -> Status {
        self.add_checked(checked_url(raw))
    }

    fn add_site(&mut self, observed: Option<&str>) -> Status {
        let address = observed
            .and_then(eligible_site::parse)
            .ok_or(Status::SiteUnavailable);
        self.add_checked(address)
    }

    fn add_checked(&mut self, checked: Result<Url, Status>) -> Status {
        self.status = match checked {
            Err(status) => status,
            Ok(address) => self.insert(address),
        };
        self.status
    }

    fn insert(&mut self, address: Url) -> Status {
        if let Some(existing) = self.records.iter().find(|record| record.address == address) {
            if existing.parent != self.parent {
                return Status::OtherFolder;
            }
            let selected = self
                .scoped()
                .iter()
                .position(|record| record.id == existing.id);
            if let Some(index) = selected {
                self.selected = index;
            }
            return Status::AlreadyAdded;
        }
        if self.records.len() >= LIMIT {
            return Status::AtCapacity;
        }
        // Root folder has reserved position zero. A separate unique order
        // for each insertion also makes it impossible to reuse an old link ID.
        let Some(order) = self.next_order.checked_add(1) else {
            return Status::AtCapacity;
        };
        self.next_order = order;
        self.records.push(LinkRecord {
            id: BookmarkId(u64::from(order)),
            order,
            parent: self.parent,
            address,
            name: None,
        });
        self.selected = self.scoped().len().saturating_sub(1);
        Status::Added
    }

    fn insert_bulk(&mut self, parent: Option<FolderId>, roots: Vec<Url>) -> Status {
        if parent != self.parent || (parent.is_some() && self.folder.is_none()) {
            return Status::BulkChanged;
        }
        if roots.is_empty() {
            return Status::BulkNothingNew;
        }
        if roots.len() > LIMIT.saturating_sub(self.records.len()) {
            return Status::AtCapacity;
        }
        let Ok(count) = u32::try_from(roots.len()) else {
            return Status::AtCapacity;
        };
        let Some(last) = self.next_order.checked_add(count) else {
            return Status::AtCapacity;
        };
        if self.records.iter().any(|record| {
            record.order > self.next_order || record.id.0 > u64::from(self.next_order)
        }) || roots.iter().enumerate().any(|(i, root)| {
            roots[..i].contains(root) || self.records.iter().any(|record| &record.address == root)
        }) {
            return Status::BulkChanged;
        }
        // Everything is already validated. No callbacks or per-link partial
        // success path during the append, and existing records never move.
        self.records.extend(
            (self.next_order + 1..=last)
                .zip(roots)
                .map(|(order, address)| LinkRecord {
                    id: BookmarkId(u64::from(order)),
                    order,
                    parent,
                    address,
                    name: None,
                }),
        );
        self.next_order = last;
        self.selected = self.scoped().len().saturating_sub(1);
        Status::BulkSaved
    }

    fn create_folder(&mut self, raw: &str) -> Status {
        self.status = if self.folder.is_some() {
            Status::FolderExists
        } else if let Some(name) = checked_folder_name(raw) {
            self.folder = Some(name.to_owned());
            Status::FolderCreated
        } else {
            Status::InvalidFolder
        };
        self.status
    }

    fn rename_folder(&mut self, raw: &str) -> Status {
        self.status = match (self.folder.as_mut(), checked_folder_name(raw)) {
            (None, _) => Status::FolderMissing,
            (Some(_), None) => Status::InvalidFolder,
            (Some(current), Some(name)) if current.as_str() == name => Status::FolderNameUnchanged,
            (Some(current), Some(name)) => {
                current.clear();
                current.push_str(name);
                self.folder_revision = self.folder_revision.saturating_add(1);
                Status::FolderRenamed
            }
        };
        self.status
    }

    fn choose_scope(&mut self, folder: bool) -> bool {
        if folder && self.folder.is_none() {
            return false;
        }
        let current_scope = usize::from(self.parent.is_some());
        let current = self.scoped().get(self.selected).map(|row| row.id);
        self.remembered_selection[current_scope] = current;
        self.parent = folder.then_some(SESSION_FOLDER);
        let desired = self.remembered_selection[usize::from(folder)];
        // Reconcile against the current validated tree in the destination.
        // Index zero selects only when an actual first row exists; an empty
        // or invalid tree remains unselected by every mounted consumer.
        let (selected, reconciled) = {
            let rows = self.scoped();
            let selected = desired
                .and_then(|id| rows.iter().position(|row| row.id == id))
                .unwrap_or(0);
            (selected, rows.get(selected).map(|row| row.id))
        };
        self.selected = selected;
        self.remembered_selection[usize::from(folder)] = reconciled;
        self.status = Status::Ready;
        true
    }

    fn scoped(&self) -> Vec<&LinkRecord> {
        let mut entries: Vec<_> = self
            .records
            .iter()
            .map(|record| Entry {
                id: EntryId::Bookmark(record.id),
                parent: record.parent,
                order: record.order,
            })
            .collect();
        if self.folder.is_some() {
            entries.push(Entry {
                id: EntryId::Folder(SESSION_FOLDER),
                parent: None,
                order: 0,
            });
        }
        let Ok(tree) = BookmarkTree::project(&entries) else {
            return Vec::new();
        };
        let Some(children) = tree.children(self.parent) else {
            return Vec::new();
        };
        children
            .filter_map(|row| match row.id {
                EntryId::Bookmark(id) => self.records.iter().find(|record| record.id == id),
                EntryId::Folder(_) => None,
            })
            .collect()
    }

    fn apply_name(&mut self, owner: &WindowKey, edit: &NameEdit, raw: &str) -> Option<Status> {
        if !edit.matches(owner, self) {
            return None;
        }
        let name = raw.trim_matches(' ');
        if raw.len() > NAME_BYTES
            || !raw
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'-' | b'_'))
            || (!name.is_empty() && !name.bytes().any(|byte| byte.is_ascii_alphanumeric()))
        {
            return Some(Status::InvalidName);
        }
        let row = self.records.iter_mut().find(|row| row.id == edit.record)?;
        row.name = (!name.is_empty()).then(|| name.to_owned());
        Some(if row.name.is_some() {
            Status::LinkNamed
        } else {
            Status::LinkNameCleared
        })
    }

    fn current(&self) -> Option<&Url> {
        self.scoped()
            .get(self.selected)
            .map(|record| &record.address)
    }

    fn step(&mut self, forward: bool) {
        if forward {
            self.selected = (self.selected + 1).min(self.scoped().len().saturating_sub(1));
        } else {
            self.selected = self.selected.saturating_sub(1);
        }
    }

    fn remove(&mut self) -> Option<LinkRecord> {
        let id = self.scoped().get(self.selected)?.id;
        let index = self.records.iter().position(|record| record.id == id)?;
        let removed = self.records.remove(index);
        self.selected = self.selected.min(self.scoped().len().saturating_sub(1));
        self.status = Status::Removed;
        Some(removed)
    }

    fn move_selected(&mut self, owner: &WindowKey, plan: &ScopeMove) -> bool {
        if ScopeMove::capture(owner, self).as_ref() != Some(plan) || self.parent == plan.destination
        {
            return false;
        }
        let Some(order) = self.next_order.checked_add(1) else {
            return false;
        };
        let Some(index) = self.records.iter().position(|row| row.id == plan.selected) else {
            return false;
        };
        let mut entries: Vec<_> = self
            .records
            .iter()
            .enumerate()
            .map(|(i, row)| Entry {
                id: EntryId::Bookmark(row.id),
                parent: if i == index {
                    plan.destination
                } else {
                    row.parent
                },
                order: if i == index { order } else { row.order },
            })
            .collect();
        entries.push(Entry {
            id: EntryId::Folder(SESSION_FOLDER),
            parent: None,
            order: 0,
        });
        let Ok(tree) = BookmarkTree::project(&entries) else {
            return false;
        };
        let Some(children) = tree.children(plan.destination) else {
            return false;
        };
        let Some(selected) = children
            .filter(|row| matches!(row.id, EntryId::Bookmark(_)))
            .position(|row| row.id == EntryId::Bookmark(plan.selected))
        else {
            return false;
        };
        // All checks precede the single existing-record update. No new ID or
        // URL is issued and sibling order keys are left exactly as they were.
        self.records[index].parent = plan.destination;
        self.records[index].order = order;
        self.next_order = order;
        // The outgoing selection moved; its former scope must not hold it.
        self.remembered_selection[usize::from(self.parent.is_some())] = None;
        self.parent = plan.destination;
        self.selected = selected;
        self.remembered_selection[usize::from(self.parent.is_some())] = Some(plan.selected);
        self.status = Status::LinkMoved;
        true
    }

    fn can_restore(&self, record: &LinkRecord) -> bool {
        self.status == Status::Removed
            && record.parent == self.parent
            && (self.parent.is_none() || self.folder.is_some())
            && self.records.len() < LIMIT
            && !self.records.iter().any(|row| {
                row.id == record.id
                    || row.address == record.address
                    || (row.parent == record.parent && row.order == record.order)
            })
    }

    fn restore_removed(&mut self, record: LinkRecord) -> bool {
        if !self.can_restore(&record) {
            return false;
        }
        let selected = self
            .scoped()
            .iter()
            .filter(|row| row.order < record.order)
            .count();
        self.records.push(record);
        self.restores = self.restores.saturating_add(1);
        self.selected = selected;
        self.status = Status::Restored;
        true
    }
}

fn checked_folder_name(raw: &str) -> Option<&str> {
    // Plain ASCII with a byte cap; no pasted paths, controls, bidi marks,
    // or confusable spelling of the reserved Unfiled scope.
    if raw.len() > FOLDER_NAME_BYTES
        || !raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'-' | b'_'))
    {
        return None;
    }
    let name = raw.trim_matches(' ');
    (name.bytes().any(|byte| byte.is_ascii_alphanumeric()) && !name.eq_ignore_ascii_case("Unfiled"))
        .then_some(name)
}

fn checked_url(raw: &str) -> Result<Url, Status> {
    if raw.len() > URL_BYTES {
        return Err(Status::TooLong);
    }
    if raw.contains('\\') || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(Status::Invalid);
    }
    let (scheme, rest) = raw.split_once("://").ok_or(Status::Invalid)?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return Err(Status::Invalid);
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(Status::Invalid);
    }
    let url = Url::parse(raw).map_err(|_| Status::Invalid)?;
    if url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err(Status::Invalid);
    }
    if url.as_str().len() > URL_BYTES {
        return Err(Status::TooLong);
    }
    Ok(url)
}

fn display_address(address: &Url) -> String {
    // Slice only through the end of the path, never through a query or fragment.
    let safe = &address[Position::BeforeScheme..Position::AfterPath];
    let mut chars = safe.chars();
    let mut label: String = chars.by_ref().take(DISPLAY_CHARS).collect();
    if chars.next().is_some() {
        label.push('…');
    }
    label
}

#[derive(Clone)]
struct ChoiceTarget {
    scope: Scope,
    epoch: u64,
    id: BookmarkId,
}

#[derive(Clone, Copy)]
enum ChoiceCommand {
    Select,
    Move { earlier: bool, neighbor: BookmarkId },
}

fn adjacent(index: usize, earlier: bool) -> Option<usize> {
    if earlier {
        index.checked_sub(1)
    } else {
        index.checked_add(1)
    }
}

struct ChoiceView {
    scope: Scope,
    epoch: u64,
    order: Vec<BookmarkId>,
}

impl ChoiceView {
    fn resolve(
        &self,
        window: &WindowKey,
        links: &SessionLinks,
        hit: &ChoiceTarget,
    ) -> Option<usize> {
        if hit.scope != self.scope
            || hit.epoch != self.epoch
            || self.scope != Scope::new(window, links.parent)
        {
            return None;
        }
        // A row belongs to this exact snapshot. Do not reinterpret an old
        // ordinal on a different revision of the list.
        links
            .scoped()
            .iter()
            .map(|record| record.id)
            .eq(self.order.iter().copied())
            .then_some(())?;
        self.order.iter().position(|id| *id == hit.id)
    }

    fn position_for(
        &self,
        window: &WindowKey,
        links: &SessionLinks,
        hit: &ChoiceTarget,
        command: ChoiceCommand,
    ) -> Option<usize> {
        let current = self.resolve(window, links, hit)?;
        match command {
            ChoiceCommand::Select => Some(current),
            ChoiceCommand::Move { earlier, neighbor } => {
                if current != links.selected {
                    return None;
                }
                let destination = adjacent(current, earlier)?;
                (self.order.get(destination) == Some(&neighbor)).then_some(destination)
            }
        }
    }

    fn apply(
        &self,
        window: &WindowKey,
        links: &mut SessionLinks,
        hit: &ChoiceTarget,
        command: ChoiceCommand,
    ) -> Option<()> {
        let destination = self.position_for(window, links, hit, command)?;
        if let ChoiceCommand::Move { neighbor, .. } = command {
            let parent = links.parent;
            let index = |id| {
                links
                    .records
                    .iter()
                    .position(|row| row.id == id && row.parent == parent)
            };
            let current = index(hit.id)?;
            let adjacent = index(neighbor)?;
            let orders = (links.records[adjacent].order, links.records[current].order);
            (links.records[current].order, links.records[adjacent].order) = orders;
            links.status = Status::LinkMoved;
        }
        links.selected = destination;
        Some(())
    }
}

#[derive(Default)]
struct PendingChoice(Cell<Option<u64>>);

impl PendingChoice {
    fn offer(&self, epoch: u64) -> bool {
        if self.0.get().is_some() {
            return false;
        }
        self.0.set(Some(epoch));
        true
    }

    fn consume(&self, epoch: u64) -> bool {
        if self.0.get() != Some(epoch) {
            return false;
        }
        self.cancel();
        true
    }

    fn cancel(&self) {
        self.0.set(None);
    }
}

fn choice_caption(ordinal: usize, address: &Url) -> String {
    format!("{ordinal}. {}", display_address(address))
}

#[derive(Eq, PartialEq)]
struct OpenTarget {
    scope: Scope,
    id: BookmarkId,
    address: Url,
}

impl OpenTarget {
    fn selected(owner: &WindowKey, links: &SessionLinks) -> Option<Self> {
        let rows = links.scoped();
        let row = rows.get(links.selected)?;
        Some(Self {
            scope: Scope::new(owner, links.parent),
            id: row.id,
            address: row.address.clone(),
        })
    }
}

#[derive(Clone)]
struct OpenMount {
    // Each fresh registration gets its own identity, even for the same record.
    target: Rc<OpenTarget>,
    control: LabelButton,
}

#[derive(Default)]
struct PendingOpen(RefCell<Option<Rc<OpenTarget>>>);

impl PendingOpen {
    fn offer(&self, target: &Rc<OpenTarget>) -> bool {
        let mut pending = self.0.borrow_mut();
        if pending.is_some() {
            return false;
        }
        *pending = Some(Rc::clone(target));
        true
    }

    fn consume(&self, target: &Rc<OpenTarget>) -> bool {
        let mut pending = self.0.borrow_mut();
        if !pending
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, target))
        {
            return false;
        }
        pending.take();
        true
    }

    fn cancel(&self) {
        self.0.borrow_mut().take();
    }
}

type OpenLink = dyn Fn(&Window, &str) -> bool;
type CaptureSite = dyn Fn(&Window) -> Option<String>;
type CapturePage = dyn Fn(&Window) -> Option<PageUrlReceipt>;
type CaptureBulk = dyn Fn(&Window) -> Option<Vec<Candidate>>;
type RestoreFocus = dyn Fn(&Window);

struct ReviewView {
    review: Review,
    page: usize,
    seen_through: usize,
}

impl ReviewView {
    fn new(review: Review) -> Option<Self> {
        if !review.roots().iter().all(|root| {
            let address = root.as_str();
            !address.is_empty() && address.is_ascii() && address.len() <= ROOT_REVIEW_BYTES
        }) {
            return None;
        }
        Some(Self {
            review,
            page: 0,
            seen_through: 0,
        })
    }

    fn page_count(&self) -> usize {
        self.review
            .roots()
            .iter()
            .map(|root| root.as_str().len().div_ceil(ROOT_PAGE_BYTES))
            .sum()
    }

    fn current(&self) -> Option<(usize, usize, usize, &str)> {
        let mut offset = self.page;
        for (root_index, root) in self.review.roots().iter().enumerate() {
            let address = root.as_str();
            let parts = address.len().div_ceil(ROOT_PAGE_BYTES);
            if offset < parts {
                let start = offset * ROOT_PAGE_BYTES;
                let end = (start + ROOT_PAGE_BYTES).min(address.len());
                return Some((root_index, offset, parts, &address[start..end]));
            }
            offset -= parts;
        }
        None
    }

    fn step(&mut self, forward: bool) {
        if forward {
            if self.has_next() {
                self.page += 1;
                self.seen_through = self.seen_through.max(self.page);
            }
        } else {
            self.page = self.page.saturating_sub(1);
        }
    }

    fn has_next(&self) -> bool {
        self.page + 1 < self.page_count()
    }

    fn can_save(&self) -> bool {
        self.seen_through + 1 == self.page_count()
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct UndoTicket {
    owner: u64,
    generation: u64,
}

static NEXT_UNDO_OWNER: AtomicU64 = AtomicU64::new(1);
// Match the native window cap without opening or retaining any window here.
const MAX_PENDING_UNDOS: usize = 8;

thread_local! {
    // Pending only: neither this UI-thread registry nor the queued task owns a
    // shelf or a native view. Numeric owners are never reused in this process.
    static UNDO_ROUTES: RefCell<BTreeMap<UndoTicket, Weak<Driver>>> =
        const { RefCell::new(BTreeMap::new()) };
}

fn queue_undo(ticket: UndoTicket, driver: Weak<Driver>) -> bool {
    UNDO_ROUTES
        .try_with(|routes| {
            let Ok(mut routes) = routes.try_borrow_mut() else {
                return false;
            };
            if routes.len() >= MAX_PENDING_UNDOS {
                return false;
            }
            let RouteEntry::Vacant(slot) = routes.entry(ticket) else {
                return false;
            };
            slot.insert(driver);
            true
        })
        .unwrap_or(false)
}

fn take_undo_route(ticket: UndoTicket) -> Option<Weak<Driver>> {
    UNDO_ROUTES
        .try_with(|routes| routes.try_borrow_mut().ok()?.remove(&ticket))
        .ok()?
}

fn retire_undo_owner(owner: Option<u64>) {
    let Some(owner) = owner else { return };
    let _ = UNDO_ROUTES.try_with(|routes| {
        if let Ok(mut routes) = routes.try_borrow_mut() {
            routes.retain(|ticket, _| ticket.owner != owner);
        }
    });
}

struct UndoWitness {
    scope: Scope,
    ticket: UndoTicket,
}

impl UndoWitness {
    fn matches(&self, owner: &WindowKey, parent: Option<FolderId>) -> bool {
        self.scope == Scope::new(owner, parent)
    }
}

struct UndoMount {
    record: LinkRecord,
    witness: Rc<UndoWitness>,
    control: LabelButton,
}

struct Driver {
    undo_owner: Cell<Option<u64>>,
    undo_generation: Cell<u64>,
    undo: RefCell<Option<UndoMount>>,
    links: RefCell<SessionLinks>,
    open_mount: RefCell<Option<OpenMount>>,
    pending_open: PendingOpen,
    weak_self: Weak<Driver>,
    choice: RefCell<Option<ChoiceView>>,
    choice_epoch: Cell<u64>,
    pending_choice: PendingChoice,
    appearance: ChromeAppearance,
    folders_visible: Cell<bool>,
    renaming_folder: Cell<bool>,
    name_edit: RefCell<Option<NameEdit>>,
    name_revision: Cell<u64>,
    pending_name: PendingChoice,
    scope_move: ScopeMoveUi,
    review_visible: Cell<bool>,
    review_busy: Cell<bool>,
    review_epoch: Cell<u64>,
    review: RefCell<Option<ReviewView>>,
    window_key: WindowKey,
    capture_bulk: Box<CaptureBulk>,
    open_link: Box<OpenLink>,
    capture_site: Box<CaptureSite>,
    capture_page: Box<CapturePage>,
    restore_menu_focus: Box<RestoreFocus>,
}

impl Drop for Driver {
    fn drop(&mut self) {
        retire_undo_owner(self.undo_owner.take());
    }
}

#[derive(Default)]
struct ScopeMoveUi {
    mount: RefCell<Option<ScopeMoveMount>>,
    retired: RefCell<Option<LabelButton>>,
    page_url: RefCell<Option<PageUrlMount>>,
    retired_page_url: RefCell<Option<LabelButton>>,
    size: Cell<Option<(i32, i32)>>,
    epoch: Cell<u64>,
    syncing: Cell<bool>,
}

struct ScopeMoveMount {
    plan: Rc<ScopeMove>,
    review: bool,
    control: LabelButton,
    page: View,
    browser: i32,
}

struct PageUrlMount {
    control: LabelButton,
    page: View,
    browser: i32,
    parent: Option<FolderId>,
    receipt: Option<PageUrlReceipt>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PageUrlReceipt {
    document: u64,
    address: String,
}

impl PageUrlReceipt {
    pub(super) fn new(document: u64, raw: &str) -> Option<Self> {
        if document == 0 || document == u64::MAX {
            return None;
        }
        eligible_site::plain_page(raw)?;
        Some(Self {
            document,
            address: raw.to_owned(),
        })
    }

    fn retained_address(&self, current: Option<&Self>) -> Option<&str> {
        (Some(self) == current).then_some(self.address.as_str())
    }
}

#[derive(Clone, Copy)]
enum Action {
    Add,
    AddSite,
    ToggleFolders,
    SaveFolder,
    BeginRename,
    BeginName,
    CancelRename,
    UseFolder,
    Unfiled,
    ReviewRoots,
    BulkPrevious,
    BulkNext,
    BulkSave,
    ChooseLink,
    Previous,
    Next,
    Remove,
    Close,
    Display,
}

pub(super) struct LinkShelf {
    panel: Panel,
    driver: Rc<Driver>,
}

impl Drop for LinkShelf {
    fn drop(&mut self) {
        // Tabs retires this shelf on native window destruction, even when
        // CEF still holds a control delegate to the driver.
        retire_undo_owner(self.driver.undo_owner.take());
    }
}

impl LinkShelf {
    /// The callbacks should capture only a weak handle to the native owner.
    /// A false open result keeps the shelf open and displays a fixed message.
    /// Capture callbacks must only read verified native documents. Bulk
    /// additionally returns an ordered, window-owned snapshot for each click.
    pub(super) fn build(
        appearance: ChromeAppearance,
        open_link: impl Fn(&Window, &str) -> bool + 'static,
        capture_site: impl Fn(&Window) -> Option<String> + 'static,
        capture_page: impl Fn(&Window) -> Option<PageUrlReceipt> + 'static,
        key: WindowKey,
        capture_bulk: impl Fn(&Window) -> Option<Vec<Candidate>> + 'static,
        restore_menu_focus: impl Fn(&Window) + 'static,
    ) -> Option<Self> {
        let driver = Rc::new_cyclic(|weak_self| Driver {
            undo_owner: Cell::new(
                NEXT_UNDO_OWNER
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                    .ok(),
            ),
            undo_generation: Cell::new(0),
            undo: RefCell::new(None),
            links: RefCell::new(SessionLinks::default()),
            open_mount: RefCell::new(None),
            pending_open: PendingOpen::default(),
            weak_self: weak_self.clone(),
            choice: RefCell::new(None),
            choice_epoch: Cell::new(0),
            pending_choice: PendingChoice::default(),
            appearance,
            folders_visible: Cell::new(false),
            renaming_folder: Cell::new(false),
            name_edit: RefCell::new(None),
            name_revision: Cell::new(0),
            pending_name: PendingChoice::default(),
            scope_move: ScopeMoveUi::default(),
            review_visible: Cell::new(false),
            review_busy: Cell::new(false),
            review_epoch: Cell::new(0),
            review: RefCell::new(None),
            window_key: key,
            capture_bulk: Box::new(capture_bulk),
            open_link: Box::new(open_link),
            capture_site: Box::new(capture_site),
            capture_page: Box::new(capture_page),
            restore_menu_focus: Box::new(restore_menu_focus),
        });
        let mut layout_delegate = ScopeMoveLayout::new(driver.weak_self.clone());
        let panel = panel_create(Some(&mut layout_delegate))?;
        panel.set_id(PANEL);
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 2,
            inside_border_insets: Insets {
                top: 4,
                bottom: 4,
                left: 8,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        appearance.apply_tab_strip(&panel);
        let (header, header_layout) = row()?;
        header.set_id(CHOICE_HEADER);
        let heading = control(
            &driver,
            appearance,
            Action::Display,
            HEADING,
            "Session links",
            120,
        )?;
        add_flexible(&header, &header_layout, View::from(&heading));
        // Put the optional trigger before Folders/Close, not before Open in
        // the ordinary forward traversal from the URL field.
        let choose = control(
            &driver,
            appearance,
            Action::ChooseLink,
            CHOOSE_LINK,
            "List",
            46,
        )?;
        let name = CefString::from("Choose link");
        choose.set_accessible_name(Some(&name));
        choose.set_tooltip_text(Some(&name));
        choose.set_visible(0);
        choose.set_enabled(0);
        header.add_child_view(Some(&mut View::from(&choose)));
        let (ordering, _) = row()?;
        ordering.set_id(CHOICE_ORDER);
        ordering.set_visible(0);
        header.add_child_view(Some(&mut View::from(&ordering)));
        let mode = control(
            &driver,
            appearance,
            Action::ToggleFolders,
            MODE,
            "Folders",
            72,
        )?;
        header.add_child_view(Some(&mut View::from(&mode)));
        let close = control(&driver, appearance, Action::Close, 0, "Close", 62)?;
        header.add_child_view(Some(&mut View::from(&close)));
        panel.add_child_view(Some(&mut View::from(&header)));

        let (form, form_layout) = row()?;
        form.set_id(LINK_FORM);
        let mut editor = LinkEditor::new(Rc::clone(&driver), false);
        let input = textfield_create(Some(&mut editor))?;
        input.set_id(INPUT);
        input.set_accessible_name(Some(&CefString::from(
            "Session link URL. Page Up and Page Down select saved links.",
        )));
        input.set_placeholder_text(Some(&CefString::from("https://example.com")));
        add_flexible(&form, &form_layout, View::from(&input));
        let add = control(&driver, appearance, Action::Add, 0, "Add", 62)?;
        form.add_child_view(Some(&mut View::from(&add)));
        panel.add_child_view(Some(&mut View::from(&form)));
        let name_form = panel_create(None)?;
        name_form.set_id(NAME_FORM);
        name_form.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        name_form.set_visible(0);
        panel.add_child_view(Some(&mut View::from(&name_form)));

        let (status, status_layout) = row()?;
        status.set_id(STATUS);
        let status_text = control(&driver, appearance, Action::Display, STATUS_TEXT, "", 180)?;
        add_flexible(&status, &status_layout, View::from(&status_text));
        panel.add_child_view(Some(&mut View::from(&status)));

        let (list, list_layout) = row()?;
        list.set_id(LINK_LIST);
        let previous = control(&driver, appearance, Action::Previous, PREVIOUS, "Prev", 50)?;
        let previous_name = CefString::from("Previous session link. Page Up from the URL field.");
        previous.set_accessible_name(Some(&previous_name));
        previous.set_tooltip_text(Some(&previous_name));
        let entry = control(&driver, appearance, Action::Display, ENTRY, "", 128)?;
        let next = control(&driver, appearance, Action::Next, NEXT, "Next", 50)?;
        let next_name = CefString::from("Next session link. Page Down from the URL field.");
        next.set_accessible_name(Some(&next_name));
        next.set_tooltip_text(Some(&next_name));
        list.add_child_view(Some(&mut View::from(&previous)));
        add_flexible(&list, &list_layout, View::from(&entry));
        list.add_child_view(Some(&mut View::from(&next)));
        panel.add_child_view(Some(&mut View::from(&list)));

        let (actions, _) = row()?;
        actions.set_id(LINK_ACTIONS);
        let open = control(
            &driver,
            appearance,
            Action::Display,
            OPEN_EMPTY,
            "Open tab",
            94,
        )?;
        let open_name = CefString::from("Open in new tab");
        open.set_accessible_name(Some(&open_name));
        open.set_tooltip_text(Some(&open_name));
        let name = control(&driver, appearance, Action::BeginName, NAME, "Name", 50)?;
        let edit_name = CefString::from("Name the selected session link");
        name.set_accessible_name(Some(&edit_name));
        name.set_tooltip_text(Some(&edit_name));
        let remove = control(&driver, appearance, Action::Remove, REMOVE, "Remove", 76)?;
        // 94 + 50 + 76 + 66 + three 6px gaps + two 8px panel insets = 320px.
        let add_site = control(
            &driver,
            appearance,
            Action::AddSite,
            ADD_SITE,
            "Add site",
            66,
        )?;
        let add_site_name = CefString::from("Add the current site root to Session Links");
        add_site.set_accessible_name(Some(&add_site_name));
        add_site.set_tooltip_text(Some(&add_site_name));
        actions.add_child_view(Some(&mut View::from(&open)));
        actions.add_child_view(Some(&mut View::from(&name)));
        actions.add_child_view(Some(&mut View::from(&remove)));
        actions.add_child_view(Some(&mut View::from(&add_site)));
        panel.add_child_view(Some(&mut View::from(&actions)));

        let (folder_form, folder_layout) = row()?;
        folder_form.set_id(FOLDER_FORM);
        let mut folder_editor = LinkEditor::new(Rc::clone(&driver), true);
        let folder_input = textfield_create(Some(&mut folder_editor))?;
        folder_input.set_id(FOLDER_INPUT);
        folder_input.set_accessible_name(Some(&CefString::from("Session folder name")));
        folder_input.set_placeholder_text(Some(&CefString::from("Folder name")));
        add_flexible(&folder_form, &folder_layout, View::from(&folder_input));
        let create = control(
            &driver,
            appearance,
            Action::SaveFolder,
            CREATE_FOLDER,
            "New folder",
            96,
        )?;
        let cancel = control(
            &driver,
            appearance,
            Action::CancelRename,
            CANCEL_RENAME,
            "Cancel",
            64,
        )?;
        cancel.set_visible(0);
        folder_form.add_child_view(Some(&mut View::from(&create)));
        folder_form.add_child_view(Some(&mut View::from(&cancel)));
        panel.add_child_view(Some(&mut View::from(&folder_form)));
        folder_form.set_visible(0);

        let (name_row, name_layout) = row()?;
        name_row.set_id(FOLDER_NAME_ROW);
        let folder_label = control(&driver, appearance, Action::Display, FOLDER_LABEL, "", 180)?;
        add_flexible(&name_row, &name_layout, View::from(&folder_label));
        let rename = control(
            &driver,
            appearance,
            Action::BeginRename,
            RENAME_FOLDER,
            "Rename",
            82,
        )?;
        rename.set_accessible_name(Some(&CefString::from("Rename session folder")));
        name_row.add_child_view(Some(&mut View::from(&rename)));
        panel.add_child_view(Some(&mut View::from(&name_row)));
        name_row.set_visible(0);

        let (scope, _) = row()?;
        scope.set_id(FOLDER_SCOPE);
        let unfiled = control(&driver, appearance, Action::Unfiled, UNFILED, "Unfiled", 80)?;
        let use_folder = control(
            &driver,
            appearance,
            Action::UseFolder,
            USE_FOLDER,
            "Use folder",
            96,
        )?;
        scope.add_child_view(Some(&mut View::from(&unfiled)));
        scope.add_child_view(Some(&mut View::from(&use_folder)));
        // 80 + 96 + 88 + two 6px gaps + 16px panel insets = 292px.
        let tab_roots = control(
            &driver,
            appearance,
            Action::ReviewRoots,
            TAB_ROOTS,
            "Tab roots",
            88,
        )?;
        scope.add_child_view(Some(&mut View::from(&tab_roots)));
        panel.add_child_view(Some(&mut View::from(&scope)));
        scope.set_visible(0);

        for id in [BULK_DESTINATION, BULK_PROGRESS]
            .into_iter()
            .chain(BULK_LINES)
        {
            let label = control(&driver, appearance, Action::Display, id, "", 180)?;
            if id == BULK_DESTINATION || BULK_LINES.contains(&id) {
                label.set_font_list(Some(&CefString::from("monospace, 14px")));
            }
            panel.add_child_view(Some(&mut View::from(&label)));
            label.set_visible(0);
        }
        let (review_actions, _) = row()?;
        review_actions.set_id(BULK_ACTIONS);
        for (action, id, label, width) in [
            (Action::BulkPrevious, BULK_PREVIOUS, "Prev", 64),
            (Action::BulkNext, BULK_NEXT, "Next", 64),
            (Action::BulkSave, BULK_SAVE, "Save roots", 114),
        ] {
            let button = control(&driver, appearance, action, id, label, width)?;
            button.set_enabled(0);
            review_actions.add_child_view(Some(&mut View::from(&button)));
        }
        panel.add_child_view(Some(&mut View::from(&review_actions)));
        review_actions.set_visible(0);

        let choices = panel_create(None)?;
        choices.set_id(CHOICE_PANEL);
        choices.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 2,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        appearance.apply_tab_strip(&choices);
        choices.set_visible(0);
        panel.add_child_view(Some(&mut View::from(&choices)));
        panel.set_visible(0);

        Some(Self { panel, driver })
    }

    pub(super) fn attach(&self, window: &Window) {
        window.add_child_view(Some(&mut View::from(&self.panel)));
    }

    pub(super) fn is_open(&self) -> bool {
        self.panel.is_visible() != 0
    }

    pub(super) fn open(&self, window: &Window) {
        if self.is_open() {
            return;
        }
        self.driver.links.borrow_mut().status = Status::Ready;
        self.panel.set_visible(1);
        window.set_accelerator(CLOSE_SHELF, 27, 0, 0, 0, 1);
        render(window, &self.driver);
        window.layout();
        if let Some(input) = field(window) {
            input.request_focus();
        }
    }

    pub(super) fn revoke_scope_move(&self, window: &Window) {
        if self.is_open()
            && attached_to(&View::from(&self.panel), window)
            && (self.driver.scope_move.mount.borrow().is_some()
                || self.driver.scope_move.page_url.borrow().is_some())
        {
            retire_scope_move(&self.driver);
            refresh_scope_move(window, &self.driver, None);
        }
    }

    pub(super) fn close(&self, window: &Window, restore_focus: bool) -> bool {
        // The shell passes restore_focus=true for its Escape accelerator;
        // programmatic dismissals must still hide and discard in one call.
        if restore_focus && self.is_open() && in_scope_move_review(&self.driver) {
            self.revoke_scope_move(window);
            if let Some(input) = field(window) {
                input.request_focus();
            }
            return true;
        }
        if restore_focus && self.is_open() && self.driver.name_edit.borrow().is_some() {
            finish_name_edit(window, &self.driver, Status::Ready);
            return true;
        }
        if restore_focus && self.is_open() && self.driver.choice.borrow().is_some() {
            finish_choice(window, &self.driver);
            return true;
        }
        if restore_focus && self.driver.renaming_folder.get() && self.is_open() {
            finish_rename(window, &self.driver, Status::Ready);
            return true;
        }
        hide(window, &self.driver, restore_focus)
    }
}

fn row() -> Option<(Panel, BoxLayout)> {
    let panel = panel_create(None)?;
    let layout = panel.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        between_child_spacing: 6,
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }))?;
    Some((panel, layout))
}

fn add_flexible(panel: &Panel, layout: &BoxLayout, mut view: View) {
    panel.add_child_view(Some(&mut view));
    layout.set_flex_for_view(Some(&mut view), 1);
}

fn field(window: &Window) -> Option<Textfield> {
    input_for(window, INPUT)
}

fn input_for(window: &Window, id: i32) -> Option<Textfield> {
    window.view_for_id(id)?.as_textfield()
}

fn clear_editor(window: &Window, id: i32) {
    if let Some(input) = input_for(window, id) {
        input.set_text(Some(&CefString::from("")));
        input.clear_edit_history();
    }
}

fn set_visible(window: &Window, id: i32, visible: bool) {
    let visible = i32::from(visible);
    if let Some(view) = window.view_for_id(id)
        && view.is_visible() != visible
    {
        view.set_visible(visible);
    }
}

fn button(window: &Window, id: i32) -> Option<LabelButton> {
    window.view_for_id(id)?.as_button()?.as_label_button()
}

fn set_label(window: &Window, id: i32, label: &str) {
    if let Some(button) = button(window, id) {
        let text = CefString::from(label);
        button.set_text(Some(&text));
        button.set_accessible_name(Some(&text));
    }
}

fn visible_panel(window: &Window) -> Option<View> {
    window
        .view_for_id(PANEL)
        .filter(|panel| panel.is_visible() != 0)
}

fn clear_choice(window: &Window, driver: &Driver) {
    driver.pending_choice.cancel();
    let retired = driver.choice.borrow_mut().take();
    if retired.is_none() {
        return;
    }
    for id in [CHOICE_ORDER, CHOICE_PANEL] {
        if let Some(panel) = window.view_for_id(id).and_then(|view| view.as_panel()) {
            panel.set_visible(0);
            panel.remove_all_child_views();
        }
    }
}

fn clear_review(window: &Window, driver: &Driver) {
    driver
        .review_epoch
        .set(driver.review_epoch.get().saturating_add(1));
    let was_visible = driver.review_visible.replace(false);
    driver.review.borrow_mut().take();
    if !was_visible {
        return;
    }
    for id in [BULK_DESTINATION, BULK_PROGRESS]
        .into_iter()
        .chain(BULK_LINES)
    {
        set_label(window, id, "");
        set_visible(window, id, false);
    }
    set_label(window, BULK_SAVE, "Save roots");
    for id in [BULK_PREVIOUS, BULK_NEXT, BULK_SAVE] {
        set_enabled(window, id, false);
    }
    set_visible(window, BULK_ACTIONS, false);
}

fn hide(window: &Window, driver: &Driver, restore_focus: bool) -> bool {
    retire_scope_move(driver);
    remove_retired_scope_move(window, driver);
    discard_undo(window, driver);
    retire_open(window, driver);
    window.remove_accelerator(CLOSE_SHELF);
    clear_choice(window, driver);
    clear_review(window, driver);
    clear_name_edit(window, driver);
    let Some(panel) = visible_panel(window) else {
        return false;
    };
    clear_editor(window, INPUT);
    clear_editor(window, FOLDER_INPUT);
    driver.folders_visible.set(false);
    driver.renaming_folder.set(false);
    set_label(window, FOLDER_LABEL, "");
    panel.set_visible(0);
    window.layout();
    if restore_focus {
        (driver.restore_menu_focus)(window);
    }
    true
}

fn set_enabled(window: &Window, id: i32, enabled: bool) {
    if let Some(control) = button(window, id) {
        control.set_enabled(i32::from(enabled));
    }
}

fn render(window: &Window, driver: &Driver) {
    // Every existing shelf mutation that reprojects selection revokes the
    // old receipt, even if a later Undo recreates the same row values.
    retire_scope_move(driver);
    remove_retired_scope_move(window, driver);
    if driver.choice.borrow().is_some() {
        render_choice(window, driver);
        return;
    }
    if driver.review_visible.get() {
        render_review(window, driver);
        return;
    }
    set_visible(window, STATUS, true);
    let folders = driver.folders_visible.get();
    let naming = driver.name_edit.borrow().is_some();
    set_visible(window, NAME_FORM, naming);
    let (label, hint, status, previous, next, can_act, can_choose, folder_name, in_folder) = {
        let links = driver.links.borrow();
        let scoped = links.scoped();
        let current = scoped.get(links.selected);
        let label = current.map_or_else(
            || "No session links".to_owned(),
            |record| {
                format!(
                    "{}/{}  {}",
                    links.selected + 1,
                    scoped.len(),
                    record.label()
                )
            },
        );
        (
            label,
            current.and_then(|record| record.destination_hint()),
            links.status,
            current.is_some() && links.selected > 0,
            current.is_some() && links.selected + 1 < scoped.len(),
            current.is_some(),
            scoped.len() >= 2,
            links.folder.clone(),
            links.parent.is_some(),
        )
    };
    let heading = if folders {
        "Session folders"
    } else if in_folder {
        "Foldered links"
    } else {
        "Session links"
    };
    set_label(window, HEADING, heading);
    set_label(window, MODE, if folders { "Links" } else { "Folders" });
    set_enabled(window, MODE, !naming);
    set_visible(window, CHOOSE_LINK, !folders && can_choose);
    set_enabled(window, CHOOSE_LINK, !folders && can_choose && !naming);
    set_visible(window, LINK_FORM, !folders && !naming);
    for id in [LINK_LIST, LINK_ACTIONS] {
        set_visible(window, id, !folders);
    }
    let renaming = folders && driver.renaming_folder.get() && folder_name.is_some();
    set_visible(window, FOLDER_NAME_ROW, folders);
    set_visible(window, FOLDER_SCOPE, folders && !renaming);
    set_visible(
        window,
        FOLDER_FORM,
        folders && (folder_name.is_none() || renaming),
    );
    set_visible(
        window,
        RENAME_FOLDER,
        folders && folder_name.is_some() && !renaming,
    );
    set_visible(window, CANCEL_RENAME, renaming);
    set_label(
        window,
        CREATE_FOLDER,
        if renaming { "Save name" } else { "New folder" },
    );
    let folder_label = if folders {
        folder_name.as_ref().map_or_else(
            || "No session folder".to_owned(),
            |name| format!("Folder: {name}"),
        )
    } else {
        String::new()
    };
    set_label(window, FOLDER_LABEL, &folder_label);
    set_label(window, ENTRY, &label);
    if let Some(entry) = button(window, ENTRY) {
        let tooltip = hint.as_deref().map(CefString::from);
        entry.set_tooltip_text(tooltip.as_ref());
        if let Some(hint) = &hint {
            let name = format!("{label}. {hint}");
            entry.set_accessible_name(Some(&CefString::from(name.as_str())));
        }
    }
    sync_open(window, driver, hint.as_deref());
    if status != Status::Removed {
        discard_undo(window, driver);
    }
    set_label(window, STATUS_TEXT, status.label());
    for (id, enabled) in [
        (PREVIOUS, previous && !naming),
        (NEXT, next && !naming),
        (REMOVE, can_act && !naming),
        (NAME, can_act && !naming),
        (ADD_SITE, !naming),
        (USE_FOLDER, folder_name.is_some()),
    ] {
        if let Some(control) = button(window, id) {
            control.set_enabled(i32::from(enabled));
        }
    }
    refresh_scope_move(window, driver, None);
}

fn choice_panel(window: &Window) -> Option<Panel> {
    window.view_for_id(CHOICE_PANEL)?.as_panel()
}

fn render_choice(window: &Window, driver: &Driver) {
    retire_open(window, driver);
    set_label(window, HEADING, "Choose link");
    set_label(window, MODE, "Back");
    for id in [CHOOSE_LINK, LINK_FORM, STATUS, LINK_LIST, LINK_ACTIONS] {
        set_visible(window, id, false);
    }
    set_visible(window, CHOICE_PANEL, true);
}

fn start_choice(window: &Window, driver: &Rc<Driver>) {
    if window.is_closed() != 0
        || window.is_active() == 0
        || visible_panel(window).is_none()
        || driver.folders_visible.get()
        || driver.renaming_folder.get()
        || driver.review_visible.get()
        || driver.review_busy.get()
        || driver.choice.borrow().is_some()
        || driver.name_edit.borrow().is_some()
    {
        return;
    }
    let (Some(panel), Some(ordering), Some(epoch)) = (
        choice_panel(window),
        window
            .view_for_id(CHOICE_ORDER)
            .and_then(|view| view.as_panel()),
        driver.choice_epoch.get().checked_add(1),
    ) else {
        return;
    };
    let (parent, selected, rows) = {
        let links = driver.links.borrow();
        let scoped = links.scoped();
        if !(2..=CHOICE_ROWS.len()).contains(&scoped.len()) || links.selected >= scoped.len() {
            return;
        }
        let rows = scoped
            .into_iter()
            .enumerate()
            .map(|(i, record)| {
                let caption = if record.name.is_some() {
                    format!("{}. {}", i + 1, record.label())
                } else {
                    choice_caption(i + 1, &record.address)
                };
                (record.id, caption, record.destination_hint())
            })
            .collect::<Vec<_>>();
        (links.parent, links.selected, rows)
    };
    let scope = Scope::new(&driver.window_key, parent);
    let mut controls = Vec::with_capacity(rows.len());
    for (index, ((id, caption, hint), view_id)) in rows.iter().zip(CHOICE_ROWS).enumerate() {
        let target = ChoiceTarget {
            scope: scope.clone(),
            epoch,
            id: *id,
        };
        let mut delegate =
            ChoiceRow::new(Rc::clone(driver), target, view_id, ChoiceCommand::Select);
        let Some(control) = label_button_create(
            Some(&mut delegate),
            Some(&CefString::from(caption.as_str())),
        ) else {
            return;
        };
        control.set_id(view_id);
        control.set_focusable(1);
        control.set_horizontal_alignment(HorizontalAlignment::LEFT);
        let accessible = hint.as_ref().map_or_else(
            || format!("Select link {caption}"),
            |hint| format!("Select link {caption}. {hint}"),
        );
        control.set_accessible_name(Some(&CefString::from(accessible.as_str())));
        let tooltip = hint.as_deref().map(CefString::from);
        control.set_tooltip_text(tooltip.as_ref());
        driver.appearance.apply_tab(&control, index == selected);
        controls.push(control);
    }
    // Two 27px controls plus a 6px gap leave 92px for the heading at 320px.
    // The existing Back/Close and six record rows never change position.
    let mut order_controls = Vec::with_capacity(2);
    for (earlier, id, glyph, name) in [
        (true, MOVE_EARLIER, "↑", "Move selected link earlier"),
        (false, MOVE_LATER, "↓", "Move selected link later"),
    ] {
        let neighbor = adjacent(selected, earlier).and_then(|index| rows.get(index));
        let available = neighbor.is_some();
        let control = if let Some((neighbor, _, _)) = neighbor {
            let target = ChoiceTarget {
                scope: scope.clone(),
                epoch,
                id: rows[selected].0,
            };
            let mut delegate = ChoiceRow::new(
                Rc::clone(driver),
                target,
                id,
                ChoiceCommand::Move {
                    earlier,
                    neighbor: *neighbor,
                },
            );
            let Some(button) =
                label_button_create(Some(&mut delegate), Some(&CefString::from(glyph)))
            else {
                return;
            };
            button.set_id(id);
            button.set_focusable(1);
            driver.appearance.apply_tab(&button, false);
            button
        } else {
            let Some(button) = control(
                driver,
                driver.appearance,
                Action::Display,
                id,
                glyph,
                MOVE_WIDTH,
            ) else {
                return;
            };
            button
        };
        paint_order_arrow(&control, earlier, driver.appearance);
        let name = CefString::from(name);
        control.set_accessible_name(Some(&name));
        control.set_tooltip_text(Some(&name));
        // Don't expose either keyboard action before actual layout is proved.
        control.set_enabled(0);
        order_controls.push((control, available));
    }
    discard_undo(window, driver);
    driver.choice_epoch.set(epoch);
    let _ = driver.choice.replace(Some(ChoiceView {
        scope,
        epoch,
        order: rows.into_iter().map(|(id, _, _)| id).collect(),
    }));
    let still_current = || {
        driver
            .choice
            .borrow()
            .as_ref()
            .is_some_and(|choice| choice.epoch == epoch)
    };
    for (host, mut child) in controls
        .iter()
        .map(|control| (&panel, View::from(control)))
        .chain(
            order_controls
                .iter()
                .map(|(control, _)| (&ordering, View::from(control))),
        )
    {
        host.add_child_view(Some(&mut child));
        if !still_current() {
            // Destruction/close callbacks can retire the view while children
            // attach. Never reveal the incomplete retired chooser.
            for host in [&panel, &ordering] {
                if host.is_valid() != 0 {
                    host.remove_all_child_views();
                }
            }
            return;
        }
    }
    render_choice(window, driver);
    ordering.set_visible(1);
    window.layout();
    if !still_current() {
        return;
    }
    if order_controls
        .iter()
        .all(|(control, _)| move_contained(window, &View::from(control), &View::from(&ordering)))
    {
        for (control, available) in order_controls {
            control.set_enabled(i32::from(available));
        }
    } else {
        // Do not leave clipped commands in the traversal, or change normal
        // chooser layout if the native platform could not contain the group.
        ordering.set_visible(0);
        window.layout();
    }
    if still_current() && controls[selected].is_drawn() != 0 {
        controls[selected].request_focus();
    }
}

// A fixed, two-pixel stroke keeps the direction clear in the compact
// native button without relying on the installed font's arrow metrics.
const ORDER_ARROW_EDGE: usize = 12;
const ORDER_ARROW_UP: [u16; ORDER_ARROW_EDGE] = [
    0b000000000000,
    0b000001100000,
    0b000011110000,
    0b000111111000,
    0b001101101100,
    0b011001100110,
    0b000001100000,
    0b000001100000,
    0b000001100000,
    0b000001100000,
    0b000001100000,
    0b000000000000,
];

fn order_arrow_bitmap(earlier: bool, color: u32, opacity: u8, scale: usize) -> Vec<u8> {
    let edge = ORDER_ARROW_EDGE * scale;
    let [_, red, green, blue] = color.to_be_bytes();
    let mut pixels = Vec::with_capacity(edge * edge * 4);
    for y in 0..edge {
        let row = y / scale;
        let mask = ORDER_ARROW_UP[if earlier {
            row
        } else {
            ORDER_ARROW_EDGE - 1 - row
        }];
        for x in 0..edge {
            let alpha = if mask & (1 << (x / scale)) != 0 {
                opacity
            } else {
                0
            };
            pixels.extend_from_slice(&[red, green, blue, alpha]);
        }
    }
    pixels
}

fn order_arrow_image(earlier: bool, color: u32, opacity: u8) -> Option<Image> {
    let image = image_create()?;
    for scale in [1, 2] {
        let edge = (ORDER_ARROW_EDGE * scale) as i32;
        if image.add_bitmap(
            scale as f32,
            edge,
            edge,
            ColorType::RGBA_8888,
            AlphaType::POSTMULTIPLIED,
            Some(&order_arrow_bitmap(earlier, color, opacity, scale)),
        ) == 0
        {
            return None;
        }
    }
    Some(image)
}

fn paint_order_arrow(button: &LabelButton, earlier: bool, appearance: ChromeAppearance) {
    button.set_horizontal_alignment(HorizontalAlignment::CENTER);
    let color = appearance.concept().text;
    if let (Some(mut normal), Some(mut disabled)) = (
        order_arrow_image(earlier, color, u8::MAX),
        order_arrow_image(earlier, color, 145),
    ) {
        button.set_image(ButtonState::NORMAL, Some(&mut normal));
        button.set_image(ButtonState::DISABLED, Some(&mut disabled));
        button.set_text(Some(&CefString::from("")));
    }
    // On image creation failure, retain the normal native text fallback.
}

fn finish_choice(window: &Window, driver: &Driver) {
    clear_choice(window, driver);
    if visible_panel(window).is_none() {
        return;
    }
    render(window, driver);
    window.layout();
    // Selection and Escape both return to the trigger, never directly to
    // Open. A held/repeated Enter cannot fall through to navigation.
    focus_button(window, CHOOSE_LINK);
}

fn choice_index(driver: &Driver, hit: &ChoiceTarget, command: ChoiceCommand) -> Option<usize> {
    let choice = driver.choice.try_borrow().ok()?;
    let links = driver.links.try_borrow().ok()?;
    choice
        .as_ref()?
        .position_for(&driver.window_key, &links, hit, command)
}

fn attached_to(view: &View, window: &Window) -> bool {
    view.window()
        .is_some_and(|actual| actual.is_same(Some(&mut View::from(window))) != 0)
}

fn contains(outer: &Rect, inner: &Rect) -> bool {
    fn axis(start: i32, size: i32, offset: i32, length: i32) -> bool {
        size > 0
            && length > 0
            && offset >= start
            && i64::from(offset) + i64::from(length) <= i64::from(start) + i64::from(size)
    }
    axis(outer.x, outer.width, inner.x, inner.width)
        && axis(outer.y, outer.height, inner.y, inner.height)
}

fn move_contained(window: &Window, source: &View, order: &View) -> bool {
    let (Some(shelf), Some(header)) = (visible_panel(window), window.view_for_id(CHOICE_HEADER))
    else {
        return false;
    };
    if order.is_drawn() == 0
        || source.is_drawn() == 0
        || !order
            .parent_view()
            .is_some_and(|mut parent| header.is_same(Some(&mut parent)) != 0)
        || !header
            .parent_view()
            .is_some_and(|mut parent| shelf.is_same(Some(&mut parent)) != 0)
    {
        return false;
    }
    let (header, order, action) = (
        header.bounds_in_screen(),
        order.bounds_in_screen(),
        source.bounds_in_screen(),
    );
    action.width >= MOVE_WIDTH
        && action.height >= ROW_HEIGHT
        && contains(&window.client_area_bounds_in_screen(), &header)
        && contains(&shelf.bounds_in_screen(), &header)
        && contains(&header, &order)
        && contains(&order, &action)
}

fn choice_source(window: &Window, source: &View, view_id: i32) -> bool {
    if window.is_valid() == 0
        || window.is_closed() != 0
        || window.is_active() == 0
        || visible_panel(window).is_none()
        || source.is_valid() == 0
        || source.is_enabled() == 0
        || source.is_drawn() == 0
        || !attached_to(source, window)
    {
        return false;
    }
    let (Some(panel), Some(mut parent), Some(registered)) = (
        choice_panel(window),
        source.parent_view(),
        window.view_for_id(view_id),
    ) else {
        return false;
    };
    if panel.is_drawn() == 0 || registered.is_same(Some(&mut source.clone())) == 0 {
        return false;
    }
    if matches!(view_id, MOVE_EARLIER | MOVE_LATER) {
        let Some(order) = window.view_for_id(CHOICE_ORDER) else {
            return false;
        };
        // Re-prove native containment both on press and at deferred commit.
        return order.is_same(Some(&mut parent)) != 0 && move_contained(window, source, &order);
    }
    panel.is_same(Some(&mut parent)) != 0
}

fn current_choice_page(window: &Window) -> Option<(View, i32)> {
    let page = window.view_for_id(ACTIVE_VIEW_ID)?;
    if page.is_valid() == 0 || page.is_drawn() == 0 || !attached_to(&page, window) {
        return None;
    }
    let browser = page.as_browser_view()?.browser()?;
    (browser.is_valid() != 0).then(|| (page, browser.identifier()))
}

fn focus_button(window: &Window, id: i32) {
    if let Some(control) = button(window, id).filter(|control| control.is_enabled() != 0) {
        control.request_focus();
    }
}

fn render_review(window: &Window, driver: &Driver) {
    retire_open(window, driver);
    let (progress, lines, previous, next, save, count) = {
        let borrowed = driver.review.borrow();
        let Some(state) = borrowed.as_ref() else {
            return;
        };
        let Some((root, part, parts, exact)) = state.current() else {
            return;
        };
        let count = state.review.roots().len();
        let progress = format!(
            "Root {} of {count} · Part {} of {parts}",
            root + 1,
            part + 1
        );
        let lines: [String; BULK_LINES.len()] = std::array::from_fn(|line| {
            let start = line * ROOT_LINE_BYTES;
            exact
                .get(start..(start + ROOT_LINE_BYTES).min(exact.len()))
                .unwrap_or_default()
                .to_owned()
        });
        (
            progress,
            lines,
            state.page > 0,
            state.has_next(),
            state.can_save(),
            count,
        )
    };
    let destination = {
        let links = driver.links.borrow();
        let name = if links.parent.is_some() {
            links.folder.as_deref().unwrap_or("Unavailable")
        } else {
            "Unfiled"
        };
        format!("Destination: {name}")
    };
    for id in [
        LINK_FORM,
        STATUS,
        LINK_LIST,
        LINK_ACTIONS,
        FOLDER_FORM,
        FOLDER_NAME_ROW,
        FOLDER_SCOPE,
    ] {
        set_visible(window, id, false);
    }
    set_label(window, FOLDER_LABEL, "");
    set_label(window, HEADING, "Review tab roots");
    set_label(window, MODE, "Back");
    set_label(window, BULK_DESTINATION, &destination);
    set_label(window, BULK_PROGRESS, &progress);
    for (id, line) in BULK_LINES.into_iter().zip(lines) {
        set_label(window, id, &line);
        set_visible(window, id, true);
    }
    for id in [BULK_DESTINATION, BULK_PROGRESS, BULK_ACTIONS] {
        set_visible(window, id, true);
    }
    let save_label = if count == 1 {
        "Save 1 root".to_owned()
    } else {
        format!("Save {count} roots")
    };
    set_label(window, BULK_SAVE, &save_label);
    for (id, enabled) in [
        (BULK_PREVIOUS, previous),
        (BULK_NEXT, next),
        (BULK_SAVE, save),
    ] {
        set_enabled(window, id, enabled);
    }
}

fn review_context(window: &Window, driver: &Driver, epoch: u64, reviewing: bool) -> bool {
    epoch != u64::MAX
        && driver.review_epoch.get() == epoch
        && driver.folders_visible.get()
        && driver.review_visible.get() == reviewing
        && window.is_closed() == 0
        && visible_panel(window).is_some()
}

fn rejection_status(rejection: Rejection) -> Status {
    match rejection {
        Rejection::AtCapacity => Status::AtCapacity,
        Rejection::NothingToSave => Status::BulkNothingNew,
        Rejection::TooManyCandidates
        | Rejection::DuplicateOwner
        | Rejection::ForeignWindow
        | Rejection::Changed => Status::BulkChanged,
    }
}

fn finish_review(window: &Window, driver: &Driver, status: Status) {
    clear_review(window, driver);
    driver.links.borrow_mut().status = status;
    render(window, driver);
    window.layout();
    focus_button(window, TAB_ROOTS);
}

fn start_review(window: &Window, driver: &Driver) {
    let epoch = driver.review_epoch.get();
    if !review_context(window, driver, epoch, false) || window.is_active() == 0 {
        return;
    }
    let parent = driver.links.borrow().parent;
    driver.review_busy.set(true);
    let candidates = (driver.capture_bulk)(window);
    driver.review_busy.set(false);
    if !review_context(window, driver, epoch, false) {
        return;
    }
    if window.is_active() == 0 || driver.links.borrow().parent != parent {
        finish_review(window, driver, Status::BulkChanged);
        return;
    }
    let Some(candidates) = candidates else {
        finish_review(window, driver, Status::BulkUnavailable);
        return;
    };
    let plan = {
        let links = driver.links.borrow();
        let saved: Vec<_> = links.records.iter().map(|record| &record.address).collect();
        Review::prepare(Scope::new(&driver.window_key, parent), &candidates, &saved)
    };
    let plan = match plan {
        Ok(plan) => plan,
        Err(rejection) => {
            finish_review(window, driver, rejection_status(rejection));
            return;
        }
    };
    let Some(presentation) = ReviewView::new(plan) else {
        finish_review(window, driver, Status::BulkTooLong);
        return;
    };
    let more = presentation.has_next();
    *driver.review.borrow_mut() = Some(presentation);
    driver.review_visible.set(true);
    render_review(window, driver);
    window.layout();
    // It must always take a separate intentional gesture to save.
    focus_button(window, if more { BULK_NEXT } else { MODE });
}

fn save_review(window: &Window, driver: &Driver) {
    let Some(state) = driver.review.borrow_mut().take() else {
        return;
    };
    let epoch = driver.review_epoch.get();
    if !review_context(window, driver, epoch, true) {
        return;
    }
    if window.is_active() == 0 || !state.can_save() {
        finish_review(window, driver, Status::BulkChanged);
        return;
    }
    set_enabled(window, BULK_SAVE, false);
    let parent = driver.links.borrow().parent;
    driver.review_busy.set(true);
    let fresh = (driver.capture_bulk)(window);
    driver.review_busy.set(false);
    if !review_context(window, driver, epoch, true) {
        return;
    }
    if window.is_active() == 0 || driver.links.borrow().parent != parent {
        finish_review(window, driver, Status::BulkChanged);
        return;
    }
    let status = if let Some(fresh) = fresh {
        let mut links = driver.links.borrow_mut();
        let verified = {
            let saved: Vec<_> = links.records.iter().map(|record| &record.address).collect();
            state
                .review
                .save(&Scope::new(&driver.window_key, parent), &fresh, &saved)
        };
        match verified {
            Ok(new_roots) => links.insert_bulk(parent, new_roots),
            Err(rejection) => rejection_status(rejection),
        }
    } else {
        Status::BulkChanged
    };
    finish_review(window, driver, status);
}

fn begin_rename(window: &Window, driver: &Driver) {
    if window.is_active() == 0 || driver.renaming_folder.get() {
        return;
    }
    let Some(name) = driver.links.borrow().folder.clone() else {
        return;
    };
    let Some(input) = input_for(window, FOLDER_INPUT) else {
        return;
    };
    // Any hidden or stale review belongs to the old view of the folder.
    clear_review(window, driver);
    driver.links.borrow_mut().status = Status::Ready;
    driver.renaming_folder.set(true);
    input.set_text(Some(&CefString::from(name.as_str())));
    input.clear_edit_history();
    render(window, driver);
    window.layout();
    input.request_focus();
    input.select_all(0);
}

fn finish_rename(window: &Window, driver: &Driver, status: Status) {
    driver.renaming_folder.set(false);
    clear_editor(window, FOLDER_INPUT);
    driver.links.borrow_mut().status = status;
    render(window, driver);
    window.layout();
    focus_button(window, RENAME_FOLDER);
}

fn switch_mode(window: &Window, driver: &Driver, folders: bool) {
    clear_review(window, driver);
    driver.renaming_folder.set(false);
    clear_editor(window, INPUT);
    clear_editor(window, FOLDER_INPUT);
    driver.folders_visible.set(folders);
    render(window, driver);
    window.layout();
    if folders && driver.links.borrow().folder.is_some() {
        if let Some(use_folder) = button(window, USE_FOLDER) {
            use_folder.request_focus();
        }
    } else if let Some(input) = input_for(window, if folders { FOLDER_INPUT } else { INPUT }) {
        input.request_focus();
    }
}

fn links_mode(driver: &Driver) -> bool {
    !driver.folders_visible.get()
        && !driver.renaming_folder.get()
        && !driver.review_visible.get()
        && !driver.review_busy.get()
        && driver.choice.try_borrow().is_ok_and(|slot| slot.is_none())
        && driver
            .name_edit
            .try_borrow()
            .is_ok_and(|slot| slot.is_none())
}

fn selected_open(driver: &Driver) -> Option<OpenTarget> {
    if !links_mode(driver) {
        return None;
    }
    let links = driver.links.try_borrow().ok()?;
    OpenTarget::selected(&driver.window_key, &links)
}

fn retire_open(window: &Window, driver: &Driver) {
    driver.pending_open.cancel();
    let retired = driver.open_mount.borrow_mut().take();
    let Some(mount) = retired else { return };
    // Revoke registration before touching potentially reentrant native Views.
    mount.control.set_enabled(0);
    mount.control.set_visible(0);
    if let Some(actions) = window
        .view_for_id(LINK_ACTIONS)
        .and_then(|view| view.as_panel())
        && mount
            .control
            .parent_view()
            .is_some_and(|mut parent| actions.is_same(Some(&mut parent)) != 0)
    {
        actions.remove_child_view(Some(&mut View::from(&mount.control)));
    }
    if driver.open_mount.borrow().is_none() {
        set_visible(window, OPEN_EMPTY, true);
    }
}

fn sync_open(window: &Window, driver: &Driver, hint: Option<&str>) {
    let current = selected_open(driver);
    {
        let mounted = driver.open_mount.borrow();
        if mounted.as_ref().map(|mount| mount.target.as_ref()) == current.as_ref() {
            return;
        }
    }
    retire_open(window, driver);
    let Some(current) = current else {
        if window.is_valid() != 0 && window.is_closed() == 0 {
            window.layout();
        }
        return;
    };
    let Some(actions) = window
        .view_for_id(LINK_ACTIONS)
        .and_then(|view| view.as_panel())
    else {
        return;
    };
    let target = Rc::new(current);
    let mut delegate = OpenButton::new(driver.weak_self.clone(), Rc::clone(&target));
    let Some(control) =
        label_button_create(Some(&mut delegate), Some(&CefString::from("Open tab")))
    else {
        return;
    };
    let name = hint.map_or_else(
        || "Open in new tab".to_owned(),
        |hint| format!("Open in new tab. {hint}"),
    );
    let name = CefString::from(name.as_str());
    control.set_accessible_name(Some(&name));
    control.set_tooltip_text(Some(&name));
    control.set_focusable(1);
    control.set_enabled(0);
    control.set_id(OPEN);
    driver.appearance.apply_tab(&control, false);
    if window.is_active() == 0
        || window.is_closed() != 0
        || visible_panel(window).is_none()
        || selected_open(driver).as_ref() != Some(target.as_ref())
        || driver.open_mount.borrow().is_some()
    {
        return;
    }
    driver.open_mount.replace(Some(OpenMount {
        target: Rc::clone(&target),
        control: control.clone(),
    }));
    actions.add_child_view_at(Some(&mut View::from(&control)), 0);
    // The attachment, visibility or painting may have changed the owner.
    // Never enabled until the current registered button still represents it.
    let source = View::from(&control);
    if open_is_current(window, driver, &source, &target, false) {
        set_visible(window, OPEN_EMPTY, false);
        if open_is_current(window, driver, &source, &target, false) {
            control.set_enabled(1);
            if window.is_valid() != 0 && window.is_closed() == 0 {
                window.layout();
            }
            return;
        }
    }
    if owns_open_mount(driver, &target) {
        retire_open(window, driver);
    }
}

fn owns_open_mount(driver: &Driver, target: &Rc<OpenTarget>) -> bool {
    driver.open_mount.try_borrow().ok().is_some_and(|slot| {
        slot.as_ref()
            .is_some_and(|mount| Rc::ptr_eq(&mount.target, target))
    })
}

fn open_is_current(
    window: &Window,
    driver: &Driver,
    source: &View,
    target: &Rc<OpenTarget>,
    enabled_and_drawn: bool,
) -> bool {
    if currently_on(ThreadId::UI) == 0
        || window.is_valid() == 0
        || window.is_closed() != 0
        || window.is_active() == 0
        || source.is_valid() == 0
        || source.id() != OPEN
        || !attached_to(source, window)
        || (enabled_and_drawn && (source.is_enabled() == 0 || source.is_drawn() == 0))
    {
        return false;
    }
    let (Some(panel), Some(actions), Some(registered), Some(mut parent)) = (
        visible_panel(window),
        window.view_for_id(LINK_ACTIONS),
        window.view_for_id(OPEN),
        source.parent_view(),
    ) else {
        return false;
    };
    if actions.is_same(Some(&mut parent)) == 0
        || registered.is_same(Some(&mut source.clone())) == 0
        || !parent
            .parent_view()
            .is_some_and(|mut root| panel.is_same(Some(&mut root)) != 0)
    {
        return false;
    }
    owns_open_mount(driver, target) && selected_open(driver).as_ref() == Some(target.as_ref())
}

fn in_scope_move_review(driver: &Driver) -> bool {
    driver
        .scope_move
        .mount
        .borrow()
        .as_ref()
        .is_some_and(|mount| mount.review)
}

fn retire_scope_move(driver: &Driver) {
    let state = &driver.scope_move;
    state.epoch.set(state.epoch.get().saturating_add(1));
    let old = state.mount.borrow_mut().take();
    if let Some(old) = old {
        state.retired.replace(Some(old.control));
    }
    if let Some(old) = state.page_url.borrow_mut().take() {
        state.retired_page_url.replace(Some(old.control));
    }
}

fn remove_retired_scope_move(window: &Window, driver: &Driver) {
    for (parent, retired) in [
        (LINK_ACTIONS, driver.scope_move.retired.borrow_mut().take()),
        (
            LINK_ACTIONS,
            driver.scope_move.retired_page_url.borrow_mut().take(),
        ),
    ] {
        let Some(retired) = retired else { continue };
        retired.set_enabled(0);
        retired.set_visible(0);
        if let Some(parent) = window.view_for_id(parent).and_then(|view| view.as_panel())
            && attached_to(&View::from(&retired), window)
        {
            parent.remove_child_view(Some(&mut View::from(&retired)));
        }
    }
}

fn scope_move_size(window: &Window) -> (i32, i32) {
    let bounds = window.client_area_bounds_in_screen();
    (bounds.width, bounds.height)
}

fn refresh_scope_move(window: &Window, driver: &Driver, review: Option<ScopeMove>) {
    let state = &driver.scope_move;
    if state.syncing.replace(true) {
        return;
    }
    remove_retired_scope_move(window, driver);
    let size = scope_move_size(window);
    state.size.set(Some(size));
    let mounted = mount_scope_move(window, driver, review.as_ref(), size);
    let status = if mounted && let Some(plan) = review.as_ref() {
        format!("Move to {}", plan.destination_name)
    } else {
        driver.links.borrow().status.label().to_owned()
    };
    if visible_panel(window).is_some() && links_mode(driver) {
        set_label(window, STATUS_TEXT, &status);
    }
    let page_url_mounted = review.is_none() && mount_page_url(window, driver, size);
    if (mounted || page_url_mounted) && window.is_valid() != 0 && window.is_closed() == 0 {
        window.layout();
    }
    state.syncing.set(false);
}

fn mount_scope_move(
    window: &Window,
    driver: &Driver,
    review: Option<&ScopeMove>,
    size: (i32, i32),
) -> bool {
    let try_mount = || -> Option<()> {
        let state = &driver.scope_move;
        let epoch = state.epoch.get();
        if size.0 < MOVE_SCOPE_MIN_WIDTH
            || epoch == u64::MAX
            || state.mount.borrow().is_some()
            || !links_mode(driver)
            || window.is_closed() != 0
        {
            return None;
        }
        visible_panel(window)?;
        let plan = {
            let links = driver.links.try_borrow().ok()?;
            ScopeMove::capture(&driver.window_key, &links)?
        };
        if review.is_some_and(|old| *old != plan) {
            return None;
        }
        let (page, browser) = current_choice_page(window)?;
        let actions = window.view_for_id(LINK_ACTIONS)?.as_panel()?;
        let plan = Rc::new(plan);
        let mut delegate = ScopeMoveButton::new(driver.weak_self.clone(), Rc::clone(&plan));
        let caption = CefString::from(if review.is_some() {
            "Apply move"
        } else {
            "Move link"
        });
        let control = label_button_create(Some(&mut delegate), Some(&caption))?;
        control.set_id(MOVE_SCOPE);
        control.set_accessible_name(Some(&caption));
        control.set_tooltip_text(Some(&CefString::from(
            format!(
                "Move the selected session link to {}",
                plan.destination_name
            )
            .as_str(),
        )));
        control.set_focusable(1);
        driver.appearance.apply_tab(&control, false);
        if state.epoch.get() != epoch || scope_move_size(window) != size || !links_mode(driver) {
            return None;
        }
        state.mount.replace(Some(ScopeMoveMount {
            plan,
            review: review.is_some(),
            control: control.clone(),
            page,
            browser,
        }));
        actions.add_child_view(Some(&mut View::from(&control)));
        (state.epoch.get() == epoch).then_some(())
    };
    try_mount().is_some()
}

fn exact_scope_move(
    window: &Window,
    driver: &Driver,
    source: &View,
    plan: &Rc<ScopeMove>,
) -> Option<bool> {
    if currently_on(ThreadId::UI) == 0
        || !links_mode(driver)
        || window.is_active() == 0
        || window.is_closed() != 0
        || source.id() != MOVE_SCOPE
        || !name_source(window, source, LINK_ACTIONS, false)
        || !contains(
            &window.client_area_bounds_in_screen(),
            &source.bounds_in_screen(),
        )
    {
        return None;
    }
    let size = scope_move_size(window);
    if size.0 < MOVE_SCOPE_MIN_WIDTH || driver.scope_move.size.get() != Some(size) {
        return None;
    }
    let (review, control, page, browser) = {
        let mounted = driver.scope_move.mount.try_borrow().ok()?;
        let mounted = mounted.as_ref()?;
        Rc::ptr_eq(plan, &mounted.plan).then_some(())?;
        (
            mounted.review,
            mounted.control.clone(),
            mounted.page.clone(),
            mounted.browser,
        )
    };
    let (actual, actual_browser) = current_choice_page(window)?;
    if browser != actual_browser
        || actual.is_same(Some(&mut page.clone())) == 0
        || control.is_same(Some(&mut source.clone())) == 0
    {
        return None;
    }
    let links = driver.links.try_borrow().ok()?;
    let current = ScopeMove::capture(&driver.window_key, &links)?;
    (current == **plan).then_some(review)
}

wrap_panel_delegate! {
    struct ScopeMoveLayout {
        driver: Weak<Driver>,
    }

    impl ViewDelegate {
        fn on_layout_changed(&self, view: Option<&mut View>, _bounds: Option<&Rect>) {
            let (Some(driver), Some(view)) = (self.driver.upgrade(), view) else { return };
            let Some(window) = view.window() else { return };
            if view.is_drawn() == 0 || view.id() != PANEL {
                return;
            }
            let size = scope_move_size(&window);
            if driver.scope_move.size.replace(Some(size)) == Some(size) {
                return;
            }
            // Don't detach child views from the CEF layout callback itself.
            retire_scope_move(&driver);
            let mut task = ResizeScopeMove::new(
                Rc::downgrade(&driver), window, driver.scope_move.epoch.get(),
            );
            let _ = post_task(ThreadId::UI, Some(&mut task));
        }
    }

    impl PanelDelegate {}
}

wrap_task! {
    struct ResizeScopeMove {
        driver: Weak<Driver>,
        window: Window,
        epoch: u64,
    }

    impl Task {
        fn execute(&self) {
            let Some(driver) = self.driver.upgrade() else { return };
            if driver.scope_move.epoch.get() == self.epoch && visible_panel(&self.window).is_some() {
                refresh_scope_move(&self.window, &driver, None);
                self.window.layout();
            }
        }
    }
}

wrap_button_delegate! {
    struct ScopeMoveButton {
        driver: Weak<Driver>,
        plan: Rc<ScopeMove>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: MOVE_SCOPE_WIDTH, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(driver), Some(button)) = (self.driver.upgrade(), button) else { return };
            let Some(window) = button.window() else { return };
            let source = View::from(&*button);
            if exact_scope_move(&window, &driver, &source, &self.plan).is_none() {
                return;
            }
            let mut task = CommitScopeMove::new(
                Rc::downgrade(&driver), window, source, Rc::clone(&self.plan),
            );
            let _ = post_task(ThreadId::UI, Some(&mut task));
        }
    }
}

wrap_task! {
    struct CommitScopeMove {
        driver: Weak<Driver>,
        window: Window,
        source: View,
        plan: Rc<ScopeMove>,
    }

    impl Task {
        fn execute(&self) {
            let Some(driver) = self.driver.upgrade() else { return };
            if exact_scope_move(&self.window, &driver, &self.source, &self.plan).is_none() {
                return;
            }
            // The draft's existing key guard rejects repeat; do not focus
            // Confirm, Open, a pager, or a control that changes folder.
            if let Some(field) = field(&self.window) {
                field.request_focus();
            }
            let Some(review) = exact_scope_move(&self.window, &driver, &self.source, &self.plan)
            else { return };
            if review {
                let changed = driver
                    .links
                    .borrow_mut()
                    .move_selected(&driver.window_key, &self.plan);
                if changed {
                    render(&self.window, &driver);
                }
            } else {
                retire_scope_move(&driver);
                refresh_scope_move(&self.window, &driver, Some((*self.plan).clone()));
            }
            self.window.layout();
        }
    }
}

fn mount_page_url(window: &Window, driver: &Driver, size: (i32, i32)) -> bool {
    let create = || -> Option<()> {
        let state = &driver.scope_move;
        let epoch = state.epoch.get();
        // The 320px stock actions plus both possible additions (128px
        // Move, 120px Use URL and two 6px gaps) need 580px. At 600px
        // neither the existing controls nor the URL editor has to shrink.
        if size.0 < USE_PAGE_URL_MIN_WIDTH
            || epoch == u64::MAX
            || state.page_url.try_borrow().ok()?.is_some()
            || !links_mode(driver)
            || window.is_closed() != 0
        {
            return None;
        }
        visible_panel(window)?;
        let (page, browser) = current_choice_page(window)?;
        let actions = window.view_for_id(LINK_ACTIONS)?.as_panel()?;
        let parent = driver.links.try_borrow().ok()?.parent;
        // Reused frame IDs and URL equality alone cannot bind an old click
        // after a reload or A→B→A. Capture a host document revision.
        let receipt = (driver.capture_page)(window);
        let mut delegate = UsePageUrlButton::new(driver.weak_self.clone());
        let caption = CefString::from("Use page URL");
        let control = label_button_create(Some(&mut delegate), Some(&caption))?;
        let description = CefString::from(
            "Use page URL. Fill the draft from the current page; Add saves it separately.",
        );
        control.set_id(USE_PAGE_URL);
        control.set_accessible_name(Some(&description));
        control.set_tooltip_text(Some(&description));
        control.set_focusable(1);
        control.set_enabled(1);
        driver.appearance.apply_tab(&control, false);
        if state.epoch.get() != epoch || scope_move_size(window) != size || !links_mode(driver) {
            return None;
        }
        state.page_url.replace(Some(PageUrlMount {
            control: control.clone(),
            page,
            browser,
            parent,
            receipt,
        }));
        actions.add_child_view(Some(&mut View::from(&control)));
        (state.epoch.get() == epoch).then_some(())
    };
    create().is_some()
}

fn owned_page_url(
    window: &Window,
    driver: &Driver,
    source: &View,
) -> Option<(u64, Option<PageUrlReceipt>, Textfield)> {
    let size = scope_move_size(window);
    let state = &driver.scope_move;
    if currently_on(ThreadId::UI) == 0
        || source.id() != USE_PAGE_URL
        || !links_mode(driver)
        || !name_source(window, source, LINK_ACTIONS, false)
        || size.0 < USE_PAGE_URL_MIN_WIDTH
        || state.size.get() != Some(size)
        || !contains(
            &window.client_area_bounds_in_screen(),
            &source.bounds_in_screen(),
        )
    {
        return None;
    }
    let (page, browser) = current_choice_page(window)?;
    let mounted = state.page_url.try_borrow().ok()?;
    let mounted = mounted.as_ref()?;
    if mounted.browser != browser
        || page.is_same(Some(&mut mounted.page.clone())) == 0
        || source.is_same(Some(&mut View::from(&mounted.control))) == 0
        || driver.links.try_borrow().ok()?.parent != mounted.parent
    {
        return None;
    }
    let input = field(window)?;
    if !name_source(window, &View::from(&input), LINK_FORM, false) {
        return None;
    }
    Some((state.epoch.get(), mounted.receipt.clone(), input))
}

fn stage_page_url(window: &Window, driver: &Driver, source: &View) {
    let Some((epoch, expected, input)) = owned_page_url(window, driver, source) else {
        return;
    };
    let status = if !CefString::from(&input.text()).to_string().is_empty() {
        Status::PageUrlKeepDraft
    } else {
        let current = (driver.capture_page)(window);
        let Some((live_epoch, live_expected, live_input)) = owned_page_url(window, driver, source)
        else {
            return;
        };
        if live_epoch != epoch
            || live_expected != expected
            || live_input.is_same(Some(&mut View::from(&input))) == 0
        {
            return;
        }
        if !CefString::from(&live_input.text()).to_string().is_empty() {
            Status::PageUrlKeepDraft
        } else if let Some(raw) = expected
            .as_ref()
            .and_then(|receipt| receipt.retained_address(current.as_ref()))
        {
            // Set only the editable draft. Do not route through Add, Open or
            // focus an action that could reinterpret the still-held input.
            live_input.set_text(Some(&CefString::from(raw)));
            Status::PageUrlStaged
        } else if expected.is_some() || current.is_some() {
            // Reopening reprojects an action for the current document. The
            // old click must not silently acquire fresh gesture authority.
            Status::PageUrlChanged
        } else {
            Status::PageUrlUnavailable
        }
    };
    // Repaint only the same window's transient status, without replacing
    // the selection, Open registration or native URL editor.
    if let Ok(mut links) = driver.links.try_borrow_mut() {
        links.status = status;
        drop(links);
        set_label(window, STATUS_TEXT, status.label());
    }
}

wrap_button_delegate! {
    struct UsePageUrlButton {
        driver: Weak<Driver>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: USE_PAGE_URL_WIDTH, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(driver), Some(button)) = (self.driver.upgrade(), button) else { return };
            let Some(window) = button.window() else { return };
            stage_page_url(&window, &driver, &View::from(&*button));
        }
    }
}

fn name_form(window: &Window) -> Option<Panel> {
    window.view_for_id(NAME_FORM)?.as_panel()
}

fn name_source(window: &Window, source: &View, parent_id: i32, wrapped: bool) -> bool {
    if window.is_valid() == 0
        || window.is_active() == 0
        || window.is_closed() != 0
        || source.is_valid() == 0
        || source.is_enabled() == 0
        || source.is_drawn() == 0
        || !attached_to(source, window)
    {
        return false;
    }
    let (Some(panel), Some(mut parent), Some(registered), Some(expected)) = (
        visible_panel(window),
        source.parent_view(),
        window.view_for_id(source.id()),
        window.view_for_id(parent_id),
    ) else {
        return false;
    };
    if wrapped {
        let Some(container) = parent.parent_view() else {
            return false;
        };
        parent = container;
    }
    expected.is_same(Some(&mut parent)) != 0
        && registered.is_same(Some(&mut source.clone())) != 0
        && parent
            .parent_view()
            .is_some_and(|mut owner| panel.is_same(Some(&mut owner)) != 0)
}

fn undo_is_current(
    window: &Window,
    driver: &Driver,
    source: &View,
    witness: &Rc<UndoWitness>,
) -> bool {
    if driver.undo_owner.get() != Some(witness.ticket.owner)
        || !links_mode(driver)
        || !name_source(window, source, STATUS, false)
        || source.id() != UNDO_REMOVE
    {
        return false;
    }
    let (Ok(undo), Ok(links)) = (driver.undo.try_borrow(), driver.links.try_borrow()) else {
        return false;
    };
    undo.as_ref().is_some_and(|mount| {
        Rc::ptr_eq(&mount.witness, witness)
            && witness.matches(&driver.window_key, links.parent)
            && mount.control.is_same(Some(&mut source.clone())) != 0
            && links.can_restore(&mount.record)
    })
}

fn detach_undo(window: &Window, control: &LabelButton) {
    if window.is_valid() == 0 || window.is_closed() != 0 {
        return;
    }
    if control.is_valid() != 0 {
        control.set_enabled(0);
        control.set_visible(0);
        if let Some(mut parent) = control.parent_view()
            && let Some(status) = window.view_for_id(STATUS).and_then(|view| view.as_panel())
            && status.is_same(Some(&mut parent)) != 0
        {
            status.remove_child_view(Some(&mut View::from(control)));
        }
    }
    set_visible(window, STATUS_TEXT, true);
    window.layout();
}

fn discard_undo(window: &Window, driver: &Driver) {
    let retired = driver.undo.borrow_mut().take();
    if let Some(mount) = retired {
        let _ = take_undo_route(mount.witness.ticket);
        detach_undo(window, &mount.control);
    }
}

fn offer_undo(window: &Window, driver: &Driver, record: LinkRecord) {
    if !links_mode(driver)
        || visible_panel(window).is_none()
        || window.is_active() == 0
        || !driver.links.borrow().can_restore(&record)
    {
        return;
    }
    let Some(status) = window.view_for_id(STATUS).and_then(|view| view.as_panel()) else {
        return;
    };
    let Some(layout) = status
        .get_layout()
        .and_then(|layout| layout.as_box_layout())
    else {
        return;
    };
    let (Some(owner), Some(generation)) = (
        driver.undo_owner.get(),
        driver.undo_generation.get().checked_add(1),
    ) else {
        return;
    };
    driver.undo_generation.set(generation);
    let witness = Rc::new(UndoWitness {
        scope: Scope::new(&driver.window_key, record.parent),
        ticket: UndoTicket { owner, generation },
    });
    let mut delegate = UndoButton::new(driver.weak_self.clone(), Rc::clone(&witness));
    let label = CefString::from("Undo remove");
    let Some(control) = label_button_create(Some(&mut delegate), Some(&label)) else {
        return;
    };
    control.set_id(UNDO_REMOVE);
    control.set_accessible_name(Some(&label));
    control.set_focusable(1);
    driver.appearance.apply_tab(&control, false);
    if driver.undo.borrow().is_some() {
        return;
    }
    driver.undo.replace(Some(UndoMount {
        record,
        witness: Rc::clone(&witness),
        control: control.clone(),
    }));
    set_visible(window, STATUS_TEXT, false);
    add_flexible(&status, &layout, View::from(&control));
    window.layout();
    if !undo_is_current(window, driver, &View::from(&control), &witness) {
        let matches = driver
            .undo
            .borrow()
            .as_ref()
            .is_some_and(|mount| Rc::ptr_eq(&mount.witness, &witness));
        if matches {
            discard_undo(window, driver);
        }
    }
}

wrap_button_delegate! {
    struct UndoButton {
        driver: Weak<Driver>,
        witness: Rc<UndoWitness>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 180, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some((button, driver)) = button.zip(self.driver.upgrade()) else { return };
            let Some(window) = button.window() else { return };
            let source = View::from(&*button);
            let ticket = self.witness.ticket;
            if !undo_is_current(&window, &driver, &source, &self.witness)
                || !queue_undo(ticket, Rc::downgrade(&driver))
            {
                return;
            }
            // CEF may drop this task without running it. The payload never owns
            // Rust Rc/Weak or a CEF handle, regardless of the destructor thread.
            let mut task = CommitUndo::new(ticket);
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                let _ = take_undo_route(ticket);
            }
        }
    }
}

wrap_task! {
    struct CommitUndo {
        ticket: UndoTicket,
    }

    impl Task {
        fn execute(&self) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some(driver) = take_undo_route(self.ticket).and_then(|owner| owner.upgrade()) else {
                return;
            };
            let (witness, source) = {
                let Ok(undo) = driver.undo.try_borrow() else { return };
                let Some(mount) = undo.as_ref().filter(|mount| mount.witness.ticket == self.ticket)
                else {
                    return;
                };
                (Rc::clone(&mount.witness), View::from(&mount.control))
            };
            if source.is_valid() == 0 {
                return;
            }
            let Some(window) = source.window() else { return };
            if !undo_is_current(&window, &driver, &source, &witness) {
                return;
            }
            // Do not let CEF auto-advance focus onto another action when removing
            // the focused button. The URL editor already rejects repeated Return.
            if source.has_focus() != 0 {
                let Some(field) = field(&window) else { return };
                if !name_source(&window, &View::from(&field), LINK_FORM, false) {
                    return;
                }
                field.request_focus();
                if field.has_focus() == 0
                    || !undo_is_current(&window, &driver, &source, &witness)
                {
                    return;
                }
            }
            let Some(mount) = driver.undo.borrow_mut().take() else { return };
            let restored = driver.links.borrow_mut().restore_removed(mount.record);
            detach_undo(&window, &mount.control);
            if restored {
                render(&window, &driver);
            }
        }
    }
}

fn begin_name_edit(window: &Window, driver: &Rc<Driver>, source: &View) {
    if currently_on(ThreadId::UI) == 0
        || !name_source(window, source, LINK_ACTIONS, false)
        || driver.folders_visible.get()
        || driver.renaming_folder.get()
        || driver.review_busy.get()
        || driver.review_visible.get()
        || driver.choice.borrow().is_some()
        || driver.name_edit.borrow().is_some()
    {
        return;
    }
    let (Some(form), Some(revision), Some((editor_row, layout))) = (
        name_form(window),
        driver.name_revision.get().checked_add(1),
        row(),
    ) else {
        return;
    };
    let Some((target, original)) = ({
        let links = driver.links.borrow();
        links.scoped().get(links.selected).map(|record| {
            (
                NameEdit {
                    scope: Scope::new(&driver.window_key, links.parent),
                    record: record.id,
                    revision,
                },
                record.name.clone(),
            )
        })
    }) else {
        return;
    };
    let mut editor = SessionNameEditor::new();
    let Some(input) = textfield_create(Some(&mut editor)) else {
        return;
    };
    input.set_id(NAME_INPUT);
    let label = CefString::from("Link name (blank clears it)");
    input.set_accessible_name(Some(&label));
    input.set_placeholder_text(Some(&label));
    if let Some(original) = &original {
        input.set_text(Some(&CefString::from(original.as_str())));
    }
    input.clear_edit_history();
    add_flexible(&editor_row, &layout, View::from(&input));
    for (id, title) in [(NAME_APPLY, "Apply"), (NAME_CANCEL, "Cancel")] {
        let mut delegate = SessionNameButton::new(Rc::downgrade(driver), target.clone(), id);
        let title = CefString::from(title);
        let Some(button) = label_button_create(Some(&mut delegate), Some(&title)) else {
            return;
        };
        button.set_id(id);
        button.set_accessible_name(Some(&title));
        button.set_focusable(1);
        driver.appearance.apply_tab(&button, false);
        editor_row.add_child_view(Some(&mut View::from(&button)));
    }
    discard_undo(window, driver);
    driver.name_revision.set(revision);
    let _ = driver.name_edit.replace(Some(target));
    driver.links.borrow_mut().status = Status::Ready;
    form.add_child_view(Some(&mut View::from(&editor_row)));
    render(window, driver);
    window.layout();
    input.request_focus();
}

fn clear_name_edit(window: &Window, driver: &Driver) {
    driver.pending_name.cancel();
    if driver.name_edit.borrow_mut().take().is_some() {
        clear_editor(window, NAME_INPUT);
        if let Some(form) = name_form(window) {
            form.set_visible(0);
            form.remove_all_child_views();
        }
    }
}

fn finish_name_edit(window: &Window, driver: &Driver, status: Status) {
    clear_name_edit(window, driver);
    driver.links.borrow_mut().status = status;
    render(window, driver);
    window.layout();
    focus_button(window, NAME);
}

fn current_name_edit(driver: &Driver, target: &NameEdit) -> bool {
    let Ok(edit) = driver.name_edit.try_borrow() else {
        return false;
    };
    edit.as_ref() == Some(target)
        && driver
            .links
            .try_borrow()
            .is_ok_and(|links| target.matches(&driver.window_key, &links))
}

fn dispatch(window: &Window, driver: &Driver, action: Action) {
    if visible_panel(window).is_none() {
        return;
    }
    if matches!(action, Action::Close) {
        hide(window, driver, true);
        return;
    }
    if driver.review_busy.get() || driver.name_edit.borrow().is_some() {
        return;
    }
    if driver.choice.borrow().is_some() {
        if matches!(action, Action::ToggleFolders) {
            finish_choice(window, driver);
        }
        return;
    }
    if driver.review_visible.get() {
        match action {
            Action::ToggleFolders => finish_review(window, driver, Status::Ready),
            Action::BulkPrevious | Action::BulkNext => {
                let forward = matches!(action, Action::BulkNext);
                let (previous, next) = {
                    let mut state = driver.review.borrow_mut();
                    let Some(state) = state.as_mut() else { return };
                    state.step(forward);
                    (state.page > 0, state.has_next())
                };
                render_review(window, driver);
                if forward && !next {
                    focus_button(window, BULK_PREVIOUS);
                } else if !forward && !previous {
                    focus_button(window, BULK_NEXT);
                }
            }
            Action::BulkSave => save_review(window, driver),
            _ => {}
        }
        return;
    }
    discard_undo(window, driver);
    let folders = driver.folders_visible.get();
    if driver.renaming_folder.get()
        && !matches!(
            action,
            Action::ToggleFolders | Action::SaveFolder | Action::CancelRename
        )
    {
        return;
    }
    match action {
        Action::BeginRename if folders => {
            begin_rename(window, driver);
            return;
        }
        Action::CancelRename if folders && driver.renaming_folder.get() => {
            finish_rename(window, driver, Status::Ready);
            return;
        }
        Action::ReviewRoots if folders => {
            start_review(window, driver);
            return;
        }
        Action::ToggleFolders => {
            driver.links.borrow_mut().status = Status::Ready;
            switch_mode(window, driver, !folders);
            return;
        }
        Action::SaveFolder if folders => {
            let Some(input) = input_for(window, FOLDER_INPUT) else {
                return;
            };
            let text = CefString::from(&input.text()).to_string();
            if driver.renaming_folder.get() {
                if window.is_active() == 0 {
                    return;
                }
                let status = driver.links.borrow_mut().rename_folder(&text);
                if status == Status::InvalidFolder {
                    render(window, driver);
                    input.request_focus();
                } else {
                    finish_rename(window, driver, status);
                }
                return;
            }
            let status = driver.links.borrow_mut().create_folder(&text);
            if status == Status::FolderCreated {
                clear_editor(window, FOLDER_INPUT);
                render(window, driver);
                window.layout();
                // Creation is not selection; focus the mode switch, not Use.
                if let Some(mode) = button(window, MODE) {
                    mode.request_focus();
                }
                return;
            }
        }
        Action::UseFolder | Action::Unfiled if folders => {
            // Retire old Open authority before reconciling the next scope.
            retire_open(window, driver);
            if visible_panel(window).is_none()
                || window.is_active() == 0
                || !driver.folders_visible.get()
            {
                return;
            }
            let chosen = driver
                .links
                .borrow_mut()
                .choose_scope(matches!(action, Action::UseFolder));
            if chosen {
                switch_mode(window, driver, false);
            }
            return;
        }
        _ if folders => return,
        Action::Add => {
            let Some(input) = field(window) else { return };
            let text = CefString::from(&input.text()).to_string();
            let status = driver.links.borrow_mut().add(&text);
            if matches!(status, Status::Added | Status::AlreadyAdded) {
                clear_editor(window, INPUT);
            }
        }
        Action::AddSite => {
            // Resolve once at the gesture, never while painting or from the text field.
            let parent = driver.links.borrow().parent;
            let current = (driver.capture_site)(window);
            if visible_panel(window).is_none()
                || driver.folders_visible.get()
                || driver.links.borrow().parent != parent
            {
                return;
            }
            driver.links.borrow_mut().add_site(current.as_deref());
        }
        Action::Previous | Action::Next => {
            driver
                .links
                .borrow_mut()
                .step(matches!(action, Action::Next));
        }
        Action::Remove => {
            let removed = driver.links.borrow_mut().remove();
            if driver.links.borrow().current().is_none()
                && let Some(input) = field(window)
            {
                input.request_focus();
            }
            render(window, driver);
            if let Some(record) = removed {
                offer_undo(window, driver, record);
            }
            return;
        }
        Action::Display
        | Action::Close
        | Action::SaveFolder
        | Action::BeginRename
        | Action::CancelRename
        | Action::BeginName
        | Action::UseFolder
        | Action::Unfiled
        | Action::ReviewRoots
        | Action::BulkPrevious
        | Action::BulkNext
        | Action::BulkSave
        | Action::ChooseLink => return,
    }
    render(window, driver);
    let pager_ids = match action {
        Action::Previous => Some((PREVIOUS, NEXT)),
        Action::Next => Some((NEXT, PREVIOUS)),
        _ => None,
    };
    if let Some((pressed, opposite)) = pager_ids
        && button(window, pressed).is_some_and(|button| button.is_enabled() == 0)
        && let Some(opposite) = button(window, opposite).filter(|button| button.is_enabled() != 0)
    {
        opposite.request_focus();
    }
}

fn is_registered_scoped_action(window: &Window, button: &Button, action: Action) -> bool {
    let id = match action {
        Action::BeginRename => RENAME_FOLDER,
        Action::CancelRename => CANCEL_RENAME,
        Action::SaveFolder => CREATE_FOLDER,
        Action::UseFolder => USE_FOLDER,
        Action::Unfiled => UNFILED,
        Action::ReviewRoots => TAB_ROOTS,
        Action::BulkPrevious => BULK_PREVIOUS,
        Action::BulkNext => BULK_NEXT,
        Action::BulkSave => BULK_SAVE,
        Action::ChooseLink => CHOOSE_LINK,
        Action::ToggleFolders => MODE,
        Action::BeginName => NAME,
        _ => return true,
    };
    button.id() == id
        && button.is_drawn() != 0
        && window
            .view_for_id(id)
            .and_then(|view| view.as_button())
            .is_some_and(|registered| button.is_same(Some(&mut View::from(&registered))) != 0)
}

fn control(
    driver: &Rc<Driver>,
    appearance: ChromeAppearance,
    action: Action,
    id: i32,
    text: &str,
    width: i32,
) -> Option<LabelButton> {
    let mut delegate = ShelfButton::new(Rc::clone(driver), action, width);
    let text = CefString::from(text);
    let button = label_button_create(Some(&mut delegate), Some(&text))?;
    if id != 0 {
        button.set_id(id);
    }
    button.set_accessible_name(Some(&text));
    let interactive = !matches!(action, Action::Display);
    button.set_focusable(i32::from(interactive));
    button.set_enabled(i32::from(interactive));
    appearance.apply_tab(&button, false);
    Some(button)
}

wrap_button_delegate! {
    struct ShelfButton {
        driver: Rc<Driver>,
        action: Action,
        width: i32,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let Some(button) = button
                && button.is_enabled() != 0
                && let Some(window) = button.window()
                && is_registered_scoped_action(&window, button, self.action)
            {
                if matches!(self.action, Action::ChooseLink) {
                    start_choice(&window, &self.driver);
                } else if matches!(self.action, Action::BeginName) {
                    begin_name_edit(&window, &self.driver, &View::from(&*button));
                } else {
                    dispatch(&window, &self.driver, self.action);
                }
            }
        }
    }
}

wrap_button_delegate! {
    struct OpenButton {
        driver: Weak<Driver>,
        target: Rc<OpenTarget>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 94, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some((button, driver)) = button.zip(self.driver.upgrade()) else { return };
            let Some(window) = button.window() else { return };
            let source = View::from(&*button);
            if !open_is_current(&window, &driver, &source, &self.target, true) {
                return;
            }
            let Some((page, browser_id)) = current_choice_page(&window) else { return };
            if browser_id <= 0 || !driver.pending_open.offer(&self.target) {
                return;
            }
            let mut task = CommitOpen::new(
                Rc::downgrade(&driver), Rc::clone(&self.target), window, source, page, browser_id,
            );
            // CEF can still be dispatching on this button; commit only later.
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                driver.pending_open.consume(&self.target);
            }
        }
    }
}

wrap_task! {
    struct CommitOpen {
        driver: Weak<Driver>,
        target: Rc<OpenTarget>,
        window: Window,
        source: View,
        page: View,
        browser_id: i32,
    }

    impl Task {
        fn execute(&self) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some(driver) = self.driver.upgrade() else { return };
            if !driver.pending_open.consume(&self.target)
                || !open_is_current(&self.window, &driver, &self.source, &self.target, true)
            {
                return;
            }
            let Some((page, browser_id)) = current_choice_page(&self.window) else { return };
            if browser_id != self.browser_id || page.is_same(Some(&mut self.page.clone())) == 0 {
                return;
            }
            discard_undo(&self.window, &driver);
            if (driver.open_link)(&self.window, self.target.address.as_str()) {
                // Opening can synchronously retire this shelf. Do not hide a
                // fresh registration created while the host attached the tab.
                if owns_open_mount(&driver, &self.target) {
                    hide(&self.window, &driver, false);
                }
            } else if open_is_current(&self.window, &driver, &self.source, &self.target, true) {
                driver.links.borrow_mut().status = Status::NoRoom;
                render(&self.window, &driver);
            }
        }
    }
}

wrap_textfield_delegate! {
    struct SessionNameEditor {}
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 120, height: ROW_HEIGHT }
        }
    }
    impl TextfieldDelegate {}
}

wrap_button_delegate! {
    struct SessionNameButton {
        driver: Weak<Driver>,
        target: NameEdit,
        id: i32,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 65, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let (Some(driver), Some(button)) = (self.driver.upgrade(), button) else { return };
            let Some(window) = button.window() else { return };
            let source = View::from(&*button);
            if source.id() != self.id
                || !name_source(&window, &source, NAME_FORM, true)
                || !current_name_edit(&driver, &self.target)
                || !driver.pending_name.offer(self.target.revision)
            {
                return;
            }
            let mut task = CommitName::new(self.driver.clone(), self.target.clone(), self.id, window, source);
            // Native Views still uses the button after its press callback.
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                driver.pending_name.consume(self.target.revision);
            }
        }
    }
}

wrap_task! {
    struct CommitName {
        driver: Weak<Driver>,
        target: NameEdit,
        id: i32,
        window: Window,
        source: View,
    }
    impl Task {
        fn execute(&self) {
            let Some(driver) = self.driver.upgrade() else { return };
            if !driver.pending_name.consume(self.target.revision)
                || self.source.id() != self.id
                || !name_source(&self.window, &self.source, NAME_FORM, true)
                || !current_name_edit(&driver, &self.target)
            {
                return;
            }
            if self.id == NAME_CANCEL {
                finish_name_edit(&self.window, &driver, Status::Ready);
                return;
            }
            let Some(input) = input_for(&self.window, NAME_INPUT) else { return };
            if self.id != NAME_APPLY || !name_source(&self.window, &View::from(&input), NAME_FORM, true) {
                return;
            }
            let raw = input.text();
            let data: Option<&sys::_cef_string_utf16_t> = (&raw).into();
            if data.is_some_and(|data| data.length > NAME_BYTES) {
                driver.links.borrow_mut().status = Status::InvalidName;
                render(&self.window, &driver);
                input.request_focus();
                return;
            }
            let text = CefString::from(&raw).to_string();
            let status = driver.links.borrow_mut().apply_name(&driver.window_key, &self.target, &text);
            match status {
                Some(Status::InvalidName) => {
                    driver.links.borrow_mut().status = Status::InvalidName;
                    render(&self.window, &driver);
                    input.request_focus();
                }
                Some(status) => finish_name_edit(&self.window, &driver, status),
                None => {}
            }
        }
    }
}

wrap_button_delegate! {
    struct ChoiceRow {
        driver: Rc<Driver>,
        target: ChoiceTarget,
        view_id: i32,
        command: ChoiceCommand,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size {
                width: match self.command {
                    ChoiceCommand::Select => 128,
                    ChoiceCommand::Move { .. } => MOVE_WIDTH,
                },
                height: ROW_HEIGHT,
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some(button) = button.filter(|button| button.is_valid() != 0) else {
                return;
            };
            let Some(window) = button.window() else { return };
            let source = View::from(&*button);
            if !choice_source(&window, &source, self.view_id)
                || choice_index(&self.driver, &self.target, self.command).is_none()
            {
                return;
            }
            let Some(page_identity) = current_choice_page(&window) else {
                return;
            };
            if !self.driver.pending_choice.offer(self.target.epoch) {
                return;
            }
            let mut task = CommitChoice::new(
                Rc::downgrade(&self.driver),
                self.target.clone(),
                self.view_id,
                self.command,
                window,
                source,
                page_identity,
            );
            // CEF still uses this native button after its press delegate
            // returns. Do not hide, reorder or remove its views on this stack.
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                self.driver.pending_choice.consume(self.target.epoch);
            }
        }
    }
}

wrap_task! {
    struct CommitChoice {
        driver: Weak<Driver>,
        target: ChoiceTarget,
        view_id: i32,
        command: ChoiceCommand,
        window: Window,
        source: View,
        page_identity: (View, i32),
    }

    impl Task {
        fn execute(&self) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some(driver) = self.driver.upgrade() else { return };
            if !driver.pending_choice.consume(self.target.epoch)
                || !choice_source(&self.window, &self.source, self.view_id)
            {
                return;
            }
            let Some((page, browser_id)) = current_choice_page(&self.window) else {
                return;
            };
            let (expected_page, expected_browser_id) = &self.page_identity;
            if browser_id != *expected_browser_id
                || page.is_same(Some(&mut expected_page.clone())) == 0
            {
                return;
            }
            {
                let Ok(choice) = driver.choice.try_borrow() else { return };
                let Some(choice) = choice.as_ref() else { return };
                let Ok(mut links) = driver.links.try_borrow_mut() else { return };
                if choice.apply(&driver.window_key, &mut links, &self.target, self.command).is_none() {
                    return;
                }
            }
            finish_choice(&self.window, &driver);
        }
    }
}

fn plain_link_url_key(event: &KeyboardInputEvent) -> bool {
    use sys::cef_event_flags_t as Flag;
    const LOCKS: u32 = Flag::CEF_EVENTFLAG_CAPS_LOCK_ON.0 | Flag::CEF_EVENTFLAG_NUM_LOCK_ON.0;
    event.type_ == KeyEventType::RAWKEYDOWN
        && event.is_system_key == 0
        && event.modifiers & !LOCKS == 0
}

fn link_url_submit_key(event: &KeyboardInputEvent) -> bool {
    plain_link_url_key(event)
        && event.dom_code == *DomCode::ENTER.as_ref() as u32
        && event.dom_key == *DomKey::ENTER.as_ref() as u32
        && event.windows_key_code == 13
}

fn link_url_page_key(event: &KeyboardInputEvent) -> Option<bool> {
    if !plain_link_url_key(event) {
        return None;
    }
    let (code, key, forward) = match event.windows_key_code {
        33 => (DomCode::PAGE_UP, DomKey::PAGE_UP, false),
        34 => (DomCode::PAGE_DOWN, DomKey::PAGE_DOWN, true),
        _ => return None,
    };
    (event.dom_code == *code.as_ref() as u32 && event.dom_key == *key.as_ref() as u32)
        .then_some(forward)
}

wrap_textfield_delegate! {
    struct LinkEditor {
        driver: Rc<Driver>,
        for_folder: bool,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 168, height: ROW_HEIGHT }
        }
    }

    impl TextfieldDelegate {
        fn on_keyboard_event(
            &self,
            input: Option<&mut Textfield>,
            event: Option<&KeyboardInputEvent>,
        ) -> i32 {
            // Match physical and logical keys; an IME-filtered key
            // dispatched as Process is left to the existing editor.
            let Some(event) = event else { return 0 };
            let page = link_url_page_key(event);
            if self.for_folder
                || currently_on(ThreadId::UI) == 0
                || (page.is_none() && !link_url_submit_key(event))
                || !links_mode(&self.driver)
            {
                return 0;
            }
            let Some(input) = input.filter(|input| input.is_valid() != 0 && input.has_focus() != 0)
            else {
                return 0;
            };
            let Some(window) = input.window() else { return 0 };
            if input.id() != INPUT || !name_source(&window, &View::from(&*input), LINK_FORM, false) {
                return 0;
            }
            if let Some(forward) = page {
                if window
                    .focused_view()
                    .is_none_or(|mut focused| input.is_same(Some(&mut focused)) == 0)
                {
                    return 0;
                }
                let changed = {
                    let Ok(mut links) = self.driver.links.try_borrow_mut() else { return 0 };
                    let before = links.selected;
                    links.step(forward);
                    links.selected != before
                };
                // Unlike the pointer pager, keep focus in the draft editor.
                // Repainting rebinds Open to the exact new record. It neither
                // edits the draft nor visits the previous or next link.
                if changed {
                    discard_undo(&window, &self.driver);
                    render(&window, &self.driver);
                }
            } else {
                // Add may repaint the selection and replace the Open button,
                // but leaves this input and its parent mounted.
                dispatch(&window, &self.driver, Action::Add);
            }
            1
        }

        fn on_after_user_action(&self, input: Option<&mut Textfield>) {
            if self.driver.choice.borrow().is_some()
                || self.driver.review_visible.get()
                || self.driver.review_busy.get()
                || self.driver.folders_visible.get() != self.for_folder
            {
                return;
            }
            let limit = if self.for_folder { FOLDER_NAME_BYTES } else { URL_BYTES };
            if let Some(input) = input
                && let Some(window) = input.window()
                && visible_panel(&window).is_some()
                && CefString::from(&input.text()).to_string().len() > limit
            {
                // Never truncate to a different, possibly valid destination/name.
                input.set_text(Some(&CefString::from("")));
                input.clear_edit_history();
                self.driver.links.borrow_mut().status = if self.for_folder {
                    Status::InvalidFolder
                } else {
                    Status::TooLong
                };
                render(&window, &self.driver);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_url_draft_refuses_reused_address_after_document_revision_changes() {
        let raw = "http://127.0.0.1:49123/kp";
        let old = PageUrlReceipt::new(14, raw).unwrap();
        let reloaded = PageUrlReceipt::new(17, raw).unwrap();
        assert_eq!(old.retained_address(Some(&old)), Some(raw));
        assert_eq!(old.retained_address(None), None);
        assert_eq!(old.retained_address(Some(&reloaded)), None);
        assert_eq!(reloaded.retained_address(Some(&reloaded)), Some(raw));
        assert!(PageUrlReceipt::new(0, raw).is_none());
        assert!(PageUrlReceipt::new(u64::MAX, raw).is_none());
    }

    #[test]
    fn link_url_submit_requires_plain_physical_return() {
        use sys::cef_event_flags_t as Flag;
        let mut event = KeyboardInputEvent {
            type_: KeyEventType::RAWKEYDOWN,
            dom_code: *DomCode::ENTER.as_ref() as u32,
            dom_key: *DomKey::ENTER.as_ref() as u32,
            windows_key_code: 13,
            ..Default::default()
        };
        assert!(link_url_submit_key(&event));
        event.modifiers = Flag::CEF_EVENTFLAG_CAPS_LOCK_ON.0 | Flag::CEF_EVENTFLAG_NUM_LOCK_ON.0;
        assert!(link_url_submit_key(&event));

        for flag in [
            Flag::CEF_EVENTFLAG_SHIFT_DOWN,
            Flag::CEF_EVENTFLAG_CONTROL_DOWN,
            Flag::CEF_EVENTFLAG_ALT_DOWN,
            Flag::CEF_EVENTFLAG_COMMAND_DOWN,
            Flag::CEF_EVENTFLAG_ALTGR_DOWN,
            Flag::CEF_EVENTFLAG_IS_REPEAT,
            Flag::CEF_EVENTFLAG_IS_KEY_PAD,
        ] {
            event.modifiers = flag.0;
            assert!(!link_url_submit_key(&event));
        }
        event.modifiers = 0;
        event.is_system_key = 1;
        assert!(!link_url_submit_key(&event));
        event.is_system_key = 0;
        event.dom_code = *DomCode::NUMPAD_ENTER.as_ref() as u32;
        assert!(!link_url_submit_key(&event));
        event.dom_code = *DomCode::ENTER.as_ref() as u32;
        event.dom_key = *DomKey::PROCESS.as_ref() as u32;
        assert!(!link_url_submit_key(&event));
        event.dom_key = *DomKey::ENTER.as_ref() as u32;
        for kind in [
            KeyEventType::KEYDOWN,
            KeyEventType::KEYUP,
            KeyEventType::CHAR,
        ] {
            event.type_ = kind;
            assert!(!link_url_submit_key(&event));
        }
    }

    #[test]
    fn link_url_paging_accepts_only_matching_plain_physical_page_keys() {
        use sys::cef_event_flags_t as Flag;
        let mut event = KeyboardInputEvent {
            type_: KeyEventType::RAWKEYDOWN,
            dom_code: *DomCode::PAGE_UP.as_ref() as u32,
            dom_key: *DomKey::PAGE_UP.as_ref() as u32,
            windows_key_code: 33,
            ..Default::default()
        };
        assert_eq!(link_url_page_key(&event), Some(false));
        assert!(!link_url_submit_key(&event));
        event.windows_key_code = 34;
        assert_eq!(link_url_page_key(&event), None);
        event.dom_code = *DomCode::PAGE_DOWN.as_ref() as u32;
        assert_eq!(link_url_page_key(&event), None);
        event.dom_key = *DomKey::PAGE_DOWN.as_ref() as u32;
        assert_eq!(link_url_page_key(&event), Some(true));

        for modifier in [
            Flag::CEF_EVENTFLAG_SHIFT_DOWN,
            Flag::CEF_EVENTFLAG_CONTROL_DOWN,
            Flag::CEF_EVENTFLAG_ALT_DOWN,
            Flag::CEF_EVENTFLAG_ALTGR_DOWN,
            Flag::CEF_EVENTFLAG_COMMAND_DOWN,
            Flag::CEF_EVENTFLAG_IS_REPEAT,
            Flag::CEF_EVENTFLAG_IS_KEY_PAD,
        ] {
            event.modifiers = modifier.0;
            assert_eq!(link_url_page_key(&event), None);
        }
        event.modifiers = Flag::CEF_EVENTFLAG_CAPS_LOCK_ON.0 | Flag::CEF_EVENTFLAG_NUM_LOCK_ON.0;
        assert_eq!(link_url_page_key(&event), Some(true));
        event.is_system_key = 1;
        assert_eq!(link_url_page_key(&event), None);
        event.is_system_key = 0;
        for kind in [
            KeyEventType::KEYDOWN,
            KeyEventType::KEYUP,
            KeyEventType::CHAR,
        ] {
            event.type_ = kind;
            assert_eq!(link_url_page_key(&event), None);
        }
    }

    #[test]
    fn undo_restores_the_original_record_order_name_and_destination_only_once() {
        let mut links = SessionLinks::default();
        assert_eq!(links.create_folder("Notes"), Status::FolderCreated);
        assert_eq!(links.add("https://example.test/unfiled"), Status::Added);
        assert!(links.choose_scope(true));
        let exact = "https://example.test/b?keep=exact#section";
        for raw in ["https://example.test/a", exact, "https://example.test/c"] {
            assert_eq!(links.add(raw), Status::Added);
        }
        links.step(false);
        let index = links
            .records
            .iter()
            .position(|row| row.address.as_str() == exact)
            .unwrap();
        links.records[index].name = Some("Keep this name".to_owned());
        let id = links.records[index].id;
        let order = links.records[index].order;
        let next_order = links.next_order;
        let removed = links.remove().unwrap();
        assert!(links.records.iter().all(|row| row.id != id));
        assert!(!links.can_restore(&LinkRecord {
            id: links.records[0].id,
            order,
            parent: links.parent,
            address: removed.address.clone(),
            name: None,
        }));
        assert!(links.restore_removed(removed));
        let scoped = links.scoped();
        assert_eq!(scoped.len(), 3);
        assert_eq!(links.selected, 1);
        assert_eq!(scoped[0].address.path(), "/a");
        assert_eq!(scoped[1].id, id);
        assert_eq!(scoped[1].order, order);
        assert_eq!(scoped[1].name.as_deref(), Some("Keep this name"));
        assert_eq!(scoped[1].address.as_str(), exact);
        assert_eq!(scoped[2].address.path(), "/c");
        assert_eq!(links.next_order, next_order);
        assert_eq!(links.status, Status::Restored);
        assert!(!links.can_restore(scoped[1]));
        assert!(links.choose_scope(false));
        assert_eq!(links.scoped().len(), 1);
    }

    #[test]
    fn undo_route_cap_retirement_and_stale_take_preserve_later_offers() {
        let old = UndoTicket {
            owner: 1,
            generation: 1,
        };
        let replacement = UndoTicket {
            owner: 1,
            generation: 2,
        };
        assert!(queue_undo(old, Weak::new()));
        assert!(!queue_undo(old, Weak::new()));
        assert!(take_undo_route(old).is_some());
        assert!(queue_undo(replacement, Weak::new()));
        assert!(take_undo_route(old).is_none());
        for owner in 2..=u64::try_from(MAX_PENDING_UNDOS).unwrap() {
            assert!(queue_undo(
                UndoTicket {
                    owner,
                    generation: 1,
                },
                Weak::new(),
            ));
        }
        let overflow = UndoTicket {
            owner: 100,
            generation: 1,
        };
        assert!(!queue_undo(overflow, Weak::new()));
        retire_undo_owner(Some(1));
        assert!(take_undo_route(replacement).is_none());
        assert!(queue_undo(overflow, Weak::new()));
        assert!(
            take_undo_route(UndoTicket {
                owner: 2,
                generation: 1,
            })
            .is_some()
        );
    }

    #[test]
    fn undo_witness_is_scoped_to_the_owner_folder_and_exact_offer() {
        let owner = WindowKey::new();
        let other = WindowKey::new();
        let parent = Some(SESSION_FOLDER);
        fn assert_copy_send<T: Copy + Send>() {}
        assert_copy_send::<UndoTicket>();
        let witness = Rc::new(UndoWitness {
            scope: Scope::new(&owner, parent),
            ticket: UndoTicket {
                owner: 1,
                generation: 1,
            },
        });
        let replacement = Rc::new(UndoWitness {
            scope: Scope::new(&owner, parent),
            ticket: UndoTicket {
                owner: 1,
                generation: 2,
            },
        });
        assert_ne!(witness.ticket, replacement.ticket);
        assert!(witness.matches(&owner, parent));
        assert!(!witness.matches(&other, parent));
        assert!(!witness.matches(&owner, None));
        assert!(!Rc::ptr_eq(&witness, &replacement));
    }

    #[test]
    fn open_targets_bind_current_record_scope_and_owner_not_an_ordinal() {
        let owner = WindowKey::new();
        let other = WindowKey::new();
        let mut links = SessionLinks::default();
        assert!(OpenTarget::selected(&owner, &links).is_none());
        let first_address = "http://127.0.0.1:8123/one?fixture=first#section";
        let second_address = "http://127.0.0.1:8123/two";
        assert_eq!(links.add(first_address), Status::Added);
        let first = OpenTarget::selected(&owner, &links).unwrap();
        assert_eq!(first.address.as_str(), first_address);
        assert!(OpenTarget::selected(&other, &links).as_ref() != Some(&first));
        assert_eq!(links.add(second_address), Status::Added);
        assert!(OpenTarget::selected(&owner, &links).as_ref() != Some(&first));
        links.step(false);
        assert!(OpenTarget::selected(&owner, &links).as_ref() == Some(&first));
        assert!(links.remove().is_some());
        assert!(OpenTarget::selected(&owner, &links).as_ref() != Some(&first));
        assert_eq!(links.add(first_address), Status::Added);
        assert_ne!(OpenTarget::selected(&owner, &links).unwrap().id, first.id);
        assert_eq!(links.create_folder("Fixture"), Status::FolderCreated);
        assert!(links.choose_scope(true));
        assert!(OpenTarget::selected(&owner, &links).is_none());
    }

    #[test]
    fn pending_open_is_one_shot_and_not_transferable_to_an_equal_replacement() {
        let owner = WindowKey::new();
        let mut links = SessionLinks::default();
        assert_eq!(links.add("http://127.0.0.1:8123/"), Status::Added);
        let first = Rc::new(OpenTarget::selected(&owner, &links).unwrap());
        let replacement = Rc::new(OpenTarget::selected(&owner, &links).unwrap());
        assert!(first == replacement);
        let pending = PendingOpen::default();
        assert!(pending.offer(&first));
        assert!(!pending.offer(&first));
        assert!(!pending.consume(&replacement));
        assert!(pending.consume(&first));
        assert!(!pending.consume(&first));
        assert!(pending.offer(&first));
        pending.cancel();
        assert!(pending.offer(&replacement));
        assert!(!pending.consume(&first));
        assert!(pending.consume(&replacement));
    }

    #[test]
    fn scope_move_preserves_identity_content_and_every_other_order_key() {
        let owner = WindowKey::new();
        let other = WindowKey::new();
        let mut links = SessionLinks::default();
        assert_eq!(links.add("https://one.test/one"), Status::Added);
        assert_eq!(links.add("https://two.test/two"), Status::Added);
        assert!(ScopeMove::capture(&owner, &links).is_none());
        assert_eq!(links.create_folder("Archive"), Status::FolderCreated);
        assert!(links.choose_scope(true));
        assert_eq!(links.add("https://folder.test/reference"), Status::Added);
        assert_eq!(
            links.add("https://move.test/exact?keep=part#exact"),
            Status::Added
        );
        let moved_id = links.scoped()[links.selected].id;
        links
            .records
            .iter_mut()
            .find(|row| row.id == moved_id)
            .unwrap()
            .name = Some("Label".into());
        let original = links
            .records
            .iter()
            .find(|row| row.id == moved_id)
            .unwrap()
            .clone();
        let untouched: Vec<_> = links
            .records
            .iter()
            .filter(|row| row.id != moved_id)
            .cloned()
            .collect();
        let plan = ScopeMove::capture(&owner, &links).unwrap();
        let mut no_change = plan.clone();
        no_change.destination = links.parent;
        assert!(!links.move_selected(&owner, &no_change));
        assert!(!links.move_selected(&other, &plan));
        links.step(false);
        assert!(!links.move_selected(&owner, &plan));
        links.step(true);
        assert_eq!(links.rename_folder("Updated"), Status::FolderRenamed);
        assert!(!links.move_selected(&owner, &plan));
        assert_eq!(links.rename_folder("Archive"), Status::FolderRenamed);
        assert!(!links.move_selected(&owner, &plan));
        let plan = ScopeMove::capture(&owner, &links).unwrap();
        // Even an Undo that returns the same selected record to the same
        // parent and order retires its old move receipt.
        let removed = links.remove().unwrap();
        assert!(links.restore_removed(removed));
        assert!(!links.move_selected(&owner, &plan));

        let plan = ScopeMove::capture(&owner, &links).unwrap();
        links.records[0].order = 2;
        links.records[1].order = 1;
        assert!(!links.move_selected(&owner, &plan));
        links.records[0].order = 1;
        links.records[1].order = 2;
        let plan = ScopeMove::capture(&owner, &links).unwrap();
        assert!(links.move_selected(&owner, &plan));
        assert_eq!(links.parent, None);
        assert_eq!(links.selected, 2);
        let selected = links.scoped()[links.selected].clone();
        assert_eq!(selected.id, original.id);
        assert_eq!(selected.address, original.address);
        assert_eq!(selected.name, original.name);
        assert!(
            links
                .records
                .iter()
                .filter(|row| row.id != moved_id)
                .eq(untouched.iter())
        );
        assert!(!links.move_selected(&owner, &plan));
        let back = ScopeMove::capture(&owner, &links).unwrap();
        assert!(links.move_selected(&owner, &back));
        assert_eq!(links.parent, Some(SESSION_FOLDER));
        assert_eq!(links.scoped()[links.selected].id, moved_id);

        links.next_order = u32::MAX;
        assert!(ScopeMove::capture(&owner, &links).is_none());
    }

    #[test]
    fn optional_name_cannot_change_identity_destination_scope_or_order() {
        let owner = WindowKey::new();
        let other = WindowKey::new();
        let mut links = SessionLinks::default();
        assert_eq!(links.add("http://localhost/one"), Status::Added);
        assert_eq!(
            links.add("http://127.0.0.1:8123/two?hidden=secret#fragment"),
            Status::Added
        );
        let records = |links: &SessionLinks| {
            links
                .records
                .iter()
                .map(|row| (row.id, row.parent, row.order, row.address.clone()))
                .collect::<Vec<_>>()
        };
        let original = records(&links);
        let edit = NameEdit {
            scope: Scope::new(&owner, None),
            record: links.records[1].id,
            revision: 1,
        };
        assert_eq!(links.apply_name(&other, &edit, "Notes"), None);
        links.step(false);
        assert_eq!(links.apply_name(&owner, &edit, "Notes"), None);
        links.step(true);
        assert_eq!(
            links.apply_name(&owner, &edit, "foo://bar"),
            Some(Status::InvalidName)
        );
        assert_eq!(
            links.apply_name(&owner, &edit, "  Notes  "),
            Some(Status::LinkNamed)
        );
        assert_eq!(links.records[1].name.as_deref(), Some("Notes"));
        let hint = links.records[1].destination_hint().unwrap();
        assert!(hint.contains("127.0.0.1:8123"));
        assert!(!hint.contains("secret") && !hint.contains("fragment"));
        assert_eq!(records(&links), original);
        assert_eq!(
            links.apply_name(&owner, &edit, ""),
            Some(Status::LinkNameCleared)
        );
        assert_eq!(links.records[1].name, None);
        assert_eq!(records(&links), original);
    }

    #[test]
    fn chooser_accepts_only_exact_id_scope_and_generation_without_leaking_query() {
        let owner = WindowKey::new();
        let other = WindowKey::new();
        let mut links = SessionLinks::default();
        assert_eq!(links.add("https://x.test/unfiled"), Status::Added);
        assert_eq!(links.create_folder("Plan"), Status::FolderCreated);
        assert!(links.choose_scope(true));
        assert_eq!(
            links.add("https://x.test/a?private=1#secret"),
            Status::Added
        );
        assert_eq!(links.add("https://x.test/b"), Status::Added);
        assert_eq!(links.add("https://x.test/a?private=2"), Status::Added);
        let ids = links.scoped().iter().map(|row| row.id).collect::<Vec<_>>();
        let scope = Scope::new(&owner, links.parent);
        let active = ChoiceView {
            scope: scope.clone(),
            epoch: 7,
            order: ids.clone(),
        };
        let chosen = ChoiceTarget {
            scope,
            epoch: 7,
            id: ids[0],
        };
        let label = choice_caption(1, &links.scoped()[0].address);
        assert_eq!(label, "1. https://x.test/a");
        assert_eq!(
            choice_caption(3, &links.scoped()[2].address),
            "3. https://x.test/a"
        );
        assert_eq!(active.resolve(&owner, &links, &chosen), Some(0));
        assert_eq!(active.resolve(&other, &links, &chosen), None);
        assert_eq!(
            active.resolve(
                &owner,
                &links,
                &ChoiceTarget {
                    epoch: 6,
                    ..chosen.clone()
                }
            ),
            None
        );
        assert_eq!(links.selected, 2, "review alone cannot select");
        assert!(links.choose_scope(false));
        assert_eq!(active.resolve(&owner, &links, &chosen), None);
        assert!(links.choose_scope(true));
        assert!(links.remove().is_some());
        assert_eq!(active.resolve(&owner, &links, &chosen), None);
    }

    #[test]
    fn chooser_arrow_masks_are_centered_mirrors_with_distinct_heads() {
        for scale in [1, 2] {
            let edge = ORDER_ARROW_EDGE * scale;
            let up = order_arrow_bitmap(true, 0xff20_2124, u8::MAX, scale);
            let down = order_arrow_bitmap(false, 0xff20_2124, u8::MAX, scale);
            let dim = order_arrow_bitmap(false, 0xffe8_eaed, 145, scale);
            assert_eq!(up.len(), edge * edge * 4);
            for y in 0..edge {
                for x in 0..edge {
                    let index = (y * edge + x) * 4;
                    let mirrored = ((edge - 1 - y) * edge + x) * 4;
                    let across = (y * edge + edge - 1 - x) * 4;
                    assert_eq!(up[index + 3], down[mirrored + 3]);
                    assert_eq!(up[index + 3], up[across + 3]);
                    assert_eq!(&dim[index..index + 3], &[0xe8, 0xea, 0xed]);
                    assert_eq!(dim[index + 3], if down[index + 3] == 0 { 0 } else { 145 });
                    if y < scale || y >= edge - scale || x < scale || x >= edge - scale {
                        assert_eq!(up[index + 3], 0);
                    }
                }
            }
            let max_width = |rows: std::ops::Range<usize>| {
                rows.map(|y| {
                    (0..edge)
                        .filter(|x| up[(y * edge + x) * 4 + 3] != 0)
                        .count()
                })
                .max()
                .unwrap()
            };
            assert!(max_width(0..edge / 2) > max_width(edge / 2..edge) + scale);
        }
    }

    #[test]
    fn order_controls_fit_the_minimum_client_without_a_footer() {
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        // Use screen coordinates so a negative-positioned client is not
        // confused with its local origin.
        let client = rect(-500, -100, 320, 300);
        for base in [86, 87] {
            let header = rect(-492, -100 + base + 4, 304, 26);
            let order = rect(header.x + 98, header.y, 60, 26);
            let later = rect(order.x + 33, order.y, MOVE_WIDTH, ROW_HEIGHT);
            assert!(contains(&client, &header));
            assert!(contains(&header, &order));
            assert!(contains(&order, &later));
            let sixth = rect(header.x, header.y + 6 * 28, 304, 26);
            let rejected_footer = rect(header.x, sixth.y + 28, 304, 26);
            assert!(contains(&client, &sixth));
            assert!(!contains(&client, &rejected_footer));
            assert!(!contains(
                &order,
                &rect(later.x + 1, later.y, later.width, later.height)
            ));
            assert!(!contains(&order, &rect(later.x, later.y, 0, later.height)));
        }
    }

    #[test]
    fn chooser_move_retains_identity_and_refuses_stale_edges_or_other_scopes() {
        let owner = WindowKey::new();
        let other = WindowKey::new();
        let mut links = SessionLinks::default();
        assert_eq!(links.add("https://x.test/unfiled"), Status::Added);
        assert_eq!(links.create_folder("Plan"), Status::FolderCreated);
        assert!(links.choose_scope(true));
        for url in [
            "https://x.test/a",
            "https://x.test/b?keep=exact#here",
            "https://x.test/c",
        ] {
            assert_eq!(links.add(url), Status::Added);
        }
        let ids =
            |links: &SessionLinks| links.scoped().iter().map(|row| row.id).collect::<Vec<_>>();
        let original = ids(&links);
        let scope = Scope::new(&owner, links.parent);
        let view = ChoiceView {
            scope: scope.clone(),
            epoch: 7,
            order: original.clone(),
        };
        let selected = ChoiceTarget {
            scope,
            epoch: 7,
            id: original[2],
        };
        let earlier = ChoiceCommand::Move {
            earlier: true,
            neighbor: original[1],
        };
        let edge = ChoiceCommand::Move {
            earlier: false,
            neighbor: original[0],
        };
        let wrong_neighbor = ChoiceCommand::Move {
            earlier: true,
            neighbor: original[0],
        };
        assert_eq!(view.apply(&other, &mut links, &selected, earlier), None);
        assert_eq!(view.apply(&owner, &mut links, &selected, edge), None);
        assert_eq!(
            view.apply(&owner, &mut links, &selected, wrong_neighbor),
            None
        );
        assert_eq!(
            view.apply(
                &owner,
                &mut links,
                &ChoiceTarget {
                    epoch: 6,
                    ..selected.clone()
                },
                earlier
            ),
            None
        );
        links.step(false);
        assert_eq!(view.apply(&owner, &mut links, &selected, earlier), None);
        links.step(true);
        assert_eq!(ids(&links), original);
        links.records[3].name = Some("Notes".to_owned());
        let before = links
            .records
            .iter()
            .map(|row| (row.id, row.parent, row.address.clone(), row.name.clone()))
            .collect::<Vec<_>>();
        let highest = links.next_order;
        assert_eq!(view.apply(&owner, &mut links, &selected, earlier), Some(()));
        assert_eq!(ids(&links), [original[0], original[2], original[1]]);
        assert_eq!(links.selected, 1);
        assert_eq!(links.status, Status::LinkMoved);
        assert_eq!(links.next_order, highest);
        assert_eq!(
            links
                .records
                .iter()
                .map(|row| (row.id, row.parent, row.address.clone(), row.name.clone()))
                .collect::<Vec<_>>(),
            before
        );
        assert_eq!(view.apply(&owner, &mut links, &selected, earlier), None);
        let fresh = ChoiceView {
            scope: selected.scope.clone(),
            epoch: 8,
            order: ids(&links),
        };
        let fresh_hit = ChoiceTarget {
            epoch: 8,
            ..selected
        };
        let later = ChoiceCommand::Move {
            earlier: false,
            neighbor: original[1],
        };
        assert!(links.choose_scope(false));
        assert_eq!(fresh.apply(&owner, &mut links, &fresh_hit, later), None);
        assert_eq!(links.scoped()[0].address.as_str(), "https://x.test/unfiled");
        assert!(links.choose_scope(true));
        assert_eq!(links.scoped()[links.selected].id, original[2]);
        let reopened = ChoiceView { epoch: 9, ..fresh };
        assert_eq!(reopened.apply(&owner, &mut links, &fresh_hit, later), None);
        let later_hit = ChoiceTarget {
            epoch: 9,
            ..fresh_hit
        };
        assert_eq!(
            reopened.apply(&owner, &mut links, &later_hit, later),
            Some(())
        );
        assert_eq!(ids(&links), original);
        assert_eq!(links.selected, 2);
    }

    #[test]
    fn pending_choice_preserves_first_offer_and_rejects_revoked_epochs() {
        let pending = PendingChoice::default();
        assert!(pending.offer(7));
        assert!(!pending.offer(7), "same generation must not schedule twice");
        assert!(!pending.offer(8), "first pending offer wins");
        assert!(
            !pending.consume(8),
            "different generation cannot consume it"
        );
        assert!(pending.consume(7), "only the first ticket may commit");
        assert!(!pending.consume(7), "replayed ticket is already consumed");

        assert!(pending.offer(8));
        pending.cancel();
        assert!(pending.offer(9));
        assert!(
            !pending.consume(8),
            "cancelled task cannot consume newer offer"
        );
        assert!(
            pending.consume(9),
            "a rejected post clears only its own ticket"
        );
        assert!(
            pending.offer(9),
            "failed queue does not wedge a live chooser"
        );
    }

    #[test]
    fn adds_only_full_web_addresses_and_removes_only_the_selected_entry() {
        let mut shelf = SessionLinks::default();
        assert_eq!(shelf.add("https://example.test/a"), Status::Added);
        assert_eq!(shelf.add("https://example.test/b"), Status::Added);
        shelf.step(false);
        assert_eq!(shelf.current().unwrap().as_str(), "https://example.test/a");
        assert!(shelf.remove().is_some());
        assert_eq!(shelf.current().unwrap().as_str(), "https://example.test/b");
        assert_eq!(shelf.records.len(), 1);
        assert_eq!(shelf.add("example.test/c"), Status::Invalid);
    }

    #[test]
    fn numbering_stays_bounded_and_duplicate_selection_does_not_insert() {
        let mut shelf = SessionLinks::default();
        for i in 0..LIMIT {
            assert_eq!(
                shelf.add(&format!("http://example.test/{i}")),
                Status::Added
            );
        }
        assert_eq!(shelf.add("http://example.test/new"), Status::AtCapacity);
        assert_eq!(shelf.add("HTTP://Example.test:80/0"), Status::AlreadyAdded);
        assert_eq!(shelf.selected, 0);
        shelf.step(false);
        assert_eq!(shelf.selected, 0);
        assert_eq!(shelf.records.len(), LIMIT);
        assert!(SessionLinks::default().current().is_none());
    }

    #[test]
    fn adding_the_current_site_is_separate_and_reuses_duplicate_and_capacity_rules() {
        let mut shelf = SessionLinks::default();
        assert_eq!(shelf.add_site(None), Status::SiteUnavailable);
        assert_eq!(
            shelf.add_site(Some("https://example.test/private")),
            Status::SiteUnavailable
        );
        assert_eq!(shelf.add_site(Some("https://example.test/")), Status::Added);
        assert_eq!(
            shelf.add_site(Some("https://example.test/")),
            Status::AlreadyAdded
        );
        assert_eq!(shelf.records.len(), 1);

        // Only the explicit typed-address flow may still add full URLs.
        assert_eq!(
            shelf.add("https://example.test/private?manual=1"),
            Status::Added
        );
        for i in 2..LIMIT {
            assert_eq!(shelf.add(&format!("https://other.test/{i}")), Status::Added);
        }
        assert_eq!(
            shelf.add_site(Some("https://third.test/")),
            Status::AtCapacity
        );
        assert_eq!(
            shelf.add_site(Some("https://example.test/")),
            Status::AlreadyAdded
        );
        assert_eq!(shelf.current().unwrap().as_str(), "https://example.test/");
        assert_eq!(shelf.records.len(), LIMIT);
    }

    #[test]
    fn accepts_no_credentials_wrong_schemes_controls_or_rewritten_prefixes() {
        for raw in [
            "https://u:p@example.test/a",
            "https://@example.test/a",
            "https:///example.test/a",
            "https://example.test/a\tb",
            "https://example.test/a\\b",
            "https://example.test/a b",
            "file:///tmp/example",
            "data:text/plain,example",
        ] {
            assert_eq!(checked_url(raw), Err(Status::Invalid));
        }
        let raw = format!("https://example.test/{}", "x".repeat(URL_BYTES));
        assert_eq!(checked_url(&raw), Err(Status::TooLong));
        let expanded = format!("https://example.test/{}", "é".repeat(400));
        assert!(expanded.len() < URL_BYTES);
        assert_eq!(checked_url(&expanded), Err(Status::TooLong));
    }

    #[test]
    fn only_the_exact_open_address_keeps_query_and_fragment() {
        let input = "https://a.test/a?token=hidden#also-hidden";
        let address = checked_url(input).unwrap();
        assert_eq!(address.as_str(), input);
        assert_eq!(display_address(&address), "https://a.test/a");
        let long = checked_url("https://example.test/a/a/a/a/a/a/a/a/a/a").unwrap();
        assert!(display_address(&long).ends_with('…'));
        assert!(display_address(&long).chars().count() <= DISPLAY_CHARS + 1);
    }

    #[test]
    fn makes_one_named_folder_without_changing_scope() {
        let mut shelf = SessionLinks::default();
        assert!(!shelf.choose_scope(true));
        for raw in [
            "",
            " ",
            "_",
            "unFILED",
            "A/B",
            "A\\B",
            "A\nB",
            "隠",
            "aaaaaaaaaaaaaaaaaaaaa",
        ] {
            assert_eq!(shelf.create_folder(raw), Status::InvalidFolder);
            assert!(shelf.folder.is_none());
        }
        assert_eq!(shelf.add("https://example.test/manual"), Status::Added);
        assert_eq!(
            shelf.create_folder("  Field notes  "),
            Status::FolderCreated
        );
        assert_eq!(shelf.folder.as_deref(), Some("Field notes"));
        assert_eq!(shelf.parent, None);
        assert_eq!(shelf.create_folder("Other"), Status::FolderExists);
        assert!(shelf.choose_scope(true));
        assert!(shelf.current().is_none());
        assert!(shelf.choose_scope(false));
        assert_eq!(
            shelf.current().unwrap().as_str(),
            "https://example.test/manual"
        );
        let fresh = SessionLinks::default();
        assert!(fresh.folder.is_none() && fresh.current().is_none());
    }

    #[test]
    fn folder_scope_restores_only_the_exact_remembered_record() {
        let owner = WindowKey::new();
        let mut links = SessionLinks::default();
        assert_eq!(links.create_folder("Plan"), Status::FolderCreated);
        assert_eq!(links.add("https://one.test/unfiled"), Status::Added);
        let exact_unfiled = "https://two.test/unfiled?keep=exact#fragment";
        assert_eq!(links.add(exact_unfiled), Status::Added);
        assert!(links.choose_scope(true));
        assert!(OpenTarget::selected(&owner, &links).is_none());
        assert_eq!(links.add("https://one.test/folder"), Status::Added);
        let exact_folder = "https://two.test/folder?keep=other#fragment";
        assert_eq!(links.add(exact_folder), Status::Added);

        assert!(links.choose_scope(false));
        assert_eq!(links.current().unwrap().as_str(), exact_unfiled);
        assert!(links.choose_scope(true));
        assert_eq!(links.current().unwrap().as_str(), exact_folder);
        assert!(links.choose_scope(true));
        assert_eq!(links.current().unwrap().as_str(), exact_folder);
        assert_eq!(links.rename_folder("Renamed"), Status::FolderRenamed);
        assert!(links.choose_scope(false));
        assert_eq!(links.current().unwrap().as_str(), exact_unfiled);
        assert!(links.choose_scope(true));
        assert_eq!(links.current().unwrap().as_str(), exact_folder);

        let mut independent = SessionLinks::default();
        assert_eq!(independent.create_folder("Renamed"), Status::FolderCreated);
        assert!(independent.choose_scope(true));
        assert!(OpenTarget::selected(&WindowKey::new(), &independent).is_none());
    }

    #[test]
    fn folder_cursor_rejects_moved_and_removed_ids_and_invalid_current_tree() {
        let owner = WindowKey::new();
        let mut links = SessionLinks::default();
        assert_eq!(links.create_folder("Plan"), Status::FolderCreated);
        assert!(links.choose_scope(true));
        assert_eq!(links.add("https://one.test/stays"), Status::Added);
        assert_eq!(links.add("https://two.test/moves"), Status::Added);
        let plan = ScopeMove::capture(&owner, &links).unwrap();
        let retired = plan.selected;
        assert!(links.move_selected(&owner, &plan));
        assert_eq!(links.current().unwrap().as_str(), "https://two.test/moves");
        // An older cursor in the old scope could still refer to this exact
        // ID. The ID is real but is never allowed to cross its new parent.
        links.remembered_selection[1] = Some(retired);
        assert!(links.choose_scope(true));
        assert_eq!(links.current().unwrap().as_str(), "https://one.test/stays");
        assert!(links.choose_scope(false));
        assert_eq!(links.remove().unwrap().id, retired);
        assert!(links.choose_scope(true));
        links.remembered_selection[0] = Some(retired);
        assert!(links.choose_scope(false));
        assert!(OpenTarget::selected(&owner, &links).is_none());

        // Corrupt tree projections stay empty rather than accepting a raw
        // Vec position as a fallback.
        assert_eq!(links.add("https://one.test/a"), Status::Added);
        assert_eq!(links.add("https://one.test/b"), Status::Added);
        let n = links.records.len();
        let duplicate = links.records[n - 2].order;
        links.records[n - 1].order = duplicate;
        assert!(links.choose_scope(true));
        assert!(links.choose_scope(false));
        assert!(OpenTarget::selected(&owner, &links).is_none());
    }

    #[test]
    fn renaming_a_session_folder_preserves_its_identity_selection_and_links() {
        let mut shelf = SessionLinks::default();
        assert_eq!(shelf.rename_folder("No folder yet"), Status::FolderMissing);
        assert_eq!(shelf.add("https://test.example/unfiled"), Status::Added);
        assert_eq!(shelf.create_folder("Draft notes"), Status::FolderCreated);
        assert!(shelf.choose_scope(true));
        assert_eq!(shelf.add("https://test.example/first"), Status::Added);
        assert_eq!(shelf.add("https://test.example/second"), Status::Added);
        let before = shelf
            .scoped()
            .into_iter()
            .map(|record| (record.id, record.order, record.parent))
            .collect::<Vec<_>>();
        let selected = shelf.selected;
        let next_order = shelf.next_order;
        assert_eq!(shelf.rename_folder("Unfiled"), Status::InvalidFolder);
        assert_eq!(shelf.folder.as_deref(), Some("Draft notes"));
        assert_eq!(
            shelf.rename_folder("  Draft notes  "),
            Status::FolderNameUnchanged
        );
        assert_eq!(shelf.rename_folder("Review pack"), Status::FolderRenamed);
        assert_eq!(shelf.folder.as_deref(), Some("Review pack"));
        assert_eq!(shelf.selected, selected);
        assert_eq!(shelf.next_order, next_order);
        assert_eq!(shelf.parent, Some(SESSION_FOLDER));
        assert_eq!(
            shelf
                .scoped()
                .into_iter()
                .map(|record| (record.id, record.order, record.parent))
                .collect::<Vec<_>>(),
            before
        );
        assert_eq!(
            shelf.current().unwrap().as_str(),
            "https://test.example/second"
        );
        assert!(shelf.choose_scope(false));
        assert_eq!(
            shelf.current().unwrap().as_str(),
            "https://test.example/unfiled"
        );
        assert!(SessionLinks::default().folder.is_none());
    }

    #[test]
    fn adds_and_removes_in_scope_with_global_capacity_and_exact_duplicate_policy() {
        let mut shelf = SessionLinks::default();
        assert_eq!(shelf.add("https://example.test/manual"), Status::Added);
        assert_eq!(shelf.create_folder("Field notes"), Status::FolderCreated);
        assert!(shelf.choose_scope(true));
        assert_eq!(shelf.add_site(None), Status::SiteUnavailable);
        assert_eq!(
            shelf.add("HTTPS://Example.test:443/manual"),
            Status::OtherFolder
        );
        assert!(shelf.current().is_none());
        assert_eq!(shelf.add_site(Some("https://example.test/")), Status::Added);
        assert_eq!(
            shelf.add_site(Some("https://example.test/")),
            Status::AlreadyAdded
        );
        for i in 2..LIMIT {
            assert_eq!(shelf.add(&format!("https://a.test/{i}")), Status::Added);
        }
        assert!(shelf.choose_scope(false));
        assert_eq!(shelf.add("https://other.test/"), Status::AtCapacity);
        assert_eq!(
            shelf.add_site(Some("https://example.test/")),
            Status::OtherFolder
        );
        assert_eq!(
            shelf.current().unwrap().as_str(),
            "https://example.test/manual"
        );
        assert!(shelf.remove().is_some());
        assert!(shelf.current().is_none());
        assert_eq!(shelf.add("https://other.test/"), Status::Added);
        assert!(shelf.choose_scope(true));
        assert_eq!(
            shelf.current().unwrap().as_str(),
            format!("https://a.test/{}", LIMIT - 1)
        );
        assert_eq!(shelf.records.len(), LIMIT);
    }
}
