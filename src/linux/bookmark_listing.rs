//! Native bookmark disclosure; explicit reopen controls require a primary-owner driver.

use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;

use super::super::{
    bookmark_reopen_intent::{PresentedReview, ReviewId},
    bookmark_startup::BookmarkPreview,
};
use super::{ChromeAppearance, Tabs};

const TRIGGER_HEIGHT: i32 = 28;
const LINE_HEIGHT: i32 = 21;
const MAX_TITLES: usize = 8;
// Allow the compact toolbar, all stock menu rows, About, our trigger and a
// small layout margin even when the user shrinks the client to 300px.
const RESERVED_HEIGHT: i32 = 256;

fn title_slots(height: i32) -> usize {
    ((height.saturating_sub(RESERVED_HEIGHT) / LINE_HEIGHT).saturating_sub(1))
        .clamp(0, MAX_TITLES as i32) as usize
}

#[derive(Clone)]
pub(super) struct BookmarkListing {
    row: Panel,
    button: LabelButton,
    details: Panel,
    status: LabelButton,
    titles: [LabelButton; MAX_TITLES],
    reopen: Rc<OnceCell<Rc<ReopenControls>>>,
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
        let mut delegate = PreviewButton::new(tabs);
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
        let status = Self::line(&details)?;
        let titles = (0..MAX_TITLES)
            .map(|_| Self::line(&details))
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()?;
        details.set_visible(0);
        let listing = Self {
            row,
            button,
            details,
            status,
            titles,
            reopen: Rc::default(),
        };
        listing.set_expanded_name(false);
        Some(listing)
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

    /// Install only for the primary owner of the same validated Snapshot.
    /// The original preview stays inert unless an adapter is registered.
    pub(super) fn install_reopen(
        &self,
        window: &Window,
        menu: &Panel,
        driver: Rc<dyn BookmarkReopenDriver>,
    ) -> Option<()> {
        if !self.owns(window, menu) {
            return None;
        }
        if self.reopen.get().is_some() {
            return Some(());
        }
        let row = panel_create(None)?;
        row.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        row.set_visible(0);
        let label = Self::line(&row)?;
        let state = Rc::new(ReopenControls {
            details: self.details.clone(),
            menu: menu.clone(),
            row,
            label,
            driver,
            trigger: OnceCell::new(),
            current: RefCell::new(None),
            retired: RefCell::new(None),
            generation: Cell::new(1),
            busy: Cell::new(false),
            palette: Cell::new(None),
        });
        let trigger = state.button(Kind::Review, 0)?;
        state.trigger.set(trigger.clone()).ok()?;
        self.reopen.set(state.clone()).ok()?;
        state.row.add_child_view(Some(&mut View::from(&trigger)));
        self.details
            .add_child_view(Some(&mut View::from(&state.row)));
        Some(())
    }

    pub(super) fn revoke_reopen(&self, window: &Window, menu: &Panel) {
        if self.owns(window, menu)
            && let Some(reopen) = self.reopen.get()
        {
            reopen.hide(window);
        }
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
            self.present(window, preview);
        }
    }

    pub(super) fn toggle(
        &self,
        window: &Window,
        menu: &Panel,
        source: &Button,
        preview: &BookmarkPreview,
    ) -> bool {
        if !self.owns(window, menu)
            || window.is_active() == 0
            || window.is_closed() != 0
            || menu.is_drawn() == 0
            || self.row.is_drawn() == 0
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
            self.present(window, preview);
        } else {
            self.collapse(window);
        }
        true
    }

    pub(super) fn close(&self, window: &Window, menu: &Panel) -> bool {
        // Deactivation invalidates permission to render. It still leaves us
        // free to clear data from the exact same attached native controls.
        if !self.owns(window, menu) {
            return false;
        }
        let visible = self.row.is_visible() != 0 || self.details.is_visible() != 0;
        if visible {
            self.collapse(window);
            self.row.set_visible(0);
        }
        visible
    }

    fn present(&self, window: &Window, preview: &BookmarkPreview) {
        let bounds = window.client_area_bounds_in_screen();
        let reopen = self.reopen.get().filter(|controls| {
            fits(bounds.width, bounds.height)
                && matches!(preview, BookmarkPreview::Ready { total: 1, .. })
                && controls.driver.available(window)
        });
        if reopen.is_none()
            && let Some(state) = self.reopen.get()
        {
            state.hide(window);
        }
        let height = bounds
            .height
            .saturating_sub(if reopen.is_some() { REOPEN_HEIGHT } else { 0 });
        let shown = if let BookmarkPreview::Ready { titles, total } = preview {
            titles.len().min(*total).min(title_slots(height))
        } else {
            0
        };
        let status = match preview {
            BookmarkPreview::Unavailable => "Bookmark preview unavailable".to_owned(),
            BookmarkPreview::Ready { total: 0, .. } => "No bookmarks in preview".to_owned(),
            BookmarkPreview::Ready { total, .. } => format!("Bookmarks: {total} · Shown: {shown}"),
        };
        set_line(&self.status, Some(&status));
        for (index, line) in self.titles.iter().enumerate() {
            let title = match preview {
                BookmarkPreview::Ready { titles, .. } if index < shown => {
                    titles.get(index).map(String::as_str)
                }
                _ => None,
            };
            set_line(line, title);
        }
        self.details.set_visible(1);
        if let Some(reopen) = reopen {
            reopen.show(window);
        }

        self.set_expanded_name(true);
    }

    fn collapse(&self, window: &Window) {
        self.details.set_visible(0);
        if let Some(reopen) = self.reopen.get() {
            reopen.hide(window);
        }
        set_line(&self.status, None);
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
        if let Some(reopen) = self.reopen.get() {
            reopen.paint(appearance);
        }
        let light = ((self.details.background_color() >> 16) & 0xff) >= 128;
        let foreground = if light { 0xff252138 } else { 0xfff3effe };
        for label in std::iter::once(&self.status).chain(self.titles.iter()) {
            appearance.apply_tab(label, false);
            label.set_text_color(ButtonState::DISABLED, foreground);
        }
    }
}

