//! Read-only native menu disclosure, backed only by the owner's startup projection.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;

use super::super::{bookmark_startup::BookmarkPreview, concept_titlebar};
use super::{ChromeAppearance, Tabs};

const TRIGGER_HEIGHT: i32 = 28;
const LINE_HEIGHT: i32 = 21;
const SEARCH_HEIGHT: i32 = 30;
const MAX_SEARCH_BYTES: usize = 96;
const KEY_ENTER: i32 = 13;
const MAX_TITLES: usize = 8;
const PAGE_BUTTON_WIDTH: i32 = 114;
const PAGE_CLIENT_MIN: i32 = 260;
// Allow the complete (max. 256 records, 1 MiB) numeric caption to fit.
// Compact previews keep their exact existing layout and focus order.
const SUMMARY_CLIENT_MIN: i32 = 480;
// Allow the compact toolbar, all stock menu rows, About, our trigger and a
// small layout margin even when the user shrinks the client to 300px.
const RESERVED_HEIGHT: i32 = 256;
const FOLDER_CLIENT_WIDTH: i32 = 960;
const FOLDER_CLIENT_HEIGHT: i32 = 660;
const FOLDER_CONTROL_HEIGHT: i32 = 26;

fn title_slots(height: i32) -> usize {
    ((height.saturating_sub(RESERVED_HEIGHT) / LINE_HEIGHT).saturating_sub(1))
        .clamp(0, MAX_TITLES as i32) as usize
}

fn search_fits(width: i32, height: i32, sample_size: usize, has_summary: bool) -> bool {
    width >= concept_titlebar::MIN_WIDTH
        && sample_size > MAX_TITLES
        && title_slots(height.saturating_sub(SEARCH_HEIGHT + i32::from(has_summary) * LINE_HEIGHT))
            == MAX_TITLES
}

#[derive(Clone, Default, Eq, PartialEq)]
enum TitleQuery {
    #[default]
    All,
    Literal(String),
    Rejected,
}

impl TitleQuery {
    fn from_text(text: &str) -> Self {
        if text.len() > MAX_SEARCH_BYTES
            || text.chars().any(|ch| ch.is_control() || ch == '\u{fffd}')
        {
            return Self::Rejected;
        }
        let text = text.trim();
        if text.is_empty() {
            Self::All
        } else {
            Self::Literal(text.to_lowercase())
        }
    }

