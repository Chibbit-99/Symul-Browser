//! Read-only native menu disclosure, backed only by the owner's startup projection.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;

use super::super::bookmark_startup::BookmarkPreview;
use super::{ChromeAppearance, Tabs};

const TRIGGER_HEIGHT: i32 = 28;
const LINE_HEIGHT: i32 = 21;
const MAX_TITLES: usize = 8;
const PAGE_BUTTON_WIDTH: i32 = 114;
const PAGE_CLIENT_MIN: i32 = 260;
// Allow the complete (max. 256 records, 1 MiB) numeric caption to fit.
// Compact previews keep their exact existing layout and focus order.
const SUMMARY_CLIENT_MIN: i32 = 480;
// Allow the compact toolbar, all stock menu rows, About, our trigger and a
// small layout margin even when the user shrinks the client to 300px.
const RESERVED_HEIGHT: i32 = 256;

fn title_slots(height: i32) -> usize {
    ((height.saturating_sub(RESERVED_HEIGHT) / LINE_HEIGHT).saturating_sub(1))
        .clamp(0, MAX_TITLES as i32) as usize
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
    page: Cell<Page>,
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
            page: Cell::new(Page::default()),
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

    fn presentation_drawn(&self, window: &Window, menu: &Panel) -> bool {
        self.owns(window, menu)
            && window.is_active() != 0
            && window.is_closed() == 0
            && menu.is_drawn() != 0
            && self.row.is_drawn() != 0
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
    ) -> Page {
        let BookmarkPreview::Ready(sample) = preview else {
            return Page::default();
        };
        let bounds = window.client_area_bounds_in_screen();
        Page::for_view(
            bounds.width,
            bounds.height,
            sample.titles().len().min(sample.total()),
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

    fn present(self: &Rc<Self>, window: &Window, preview: &BookmarkPreview) {
        let mut page = self.layout_page(window, preview, self.page.get().first, true);
        if page.paged {
            let needs_controls = self.controls.borrow().is_none();
            if needs_controls {
                if let Some(controls) = self.build_controls() {
                    self.controls.replace(Some(controls.clone()));
                    self.details
                        .add_child_view(Some(&mut View::from(&controls.row)));
                } else {
                    page = self.layout_page(window, preview, 0, false);
                }
            }
        } else {
            self.retire_controls(true);
        }
        self.present_page(preview, page);
        self.details.set_visible(1);
        self.set_expanded_name(true);
    }

    fn present_page(&self, preview: &BookmarkPreview, page: Page) {
        self.page.set(page);
        let status = match preview {
            BookmarkPreview::Unavailable => "Bookmark preview unavailable".to_owned(),
            BookmarkPreview::Ready(sample) if sample.total() == 0 => {
                "No bookmarks in preview".to_owned()
            }
            BookmarkPreview::Ready(sample) if page.paged => {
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
            BookmarkPreview::Ready(sample) => {
                format!("Bookmarks: {} · Shown: {}", sample.total(), page.shown)
            }
        };
        set_line(&self.status, Some(&status));
        for (index, line) in self.titles.iter().enumerate() {
            let title = match preview {
                BookmarkPreview::Ready(sample) if index < page.shown => {
                    sample.titles().get(page.first + index).map(String::as_str)
                }
                // Keep controls in place when the last page is short.
                // These are the existing nonfocusable inert labels.
                _ if page.paged && index < page.slots => Some(""),
                _ => None,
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
            let titles = match preview {
                BookmarkPreview::Ready(sample) => sample.titles().len().min(sample.total()),
                BookmarkPreview::Unavailable => 0,
            };
            let previous = page.step(titles, false).is_some();
            let next = page.step(titles, true).is_some();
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
        let button = source.bounds_in_screen();
        let client = window.client_area_bounds_in_screen();
        if button.width <= 0
            || button.height <= 0
            || button.x < client.x
            || button.y < client.y
            || button.x.saturating_add(button.width) > client.x.saturating_add(client.width)
            || button.y.saturating_add(button.height) > client.y.saturating_add(client.height)
        {
            return None;
        }
        let preview = tabs.bookmark_preview(&window)?;
        let BookmarkPreview::Ready(sample) = preview else {
            return None;
        };
        let page = self.page.get();
        if self.layout_page(&window, preview, page.first, true) != page {
            return None;
        }
        let first = page.step(sample.titles().len().min(sample.total()), forward)?;
        self.present_page(preview, self.layout_page(&window, preview, first, true));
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