const REOPEN_HEIGHT: i32 = LINE_HEIGHT + 2 * TRIGGER_HEIGHT;

fn client_size(window: &Window) -> (i32, i32) {
    let bounds = window.client_area_bounds_in_screen();
    (bounds.width, bounds.height)
}

fn fits(width: i32, height: i32) -> bool {
    width >= 300 && height >= RESERVED_HEIGHT + REOPEN_HEIGHT + 2 * LINE_HEIGHT
}

fn label_fits(origin: &str, width: i32) -> bool {
    // Do not authorize from a truncated origin in a small window.
    usize::try_from(width.saturating_sub(32) / 13).is_ok_and(|max| origin.len() <= max)
}

/// Authority stays with the owner. The listing never receives a URL.
pub(super) trait BookmarkReopenDriver {
    fn available(&self, window: &Window) -> bool;
    fn begin(&self, window: &Window, review: &BookmarkActivation) -> Option<PresentedReview>;
    fn open(&self, window: &Window, open: BookmarkActivation, review: ReviewId);
    fn cancel(&self, window: &Window, exact_review: ReviewId);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Review,
    Open,
    Cancel,
}

/// A fragile UI receipt, not authorization or permission to reserve a tab.
#[derive(Clone)]
pub(in crate::linux) struct BookmarkActivation {
    owner: Weak<ReopenControls>,
    view: Button,
    kind: Kind,
    generation: u64,
}

impl BookmarkActivation {
    pub(in crate::linux) fn is_review_live(&self, window: &Window) -> bool {
        self.kind == Kind::Review && self.is_live(window)
    }

    pub(in crate::linux) fn is_open_live(&self, window: &Window) -> bool {
        self.kind == Kind::Open && self.is_live(window)
    }

    fn is_live(&self, window: &Window) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|owner| owner.matches(window, self))
    }
}

#[derive(Clone)]
struct ReviewViews {
    id: ReviewId,
    client_size: (i32, i32),
    label: String,
    open: LabelButton,
    cancel: LabelButton,
}

struct ReopenControls {
    details: Panel,
    menu: Panel,
    row: Panel,
    label: LabelButton,
    driver: Rc<dyn BookmarkReopenDriver>,
    trigger: OnceCell<LabelButton>,
    current: RefCell<Option<ReviewViews>>,
    retired: RefCell<Option<ReviewViews>>,
    generation: Cell<u64>,
    busy: Cell<bool>,
    palette: Cell<Option<ChromeAppearance>>,
}

// Temporary native fixture trace. Never print a URL, title, ID, path, or input.
#[cfg(debug_assertions)]
fn review_trace_enabled() -> bool {
    std::env::var("SYMUL_FIXTURE_BOOKMARK_REVIEW_TRACE")
        .ok()
        .as_deref()
        == Some("1")
}

fn review_trace(stage: &'static str) {
    #[cfg(debug_assertions)]
    if review_trace_enabled() {
        eprintln!("SYMUL_BOOKMARK_REVIEW_TRACE {stage}");
    }
    #[cfg(not(debug_assertions))]
    let _ = stage;
}

impl ReopenControls {
    fn button(self: &Rc<Self>, kind: Kind, generation: u64) -> Option<LabelButton> {
        let title = CefString::from(match kind {
            Kind::Review => "Review saved bookmark",
            Kind::Open => "Open saved bookmark in this tab",
            Kind::Cancel => "Cancel bookmark review",
        });
        let mut delegate = ReopenButton::new(Rc::downgrade(self), kind, generation);
        let button = label_button_create(Some(&mut delegate), Some(&title))?;
        button.set_accessible_name(Some(&title));
        button.set_focusable(1);
        show_button(&button, false);
        Some(button)
    }