    fn matches(&self, title: &str) -> bool {
        match self {
            Self::All => true,
            Self::Literal(needle) => title.to_lowercase().contains(needle),
            Self::Rejected => false,
        }
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct Page {
    first: usize,
    shown: usize,
    slots: usize,
    paged: bool,
    show_summary: bool,
}

impl Page {
    fn for_view(
        width: i32,
        height: i32,
        titles: usize,
        anchor: usize,
        can_page: bool,
        has_summary: bool,
    ) -> Self {
        let slots = title_slots(height);
        // Show only if it costs none of the original title/pager slots.
        let show_summary = has_summary
            && width >= SUMMARY_CLIENT_MIN
            && title_slots(height.saturating_sub(LINE_HEIGHT)) == MAX_TITLES;
        // Paging shares one existing line's height. On short windows keep
        // the existing title preview rather than squeezing in more controls.
        if !can_page || width < PAGE_CLIENT_MIN || slots < 2 || titles <= slots {
            return Self {
                shown: titles.min(slots),
                slots,
                show_summary,
                ..Self::default()
            };
        }
        let slots = slots - 1;
        let first = anchor.min(titles - 1) / slots * slots;
        Self {
            first,
            shown: (titles - first).min(slots),
            slots,
            paged: true,
            show_summary,
        }
    }

    fn step(self, titles: usize, forward: bool) -> Option<usize> {
        if !self.paged {
            return None;
        }
        if forward {
            let next = self.first + self.slots;
            (next < titles).then_some(next)
        } else {
            self.first.checked_sub(self.slots)
        }
    }
}

#[derive(Clone)]
struct PageControls {
    row: Panel,
    previous: LabelButton,
    next: LabelButton,
}

impl PageControls {
    fn button(&self, forward: bool) -> &LabelButton {
        if forward { &self.next } else { &self.previous }
    }
}

#[derive(Clone)]
struct FolderControl {
    button: LabelButton,
    ordinal: Option<usize>,
}

#[derive(Clone)]
pub(super) struct BookmarkListing(Rc<Listing>);

impl std::ops::Deref for BookmarkListing {
    type Target = Listing;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

pub(super) struct Listing {
    row: Panel,
    button: LabelButton,
    details: Panel,
    status: LabelButton,
    titles: [LabelButton; MAX_TITLES],
    summary: LabelButton,
    tabs: Weak<Tabs>,
    controls: RefCell<Option<PageControls>>,
    search: RefCell<Option<Textfield>>,
    query: RefCell<TitleQuery>,
    clearing_search: Cell<bool>,
    page: Cell<Page>,
    folder: Cell<Option<usize>>,
    folder_control: RefCell<Option<FolderControl>>,
    appearance: Cell<Option<ChromeAppearance>>,
}

impl BookmarkListing {
    pub(super) fn build(tabs: Weak<Tabs>) -> Option<Self> {
        let row = panel_create(None)?;
        row.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            inside_border_insets: Insets {
                top: 3,
                left: 8,
                bottom: 3,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let mut delegate = PreviewButton::new(tabs.clone());
        let button = label_button_create(
            Some(&mut delegate),
            Some(&CefString::from("Bookmark preview")),
        )?;
        button.set_focusable(1);
        row.add_child_view(Some(&mut View::from(&button)));
        row.set_visible(0);

        let details = panel_create(None)?;
        details.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            inside_border_insets: Insets {
                left: 8,
                right: 8,
                ..Insets::default()
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let status = Listing::line(&details)?;
        let titles = (0..MAX_TITLES)
            .map(|_| Listing::line(&details))
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()?;
        let summary = Listing::line(&details)?;
        details.set_visible(0);
        let listing = Rc::new(Listing {
            row,
            button,
            details,
            status,
            titles,
            summary,
            tabs,
            controls: RefCell::new(None),
            search: RefCell::default(),
            query: RefCell::default(),
            clearing_search: Cell::default(),
            page: Cell::new(Page::default()),
            folder: Cell::default(),
            folder_control: RefCell::default(),
            appearance: Cell::default(),
        });
        listing.set_expanded_name(false);
        Some(Self(listing))
    }

    pub(super) fn sync(&self, window: &Window, menu: &Panel, preview: Option<&BookmarkPreview>) {
        if !self.owns(window, menu) {
            return;
        }
        let Some(preview) = preview.filter(|_| {
            window.is_active() != 0 && window.is_closed() == 0 && menu.is_visible() != 0
        }) else {
            self.close(window, menu);
            return;
        };
        self.row.set_visible(1);
        if self.details.is_visible() != 0 {
            self.0.present(window, preview);
        }
    }

    pub(super) fn show_from_toolbar(
        &self,
        window: &Window,
        menu: &Panel,
        preview: &BookmarkPreview,
    ) -> bool {
        if !self.presentation_drawn(window, menu) {
            return false;
        }
        if self.details.is_visible() == 0 {
            self.0.present(window, preview);
        }
        true
    }

    pub(super) fn focus_trigger(&self, window: &Window, menu: &Panel) {
        if self.presentation_drawn(window, menu) && self.button.is_drawn() != 0 {
            self.button.request_focus();
        }
    }

    pub(super) fn toggle(
        &self,
        window: &Window,
        menu: &Panel,
        source: &Button,
        preview: &BookmarkPreview,
    ) -> bool {
        if !self.presentation_drawn(window, menu)
            || source.is_valid() == 0
            || source.is_drawn() == 0
            || source.is_enabled() == 0
            || self.button.is_same(Some(&mut View::from(source))) == 0
            || !source
                .parent_view()
                .is_some_and(|mut parent| self.row.is_same(Some(&mut parent)) != 0)
        {
            return false;
        }
        if self.details.is_visible() == 0 {
            self.0.present(window, preview);
        } else {
            self.collapse();
        }
        true
    }
}

impl Listing {
    fn presentation_drawn(&self, window: &Window, menu: &Panel) -> bool {
        self.owns(window, menu)
            && window.is_active() != 0
            && window.is_closed() == 0
            && menu.is_drawn() != 0
            && self.row.is_drawn() != 0
    }

    fn line(panel: &Panel) -> Option<LabelButton> {
        let mut delegate = PreviewText::new();
        let label = label_button_create(Some(&mut delegate), Some(&CefString::from("")))?;
        label.set_horizontal_alignment(HorizontalAlignment::LEFT);
        label.set_focusable(0);
        label.set_enabled(0);
        label.set_visible(0);
        panel.add_child_view(Some(&mut View::from(&label)));
        Some(label)
    }

    pub(super) fn attach(&self, menu: &Panel) {
        menu.add_child_view(Some(&mut View::from(&self.row)));
        menu.add_child_view(Some(&mut View::from(&self.details)));
    }

    fn owns(&self, window: &Window, menu: &Panel) -> bool {
        let Some(mut row_parent) = self.row.parent_view() else {
            return false;
        };
        let Some(mut detail_parent) = self.details.parent_view() else {
            return false;
        };
        let Some(owner) = menu.window() else {
            return false;
        };
        currently_on(ThreadId::UI) != 0
            && window.is_valid() != 0
            && owner.is_same(Some(&mut View::from(window))) != 0
            && menu.is_same(Some(&mut row_parent)) != 0
            && menu.is_same(Some(&mut detail_parent)) != 0
    }

    pub(super) fn close(&self, window: &Window, menu: &Panel) -> bool {
        // Deactivation invalidates permission to render. It still leaves us
        // free to clear data from the exact same attached native controls.
        if !self.owns(window, menu) {
            return false;
        }
        let visible = self.row.is_visible() != 0 || self.details.is_visible() != 0;
        if visible {
            self.collapse();
            self.row.set_visible(0);
        }
        visible
    }

    fn layout_page(
        &self,
        window: &Window,
        preview: &BookmarkPreview,
        anchor: usize,
        can_page: bool,
        titles: usize,
    ) -> Page {
        let BookmarkPreview::Ready(sample) = preview else {
            return Page::default();
        };
        let bounds = window.client_area_bounds_in_screen();
        Page::for_view(
            bounds.width,
            bounds.height.saturating_sub(self.folder_height()),
            titles,
            anchor,
            can_page,
            sample.launch_export_size().is_some(),
        )
    }

    fn build_controls(self: &Rc<Self>) -> Option<PageControls> {
        let row = panel_create(None)?;
        row.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            ..BoxLayoutSettings::default()
        }))?;
        let make_button = |forward, title: &str| {
            let mut delegate = BookmarkPageButton::new(Rc::downgrade(self), forward);
            let title = CefString::from(title);
            let button = label_button_create(Some(&mut delegate), Some(&title))?;
            button.set_accessible_name(Some(&title));
            button.set_focusable(1);
            button.set_enabled(0);
            row.add_child_view(Some(&mut View::from(&button)));
            Some(button)
        };
        let previous = make_button(false, "Previous titles")?;
        let next = make_button(true, "Next titles")?;
        Some(PageControls {
            row,
            previous,
            next,
        })
    }

    fn preview_is_current(&self, window: &Window, preview: &BookmarkPreview) -> bool {
        let Some(menu) = self.row.parent_view().and_then(|parent| parent.as_panel()) else {
            return false;
        };
        self.presentation_drawn(window, &menu)
            && self.tabs.upgrade().is_some_and(|tabs| {
                tabs.bookmark_preview(window)
                    .is_some_and(|current| std::ptr::eq(current, preview))
            })
    }

    fn folder_eligible(window: &Window, preview: &BookmarkPreview) -> bool {
        let bounds = window.client_area_bounds_in_screen();
        bounds.width >= FOLDER_CLIENT_WIDTH
            && bounds.height >= FOLDER_CLIENT_HEIGHT
            && matches!(preview, BookmarkPreview::Ready(sample) if !sample.folders().is_empty())
    }

    fn folder_height(&self) -> i32 {
        if self.folder_control.borrow().is_some() {
            FOLDER_CONTROL_HEIGHT
        } else {
            0
        }
    }

    fn retire_folder_control(&self, restore_focus: bool) {
        let control = self.folder_control.replace(None);
        if let Some(control) = control.filter(|control| control.button.is_valid() != 0) {
            if restore_focus && control.button.has_focus() != 0 && self.button.is_drawn() != 0 {
                self.button.request_focus();
            }
            control.button.set_enabled(0);
            control.button.set_visible(0);
            if control
                .button
                .parent_view()
                .is_some_and(|mut parent| self.details.is_same(Some(&mut parent)) != 0)
            {
                self.details
                    .remove_child_view(Some(&mut View::from(&control.button)));
            }
        }
    }

    fn sync_folders(self: &Rc<Self>, window: &Window, preview: &BookmarkPreview) {
        if !Self::folder_eligible(window, preview) {
            self.retire_folder_control(true);
            if self.folder.replace(None).is_some() {
                self.retire_search(true);
                self.page.set(Page::default());
            }
            return;
        }
        let BookmarkPreview::Ready(sample) = preview else {
            return;
        };
        let ordinal = self.folder.get();
        if self
            .folder_control
            .borrow()
            .as_ref()
            .is_some_and(|control| control.ordinal == ordinal)
        {
            return;
        }
        self.retire_folder_control(false);
        let caption = match ordinal {
            None => "Browse folders",
            Some(index) if index + 1 < sample.folders().len() => "Next folder",
            Some(_) => "All titles",
        };
        let label = CefString::from(caption);
        let mut delegate = BookmarkFolderButton::new(Rc::downgrade(self));
        let Some(button) = label_button_create(Some(&mut delegate), Some(&label)) else {
            if self.folder.replace(None).is_some() {
                self.retire_search(true);
                self.page.set(Page::default());
            }
            return;
        };
        button.set_focusable(1);
        button.set_accessible_name(Some(&label));
        if let Some(appearance) = self.appearance.get() {
            appearance.apply_tab(&button, false);
        }
        self.folder_control.replace(Some(FolderControl {
            button: button.clone(),
            ordinal,
        }));
        self.details
            .add_child_view_at(Some(&mut View::from(&button)), 1);
    }

    fn select_folder(self: &Rc<Self>, source: &Button) -> Option<()> {
        let (tabs, window) = self.tabs.upgrade().zip(source.window())?;
        let preview = tabs.bookmark_preview(&window)?;
        let BookmarkPreview::Ready(sample) = preview else {
            return None;
        };
        let control = self.folder_control.try_borrow().ok()?.clone()?;
        if !self.preview_is_current(&window, preview)
            || !Self::folder_eligible(&window, preview)
            || self.details.is_drawn() == 0
            || source.is_valid() == 0
            || source.is_attached() == 0
            || source.is_drawn() == 0
            || source.is_enabled() == 0
            || control.ordinal != self.folder.get()
            || control.button.is_same(Some(&mut View::from(source))) == 0
            || !source
                .parent_view()
                .is_some_and(|mut parent| self.details.is_same(Some(&mut parent)) != 0)
            || !view_inside_client(&window, &View::from(source))
        {
            return None;
        }
        let restore_focus = source.has_focus() != 0;
        self.folder.set(match control.ordinal {
            None => Some(0),
            Some(index) if index + 1 < sample.folders().len() => Some(index + 1),
            Some(_) => None,
        });
        self.retire_search(false);
        self.page.set(Page::default());
        self.present(&window, preview);
        if !self.preview_is_current(&window, preview) {
            return None;
        }
        if let Some(appearance) = self.appearance.get() {
            self.paint(appearance);
        }
        window.layout();
        if !self.preview_is_current(&window, preview) {
            self.collapse();
            return None;
        }
        if restore_focus {
            let new_control = self.folder_control.borrow().clone();
            if let Some(control) = new_control.filter(|c| c.button.is_drawn() != 0) {
                control.button.request_focus();
            }
        }
        Some(())
    }

    fn search_eligible(&self, window: &Window, preview: &BookmarkPreview) -> bool {
        let BookmarkPreview::Ready(sample) = preview else {
            return false;
        };
        // Resize syncs the Menu before updating the titlebar's visibility.
        // This read-only Menu field needs space, not a mounted toolbar action.
        let bounds = window.client_area_bounds_in_screen();
        search_fits(
            bounds.width,
            bounds.height.saturating_sub(self.folder_height()),
            self.folder
                .get()
                .and_then(|index| sample.folders().get(index))
                .map_or(sample.titles().len(), |folder| folder.titles().len()),
            sample.launch_export_size().is_some(),
        )
    }

    fn registered_search(&self, source: &Textfield) -> bool {
        self.search.try_borrow().ok().is_some_and(|slot| {
            slot.as_ref().is_some_and(|field| {
                field.is_valid() != 0 && field.is_same(Some(&mut View::from(source))) != 0
            })
        })
    }

    fn search_event(&self, window: &Window, field: &Textfield, preview: &BookmarkPreview) -> bool {
        field.is_valid() != 0
            && field.is_attached() != 0
            && field.is_drawn() != 0
            && field.is_enabled() != 0
            && field.has_focus() != 0
            && self.registered_search(field)
            && field
                .parent_view()
                .is_some_and(|mut parent| self.details.is_same(Some(&mut parent)) != 0)
            && view_inside_client(window, &View::from(field))
            && self.search_eligible(window, preview)
            && self.preview_is_current(window, preview)
    }

    fn edit_search(self: &Rc<Self>, field: &Textfield) {
        if self.clearing_search.get() {
            return;
        }
        let Some((window, tabs)) = field.window().zip(self.tabs.upgrade()) else {
            return;
        };
        let Some(preview) = tabs.bookmark_preview(&window) else {
            return;
        };
        if !self.search_event(&window, field, preview) {
            return;
        }
        let raw = field.text();
        let units: Option<&sys::_cef_string_utf16_t> = (&raw).into();
        let query = if units.is_some_and(|data| data.length > MAX_SEARCH_BYTES) {
            TitleQuery::Rejected
        } else {
            TitleQuery::from_text(&CefString::from(&raw).to_string())
        };
        if !self.search_event(&window, field, preview) {
            return;
        }
        if query == TitleQuery::Rejected {
            self.clearing_search.set(true);
            field.set_text(Some(&CefString::from("")));
            field.clear_edit_history();
            self.clearing_search.set(false);
        }
        if !self.search_event(&window, field, preview) || *self.query.borrow() == query {
            return;
        }
        self.query.replace(query);
        self.page.set(Page::default());
        self.present(&window, preview);
        if !self.preview_is_current(&window, preview) {
            return;
        }
        window.layout();
        if self.registered_search(field) && !self.preview_is_current(&window, preview) {
            self.collapse();
        }
    }

    fn sync_search(self: &Rc<Self>, window: &Window, preview: &BookmarkPreview) {
        if !self.search_eligible(window, preview) {
            self.retire_search(true);
            return;
        }
        if self.search.borrow().is_some() {
            return;
        }
        let mut delegate = BookmarkSearch::new(Rc::downgrade(self));
        if let Some(field) = textfield_create(Some(&mut delegate)) {
            let label = CefString::from("Search titles");
            field.set_accessible_name(Some(&label));
            field.set_placeholder_text(Some(&label));
            field.set_focusable(1);
            field.set_enabled(1);
            field.set_visible(1);
            self.search.replace(Some(field.clone()));
            self.details
                .add_child_view_at(Some(&mut View::from(&field)), 1);
        }
    }

    fn retire_search(&self, restore_focus: bool) {
        let old = self.search.replace(None);
        if self.query.replace(TitleQuery::All) != TitleQuery::All {
            self.page.set(Page::default());
        }
        if let Some(field) = old.filter(|field| field.is_valid() != 0) {
            if restore_focus && field.has_focus() != 0 && self.button.is_drawn() != 0 {
                self.button.request_focus();
            }
            field.set_enabled(0);
            field.set_visible(0);
            field.set_text(Some(&CefString::from("")));
            field.clear_edit_history();
            if field
                .parent_view()
                .is_some_and(|mut parent| self.details.is_same(Some(&mut parent)) != 0)
            {
                self.details
                    .remove_child_view(Some(&mut View::from(&field)));
            }
        }
    }

    fn present(self: &Rc<Self>, window: &Window, preview: &BookmarkPreview) {
        self.sync_folders(window, preview);
        self.sync_search(window, preview);
        if !self.preview_is_current(window, preview) {
            self.collapse();
            return;
        }
        let query = self.query.borrow().clone();
        let titles = folder_titles(preview, self.folder.get(), &query);
        let mut page = self.layout_page(window, preview, self.page.get().first, true, titles.len());
        if page.paged {
            let needs_controls = self.controls.borrow().is_none();
            if needs_controls {
                if let Some(controls) = self.build_controls() {
                    self.controls.replace(Some(controls.clone()));
                    self.details
                        .add_child_view(Some(&mut View::from(&controls.row)));
                } else {
                    page = self.layout_page(window, preview, 0, false, titles.len());
                }
            }
        } else {
            self.retire_controls(true);
        }
        if !self.preview_is_current(window, preview) {
            self.collapse();
            return;
        }
        self.present_page(preview, page, &query, &titles);
        self.details.set_visible(1);
        self.set_expanded_name(true);
        if !self.preview_is_current(window, preview) {
            self.collapse();
        }
    }

    fn present_page(
        &self,
        preview: &BookmarkPreview,
        page: Page,
        query: &TitleQuery,
        titles: &[&str],
    ) {
        self.page.set(page);
        let selected = match preview {
            BookmarkPreview::Ready(sample) => self.folder.get().and_then(|index| {
                sample
                    .folders()
                    .get(index)
                    .map(|folder| (index, sample, folder))
            }),
            BookmarkPreview::Unavailable => None,
        };
        let status = if let Some((index, sample, folder)) = selected {
            let sampled = sample.folders().len();
            let prefix = if sampled < sample.total_folders() {
                format!("Folder {} of {sampled} sampled", index + 1)
            } else {
                format!("Folder {} of {sampled}", index + 1)
            };
            match query {
                TitleQuery::Rejected => format!("{prefix}: search not accepted"),
                TitleQuery::Literal(_) => format!("{prefix}: {} title matches", titles.len()),
                TitleQuery::All => {
                    let count = folder.total();
                    let noun = if count == 1 { "link" } else { "links" };
                    format!("{prefix}: {} · {count} {noun}", folder.name())
                }
            }
        } else {
            match (preview, query) {
                (BookmarkPreview::Ready(_), TitleQuery::Rejected) => {
                    "Search not accepted".to_owned()
                }
                (BookmarkPreview::Ready(sample), TitleQuery::Literal(_)) => {
                    let count = titles.len();
                    let sampled = sample.titles().len();
                    if page.paged {
                        format!(
                            "Title matches: {count} / {sampled} sampled · {}/{}",
                            page.first / page.slots + 1,
                            count.div_ceil(page.slots)
                        )
                    } else {
                        format!("Title matches: {count} / {sampled} sampled")
                    }
                }
                (BookmarkPreview::Unavailable, _) => "Bookmark preview unavailable".to_owned(),
                (BookmarkPreview::Ready(sample), _) if sample.total() == 0 => {
                    "No bookmarks in preview".to_owned()
                }
                (BookmarkPreview::Ready(sample), _) if page.paged => {
                    let total = sample.total();
                    let sampled = sample.titles().len().min(total);
                    let name = if sampled < total {
                        "Title sample"
                    } else {
                        "Titles"
                    };
                    format!(
                        "{name}: {} to {} of {sampled}",
                        page.first + 1,
                        page.first + page.shown
                    )
                }
                (BookmarkPreview::Ready(sample), _) => {
                    format!("Bookmarks: {} · Shown: {}", sample.total(), page.shown)
                }
            }
        };
        set_line(&self.status, Some(&status));
        for (index, line) in self.titles.iter().enumerate() {
            // Keep controls in place when the last page is short.
            let title = if index < page.shown {
                titles.get(page.first + index).copied()
            } else if page.paged && index < page.slots {
                Some("")
            } else {
                None
            };
            set_line(line, title);
        }
        let summary = match preview {
            BookmarkPreview::Ready(sample) if page.show_summary => {
                sample.launch_export_size().map(|stats| {
                    let folders = if stats.folders == 1 {
                        "folder"
                    } else {
                        "folders"
                    };
                    let links = if stats.links == 1 { "link" } else { "links" };
                    format!(
                        "At launch: {} {folders} · {} {links} · {} HTML bytes",
                        stats.folders, stats.links, stats.html_bytes
                    )
                })
            }
            _ => None,
        };
        set_line(&self.summary, summary.as_deref());
        let controls = self.controls.borrow().clone();
        if let Some(controls) = controls {
            let previous = page.step(titles.len(), false).is_some();
            let next = page.step(titles.len(), true).is_some();
            // Move focus to the available direction before disabling the
            // other control, so keyboard users can turn back.
            if !previous && next && controls.previous.has_focus() != 0 {
                controls.next.set_enabled(1);
                controls.next.request_focus();
            } else if !next && previous && controls.next.has_focus() != 0 {
                controls.previous.set_enabled(1);
                controls.previous.request_focus();
            }
            controls.previous.set_enabled(i32::from(previous));
            controls.next.set_enabled(i32::from(next));
        }
    }

    fn step(&self, source: &Button, forward: bool) -> Option<()> {
        let tabs = self.tabs.upgrade()?;
        let window = source.window()?;
        let menu = self.row.parent_view()?.as_panel()?;
        let controls = self.controls.try_borrow().ok()?.clone()?;
        if !self.owns(&window, &menu)
            || window.is_active() == 0
            || window.is_closed() != 0
            || menu.is_drawn() == 0
            || self.details.is_drawn() == 0
            || controls.row.is_drawn() == 0
            || source.is_valid() == 0
            || source.is_drawn() == 0
            || source.is_enabled() == 0
            || controls
                .button(forward)
                .is_same(Some(&mut View::from(source)))
                == 0
            || !source
                .parent_view()
                .is_some_and(|mut parent| controls.row.is_same(Some(&mut parent)) != 0)
            || !controls
                .row
                .parent_view()
                .is_some_and(|mut parent| self.details.is_same(Some(&mut parent)) != 0)
        {
            return None;
        }
        if !view_inside_client(&window, &View::from(source)) {
            return None;
        }
        let preview = tabs.bookmark_preview(&window)?;
        let query = self.query.borrow().clone();
        let titles = folder_titles(preview, self.folder.get(), &query);
        let page = self.page.get();
        if self.layout_page(&window, preview, page.first, true, titles.len()) != page {
            return None;
        }
        let first = page.step(titles.len(), forward)?;
        let next = self.layout_page(&window, preview, first, true, titles.len());
        self.present_page(preview, next, &query, &titles);
        Some(())
    }

    fn retire_controls(&self, restore_focus: bool) {
        // Retire these Views on collapse or loss of room, never on a page
        // turn. A press originating in a retired disclosure cannot match
        // the fresh buttons created on the next expansion.
        if let Some(controls) = self.controls.replace(None) {
            if restore_focus
                && (controls.previous.has_focus() != 0 || controls.next.has_focus() != 0)
                && self.button.is_drawn() != 0
            {
                self.button.request_focus();
            }
            controls.row.set_visible(0);
            self.details
                .remove_child_view(Some(&mut View::from(&controls.row)));
        }
    }

    fn collapse(&self) {
        self.details.set_visible(0);
        self.retire_folder_control(false);
        self.folder.set(None);
        self.retire_search(false);
        self.retire_controls(false);
        self.page.set(Page::default());
        set_line(&self.status, None);
        set_line(&self.summary, None);
        for title in &self.titles {
            set_line(title, None);
        }
        self.set_expanded_name(false);
    }

    fn set_expanded_name(&self, expanded: bool) {
        let label = if expanded {
            "Hide bookmark preview"
        } else {
            "Show bookmark preview"
        };
        self.button
            .set_accessible_name(Some(&CefString::from(label)));
    }

    pub(super) fn paint(&self, appearance: ChromeAppearance) {
        self.appearance.set(Some(appearance));
        let folder_control = self.folder_control.borrow().clone();
        if let Some(control) = folder_control {
            appearance.apply_tab(&control.button, false);
        }
        appearance.apply_tab_strip(&self.row);
        appearance.apply_tab_strip(&self.details);
        appearance.apply_tab(&self.button, self.details.is_visible() != 0);
        let controls = self.controls.borrow().clone();
        if let Some(controls) = controls {
            appearance.apply_tab_strip(&controls.row);
            appearance.apply_tab(&controls.previous, false);
            appearance.apply_tab(&controls.next, false);
        }
        let light = ((self.details.background_color() >> 16) & 0xff) >= 128;
        let foreground = if light { 0xff252138 } else { 0xfff3effe };
        for label in [&self.status, &self.summary]
            .into_iter()
            .chain(self.titles.iter())
        {
            appearance.apply_tab(label, false);
            label.set_text_color(ButtonState::DISABLED, foreground);
        }
    }
}

fn view_inside_client(window: &Window, view: &View) -> bool {
    let bounds = view.bounds_in_screen();
    let client = window.client_area_bounds_in_screen();
    bounds.width > 0
        && bounds.height > 0
        && bounds.x >= client.x
        && bounds.y >= client.y
        && bounds.x.saturating_add(bounds.width) <= client.x.saturating_add(client.width)
        && bounds.y.saturating_add(bounds.height) <= client.y.saturating_add(client.height)
}

fn folder_titles<'a>(
    preview: &'a BookmarkPreview,
    ordinal: Option<usize>,
    query: &TitleQuery,
) -> Vec<&'a str> {
    let Some(ordinal) = ordinal else {
        return matching_titles(preview, query);
    };
    let BookmarkPreview::Ready(sample) = preview else {
        return Vec::new();
    };
    sample
        .folders()
        .get(ordinal)
        .map_or_else(Vec::new, |folder| {
            folder
                .titles()
                .iter()
                .filter(|title| query.matches(title))
                .map(String::as_str)
                .collect()
        })
}