    fn matches(&self, window: &Window, action: &BookmarkActivation) -> bool {
        if currently_on(ThreadId::UI) == 0
            || window.is_valid() == 0
            || window.is_closed() != 0
            || window.is_active() == 0
            || self.generation.get() != action.generation
            || action.generation == u64::MAX
            || self.menu.is_drawn() == 0
            || self.row.is_drawn() == 0
            || action.view.is_valid() == 0
            || action.view.is_drawn() == 0
            || action.view.is_enabled() == 0
            || action.view.has_focus() == 0
        {
            return false;
        }
        let size = client_size(window);
        if !fits(size.0, size.1) {
            return false;
        }
        let Some(mut owner) = self.menu.window().map(|owner| View::from(&owner)) else {
            return false;
        };
        let Some(mut menu) = self.details.parent_view() else {
            return false;
        };
        let Some(mut details) = self.row.parent_view() else {
            return false;
        };
        let Some(mut row) = action.view.parent_view() else {
            return false;
        };
        if window.is_same(Some(&mut owner)) == 0
            || self.menu.is_same(Some(&mut menu)) == 0
            || self.details.is_same(Some(&mut details)) == 0
            || self.row.is_same(Some(&mut row)) == 0
        {
            return false;
        }
        let current = self.current.borrow().clone();
        let registered = match (action.kind, current) {
            (Kind::Review, None) => self.trigger.get().cloned(),
            (Kind::Open, Some(views))
                if views.client_size == size && label_fits(&views.label, size.0) =>
            {
                Some(views.open)
            }
            (Kind::Cancel, Some(views)) if views.client_size == size => Some(views.cancel),
            _ => None,
        };
        registered.is_some_and(|view| {
            view.is_same(Some(&mut View::from(&action.view))) != 0
                && self.generation.get() == action.generation
        })
    }

    fn show(&self, window: &Window) {
        let width = window.client_area_bounds_in_screen().width;
        let clipped = self
            .current
            .borrow()
            .as_ref()
            .is_some_and(|views| !label_fits(&views.label, width));
        if clipped {
            self.retire(window);
        }
        self.row.set_visible(1);
        let ready = self.current.borrow().is_none();
        if let Some(trigger) = self.trigger.get() {
            show_button(trigger, ready);
        }
    }

    fn hide(&self, window: &Window) {
        self.retire(window);
        self.row.set_visible(0);
    }

    fn retire(&self, window: &Window) {
        self.generation.set(self.generation.get().saturating_add(1));
        let prior = self.current.borrow_mut().take();
        set_line(&self.label, None);
        if let Some(prior) = prior {
            show_button(&prior.open, false);
            show_button(&prior.cancel, false);
            let id = prior.id;
            self.retired.replace(Some(prior));
            self.driver.cancel(window, id);
        }
    }

    fn paint(&self, appearance: ChromeAppearance) {
        self.palette.set(Some(appearance));
        appearance.apply_tab_strip(&self.row);
        let light = ((self.row.background_color() >> 16) & 0xff) >= 128;
        appearance.apply_tab(&self.label, false);
        self.label.set_text_color(
            ButtonState::DISABLED,
            if light { 0xff252138 } else { 0xfff3effe },
        );
        if let Some(trigger) = self.trigger.get() {
            appearance.apply_tab(trigger, false);
        }
        let current = self.current.borrow().clone();
        if let Some(views) = current {
            appearance.apply_tab(&views.cancel, false);
            appearance.apply_tab(&views.open, true);
        }
    }

    fn activate(self: &Rc<Self>, window: &Window, action: BookmarkActivation) {
        if action.kind == Kind::Review {
            #[cfg(debug_assertions)]
            if review_trace_enabled() {
                review_trace(if action.view.has_focus() == 0 {
                    "native-review-not-focused"
                } else {
                    "native-review-focused"
                });
            }
        }
        if !action.is_live(window) || self.busy.replace(true) {
            if action.kind == Kind::Review {
                review_trace("initial-proof-or-busy");
            }
            return;
        }
        match action.kind {
            Kind::Review => {
                if let Some(review) = self.driver.begin(window, &action) {
                    review_trace("source-admitted");
                    if !self.present(window, &action, &review) {
                        self.driver.cancel(window, review.id);
                    }
                } else {
                    review_trace("source-rejected");
                }
            }
            Kind::Cancel => {
                self.retire(window);
                if self.row.is_drawn() != 0
                    && let Some(trigger) = self.trigger.get()
                {
                    show_button(trigger, true);
                    window.layout();
                    if trigger.is_drawn() != 0 {
                        trigger.request_focus();
                    }
                }
            }
            Kind::Open => {
                let review = self.current.borrow().as_ref().map(|views| views.id);
                if let Some(review) = review {
                    self.driver.open(window, action, review);
                }
            }
        }
        self.busy.set(false);
    }

    fn present(
        self: &Rc<Self>,
        window: &Window,
        action: &BookmarkActivation,
        review: &PresentedReview,
    ) -> bool {
        let Some(next) = action
            .generation
            .checked_add(1)
            .filter(|next| *next != u64::MAX)
        else {
            return false;
        };
        let scheme = if review.secure { "https" } else { "http" };
        let label = format!("{scheme}://{}:{}", review.host, review.port);
        let size = client_size(window);
        if !label_fits(&label, size.0) {
            review_trace("origin-does-not-fit");
            return false;
        }
        let (Some(cancel), Some(open)) = (
            self.button(Kind::Cancel, next),
            self.button(Kind::Open, next),
        ) else {
            review_trace("native-control-creation-failed");
            return false;
        };
        if client_size(window) != size || !action.is_live(window) {
            review_trace("pre-attach-proof-rejected");
            return false;
        }
        // Remove old controls from a *separate* Review delegate, never from
        // their own callback. Each presentation gets new native View objects.
        let retired = self.retired.replace(None);
        if let Some(old) = retired {
            self.row.remove_child_view(Some(&mut View::from(&old.open)));
            self.row
                .remove_child_view(Some(&mut View::from(&old.cancel)));
        }
        self.row.add_child_view(Some(&mut View::from(&cancel)));
        self.row.add_child_view(Some(&mut View::from(&open)));
        if client_size(window) != size || !action.is_live(window) {
            review_trace("post-attach-proof-rejected");
            self.retired.replace(Some(ReviewViews {
                id: review.id,
                client_size: size,
                label,
                open,
                cancel,
            }));
            return false;
        }
        self.generation.set(next);
        self.current.replace(Some(ReviewViews {
            id: review.id,
            client_size: size,
            label: label.clone(),
            open: open.clone(),
            cancel: cancel.clone(),
        }));
        if let Some(trigger) = self.trigger.get() {
            show_button(trigger, false);
        }
        set_line(&self.label, Some(&label));
        show_button(&cancel, self.generation.get() == next);
        show_button(&open, self.generation.get() == next);
        if let Some(appearance) = self.palette.get() {
            self.paint(appearance);
        }
        window.layout();
        // Cancel takes focus initially, not Open (including a held Enter).
        if self.generation.get() == next && cancel.is_drawn() != 0 {
            cancel.request_focus();
        }
        if self.generation.get() == next {
            #[cfg(debug_assertions)]
            if review_trace_enabled() {
                review_trace(if cancel.is_drawn() == 0 {
                    "cancel-not-drawn"
                } else if cancel.has_focus() == 0 {
                    "drawn-cancel-not-focused"
                } else {
                    "drawn-cancel-focused"
                });
                review_trace(if open.is_drawn() == 0 {
                    "open-not-drawn"
                } else {
                    "open-drawn"
                });
            }
            true
        } else {
            review_trace("presentation-revoked");
            // A reentrant dismissal may occur inside set_line or set_visible.
            // Clear only this retired presentation; busy guards newer ones.
            show_button(&open, false);
            show_button(&cancel, false);
            set_line(&self.label, None);
            false
        }
    }
}

fn show_button(button: &LabelButton, show: bool) {
    button.set_visible(i32::from(show));
    button.set_enabled(i32::from(show));
}

wrap_button_delegate! {
    struct ReopenButton { owner: Weak<ReopenControls>, kind: Kind, generation: u64 }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 244, height: TRIGGER_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(owner), Some(button)) = (self.owner.upgrade(), button) else { return };
            let Some(window) = button.window() else { return };
            let generation = if self.kind == Kind::Review { owner.generation.get() } else { self.generation };
            owner.activate(&window, BookmarkActivation {
                owner: self.owner.clone(), view: button.clone(), kind: self.kind, generation,
            });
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
    fn reopen_layout_reserves_rows_and_refuses_partial_origins() {
        assert!(!fits(299, 600));
        assert!(!fits(320, 374));
        assert!(fits(320, 375));
        assert_eq!(title_slots(375 - REOPEN_HEIGHT), 1);
        assert!(label_fits("http://127.0.0.1:8123", 320));
        assert!(!label_fits("https://long-name.example.invalid:8443", 320));
    }

    #[test]
    fn bounded_titles_fit_after_all_compact_controls() {
        assert_eq!(title_slots(0), 0);
        assert_eq!(title_slots(300), 1);
        assert_eq!(title_slots(348), 3);
        assert_eq!(title_slots(620), 8);
        assert_eq!(title_slots(i32::MAX), 8);
    }
}