fn matching_titles<'a>(preview: &'a BookmarkPreview, query: &TitleQuery) -> Vec<&'a str> {
    match preview {
        BookmarkPreview::Ready(sample) => sample
            .titles()
            .iter()
            .filter(|title| query.matches(title))
            .map(String::as_str)
            .collect(),
        BookmarkPreview::Unavailable => Vec::new(),
    }
}

fn set_line(label: &LabelButton, value: Option<&str>) {
    let text = CefString::from(value.unwrap_or(""));
    label.set_text(Some(&text));
    label.set_accessible_name(Some(&text));
    label.set_visible(i32::from(value.is_some()));
}

wrap_button_delegate! {
    struct PreviewButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 162, height: TRIGGER_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button) else { return };
            if currently_on(ThreadId::UI) != 0 && let Some(window) = button.window() {
                tabs.toggle_bookmarks_from_menu(&window, button);
            }
        }
    }
}

wrap_textfield_delegate! {
    struct BookmarkSearch {
        listing: Weak<Listing>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 280, height: SEARCH_HEIGHT }
        }
    }

    impl TextfieldDelegate {
        fn on_after_user_action(&self, field: Option<&mut Textfield>) {
            if let Some((listing, field)) = self.listing.upgrade().zip(field) {
                listing.edit_search(field);
            }
        }

        fn on_key_event(&self, field: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            let Some((field, event)) = field.zip(event) else { return 0 };
            // Do not intercept Escape. The existing high-priority Menu
            // accelerator closes the disclosure and restores its origin.
            if event.windows_key_code != KEY_ENTER { return 0; }
            let Some(listing) = self.listing.upgrade() else { return 0 };
            let Some((window, tabs)) = field.window().zip(listing.tabs.upgrade()) else { return 0 };
            i32::from(tabs.bookmark_preview(&window).is_some_and(|preview| {
                listing.search_event(&window, field, preview)
            }))
        }
    }
}

wrap_button_delegate! {
    struct BookmarkPageButton {
        listing: Weak<Listing>,
        forward: bool,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: PAGE_BUTTON_WIDTH, height: LINE_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(listing), Some(button)) = (self.listing.upgrade(), button) else { return };
            let _ = listing.step(button, self.forward);
        }
    }
}

wrap_task! {
    struct SelectBookmarkFolder {
        listing: Weak<Listing>,
        source: Button,
    }

    impl Task {
        fn execute(&self) {
            if let Some(listing) = self.listing.upgrade() {
                let _ = listing.select_folder(&self.source);
            }
        }
    }
}

wrap_button_delegate! {
    struct BookmarkFolderButton {
        listing: Weak<Listing>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 164, height: FOLDER_CONTROL_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let Some(button) = button else { return };
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            // Finish CEF's native button dispatch before replacing its view.
            let mut task = SelectBookmarkFolder::new(self.listing.clone(), button.clone());
            let _ = post_task(ThreadId::UI, Some(&mut task));
        }
    }
}

wrap_button_delegate! {
    struct PreviewText {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 280, height: LINE_HEIGHT }
        }
    }

    impl ButtonDelegate {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_uses_only_spare_wide_space_and_keeps_existing_pages() {
        let wide = concept_titlebar::MIN_WIDTH;
        for (width, height, len, summary, expected) in [
            (0, 620, 32, false, false),
            (320, 620, 32, false, false),
            (wide - 1, 620, 32, true, false),
            (wide, 620, 32, true, true),
            (900, 620, 8, true, false),
            (900, 495, 32, true, false),
            (900, 496, 32, true, true),
            (900, 475, 32, false, true),
        ] {
            assert_eq!(search_fits(width, height, len, summary), expected);
            let usable = height - SEARCH_HEIGHT - i32::from(summary) * LINE_HEIGHT;
            if expected {
                assert_eq!(title_slots(usable), MAX_TITLES);
            }
        }
    }

    #[test]
    fn title_filter_is_literal_bounded_and_preserves_sample_order() {
        let preview = BookmarkPreview::from_titles([
            "Proof Tango",
            "Café Proof",
            "Proof Tango",
            "Only Elsewhere",
        ]);
        assert_eq!(
            matching_titles(&preview, &TitleQuery::from_text(" PROOF ")),
            ["Proof Tango", "Café Proof", "Proof Tango"]
        );
        assert_eq!(
            matching_titles(&preview, &TitleQuery::from_text("CAFÉ")),
            ["Café Proof"]
        );
        for query in [
            "not-a-title",
            ".*",
            "bad\ntext",
            &"a".repeat(MAX_SEARCH_BYTES + 1),
        ] {
            assert!(matching_titles(&preview, &TitleQuery::from_text(query)).is_empty());
        }
        assert_eq!(
            matching_titles(&preview, &TitleQuery::from_text(" ")).len(),
            4
        );
    }

    #[test]
    fn bounded_titles_fit_after_all_compact_controls() {
        assert_eq!(title_slots(0), 0);
        assert_eq!(title_slots(300), 1);
        assert_eq!(title_slots(348), 3);
        assert_eq!(title_slots(620), 8);
        assert_eq!(title_slots(i32::MAX), 8);
    }

    #[test]
    fn pages_use_the_old_height_budget_and_have_hard_endpoints() {
        let mut pos = 0;
        for (first, shown) in [(0usize, 7usize), (7, 7), (14, 7), (21, 7), (28, 4)] {
            let page = Page::for_view(320, 620, 32, pos, true, true);
            assert!(page.paged);
            assert_eq!((page.first, page.shown), (first, shown));
            assert_eq!(page.slots + 1, title_slots(620));
            assert_eq!(page.step(32, false), first.checked_sub(7));
            pos = page.step(32, true).unwrap_or(usize::MAX);
        }
        assert_eq!(pos, usize::MAX);
        assert_eq!(
            Page::for_view(900, 620, 32, 0, true, true).step(32, true),
            Some(7)
        );
    }

    #[test]
    fn compact_small_lists_and_unavailable_pagers_keep_first_page_only() {
        for (width, height, len, available, shown) in [
            (320, 300, 32, true, 1),
            (259, 620, 32, true, 8),
            (320, 620, 2, true, 2),
            (320, 620, 32, false, 8),
            (320, 620, 0, true, 0),
        ] {
            let page = Page::for_view(width, height, len, 21, available, false);
            assert!(!page.paged);
            assert_eq!((page.first, page.shown), (0, shown));
            assert_eq!(page.step(len, true), None);
        }
    }

    #[test]
    fn launch_summary_requires_spare_height_and_never_changes_paging() {
        for (width, height, has_summary, expected) in [
            (479, 620, true, false),
            (480, 465, true, false),
            (480, 466, true, true),
            (900, 620, true, true),
            (900, 620, false, false),
        ] {
            let mut stocked = Page::for_view(width, height, 32, 21, true, has_summary);
            assert_eq!(stocked.show_summary, expected);
            stocked.show_summary = false;
            assert!(stocked == Page::for_view(width, height, 32, 21, true, false));
        }
    }
}
